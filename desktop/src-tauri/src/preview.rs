// The Browser panel's developer tools: a preview proxy and a screenshot of the preview.
//
// A frame of another origin cannot be inspected from the app's page. So the panel shows a local dev
// server through a small proxy on 127.0.0.1 that adds one script (preview_agent.js) to its HTML pages;
// the script reports console lines, requests, the page's address and a picked element to the panel by
// postMessage, and the panel takes them as untrusted text. The frame stays what it was before: a
// sandboxed frame of a loopback origin that is not the app's. Tauri never gives a frame the bridge, and
// no capability names a remote origin, so the page cannot call a command (tests below check the config).
//
// The proxy forwards only to the one loopback address it was started for, answers only requests whose
// Host is its own address (a page elsewhere cannot reach it through DNS rebinding) and that carry no
// Origin or its own (another site's request must not pass the dev server's origin checks), and passes
// everything that is not an HTML page (scripts, images, web sockets for hot reload) through untouched.
//
// An https dev server is reached over TLS that accepts its self-signed certificate, but only for the names localhost
// and 127.0.0.1 and only once the socket's other end is a loopback address; a server that does not speak TLS gets
// plain http instead (once tried, the proxy remembers). The frame still loads the proxy's own http origin.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

const AGENT_JS: &str = include_str!("preview_agent.js");
/// The script with the app's origins it talks to.
static AGENT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    AGENT_JS.replacen(r#"/*APP_ORIGINS*/["tauri://localhost"]"#, &app_origins(cfg!(windows), cfg!(debug_assertions)), 1)
});
/// The bundled app's origin (Windows serves it over http://<scheme>.localhost), and in a dev build the dev server's too.
fn app_origins(windows: bool, dev: bool) -> String {
    let app = if windows { "http://tauri.localhost" } else { "tauri://localhost" };
    format!(r#"["{app}"{}]"#, if dev { r#","http://localhost:5173""# } else { "" })
}
const AGENT_PATH: &str = "/__practorum/agent.js";
const UP_PATH: &str = "/__practorum/up";
const COOKIE_PATH: &str = "/__practorum/cookie";
/// The panel's own load of a page carries this secret (in the address preview_proxy gives), which the proxy takes off
/// before the dev server sees it: with it, or from the page itself (same origin), a request gets the jar's cookies;
/// another site's request to the proxy never does.
const PASS_KEY: &str = "__practorum_pass";
static PASS: LazyLock<String> = LazyLock::new(|| prefix().unwrap_or_default());
const MAX_HEAD: usize = 64 * 1024;
const MAX_HTML: usize = 20 * 1024 * 1024;

/// (target host, target port) → the proxy's port and whether it speaks TLS to the dev server now; one proxy per dev
/// server, kept while the app runs.
type Proxies = HashMap<(String, u16), (u16, Arc<AtomicBool>)>;
static PROXIES: LazyLock<Mutex<Proxies>> = LazyLock::new(Default::default);

/// A dev server address the panel may show: http or https on localhost or 127.0.0.1. Gives host, port and path.
fn parse_target(raw: &str) -> Result<(String, u16, String), String> {
    let u = url::Url::parse(raw).map_err(|_| "not a web address".to_string())?;
    let host = u.host_str().unwrap_or_default();
    if !matches!(u.scheme(), "http" | "https") || !(host == "localhost" || host == "127.0.0.1") {
        return Err("only localhost and 127.0.0.1 pages are shown here".into());
    }
    let port = u.port_or_known_default().unwrap_or(80);
    if PORTS.contains(&port) {   // a proxy of a proxy: the second one would take the first, this app, for the page
        return Err(format!("the ports {} to {} are the preview's own", PORTS.start, PORTS.end - 1));
    }
    Ok((host.to_string(), port, u[url::Position::BeforePath..].to_string()))
}

/// The dev server a preview proxy on `port` shows, as an address ("http://localhost:5173").
pub(crate) fn shown_at(port: u16) -> Option<String> {
    let m = PROXIES.lock().ok()?;
    let ((h, tp), (_, tls)) = m.iter().find(|(_, (p, _))| *p == port)?;
    Some(format!("{}://{h}:{tp}", if tls.load(Ordering::Relaxed) { "https" } else { "http" }))
}

/// The ports this app's preview proxies listen on (the Ports list leaves them out).
pub(crate) fn own_ports() -> Vec<u16> {
    PROXIES.lock().map(|m| m.values().map(|(p, _)| *p).collect()).unwrap_or_default()
}

/// Accepts a dev server's own (self-signed) certificate, for a loopback name only; signatures are still checked.
#[derive(Debug)]
struct Loopback(Arc<rustls::crypto::CryptoProvider>);

fn loopback_name(name: &rustls::pki_types::ServerName) -> bool {
    use rustls::pki_types::ServerName;
    match name {
        ServerName::DnsName(d) => d.as_ref().eq_ignore_ascii_case("localhost"),
        ServerName::IpAddress(ip) => std::net::IpAddr::from(*ip).is_loopback(),
        _ => false,
    }
}

/// The socket's other end must be this Mac: a "localhost" that resolves elsewhere gets no TLS (nor its certificate trust).
fn loopback_peer(a: &std::net::SocketAddr) -> io::Result<()> {
    if a.ip().is_loopback() { Ok(()) } else { Err(io::Error::new(io::ErrorKind::PermissionDenied, "not a loopback address")) }
}

impl rustls::client::danger::ServerCertVerifier for Loopback {
    fn verify_server_cert(&self, _: &rustls::pki_types::CertificateDer<'_>, _: &[rustls::pki_types::CertificateDer<'_>],
                          name: &rustls::pki_types::ServerName<'_>, _: &[u8], _: rustls::pki_types::UnixTime)
                          -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if loopback_name(name) { Ok(rustls::client::danger::ServerCertVerified::assertion()) }
        else { Err(rustls::Error::General("not a loopback dev server".into())) }
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &rustls::pki_types::CertificateDer<'_>, d: &rustls::DigitallySignedStruct)
                              -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &rustls::pki_types::CertificateDer<'_>, d: &rustls::DigitallySignedStruct)
                              -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> { self.0.signature_verification_algorithms.supported_schemes() }
}

/// ring, already in the app through the updater; post-quantum key exchange (aws-lc) adds nothing on a loopback hop.
#[allow(deprecated)]
fn ring() -> Arc<rustls::crypto::CryptoProvider> { Arc::new(rustls::crypto::ring::default_provider()) }

static TLS: LazyLock<Option<Arc<rustls::ClientConfig>>> = LazyLock::new(|| {
    let p = ring();
    let c = rustls::ClientConfig::builder_with_provider(p.clone()).with_safe_default_protocol_versions().ok()?
        .dangerous().with_custom_certificate_verifier(Arc::new(Loopback(p))).with_no_client_auth();
    Some(Arc::new(c))
});

/// The dev server's end of a proxied request: plain TCP, or one TLS stream the two pipe directions share (its socket
/// reads time out often, so a writer waits at most that long for the lock).
enum Up {
    Plain(TcpStream),
    Tls(Arc<Mutex<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>>, TcpStream),
}

impl Up {
    fn try_clone(&self) -> io::Result<Up> {
        Ok(match self { Up::Plain(s) => Up::Plain(s.try_clone()?), Up::Tls(t, s) => Up::Tls(t.clone(), s.try_clone()?) })
    }
    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        match self { Up::Plain(s) | Up::Tls(_, s) => s.shutdown(how) }
    }
}

impl Read for Up {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let t = match self { Up::Plain(s) => return s.read(buf), Up::Tls(t, _) => t };
        loop {
            let r = t.lock().map_err(|_| io::Error::other("tls lock"))?.read(buf);
            match r {
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => std::thread::sleep(Duration::from_millis(1)),
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(0),  // many dev servers close without close_notify
                r => return r,
            }
        }
    }
}

impl Write for Up {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self { Up::Plain(s) => s.write(buf), Up::Tls(t, _) => t.lock().map_err(|_| io::Error::other("tls lock"))?.write(buf) }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self { Up::Plain(s) => s.flush(), Up::Tls(t, _) => t.lock().map_err(|_| io::Error::other("tls lock"))?.flush() }
    }
}

/// A TLS connection to the dev server, handshake done; an error here means "try plain http".
fn tls_connect(host: &str, port: u16) -> io::Result<Up> {
    let s = connect(host, port)?;
    loopback_peer(&s.peer_addr()?)?;
    let cfg = TLS.clone().ok_or_else(|| io::Error::other("no TLS"))?;
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_| io::Error::other("bad name"))?;
    let mut conn = rustls::ClientConnection::new(cfg, name).map_err(io::Error::other)?;
    let mut sock = s.try_clone()?;
    sock.set_read_timeout(Some(Duration::from_secs(5)))?;
    while conn.is_handshaking() { conn.complete_io(&mut sock)?; }
    sock.set_read_timeout(Some(Duration::from_millis(20)))?;
    Ok(Up::Tls(Arc::new(Mutex::new(rustls::StreamOwned::new(conn, sock))), s))
}

/// The address to show `target` at in the panel: the same path on this dev server's proxy.
/// Root folder (canonical) → the port of its file server and its random path prefix; one per folder, kept while the app runs.
static FILE_SERVERS: LazyLock<Mutex<HashMap<String, (u16, String)>>> = LazyLock::new(Default::default);

/// 16 random bytes as hex: a file server's path prefix. Its own page's addresses carry it, another site cannot know it.
pub(crate) fn prefix() -> Result<String, String> {
    Ok(crate::account::random_bytes::<16>()?.iter().map(|x| format!("{x:02x}")).collect())
}
/// What the file server serves: web files only, by extension, with their type.
const WEB_FILES: &[(&str, &str)] = &[("html", "text/html; charset=utf-8"), ("htm", "text/html; charset=utf-8"), ("css", "text/css"),
    ("js", "text/javascript"), ("mjs", "text/javascript"), ("json", "application/json"), ("map", "application/json"), ("svg", "image/svg+xml"),
    ("png", "image/png"), ("jpg", "image/jpeg"), ("jpeg", "image/jpeg"), ("gif", "image/gif"), ("webp", "image/webp"), ("avif", "image/avif"),
    ("ico", "image/x-icon"), ("woff", "font/woff"), ("woff2", "font/woff2"), ("ttf", "font/ttf"), ("otf", "font/otf"), ("txt", "text/plain; charset=utf-8"),
    ("mp4", "video/mp4"), ("m4v", "video/mp4"), ("mov", "video/quicktime"), ("webm", "video/webm")];
/// A page may load its own files and nothing from anywhere else (no request leaves this origin).
const FILE_CSP: &str = "default-src 'self' data: blob: 'unsafe-inline'; connect-src 'self'; form-action 'none'; base-uri 'none'; webrtc 'block'";
const SVG_CSP: &str = "default-src 'self' data: 'unsafe-inline'; script-src 'none'; connect-src 'none'; form-action 'none'; base-uri 'none'; webrtc 'block'";

/// A file under `root` the file server may give out, as its full path and type: a web file type, no dotfile or
/// dot folder (.env, .git) on the way, and inside the folder once links are followed.
fn served(root: &str, rel: &str) -> Result<(PathBuf, &'static str), (&'static str, &'static str)> {
    const NO: (&str, &str) = ("403 Forbidden", "not served");
    // the name asked for and, once links are followed, the file it is: both must pass (env.html -> .env does not)
    let web = |rel: &str| -> Option<&'static str> {
        if rel.split(['/', '\\']).any(|c| c.starts_with('.')) { return None }
        let ext = rel.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        WEB_FILES.iter().find(|(e, _)| *e == ext).map(|(_, c)| *c)
    };
    let ctype = web(rel).ok_or(NO)?;
    let full = match crate::files::inside(root, rel) {
        Ok(p) => p,
        Err(e) if e == "file not found" => return Err(("404 Not Found", "no such file")),
        Err(_) => return Err(NO),
    };
    let real = Path::new(root).canonicalize().ok().and_then(|r| full.strip_prefix(r).ok().map(|p| p.to_string_lossy().into_owned()));
    match real.as_deref().and_then(web) { Some(_) => Ok((full, ctype)), None => Err(NO) }
}

fn unescape(path: &str) -> Option<String> {
    let b = path.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?, 16).ok()?);
            i += 3;
        } else { out.push(b[i]); i += 1 }
    }
    String::from_utf8(out).ok()
}

/// The address of an HTML file (or another web file) of a folder on that folder's own loopback file server, which
/// adds the panel's script to its pages and keeps every request on its own origin (see FILE_CSP).
#[tauri::command]
pub fn preview_file(root: String, path: String) -> Result<String, String> {
    crate::permissions::known(&root)?;
    served(&root, &path).map_err(|(_, why)| format!("this file is {why} in the preview"))?;
    let key = Path::new(&root).canonicalize().map_err(|_| "folder not found".to_string())?.to_string_lossy().into_owned();
    let mut map = FILE_SERVERS.lock().map_err(|e| e.to_string())?;
    let (me, pre) = match map.get(&key) {
        Some(p) => p.clone(),
        None => {
            let pre = prefix()?;
            let l = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
            let me = l.local_addr().map_err(|e| e.to_string())?.port();
            let (r, p2) = (key.clone(), pre.clone());
            std::thread::spawn(move || {
                for c in l.incoming().flatten() {
                    let (r, p2) = (r.clone(), p2.clone());
                    std::thread::spawn(move || {
                        let end = c.try_clone();
                        let _ = serve_file(c, &r, me, &p2);
                        if let Ok(mut c) = end { let _ = hang_up(&mut c); }
                    });
                }
            });
            map.insert(key, (me, pre.clone()));
            (me, pre)
        }
    };
    let mut u = url::Url::parse(&format!("http://127.0.0.1:{me}/{pre}/")).map_err(|e| e.to_string())?;
    u.path_segments_mut().map_err(|_| "bad address")?.pop().extend(path.split('/'));
    Ok(u.to_string())
}

fn serve_file(mut client: TcpStream, root: &str, me: u16, pre: &str) -> io::Result<()> {
    let mut cr = BufReader::new(client.try_clone()?);
    let _ = cr.get_ref().set_read_timeout(Some(Duration::from_secs(10)));   // on what reads: Windows keeps it per clone
    let (line, headers) = read_head(&mut cr)?;
    let own = [format!("127.0.0.1:{me}"), format!("localhost:{me}")];
    if !header(&headers, "host").is_some_and(|h| own.iter().any(|o| o == h)) {
        return respond(&mut client, "403 Forbidden", "text/plain", b"not for this host");
    }
    let mut parts = line.split(' ');
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or("/"));
    let path = target.split(['?', '#']).next().unwrap_or("/");
    if method != "GET" && method != "HEAD" { return respond(&mut client, "405 Method Not Allowed", "text/plain", b"read only") }
    if path == AGENT_PATH { return respond(&mut client, "200 OK", "text/javascript; charset=utf-8", AGENT.as_bytes()) }
    // the preview frame's origin is opaque ("null"), so its module scripts, fonts and fetches need CORS
    let cors = if header(&headers, "origin") == Some("null") { "Access-Control-Allow-Origin: null\r\n" } else { "" };
    let Some(path) = path.strip_prefix(&format!("/{pre}/")) else {
        // a root-relative address (src="/app.js") of its own page: that page's address, with the secret prefix, is the
        // Referer (Referrer-Policy below). It is sent on to the same address under the prefix, so whatever that file
        // loads in turn (a module's `./b.js`, a stylesheet's url(), a link to another page) is under the prefix too.
        // Another local client knows no prefix, so it gets no file of the folder
        let from_page = header(&headers, "referer").is_some_and(|r| own.iter().any(|o| r.starts_with(&format!("http://{o}/{pre}/"))));
        if !from_page || !target.starts_with('/') || target.chars().any(char::is_control) {
            return respond(&mut client, "403 Forbidden", "text/plain", b"not served");
        }
        return write!(client, "HTTP/1.1 307 Temporary Redirect\r\nLocation: /{pre}{target}\r\n{cors}Content-Length: 0\r\n\
                               Cache-Control: no-store\r\nConnection: close\r\n\r\n");
    };
    let Some(rel) = unescape(path) else { return respond(&mut client, "403 Forbidden", "text/plain", b"not served") };
    let (full, ctype) = match served(root, &rel) {
        Ok(x) => x,
        Err((status, why)) => return respond(&mut client, status, "text/plain", why.as_bytes()),
    };
    if ctype.starts_with("video/") {   // a media element needs no CORS
        return serve_video(client, &full, ctype, method, header(&headers, "range"));
    }
    let mut body = Vec::new();
    std::fs::File::open(&full)?.take(MAX_HTML as u64 + 1).read_to_end(&mut body)?;
    if body.len() > MAX_HTML { return respond(&mut client, "403 Forbidden", "text/plain", b"too large") }
    if ctype.starts_with("text/html") { body = inject_with(&body, NO_RTC) }
    // an SVG opened as a page (or in a frame of one) would run its own scripts, with no NO_RTC: it gets none
    let csp = if ctype.starts_with("image/svg") { SVG_CSP } else { FILE_CSP };
    write!(client, "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nContent-Security-Policy: {csp}\r\n\
                    {cors}X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer-when-downgrade\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len())?;
    if method == "GET" { client.write_all(&body)?; }
    Ok(())
}

/// A video of the folder, whole or one byte range (a player asks for ranges to seek), streamed from the file.
fn serve_video(mut client: TcpStream, full: &Path, ctype: &str, method: &str, range: Option<&str>) -> io::Result<()> {
    let mut f = std::fs::File::open(full)?;
    let len = f.metadata()?.len();
    // one range only: "bytes=a-b", "bytes=a-" or "bytes=-n"
    let want = range.and_then(|r| r.strip_prefix("bytes=")).filter(|r| !r.contains(',')).map(|r| {
        let (a, b) = r.split_once('-').unwrap_or((r, ""));
        match (a.trim().parse::<u64>().ok(), b.trim().parse::<u64>().ok()) {
            (Some(a), b) => Some((a, b.unwrap_or(u64::MAX).min(len.saturating_sub(1)))),
            (None, Some(n)) if n > 0 => Some((len.saturating_sub(n), len.saturating_sub(1))),
            _ => None,
        }
    });
    let (status, start, end) = match want {
        None => ("200 OK", 0, len.saturating_sub(1)),
        Some(Some((a, b))) if a < len && a <= b => ("206 Partial Content", a, b),
        Some(Some((a, _))) if a >= len => {   // a start past the end: not satisfiable (RFC 9110)
            return write!(client, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
        Some(_) => ("200 OK", 0, len.saturating_sub(1)),   // a Range that is not valid ("bytes=abc", "bytes=5-3") is ignored
    };
    let n = if len == 0 { 0 } else { end - start + 1 };
    let part = if status.starts_with("206") { format!("Content-Range: bytes {start}-{end}/{len}\r\n") } else { String::new() };
    write!(client, "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {n}\r\nAccept-Ranges: bytes\r\n{part}\
                    X-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
    if method == "GET" {
        f.seek(io::SeekFrom::Start(start))?;
        io::copy(&mut f.take(n), &mut client)?;
    }
    Ok(())
}

#[tauri::command]
pub fn preview_proxy(target: String) -> Result<String, String> {
    let (host, port, path) = parse_target(&target)?;
    let https = target.trim_start().get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:"));
    let mut map = PROXIES.lock().map_err(|e| e.to_string())?;
    let me = match map.get(&(host.clone(), port)) {
        Some((p, tls)) => { if https { tls.store(true, Ordering::Relaxed) } *p }
        None => {
            let tls = Arc::new(AtomicBool::new(https));
            let p = start(host.clone(), port, tls.clone()).map_err(|e| format!("could not start the preview proxy: {e}"))?;
            map.insert((host, port), (p, tls));
            p
        }
    };
    let (path, frag) = path.split_once('#').map_or((path.as_str(), String::new()), |(p, f)| (p, format!("#{f}")));
    Ok(with_pass(&format!("http://127.0.0.1:{me}{path}{frag}")))
}

/// Whether a Location resolves, as a browser reads it ("/\\x", "//x" and "http://127.0.0.1:5173.evil" included), to this
/// proxy itself (`mine` is "http://127.0.0.1:<port>"): only then may the pass go with it.
fn on_proxy(mine: &str, loc: &str) -> bool {
    let (Ok(base), true) = (url::Url::parse(mine), !loc.chars().any(char::is_control)) else { return false };
    base.join(loc).is_ok_and(|u| u.scheme() == "http" && u.host_str() == Some("127.0.0.1")   // the address it listens on: "localhost" may be ::1, another listener
        && u.port() == base.port() && u.username().is_empty() && u.password().is_none())
}

/// `url` with the panel's pass added to its query (before any fragment).
fn with_pass(url: &str) -> String {
    if PASS.is_empty() { return url.into() }
    let (u, frag) = url.split_once('#').map_or((url, String::new()), |(u, f)| (u, format!("#{f}")));
    format!("{u}{}{PASS_KEY}={}{frag}", if u.contains('?') { '&' } else { '?' }, *PASS)
}

/// `url` without the panel's pass in its query.
fn without_pass(url: &str) -> String {
    if PASS.is_empty() { return url.into() }
    let want = format!("{PASS_KEY}={}", *PASS);
    let Some((p, q)) = url.split_once('?') else { return url.into() };
    let (q, frag) = q.split_once('#').map_or((q, String::new()), |(q, f)| (q, format!("#{f}")));
    let keep: Vec<&str> = q.split('&').filter(|kv| *kv != want).collect();
    if keep.is_empty() { format!("{p}{frag}") } else { format!("{p}?{}{frag}", keep.join("&")) }
}

/// The request line without the panel's pass, and whether it had it.
fn take_pass(line: &str) -> (String, bool) {
    let mut parts = line.splitn(3, ' ');
    let (m, target, v) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let Some((p, q)) = target.split_once('?') else { return (line.into(), false) };
    let want = format!("{PASS_KEY}={}", *PASS);
    let keep: Vec<&str> = q.split('&').filter(|kv| PASS.is_empty() || *kv != want).collect();
    if keep.len() == q.split('&').count() { return (line.into(), false) }
    let t = if keep.is_empty() { p.to_string() } else { format!("{p}?{}", keep.join("&")) };
    (format!("{m} {t} {v}"), true)
}

/// Where the proxies listen: practorum/sandbox.py closes these ports to every sandboxed command on macOS, as a proxy sends the
/// page's cookies along.
const PORTS: std::ops::Range<u16> = 47800..47864;

fn start(host: String, port: u16, tls: Arc<AtomicBool>) -> io::Result<u16> {
    let l = PORTS.clone().find_map(|p| TcpListener::bind(("127.0.0.1", p)).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::AddrInUse, format!("the ports {} to {} are all in use", PORTS.start, PORTS.end - 1)))?;
    let me = l.local_addr()?.port();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let (h, tls) = (host.clone(), tls.clone());
            std::thread::spawn(move || { let _ = serve(c, &h, port, me, &tls); });
        }
    });
    Ok(me)
}

/// The head of a request or response: its first line and its headers.
fn read_head(r: &mut impl BufRead) -> io::Result<(String, Vec<(String, String)>)> {
    let (mut first, mut headers, mut total) = (String::new(), Vec::new(), 0);
    loop {
        let mut buf = Vec::new();
        let n = r.read_until(b'\n', &mut buf)?;
        total += n;
        if n == 0 || total > MAX_HEAD {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "no complete head"));
        }
        let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
        if first.is_empty() { first = line; continue }
        if line.is_empty() { return Ok((first, headers)) }
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
}

fn header<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
    h.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

fn respond(c: &mut TcpStream, status: &str, ctype: &str, body: &[u8]) -> io::Result<()> {
    write!(c, "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len())?;
    c.write_all(body)?;
    hang_up(c)
}

/// Closing with a request body unread resets the connection, and the answer can be lost with it.
fn hang_up(c: &mut TcpStream) -> io::Result<()> {
    c.shutdown(Shutdown::Write)?;
    c.set_read_timeout(Some(Duration::from_millis(300)))?;
    let _ = io::copy(&mut c.take(1 << 20), &mut io::sink());
    Ok(())
}

/// A connection to the dev server; only to a loopback address ("localhost" that resolves elsewhere is refused).
fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    let mut last = io::Error::new(io::ErrorKind::PermissionDenied, "not a loopback address");
    for a in (host, port).to_socket_addrs()?.filter(|a| a.ip().is_loopback()) {
        match TcpStream::connect_timeout(&a, Duration::from_secs(5)) { Ok(s) => return Ok(s), Err(e) => last = e }
    }
    Err(last)
}

/// Whether the app's own web view is at the other end of `c`. On Linux the sandbox cannot close single ports, so any program could
/// ask here and say it is the page: there only a socket of WebKit's network process, a child of this one, counts.
#[cfg(target_os = "linux")]
fn from_web_view(c: &TcpStream) -> bool {
    let (Ok(std::net::SocketAddr::V4(peer)), Ok(std::net::SocketAddr::V4(here))) = (c.peer_addr(), c.local_addr()) else { return false };
    let row = |a: std::net::SocketAddrV4| format!("{:08X}:{:04X}", u32::from_ne_bytes(a.ip().octets()), a.port());
    let (from, to) = (row(peer), row(here));
    let table = std::fs::read_to_string("/proc/net/tcp").unwrap_or_default();
    let Some(inode) = table.lines().map(|l| l.split_whitespace().collect::<Vec<_>>())
        .find(|f| f.len() > 9 && f[1] == from && f[2] == to).map(|f| f[9].to_string()) else { return false };
    let (me, socket) = (std::process::id().to_string(), format!("socket:[{inode}]"));
    let holds = |p: &Path| std::fs::read_dir(p.join("fd")).into_iter().flatten().flatten()
        .any(|f| std::fs::read_link(f.path()).is_ok_and(|l| l.as_os_str() == socket.as_str()));
    cfg!(test) && holds(Path::new("/proc/self")) || std::fs::read_dir("/proc").into_iter().flatten().flatten().any(|e| {
        // "<pid> (<name>) <state> <parent> ..."; the kernel cuts a name after 15 characters
        std::fs::read_to_string(e.path().join("stat")).ok().and_then(|s| {
            let (name, rest) = s.split_once('(')?.1.rsplit_once(')')?;
            Some(name.starts_with("WebKitNetwork") && rest.split_whitespace().nth(1) == Some(me.as_str()))
        }).unwrap_or(false) && holds(&e.path())
    })
}

/// macOS: the sandbox closes `PORTS`. Windows: builds run in WSL, whose network does not reach this address as it comes.
#[cfg(not(target_os = "linux"))]
fn from_web_view(_: &TcpStream) -> bool { true }

fn serve(mut client: TcpStream, host: &str, port: u16, me: u16, tls: &AtomicBool) -> io::Result<()> {
    let mut cr = BufReader::new(client.try_clone()?);
    let _ = cr.get_ref().set_read_timeout(Some(Duration::from_secs(10)));  // a client that never sends its head does not keep a thread
    let (line, headers) = read_head(&mut cr)?;
    let _ = cr.get_ref().set_read_timeout(None);  // the body and a web socket may idle as long as they like
    let (line, passed) = take_pass(&line);
    // the page's own requests (WebKit says same-origin, or none for a typed address) and the panel's load; a request
    // that says nothing (curl, another process) gets no cookie
    let ours = passed || header(&headers, "sec-fetch-site").is_some_and(|s| s == "same-origin" || s == "none") && from_web_view(&client);
    let own = [format!("127.0.0.1:{me}"), format!("localhost:{me}")];
    if !header(&headers, "host").is_some_and(|h| own.iter().any(|o| o == h)) {
        return respond(&mut client, "403 Forbidden", "text/plain", b"not for this host");
    }
    let mut parts = line.split(' ');
    let (method, path) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("/"));
    if path.split('?').next() == Some(AGENT_PATH) {
        return respond(&mut client, "200 OK", "text/javascript; charset=utf-8", AGENT.as_bytes());
    }
    if path.split('?').next() == Some(UP_PATH) {  // the error page asks whether the dev server listens yet
        return match connect(host, port) {
            Ok(_) => respond(&mut client, "200 OK", "text/plain", b"up"),
            Err(_) => respond(&mut client, "503 Service Unavailable", "text/plain", b"down"),
        };
    }
    let mine = format!("http://127.0.0.1:{me}");
    // a request another site's page sends here must not pass the dev server's own origin checks as the dev server
    if header(&headers, "origin").is_some_and(|o| o != mine && o != format!("http://localhost:{me}")) {
        return respond(&mut client, "403 Forbidden", "text/plain", b"not from the preview");
    }
    let req_path = path.split(['?', '#']).next().unwrap_or("/").to_string();
    if req_path == COOKIE_PATH { return cookie_api(&mut client, &mut cr, &method, path, &headers, host) }
    let https = tls.load(Ordering::Relaxed);
    let tried = https.then(|| tls_connect(host, port));
    let fell_back = matches!(tried, Some(Err(_)));
    let up = match tried {
        Some(Ok(t)) => Ok(t),
        Some(Err(e)) if e.kind() == io::ErrorKind::ConnectionRefused => Err(e),
        // not a TLS server (or a TLS error): plain http once, and from then on if an http answer comes (in `answer`)
        Some(Err(_)) => connect(host, port).map(Up::Plain),
        None => connect(host, port).map(Up::Plain),
    };
    let mut up = match up {
        Ok(s) => s,
        Err(e) => return respond(&mut client, "502 Bad Gateway", "text/html; charset=utf-8", down_page(&format!("{}://{host}:{port}", if https { "https" } else { "http" }), &e).as_bytes()),
    };
    let theirs = format!("{}://{host}:{port}", if matches!(up, Up::Tls(..)) { "https" } else { "http" });
    let upgrade = header(&headers, "upgrade").is_some();  // a web socket (hot reload): piped as it is
    // htmx, Turbo or fetch("/partial") get their HTML as it is; a browser that does not say (or curl) gets a page
    let page = header(&headers, "sec-fetch-dest").is_none_or(|d| matches!(d.to_ascii_lowercase().as_str(), "document" | "iframe" | "frame"));
    let mut out = format!("{line}\r\n");
    for (k, v) in &headers {
        match k.to_ascii_lowercase().as_str() {
            "host" => out += &format!("Host: {host}:{port}\r\n"),
            "origin" => out += &format!("Origin: {theirs}\r\n"),
            "referer" => out += &format!("Referer: {}\r\n", without_pass(&swap_origin(v, &mine, &theirs))),   // never the pass upstream
            "accept-encoding" | "cookie" => {}  // plain bytes back, so a page can take the script; cookies come from the jar
            "connection" | "keep-alive" | "proxy-connection" if !upgrade => {}
            _ => out += &format!("{k}: {v}\r\n"),
        }
    }
    if let Some(c) = crate::preview_cookies::header(host, &req_path, false).filter(|_| ours) { out += &format!("Cookie: {c}\r\n") }
    if !upgrade { out += "Connection: close\r\n" }
    out += "\r\n";
    up.write_all(out.as_bytes())?;
    up.write_all(cr.buffer())?;  // the start of a body the head's read already took
    let (mut c_in, mut u_out) = (cr.into_inner(), up.try_clone()?);
    std::thread::spawn(move || { let _ = io::copy(&mut c_in, &mut u_out); let _ = u_out.shutdown(Shutdown::Write); });

    let plain_answered = || if fell_back { tls.store(false, Ordering::Relaxed) };
    let result = if upgrade { io::copy(&mut up, &mut client).map(|_| ()) } else { answer(&mut client, up.try_clone()?, &method, page, &theirs, &mine, ours.then_some((host, req_path.as_str())), passed, plain_answered) };
    let _ = (client.shutdown(Shutdown::Both), up.shutdown(Shutdown::Both));
    result
}

/// The page script's `document.cookie`: GET gives the cookies a script may read for the page's path (`?p=`), POST keeps
/// the one cookie in the body. Only the preview's own page (serve() already refused another Host or Origin, and a
/// browser's Sec-Fetch-Site says where a request came from).
fn cookie_api(client: &mut TcpStream, cr: &mut BufReader<TcpStream>, method: &str, path: &str, headers: &[(String, String)], host: &str) -> io::Result<()> {
    if !header(headers, "sec-fetch-site").is_some_and(|s| s == "same-origin") || !from_web_view(client) {   // WebKit always says
        return respond(client, "403 Forbidden", "text/plain", b"not from the preview");
    }
    let page = path.split_once("?p=").and_then(|(_, p)| unescape(p.split('&').next().unwrap_or(""))).filter(|p| p.starts_with('/'))
        .unwrap_or_else(|| "/".into());
    match method {
        "GET" => {
            let c = crate::preview_cookies::header(host, &page, true).unwrap_or_default();
            write!(client, "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nX-Content-Type-Options: nosniff\r\n\
                            Cache-Control: no-store\r\nConnection: close\r\n\r\n{c}", c.len())
        }
        "POST" => {
            let n = header(headers, "content-length").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
            if n > 4096 { return respond(client, "413 Payload Too Large", "text/plain", b"too large") }
            let mut body = vec![0; n];
            cr.read_exact(&mut body)?;
            if let Some(c) = crate::preview_cookies::parse(&String::from_utf8_lossy(&body), &page) { crate::preview_cookies::store(host, c, true) }
            write!(client, "HTTP/1.1 204 No Content\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")
        }
        _ => respond(client, "405 Method Not Allowed", "text/plain", b"GET or POST"),
    }
}

/// Why a dev server does not answer: a fixed code the panel translates (never the raw error text).
fn cause(e: &io::Error) -> (&'static str, &'static str) {
    match e.kind() {
        io::ErrorKind::ConnectionRefused => ("refused", "nothing is listening on that port"),
        io::ErrorKind::TimedOut => ("timeout", "the connection timed out"),
        _ => ("unreachable", "it could not be reached"),
    }
}

/// The 502 page: names the cause, carries the agent script (it reports the error to the panel) and reloads
/// itself once the dev server listens (it asks UP_PATH every second, for up to 10 minutes).
fn down_page(target: &str, e: &io::Error) -> String {
    let (code, text) = cause(e);
    format!(r#"<!doctype html><html><head><meta charset="utf-8"><script src="{AGENT_PATH}"></script>
<meta name="practorum-error" content="{code}" data-target="{target}"><title>Dev server not answering</title>
<style>body{{font:14px -apple-system,system-ui,sans-serif;color:#333;background:#fafafa;margin:0;display:grid;place-items:center;min-height:100vh}}
main{{max-width:28rem;padding:1.5rem}}h1{{font-size:1.05rem;margin:0 0 .5rem}}p{{margin:.25rem 0;color:#555}}code{{font:12px ui-monospace,monospace}}</style></head>
<body><main><h1>The dev server does not answer</h1><p><code>{target}</code>: <span>{text}</span>.</p>
<p>This page reloads by itself once the server starts.</p></main>
<script>(() => {{ let n = 0; const t = setInterval(() => {{ if (++n > 600) return clearInterval(t);
  fetch("{UP_PATH}", {{ cache: "no-store" }}).then((r) => {{ if (r.ok) {{ clearInterval(t); location.reload() }} }}, () => {{}}) }}, 1000) }})()</script>
</body></html>"#)
}

/// The dev server's response to the client: an HTML page with the script added, anything else as it is. `answered`
/// runs once an http response head has come.
/// `passed`: the panel's own load, whose redirect on this proxy keeps the pass (WebKit calls the next hop cross-site too).
/// `page`: the request loads a document (not a fetch of a fragment), so an HTML answer gets the script.
#[allow(clippy::too_many_arguments)]
fn answer(client: &mut TcpStream, up: Up, method: &str, page: bool, theirs: &str, mine: &str, jar: Option<(&str, &str)>, passed: bool, answered: impl FnOnce()) -> io::Result<()> {
    let mut ur = BufReader::new(up);
    let (status, headers) = read_head(&mut ur)?;
    if !status.starts_with("HTTP/1.") { return Err(io::Error::new(io::ErrorKind::InvalidData, "not an http answer")) }
    answered();
    let code: u16 = status.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let encoded = header(&headers, "content-encoding").is_some_and(|e| !e.eq_ignore_ascii_case("identity"));
    let html = page && method != "HEAD" && code >= 200 && code != 204 && code != 304 && !encoded
        && header(&headers, "content-type").is_some_and(|t| t.to_ascii_lowercase().contains("text/html"));
    let mut out = format!("{status}\r\n");
    for (k, v) in &headers {
        let lk = k.to_ascii_lowercase();
        if lk == "set-cookie" {  // kept by the proxy: WebKit would drop it for this third-party frame
            if let Some((h, p)) = jar && let Some(c) = crate::preview_cookies::parse(v, p) { crate::preview_cookies::store(h, c, false) }
            continue;
        }
        if html && matches!(lk.as_str(), "content-length" | "transfer-encoding" | "connection" | "keep-alive") { continue }
        let v = if lk == "location" { swap_origin(v, theirs, mine) } else { v.clone() };
        let v = if lk == "location" && passed && (300..400).contains(&code) && on_proxy(mine, &v) {
            with_pass(&v)
        } else { v };
        out += &format!("{k}: {v}\r\n");
    }
    if !html {
        client.write_all(format!("{out}\r\n").as_bytes())?;
        return io::copy(&mut ur, client).map(|_| ());
    }
    let body = if header(&headers, "transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked")) {
        dechunk(&mut ur)?
    } else {
        let n = header(&headers, "content-length").and_then(|n| n.parse::<u64>().ok()).unwrap_or(MAX_HTML as u64 + 1);
        let mut b = Vec::new();
        ur.by_ref().take(n.min(MAX_HTML as u64 + 1)).read_to_end(&mut b)?;
        b
    };
    if body.len() > MAX_HTML { return Err(io::Error::new(io::ErrorKind::InvalidData, "page too large")) }
    let body = inject(&body);
    client.write_all(format!("{out}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes())?;
    client.write_all(&body)
}

fn dechunk(r: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "bad chunk");
    let mut out = Vec::new();
    loop {
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 { return Err(bad()) }
        let n = usize::from_str_radix(line.trim().split(';').next().unwrap_or(""), 16).map_err(|_| bad())?;
        if n == 0 { return Ok(out) }  // trailers are not kept
        if n > MAX_HTML - out.len() { return Err(bad()) }  // never `out.len() + n`: a huge size wraps it
        let at = out.len();
        out.resize(at + n, 0);
        r.read_exact(&mut out[at..])?;
        let mut crlf = [0; 2];
        r.read_exact(&mut crlf)?;
    }
}

/// `url` with its origin `from` changed to `to`; unchanged when it is not at that origin (`:80` is not `:8080`).
fn swap_origin(url: &str, from: &str, to: &str) -> String {
    match url.strip_prefix(from) {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '?', '#']) => format!("{to}{rest}"),
        _ => url.to_string(),
    }
}

/// A file page has no WebRTC, which no policy governs everywhere (WebKit ignores `webrtc 'block'`) and would reach the
/// network past FILE_CSP; this runs before any script of the page: first in the document, after a doctype only. Its
/// frames (srcdoc, data:, blob:, an SVG) are other realms: FRAMES_NO_RTC, in every frame, covers them.
const NO_RTC: &str = r#"<script>for (const k of ["RTCPeerConnection", "webkitRTCPeerConnection", "RTCDataChannel", "RTCSessionDescription", "RTCIceCandidate", "RTCRtpSender", "RTCRtpReceiver", "RTCRtpTransceiver"]) try { Object.defineProperty(window, k, { value: undefined, writable: false, configurable: false }) } catch {}</script>"#;

/// The page with the agent's script first in its head (else after <html>, else at the start). A tag inside a comment
/// or inside a script, style or textarea block is not a tag, so the search skips those.
fn inject(body: &[u8]) -> Vec<u8> {
    inject_with(body, "")
}

/// The same with `first` at the very start of the document: after a byte order mark, comments and a doctype (one
/// before the doctype would put the page in quirks mode), before anything a page could run.
fn inject_with(body: &[u8], first: &str) -> Vec<u8> {
    let tag = format!("<script src=\"{AGENT_PATH}\"></script>");
    let low = body.to_ascii_lowercase();
    let start = {
        let mut i = if low.starts_with(b"\xef\xbb\xbf") { 3 } else { 0 };
        let bom = i;
        loop {
            while low.get(i).is_some_and(u8::is_ascii_whitespace) { i += 1 }
            if !low[i..].starts_with(b"<!--") { break }
            match low[i..].windows(3).position(|w| w == b"-->") { Some(k) => i += k + 3, None => { i = bom; break } }
        }
        if low[i..].starts_with(b"<!doctype") { low[i..].iter().position(|&b| b == b'>').map_or(bom, |k| i + k + 1) } else { bom }
    };
    let find = |hay: &[u8], from: usize, pat: &[u8]| hay.get(from..).and_then(|h| h.windows(pat.len()).position(|w| w == pat)).map(|i| from + i);
    let tag_at = |i: usize, name: &[u8]| low[i..].starts_with(name) && matches!(low.get(i + name.len()), Some(b'>' | b' ' | b'\t' | b'\r' | b'\n' | b'/'));
    let after = |name: &[u8]| {
        let mut i = 0;
        while let Some(j) = find(&low, i, b"<") {
            if low[j..].starts_with(b"<!--") {
                i = find(&low, j + 4, b"-->").map_or(low.len(), |k| k + 3);
                continue;
            }
            if let Some(raw) = [&b"script"[..], b"style", b"textarea"].into_iter().find(|r| tag_at(j + 1, r)) {
                let close = [&b"</"[..], raw].concat();
                i = find(&low, j + 1, &close).map_or(low.len(), |k| k + close.len());
                continue;
            }
            if tag_at(j, name) { return low[j..].iter().position(|&b| b == b'>').map(|k| j + k + 1) }
            i = j + 1;
        }
        None
    };
    let at = after(b"<head").or_else(|| after(b"<html")).unwrap_or(0).max(start);
    [&body[..start], first.as_bytes(), &body[start..at], tag.as_bytes(), &body[at..]].concat()
}

/// In every frame of the app's web views, before its own scripts: an opaque-origin frame (a file page, a chart, and
/// any frame those make: srcdoc, data:, blob:, an SVG, each a realm of its own) or a frame inside a file server's page
/// gets no WebRTC. The app's own page and a dev server's page (a real origin) keep it.
pub(crate) const FRAMES_NO_RTC: &str = r#"(() => {
  let file = self.origin === "null";
  try { for (let w = self; !file; w = w.parent) { file = /^http:\/\/(127\.0\.0\.1|localhost):\d+\/[0-9a-f]{32}\//.test(w.location.href); if (w === w.parent) break } } catch {}
  if (file) for (const k of ["RTCPeerConnection", "webkitRTCPeerConnection", "RTCDataChannel", "RTCSessionDescription", "RTCIceCandidate", "RTCRtpSender", "RTCRtpReceiver", "RTCRtpTransceiver"]) try { Object.defineProperty(window, k, { value: undefined, writable: false, configurable: false }) } catch {}
})();"#;

/// A PNG of a part of the app's own page (the preview's frame, in CSS pixels times the page zoom), saved
/// in the temp folder; gives its path. Only this app's web view is captured, never the screen.
#[tauri::command]
pub async fn preview_snapshot(webview: tauri::Webview, x: f64, y: f64, width: f64, height: f64) -> Result<String, String> {
    let ok = |v: f64| v.is_finite() && (0.0..=20000.0).contains(&v);
    if !(ok(x) && ok(y) && ok(width) && ok(height) && width >= 1.0 && height >= 1.0) {
        return Err("nothing to capture".into());
    }
    let png = snapshot(&webview, x, y, width, height)?;
    let dir = std::env::temp_dir().join("practorum-preview");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    drop_old_snapshots(&dir, Duration::from_secs(24 * 3600));
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let path = dir.join(format!("preview-{ms}.png"));
    std::fs::write(&path, png).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

/// Screenshots older than `age` go: one sent with a message was copied into its chat by then.
fn drop_old_snapshots(dir: &Path, age: Duration) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > age);
        if old && e.file_name().to_string_lossy().starts_with("preview-") { let _ = std::fs::remove_file(e.path()); }
    }
}

#[cfg(target_os = "macos")]
fn snapshot(webview: &tauri::Webview, x: f64, y: f64, w: f64, h: f64) -> Result<Vec<u8>, String> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSDictionary, NSError, NSPoint, NSRect, NSSize};
    use objc2_web_kit::{WKSnapshotConfiguration, WKWebView};
    let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<u8>, String>>();
    let fail = tx.clone();
    webview.with_webview(move |pw| {
        let Some(mtm) = MainThreadMarker::new() else { let _ = fail.send(Err("not on the main thread".into())); return };
        // SAFETY: on macOS the platform web view is the WKWebView, used here on the main thread.
        let view: &WKWebView = unsafe { &*pw.inner().cast::<WKWebView>() };
        let conf = unsafe { WKSnapshotConfiguration::new(mtm) };
        unsafe { conf.setRect(NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))) };  // WKWebView is flipped: top-left origin, like CSS
        let done = block2::RcBlock::new(move |img: *mut NSImage, _err: *mut NSError| {
            // SAFETY: WebKit hands a valid image or null.
            let png = unsafe { img.as_ref() }.and_then(|i| i.TIFFRepresentation())
                .and_then(|t| NSBitmapImageRep::imageRepWithData(&t))
                .and_then(|r| unsafe { r.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) })
                .map(|d| d.to_vec());
            let _ = tx.send(png.ok_or_else(|| "the preview could not be captured".to_string()));
        });
        unsafe { view.takeSnapshotWithConfiguration_completionHandler(Some(&conf), &done) };
    }).map_err(|e| e.to_string())?;
    rx.recv_timeout(Duration::from_secs(10)).map_err(|_| "the capture took too long".to_string())?
}

/// The site data "Clear cookies and site data" removes: the preview's own origin (its proxies and file servers listen on
/// 127.0.0.1). Never "localhost": WebKit files the app's own storage (its settings) under that name too.
fn cleared(display_name: &str) -> bool {
    display_name == "127.0.0.1"
}

/// Clear the preview's cookies and site data (every loopback preview: cookies ignore ports); gives how many sites it cleared.
#[tauri::command]
pub async fn preview_clear_data(webview: tauri::Webview) -> Result<usize, String> {
    crate::preview_cookies::clear();
    clear_data(&webview)
}

#[cfg(target_os = "macos")]
fn clear_data(webview: &tauri::Webview) -> Result<usize, String> {
    use objc2::MainThreadMarker;
    use objc2_foundation::NSArray;
    use objc2_web_kit::{WKWebsiteDataRecord, WKWebsiteDataStore};
    let (tx, rx) = std::sync::mpsc::channel::<usize>();
    webview.with_webview(move |_| {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let store = unsafe { WKWebsiteDataStore::defaultDataStore(mtm) };
        let types = unsafe { WKWebsiteDataStore::allWebsiteDataTypes(mtm) };
        let (s, ty) = (store.clone(), types.clone());
        let got = block2::RcBlock::new(move |records: std::ptr::NonNull<NSArray<WKWebsiteDataRecord>>| {
            // SAFETY: WebKit hands a valid array of its records.
            let all = unsafe { records.as_ref() };
            let ours: Vec<_> = (0..all.count()).map(|i| all.objectAtIndex(i)).filter(|r| cleared(&unsafe { r.displayName() }.to_string())).collect();
            let n = ours.len();
            let tx = tx.clone();
            let done = block2::RcBlock::new(move || { let _ = tx.send(n); });
            unsafe { s.removeDataOfTypes_forDataRecords_completionHandler(&ty, &NSArray::from_retained_slice(&ours), &done) };
        });
        unsafe { store.fetchDataRecordsOfTypes_completionHandler(&types, &got) };
    }).map_err(|e| e.to_string())?;
    rx.recv_timeout(Duration::from_secs(10)).map_err(|_| "clearing the site data took too long".to_string())
}

/// The cookies are gone already (the proxy keeps them); what a page stored itself stays, and the menu says only "Clear cookies".
#[cfg(not(target_os = "macos"))]
fn clear_data(_: &tauri::Webview) -> Result<usize, String> {
    Ok(0)
}

#[cfg(not(target_os = "macos"))]
fn snapshot(_: &tauri::Webview, _: f64, _: f64, _: f64, _: f64) -> Result<Vec<u8>, String> {
    Err("screenshots of the preview work on macOS only".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn only_loopback_http_addresses_get_a_proxy() {
        assert_eq!(parse_target("http://localhost:5173/a?b=1").unwrap(), ("localhost".into(), 5173, "/a?b=1".into()));
        assert_eq!(parse_target("http://127.0.0.1/").unwrap(), ("127.0.0.1".into(), 80, "/".into()));
        assert_eq!(parse_target("https://localhost:5173/a").unwrap(), ("localhost".into(), 5173, "/a".into()));
        for bad in ["https://192.168.1.5:3000/", "https://example.com/", "http://192.168.1.5:3000/", "http://localhost.evil.test/", "file:///etc/passwd", "localhost:5173", "http://[::1]:3000/"] {
            assert!(parse_target(bad).is_err(), "{bad} must be refused");
            assert!(preview_proxy(bad.into()).is_err());
        }
    }

    #[test]
    fn only_the_preview_origins_site_data_is_cleared() {
        assert!(cleared("127.0.0.1"), "the proxies and file servers");
        for keep in ["localhost", "", "example.com", "127.0.0.1.evil.test"] { assert!(!cleared(keep), "{keep} keeps its data") }
    }

    #[test]
    fn an_origin_is_swapped_only_when_the_address_is_at_it() {
        let (a, b) = ("http://127.0.0.1:80", "http://127.0.0.1:5555");
        assert_eq!(swap_origin("http://127.0.0.1:80/x?y", a, b), "http://127.0.0.1:5555/x?y");
        assert_eq!(swap_origin("http://127.0.0.1:80", a, b), b);
        assert_eq!(swap_origin("http://127.0.0.1:8080/x", a, b), "http://127.0.0.1:8080/x", ":80 is not :8080");
        assert_eq!(swap_origin("http://127.0.0.1:80.evil.test/", a, b), "http://127.0.0.1:80.evil.test/");
        assert_eq!(swap_origin("https://other.test/?u=http://127.0.0.1:80/", a, b), "https://other.test/?u=http://127.0.0.1:80/", "only at the start");
    }

    #[test]
    fn the_script_goes_first_into_the_head() {
        let s = format!("<script src=\"{AGENT_PATH}\"></script>");
        assert_eq!(String::from_utf8(inject(b"<!doctype html><HTML><Head lang=x><title>t</title></head>")).unwrap(),
                   format!("<!doctype html><HTML><Head lang=x>{s}<title>t</title></head>"));
        assert_eq!(String::from_utf8(inject(b"<html><header>h</header>")).unwrap(), format!("<html>{s}<header>h</header>"), "<header> is not <head>");
        assert_eq!(String::from_utf8(inject(b"plain")).unwrap(), format!("{s}plain"));
    }

    #[test]
    fn chunked_bodies_are_joined() {
        let mut r = BufReader::new(&b"5\r\nhello\r\n6;x=y\r\n world\r\n0\r\n\r\n"[..]);
        assert_eq!(dechunk(&mut r).unwrap(), b"hello world");
        assert!(dechunk(&mut BufReader::new(&b"zz\r\n"[..])).is_err());
        // a size that would wrap `len + n` is refused, never sliced
        assert!(dechunk(&mut BufReader::new(&b"1\r\nx\r\nffffffffffffffff\r\nrest"[..])).is_err());
    }

    #[test]
    fn the_script_skips_heads_in_comments_and_scripts() {
        let s = format!("<script src=\"{AGENT_PATH}\"></script>");
        let got = |p: &str| String::from_utf8(inject(p.as_bytes())).unwrap();
        assert_eq!(got("<!-- <head> moved --><html><head><title>t</title></head>"), format!("<!-- <head> moved --><html><head>{s}<title>t</title></head>"));
        assert_eq!(got("<html><script>var t = '<head >';</script><head></head>"), format!("<html><script>var t = '<head >';</script><head>{s}</head>"));
        assert_eq!(got("<html><style>/* <head> */</style><head></head>"), format!("<html><style>/* <head> */</style><head>{s}</head>"));
        assert_eq!(got("<!-- never closed <head>"), format!("{s}<!-- never closed <head>"));
    }

    #[test]
    fn old_snapshots_are_deleted() {
        let d = std::env::temp_dir().join(format!("preview-snaps-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("preview-1.png"), b"x").unwrap();
        std::fs::write(d.join("other.txt"), b"x").unwrap();
        drop_old_snapshots(&d, Duration::from_secs(3600));
        assert!(d.join("preview-1.png").exists(), "a new one stays");
        drop_old_snapshots(&d, Duration::ZERO);
        assert!(!d.join("preview-1.png").exists() && d.join("other.txt").exists(), "an old one goes, nothing else");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A dev server that answers each connection with the next canned response and reports the request head.
    fn upstream(responses: impl FnOnce(u16) -> Vec<String>) -> (u16, mpsc::Receiver<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let responses = responses(port);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for (c, resp) in l.incoming().flatten().zip(responses) {
                let mut r = BufReader::new(c.try_clone().unwrap());
                let (line, h) = read_head(&mut r).unwrap();
                let _ = tx.send(format!("{line}\n{}", h.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n")));
                let mut c = c;
                c.write_all(resp.as_bytes()).unwrap();
            }
        });
        (port, rx)
    }

    fn get(port: u16, path: &str, host: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: http://127.0.0.1:{port}\r\nAccept-Encoding: gzip\r\nConnection: keep-alive\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn the_proxy_adds_the_script_to_pages_and_passes_the_rest_through() {
        let page = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nTransfer-Encoding: chunked\r\n\r\nd\r\n<head></head>\r\n2\r\nhi\r\n0\r\n\r\n";
        let css = "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nContent-Length: 6\r\n\r\na{b:c}";
        let (port, seen) = upstream(|p| vec![page.into(), css.into(),
            format!("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{p}/next\r\nContent-Length: 0\r\n\r\n")]);
        let url = preview_proxy(format!("http://127.0.0.1:{port}/app?x=1")).unwrap();
        assert!(url.contains("/app?x=1&"), "{url}");
        let me: u16 = url.trim_start_matches("http://127.0.0.1:").split('/').next().unwrap().parse().unwrap();
        assert!(preview_proxy(format!("http://127.0.0.1:{port}/other")).unwrap().starts_with(&format!("http://127.0.0.1:{me}/other?")), "one proxy per dev server");
        let host = format!("127.0.0.1:{me}");

        let html = get(me, "/app", &host);
        let req = seen.recv().unwrap();
        assert!(req.contains(&format!("Host: 127.0.0.1:{port}")) && req.contains(&format!("Origin: http://127.0.0.1:{port}")) && !req.to_lowercase().contains("accept-encoding") && req.contains("Connection: close"), "{req}");
        let body = html.split("\r\n\r\n").nth(1).unwrap();
        assert_eq!(body, format!("<head><script src=\"{AGENT_PATH}\"></script></head>hi"));
        assert!(html.contains(&format!("Content-Length: {}", body.len())) && !html.contains("chunked"), "{html}");

        assert!(get(me, "/a.css", &host).ends_with("\r\n\r\na{b:c}"), "other files are passed through");
        seen.recv().unwrap();
        assert!(get(me, "/old", &host).contains(&format!("Location: http://127.0.0.1:{me}/next")), "a redirect stays on the proxy");
        seen.recv().unwrap();

        let js = get(me, AGENT_PATH, &host);
        assert!(js.starts_with("HTTP/1.1 200") && js.contains("postMessage") && !js.contains("__TAURI"));
        assert!(get(me, "/app", "evil.test").starts_with("HTTP/1.1 403"), "another Host (DNS rebinding) is refused");
        let mut s = TcpStream::connect(("127.0.0.1", me)).unwrap();
        write!(s, "GET /ws HTTP/1.1\r\nHost: {host}\r\nOrigin: https://evil.test\r\nUpgrade: websocket\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 403"), "another site's request is refused: {out}");
        assert!(seen.recv_timeout(Duration::from_millis(200)).is_err(), "a refused request never reaches the dev server");
    }

    /// A request to the proxy with a method, extra header lines and a body; gives the whole answer.
    fn ask(port: u16, method: &str, path: &str, more: &str, body: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{more}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    const SAME: &str = "Sec-Fetch-Site: same-origin\r\n";

    #[test]
    fn a_fetched_fragment_gets_no_script() {
        let frag = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 11\r\n\r\n<li>new</li>";
        let page = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 13\r\n\r\n<head></head>";
        let (port, _seen) = upstream(|_| vec![frag.into(), page.into()]);
        let me: u16 = preview_proxy(format!("http://127.0.0.1:{port}/")).unwrap()
            .trim_start_matches("http://127.0.0.1:").split('/').next().unwrap().parse().unwrap();
        let out = ask(me, "GET", "/partial", "Sec-Fetch-Dest: empty\r\n", "");
        assert!(out.ends_with("\r\n\r\n<li>new</li>") && !out.contains(AGENT_PATH), "{out}");
        assert!(ask(me, "GET", "/", "Sec-Fetch-Dest: iframe\r\n", "").contains(AGENT_PATH), "a page in a frame gets it");
    }

    #[test]
    fn the_proxy_keeps_the_pages_cookies_and_its_script_reads_and_writes_them() {
        let _one = crate::preview_cookies::TEST_JAR.lock().unwrap_or_else(|e| e.into_inner());
        let login = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nSet-Cookie: sid=s1; Path=/; HttpOnly\r\nSet-Cookie: theme=dark\r\nContent-Length: 2\r\n\r\nok";
        let plain = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\nok";
        let (port, seen) = upstream(|_| vec![login.into(), plain.into(), plain.into(), login.into(), plain.into(), plain.into(), plain.into()]);
        let me = proxy_port(&preview_proxy(format!("http://localhost:{port}/")).unwrap());
        let own = format!("Origin: http://127.0.0.1:{me}\r\n");

        let first = ask(me, "GET", "/login", &format!("{SAME}Cookie: native=1\r\n"), "");
        assert!(!first.to_lowercase().contains("set-cookie"), "the jar takes the cookies, the frame gets none: {first}");
        assert!(!seen.recv().unwrap().to_lowercase().contains("cookie:"), "the frame's own cookies are not sent");
        ask(me, "GET", "/api/me", SAME, "");
        let req = seen.recv().unwrap();
        assert!(req.contains("Cookie: sid=s1; theme=dark") || req.contains("Cookie: theme=dark; sid=s1"), "the next request carries them: {req}");

        let read = ask(me, "GET", "/__practorum/cookie?p=%2F", SAME, "");
        assert!(read.starts_with("HTTP/1.1 200") && read.ends_with("\r\n\r\ntheme=dark") && read.contains("nosniff"), "the script sees no HttpOnly cookie: {read}");
        assert!(ask(me, "POST", "/__practorum/cookie?p=%2F", &format!("{own}{SAME}"), "seen=yes; path=/").starts_with("HTTP/1.1 204"));
        assert!(ask(me, "POST", "/__practorum/cookie?p=%2F", &format!("{own}{SAME}"), "sid=stolen; path=/").starts_with("HTTP/1.1 204"));
        assert!(ask(me, "GET", "/__practorum/cookie?p=%2F", SAME, "").ends_with("theme=dark; seen=yes"));
        assert!(ask(me, "GET", "/__practorum/cookie?p=%2F", "", "").starts_with("HTTP/1.1 403"), "a request that does not say where it came from (curl) reads nothing");
        assert!(ask(me, "POST", "/__practorum/cookie", "Origin: https://evil.test\r\n", "x=1").starts_with("HTTP/1.1 403"), "another site cannot write");
        assert!(ask(me, "GET", "/__practorum/cookie", "Sec-Fetch-Site: cross-site\r\n", "").starts_with("HTTP/1.1 403"), "nor read");
        ask(me, "GET", "/again", SAME, "");
        let again = seen.recv().unwrap();
        assert!(again.contains("sid=s1") && !again.contains("stolen") && again.contains("seen=yes"), "{again}");

        let theirs = ask(me, "GET", "/csrf?x=1", "Sec-Fetch-Site: cross-site\r\n", "");
        let req = seen.recv().unwrap();
        assert!(!req.contains("Cookie:") && !theirs.to_lowercase().contains("set-cookie"), "another site's request carries no cookie: {req}");
        let url = preview_proxy(format!("http://localhost:{port}/home?x=1")).unwrap();
        assert!(url.ends_with(&format!("/home?x=1&{PASS_KEY}={}", *PASS)), "the panel's own load carries the pass: {url}");
        ask(me, "GET", &url[url.find("/home").unwrap()..], "Sec-Fetch-Site: cross-site\r\n", "");
        let req = seen.recv().unwrap();
        assert!(req.starts_with("GET /home?x=1 HTTP/1.1") && req.contains("sid=s1"), "the pass is taken off and the cookies go: {req}");

        ask(me, "GET", "/curl", "", "");
        assert!(!seen.recv().unwrap().contains("Cookie:"), "nor does it get the jar sent upstream");
        crate::preview_cookies::clear();
        ask(me, "GET", "/after", SAME, "");
        assert!(!seen.recv().unwrap().contains("Cookie:"), "Clear cookies empties the jar");
    }

    #[test]
    fn the_panels_load_keeps_its_pass_over_a_redirect_and_the_pass_never_goes_upstream() {
        let moved = "HTTP/1.1 302 Found\r\nLocation: /dashboard#top\r\nContent-Length: 0\r\n\r\n";
        let plain = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\nok";
        let (port, seen) = upstream(|_| vec![moved.into(), plain.into(), moved.into()]);
        let url = preview_proxy(format!("http://localhost:{port}/")).unwrap();
        let me = proxy_port(&url);
        let first = ask(me, "GET", &url[url.find(&format!(":{me}")).unwrap() + me.to_string().len() + 1..], "Sec-Fetch-Site: cross-site\r\n", "");
        assert!(first.contains(&format!("Location: /dashboard?{PASS_KEY}={}#top", *PASS)), "the next hop is the panel's load too: {first}");
        seen.recv().unwrap();
        ask(me, "GET", "/x", &format!("{SAME}Referer: http://127.0.0.1:{me}/?a=1&{PASS_KEY}={}\r\n", *PASS), "");
        let req = seen.recv().unwrap();
        assert!(req.contains(&format!("Referer: http://localhost:{port}/?a=1\n")) && !req.contains(PASS_KEY), "{req}");
        let mine = format!("http://127.0.0.1:{me}");
        for ok in ["/dashboard", "next", &format!("{mine}/a")] { assert!(on_proxy(&mine, ok), "{ok}") }
        for bad in ["//evil.test/", "/\\evil.test/", "\\\\evil.test", &format!("{mine}.evil.test/"), &format!("{mine}0/"), &format!("http://u@127.0.0.1:{me}/"),
                    "https://evil.test/", "/\tx", "javascript:alert(1)", &format!("http://localhost:{me}/a")] {
            assert!(!on_proxy(&mine, bad), "{bad}");
        }
        let other = ask(me, "GET", "/y", SAME, "");
        assert!(other.contains("Location: /dashboard#top"), "a page's own redirect gets no pass: {other}");
    }

    /// A throwaway self-signed certificate and key for "localhost", made at test time in a temp folder and deleted.
    fn test_cert() -> (Vec<rustls::pki_types::CertificateDer<'static>>, rustls::pki_types::PrivateKeyDer<'static>) {
        use rustls::pki_types::pem::PemObject;
        let d = std::env::temp_dir().join(format!("preview-tls-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&d).unwrap();
        let ok = std::process::Command::new("openssl").current_dir(&d)
            .args(["req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "1",
                   "-subj", "/CN=localhost", "-keyout", "key.pem", "-out", "cert.pem"])
            .stderr(std::process::Stdio::null()).status().unwrap().success();
        assert!(ok, "openssl made the test certificate");
        let cert = rustls::pki_types::CertificateDer::pem_file_iter(d.join("cert.pem")).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
        let key = rustls::pki_types::PrivateKeyDer::from_pem_file(d.join("key.pem")).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        (cert, key)
    }

    /// An https dev server on loopback that answers each connection with the next canned response.
    fn tls_upstream(responses: Vec<String>) -> (u16, mpsc::Receiver<String>) {
        let (cert, key) = test_cert();
        let cfg = std::sync::Arc::new(rustls::ServerConfig::builder_with_provider(ring())
            .with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(cert, key).unwrap());
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for (c, resp) in l.incoming().flatten().zip(responses) {
                let mut s = rustls::StreamOwned::new(rustls::ServerConnection::new(cfg.clone()).unwrap(), c);
                let mut r = BufReader::new(&mut s);
                let Ok((line, h)) = read_head(&mut r) else { continue };
                let _ = tx.send(format!("{line}\n{}", h.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n")));
                s.write_all(resp.as_bytes()).unwrap();
                s.conn.send_close_notify();
                let _ = s.flush();
            }
        });
        (port, rx)
    }

#[test]
    fn the_proxies_listen_where_the_sandbox_lets_no_command_ask() {
        let me = proxy_port(&preview_proxy("http://localhost:9/".into()).unwrap());
        assert!(PORTS.contains(&me), "{me}");
        assert!(preview_proxy(format!("http://localhost:{me}/")).is_err(), "and never show each other");
        let py = include_str!("../../../practorum/sandbox.py");
        assert!(py.contains(&format!("PREVIEW_PORTS = range({}, {})", PORTS.start, PORTS.end)), "the same ports in both");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn another_program_is_not_the_web_view() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let own = TcpStream::connect(("127.0.0.1", port)).unwrap();
        assert!(from_web_view(&l.accept().unwrap().0));
        drop(own);
        let mut other = std::process::Command::new("python3").args(["-c", &format!("import socket, time; s = socket.create_connection(('127.0.0.1', {port})); time.sleep(20)")]).spawn().unwrap();
        let there = l.accept().unwrap().0;
        let is = from_web_view(&there);
        let _ = (other.kill(), other.wait());
        assert!(!is);
    }

        fn proxy_port(url: &str) -> u16 { url.trim_start_matches("http://127.0.0.1:").split('/').next().unwrap().parse().unwrap() }

    #[test]
    fn an_https_dev_server_is_proxied_and_gets_the_script() {
        let page = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 15\r\n\r\n<head></head>hi";
        let (port, seen) = tls_upstream(vec![page.into(), "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\nhello".into()]);
        let url = preview_proxy(format!("https://localhost:{port}/app")).unwrap();
        assert!(url.starts_with("http://127.0.0.1:") && url.contains("/app?"), "the frame still loads the proxy's http origin: {url}");
        let me = proxy_port(&url);
        let host = format!("127.0.0.1:{me}");
        let html = get(me, "/app", &host);
        let req = seen.recv().unwrap();
        assert!(req.contains(&format!("Host: localhost:{port}")) && req.contains(&format!("Origin: https://localhost:{port}")), "{req}");
        assert_eq!(html.split("\r\n\r\n").nth(1).unwrap(), format!("<head><script src=\"{AGENT_PATH}\"></script></head>hi"), "{html}");
        assert_eq!(shown_at(me).as_deref(), Some(format!("https://localhost:{port}").as_str()));
        // a web socket (hot reload) is piped both ways through the TLS stream
        let mut s = TcpStream::connect(("127.0.0.1", me)).unwrap();
        write!(s, "GET /ws HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 101") && out.ends_with("hello"), "{out}");
        assert!(seen.recv().unwrap().starts_with("GET /ws"));
    }

    #[test]
    fn an_https_address_falls_back_to_http_on_a_tls_error() {
        let page = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 13\r\n\r\n<head></head>";
        // a plain http server: a TLS hello (first byte 0x16) gets a 400 at once, as real dev servers answer it
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (tx, seen) = mpsc::channel();
        let hellos = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h2 = hellos.clone();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut r = BufReader::new(c.try_clone().unwrap());
                if r.fill_buf().unwrap().first() == Some(&0x16) { h2.fetch_add(1, Ordering::SeqCst); let _ = c.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n"); continue }
                let (line, h) = read_head(&mut r).unwrap();
                let _ = tx.send(format!("{line}\n{}", h.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n")));
                c.write_all(page.as_bytes()).unwrap();
            }
        });
        let me = proxy_port(&preview_proxy(format!("https://127.0.0.1:{port}/")).unwrap());
        let host = format!("127.0.0.1:{me}");
        assert!(get(me, "/", &host).contains(AGENT_PATH), "the page came over plain http");
        let req = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(req.starts_with("GET / ") && req.contains(&format!("Origin: http://127.0.0.1:{port}")), "{req}");
        assert!(get(me, "/", &host).contains(AGENT_PATH));
        assert!(seen.recv_timeout(Duration::from_secs(5)).unwrap().starts_with("GET / "));
        assert_eq!(hellos.load(Ordering::SeqCst), 1, "the proxy remembers: no second TLS try");
        assert_eq!(shown_at(me).as_deref(), Some(format!("http://127.0.0.1:{port}").as_str()));
    }

    #[test]
    fn one_tls_error_does_not_turn_an_https_dev_server_into_http() {
        let page = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 13\r\n\r\n<head></head>";
        let (cert, key) = test_cert();
        let cfg = std::sync::Arc::new(rustls::ServerConfig::builder_with_provider(ring())
            .with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(cert, key).unwrap());
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            // the first connection is dropped mid-handshake (a TLS error); the plain retry gets no http answer
            for (n, c) in l.incoming().flatten().enumerate() {
                if n == 0 { drop(c); continue }
                let mut s = rustls::StreamOwned::new(rustls::ServerConnection::new(cfg.clone()).unwrap(), c);
                if read_head(&mut BufReader::new(&mut s)).is_err() { continue }
                let _ = s.write_all(page.as_bytes());
                s.conn.send_close_notify();
                let _ = s.flush();
            }
        });
        let me = proxy_port(&preview_proxy(format!("https://localhost:{port}/")).unwrap());
        let host = format!("127.0.0.1:{me}");
        assert!(!get(me, "/", &host).contains(AGENT_PATH), "the first try failed");
        assert_eq!(shown_at(me).as_deref(), Some(format!("https://localhost:{port}").as_str()), "no plain http answer: still https");
        assert!(get(me, "/", &host).contains(AGENT_PATH), "the next request is TLS again and gets the page");
    }

    #[test]
    fn tls_is_refused_for_a_name_or_peer_that_is_not_loopback() {
        use rustls::pki_types::ServerName;
        for ok in ["localhost", "127.0.0.1"] { assert!(loopback_name(&ServerName::try_from(ok).unwrap()), "{ok}") }
        for bad in ["example.com", "localhost.evil.test", "192.168.1.5", "10.0.0.1"] {
            assert!(!loopback_name(&ServerName::try_from(bad).unwrap()), "{bad} is not loopback");
        }
        let (cert, _) = test_cert();
        let v = Loopback(ring());
        use rustls::client::danger::ServerCertVerifier;
        let now = rustls::pki_types::UnixTime::now();
        assert!(v.verify_server_cert(&cert[0], &[], &ServerName::try_from("localhost").unwrap(), &[], now).is_ok());
        assert!(v.verify_server_cert(&cert[0], &[], &ServerName::try_from("example.com").unwrap(), &[], now).is_err(), "a self-signed cert elsewhere is refused");
        assert!(loopback_peer(&"127.0.0.1:443".parse().unwrap()).is_ok() && loopback_peer(&"[::1]:443".parse().unwrap()).is_ok());
        for bad in ["192.168.1.5:443", "93.184.216.34:443", "[2001:db8::1]:443"] {
            assert!(loopback_peer(&bad.parse().unwrap()).is_err(), "{bad}: localhost that resolves elsewhere is refused");
        }
        let e = connect("192.0.2.1", 80).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied, "the proxy never dials an address off this Mac: {e}");
    }

    /// A port nobody listens on. A process another test starts at that moment can inherit the listener and keep it open: then
    /// another port.
    fn closed_port() -> u16 {
        loop {
            let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
            if TcpStream::connect(("127.0.0.1", port)).is_err() { return port }
        }
    }

    #[test]
    fn a_dev_server_that_is_down_gets_a_502() {
        let port = closed_port();
        let url = preview_proxy(format!("http://127.0.0.1:{port}/")).unwrap();
        let me: u16 = url.trim_start_matches("http://127.0.0.1:").split(['/', '?']).next().unwrap().parse().unwrap();
        let page = get(me, "/", &format!("localhost:{me}"));
        assert!(page.starts_with("HTTP/1.1 502") && page.contains("Content-Type: text/html"), "{page}");
        assert!(page.contains("nothing is listening") && page.contains(&format!("<script src=\"{AGENT_PATH}\"></script>")), "{page}");
    }

    #[test]
    fn the_error_page_comes_back_when_the_server_starts() {
        let port = closed_port();
        let url = preview_proxy(format!("http://127.0.0.1:{port}/")).unwrap();
        let me: u16 = url.trim_start_matches("http://127.0.0.1:").split(['/', '?']).next().unwrap().parse().unwrap();
        let host = format!("127.0.0.1:{me}");
        assert!(get(me, UP_PATH, &host).starts_with("HTTP/1.1 503"));
        assert!(get(me, "/", &host).contains(UP_PATH), "the 502 page polls the up path");
        let _l = TcpListener::bind(("127.0.0.1", port)).unwrap();
        assert!(get(me, UP_PATH, &host).starts_with("HTTP/1.1 200"));
        assert!(get(me, UP_PATH, "evil.test").starts_with("HTTP/1.1 403"), "only for its own host");
    }

    #[test]
    fn a_video_streams_from_the_file_server_in_byte_ranges() {
        let root = std::env::temp_dir().join(format!("preview-video-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let body: Vec<u8> = (0..(MAX_HTML + 1000)).map(|i| (i % 251) as u8).collect();   // larger than any page may be
        std::fs::write(root.join("clip.mp4"), &body).unwrap();
        let url = preview_file(root.to_string_lossy().into(), "clip.mp4".into()).unwrap();
        let me: u16 = url.trim_start_matches("http://127.0.0.1:").split('/').next().unwrap().parse().unwrap();
        let path = &url[url.find(&format!(":{me}")).unwrap() + format!(":{me}").len()..];
        let raw = |range: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", me)).unwrap();
            write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{me}\r\n{range}\r\n").unwrap();
            let mut out = Vec::new();
            s.read_to_end(&mut out).unwrap();
            let at = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            (String::from_utf8_lossy(&out[..at]).into_owned(), out[at + 4..].to_vec())
        };
        let (head, part) = raw("Range: bytes=10-19\r\n");
        assert!(head.starts_with("HTTP/1.1 206") && head.contains(&format!("Content-Range: bytes 10-19/{}", body.len())) && head.contains("Content-Type: video/mp4"), "{head}");
        assert_eq!(part, &body[10..20]);
        let (head, tail) = raw("Range: bytes=-5\r\n");
        assert!(head.starts_with("HTTP/1.1 206"), "{head}");
        assert_eq!(tail, &body[body.len() - 5..]);
        let (head, all) = raw("");
        assert!(head.starts_with("HTTP/1.1 200") && head.contains("Accept-Ranges: bytes"), "{head}");
        assert_eq!(all.len(), body.len(), "a whole video, past the page size cap");
        assert!(raw(&format!("Range: bytes={}-\r\n", body.len() + 5)).0.starts_with("HTTP/1.1 416"));
        for bad in ["bytes=abc", "bytes=5-3", "bytes=-0"] {
            assert!(raw(&format!("Range: {bad}\r\n")).0.starts_with("HTTP/1.1 200"), "{bad} is ignored");
        }
        assert!(get(me, "/clip.mp4", &format!("127.0.0.1:{me}")).starts_with("HTTP/1.1 403"), "not without the secret prefix");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn the_file_server_serves_only_inside_its_root() {
        let t = std::env::temp_dir().join(format!("preview-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let root = t.join("site");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("index.html"), "<html><head><title>x</title></head><body>hi</body></html>").unwrap();
        std::fs::write(root.join("sub/a.css"), "a{b:c}").unwrap();
        std::fs::write(root.join(".env"), "KEY=secret").unwrap();
        std::fs::write(root.join("notes.sh"), "rm -rf /").unwrap();
        std::fs::write(t.join("outside.html"), "secret").unwrap();
        std::os::unix::fs::symlink(t.join("outside.html"), root.join("link.html")).unwrap();
        std::os::unix::fs::symlink(root.join(".env"), root.join("env.html")).unwrap();   // a web name for a dotfile inside
        std::os::unix::fs::symlink(root.join("notes.sh"), root.join("notes.txt")).unwrap();
        let url = preview_file(root.to_string_lossy().into(), "index.html".into()).unwrap();
        let me: u16 = url.trim_start_matches("http://127.0.0.1:").split('/').next().unwrap().parse().unwrap();
        // the address carries the server's own random prefix (another site cannot know it)
        let pre = url.split('/').nth(3).unwrap().to_string();
        assert!(pre.len() == 32 && pre.chars().all(|c| c.is_ascii_hexdigit()), "{url}");
        assert_eq!(url, format!("http://127.0.0.1:{me}/{pre}/index.html"));
        assert_eq!(preview_file(root.to_string_lossy().into(), "sub/a.css".into()).unwrap(), format!("http://127.0.0.1:{me}/{pre}/sub/a.css"), "one server per folder");
        let host = format!("127.0.0.1:{me}");
        let page = get(me, &format!("/{pre}/index.html"), &host);
        assert!(page.starts_with("HTTP/1.1 200") && page.contains(&format!("\r\n\r\n{NO_RTC}<html><head><script src=\"{AGENT_PATH}\"></script><title>")), "{page}");
        assert!(page.contains("Content-Security-Policy: default-src 'self'") && page.contains("connect-src 'self'") && page.contains("webrtc 'block'"), "{page}");
        assert!(page.contains("\r\nReferrer-Policy: no-referrer-when-downgrade\r\n"), "its own requests carry its address");
        assert!(get(me, &format!("/{pre}/sub/a.css"), &host).ends_with("\r\n\r\na{b:c}"));
        // without the prefix, only for its own page (a root-relative address): another local client gets nothing
        assert!(get(me, "/index.html", &host).starts_with("HTTP/1.1 403") && get(me, "/sub/a.css", &host).starts_with("HTTP/1.1 403"));
        assert!(get(me, AGENT_PATH, &host).contains("postMessage"));
        for bad in ["/../outside.html", "/sub/../../outside.html", "/%2e%2e/outside.html", "/link.html", "/.env", "/notes.sh", "/env.html", "/notes.txt", "/"] {
            let r = get(me, bad, &host);
            assert!(r.starts_with("HTTP/1.1 403") || r.starts_with("HTTP/1.1 404"), "{bad}: {r}");
            assert!(!r.contains("secret") && !r.contains("rm -rf"), "{bad}: {r}");
        }
        assert!(get(me, "/index.html", "evil.test").starts_with("HTTP/1.1 403"));
        // the preview frame has an opaque origin: its own module scripts and fetches get CORS, another site's frame not
        let from = |referer: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", me)).unwrap();
            write!(s, "GET /sub/a.css HTTP/1.1\r\nHost: {host}\r\nOrigin: null\r\n{referer}\r\n").unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out.contains("\r\nAccess-Control-Allow-Origin: null\r\n")
        };
        assert!(from(&format!("Referer: http://127.0.0.1:{me}/{pre}/index.html\r\n")), "its own page (sent on under the prefix)");
        assert!(!from(&format!("Referer: http://127.0.0.1:{me}/index.html\r\n")), "an address without the prefix is not its page");
        assert!(!from("Referer: https://evil.test/\r\n") && !from("") && !from(&format!("Referer: http://127.0.0.1:{me}.evil.test/\r\n")), "not another page");
        // a page with no referrer (its policy no-referrer) still loads its own modules and fetches: by the prefix
        let by = |path: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", me)).unwrap();
            write!(s, "GET {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: null\r\n\r\n").unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        let mine = by(&format!("/{pre}/sub/a.css"));
        assert!(mine.contains("\r\nAccess-Control-Allow-Origin: null\r\n") && mine.ends_with("a{b:c}"), "{mine}");
        assert!(by("/00000000000000000000000000000000/sub/a.css").starts_with("HTTP/1.1 403"), "a guessed prefix is no file");
        for bad in ["/../outside.html", "/%2e%2e/outside.html", "/.env", "/link.html"] {
            let r = by(&format!("/{pre}{bad}"));
            assert!((r.starts_with("HTTP/1.1 403") || r.starts_with("HTTP/1.1 404")) && !r.contains("secret"), "{bad}: {r}");
        }
        assert!(preview_file(root.to_string_lossy().into(), "../outside.html".into()).is_err());
        assert!(preview_file(root.to_string_lossy().into(), ".env".into()).is_err());
    }

    #[test]
    fn a_built_site_loads_all_its_files_through_the_prefix() {
        // a Vite-like dist: root-relative entry points, then relative imports, a stylesheet's url() and a second page
        let root = std::env::temp_dir().join(format!("preview-dist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join("index.html"), r#"<!doctype html><html><head><script type="module" src="/assets/a.js"></script><link rel="stylesheet" href="/assets/s.css"></head><body><a href="/about.html?x=1">about</a><video src="/assets/v.mp4"></video></body></html>"#).unwrap();
        std::fs::write(root.join("about.html"), r#"<html><head><script type="module" src="/assets/a.js"></script></head></html>"#).unwrap();
        std::fs::write(root.join("assets/a.js"), "import './b.js'").unwrap();
        std::fs::write(root.join("assets/b.js"), "export const b = 1").unwrap();
        std::fs::write(root.join("assets/s.css"), "@font-face{src:url(f.woff2)}").unwrap();
        std::fs::write(root.join("assets/f.woff2"), "font").unwrap();
        std::fs::write(root.join("assets/v.mp4"), "video").unwrap();
        let start = preview_file(root.to_string_lossy().into(), "index.html".into()).unwrap();
        let me: u16 = start.trim_start_matches("http://127.0.0.1:").split('/').next().unwrap().parse().unwrap();
        // what a browser does: the address resolved against the loading file's, the Referer kept over a redirect
        let load = |url: &str, referer: &str| -> (String, String) {
            let mut url = url.to_string();
            for _ in 0..3 {
                let path = &url[format!("http://127.0.0.1:{me}").len()..];
                let mut c = TcpStream::connect(("127.0.0.1", me)).unwrap();
                write!(c, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{me}\r\nOrigin: null\r\nReferer: {referer}\r\n\r\n").unwrap();
                let mut out = String::new();
                c.read_to_string(&mut out).unwrap();
                let Some(to) = out.starts_with("HTTP/1.1 307").then(|| out.lines().find_map(|l| l.strip_prefix("Location: ")).unwrap().to_string()) else {
                    // a media element asks with no CORS
                    assert!(out.starts_with("HTTP/1.1 200") && (out.contains("\r\nAccess-Control-Allow-Origin: null\r\n") || out.contains("video/")), "{url}: {out}");
                    return (url, out);
                };
                assert!(out.contains("\r\nAccess-Control-Allow-Origin: null\r\n"), "a module's redirect passes CORS too: {out}");
                url = url::Url::parse(&url).unwrap().join(&to).unwrap().to_string();
            }
            panic!("{url}: redirected again and again")
        };
        let at = |base: &str, rel: &str| url::Url::parse(base).unwrap().join(rel).unwrap().to_string();
        let (page, _) = load(&start, "");
        let (a, body) = load(&at(&page, "/assets/a.js"), &page);
        assert!(body.ends_with("import './b.js'") && a.contains("/assets/a.js") && a != at(&page, "/assets/a.js"), "{a}");
        let (_, body) = load(&at(&a, "./b.js"), &a);
        assert!(body.ends_with("export const b = 1"), "a module's own import");
        let (css, _) = load(&at(&page, "/assets/s.css"), &page);
        assert!(load(&at(&css, "f.woff2"), &css).1.ends_with("font"), "a stylesheet's url()");
        assert!(load(&at(&page, "/assets/v.mp4"), &page).1.ends_with("video"), "a video");
        let (about, _) = load(&at(&page, "/about.html?x=1"), &page);
        assert!(about.ends_with("/about.html?x=1"), "the query stays: {about}");
        let (a2, _) = load(&at(&about, "/assets/a.js"), &about);
        assert!(load(&at(&a2, "./b.js"), &a2).1.ends_with("export const b = 1"), "the second page's modules");
        // another local client, with no page's address: nothing, and no prefix in a redirect
        for path in ["/assets/a.js", "/about.html"] {
            let r = get(me, path, &format!("127.0.0.1:{me}"));
            assert!(r.starts_with("HTTP/1.1 403") && !r.contains("Location"), "{path}: {r}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn webrtc_goes_first_in_the_document_and_an_svg_runs_no_script() {
        let got = |p: &str| String::from_utf8(inject_with(p.as_bytes(), "<R>")).unwrap();
        let s = format!("<script src=\"{AGENT_PATH}\"></script>");
        // the reviewer's cases: a script before <head>, a <head> in an attribute or a title, a doctype first
        assert_eq!(got("<html><script>evil()</script><head></head>"), format!("<R><html><script>evil()</script><head>{s}</head>"));
        assert_eq!(got("<!doctype html><script>evil()</script><html><head></head>"), format!("<!doctype html><R><script>evil()</script><html><head>{s}</head>"));
        assert!(got("<html><body><img alt=\"<head>\"><script>evil()</script></body></html>").starts_with("<R><html>"));
        assert!(got("<!doctype html><title><head></title><script>evil()</script>").starts_with("<!doctype html><R><title>"));
        assert_eq!(got("\u{feff}  <!-- c --> <!DOCTYPE html>\n<p>x"), format!("\u{feff}  <!-- c --> <!DOCTYPE html><R>{s}\n<p>x"), "after a byte order mark, comments and the doctype");
        assert_eq!(got("<!-- never closed"), format!("<R>{s}<!-- never closed"));
        assert_eq!(got("plain"), format!("<R>{s}plain"));
        // the panel's frames: every one gets the script that takes WebRTC from opaque-origin frames and file pages
        assert!(FRAMES_NO_RTC.contains(r#"self.origin === "null""#) && FRAMES_NO_RTC.contains("RTCPeerConnection"));
        let root = std::env::temp_dir().join(format!("preview-svg-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("x.svg"), "<svg xmlns='http://www.w3.org/2000/svg'><script>evil()</script></svg>").unwrap();
        let url = preview_file(root.to_string_lossy().into(), "x.svg".into()).unwrap();
        let me: u16 = url.trim_start_matches("http://127.0.0.1:").split('/').next().unwrap().parse().unwrap();
        let svg = get(me, &url[url.find(&format!(":{me}")).unwrap() + format!(":{me}").len()..], &format!("127.0.0.1:{me}"));
        assert!(svg.starts_with("HTTP/1.1 200") && svg.contains("script-src 'none'"), "{svg}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The preview is a frame of a loopback origin. What keeps it from the app's commands: Tauri gives frames
    /// no bridge, and commands are refused for an origin no capability names. So a capability names only the
    /// app's own windows (main, and win-2, win-3, … from New Window, which load only the app's bundle), never a
    /// remote origin or a web view, and frames may come only from loopback dev servers.
    #[test]
    fn the_opener_opens_web_links_local_pages_and_mail_only() {
        let f = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities/default.json");
        let c: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(f).unwrap()).unwrap();
        let opener = c["permissions"].as_array().unwrap().iter().find(|p| p["identifier"] == "opener:allow-open-url").unwrap();
        let urls: std::collections::BTreeSet<&str> = opener["allow"].as_array().unwrap().iter().map(|a| a["url"].as_str().unwrap()).collect();
        assert_eq!(urls, ["https://*", "http://localhost:*", "http://127.0.0.1:*", "mailto:*"].into_iter().collect());
    }

    #[test]
    fn no_capability_reaches_the_preview() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        let mut n = 0;
        for f in std::fs::read_dir(&dir).unwrap().flatten() {
            let c: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(f.path()).unwrap()).unwrap();
            assert!(c.get("remote").is_none(), "{:?} must not open commands to a remote origin", f.path());
            assert!(c.get("webviews").is_none(), "{:?} must not name web views", f.path());
            let windows = c["windows"].as_array().expect("a capability lists its windows");
            assert!(!windows.is_empty() && windows.iter().all(|w| w == "main" || w == "win-*"),
                    "{:?} may name only the app's own windows: {windows:?}", f.path());
            n += 1;
        }
        assert!(n > 0);
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let csp = conf["app"]["security"]["csp"].as_str().unwrap();
        let frames = csp.split(';').map(str::trim).find(|d| d.starts_with("frame-src")).unwrap();
        assert_eq!(frames, "frame-src http://localhost:* http://127.0.0.1:*");
        assert!(!AGENT.contains("__TAURI") && !AGENT.contains("invoke"), "the page's script never touches the bridge");
        // it talks only to the app: messages go to and come from the app's origins, never "*"
        assert!(AGENT.contains(&format!("const APP = {}", app_origins(cfg!(windows), cfg!(debug_assertions)))) && !AGENT.contains("/*APP_ORIGINS*/")
            && !AGENT.contains(r#", "*")"#), "{}", &AGENT[..400]);
        assert_eq!(app_origins(false, false), r#"["tauri://localhost"]"#);
        assert_eq!(app_origins(true, false), r#"["http://tauri.localhost"]"#, "where Windows serves the app's page");
        assert_eq!(app_origins(true, true), r#"["http://tauri.localhost","http://localhost:5173"]"#);
        assert!(AGENT.contains("APP.includes(e.origin)"));
        // the windows win-* names are the app's own: made only by New Window, from the app's bundle
        let menu = include_str!("menu.rs");
        assert!(menu.contains("format!(\"win-{}\"") && menu.contains("WebviewUrl::App(") && !menu.contains("WebviewUrl::External"));
        let windows = conf["app"]["windows"].as_array().unwrap();
        assert!(windows.iter().all(|w| w["label"].as_str().is_none_or(|l| l == "main")), "tauri.conf.json makes only main");
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for f in std::fs::read_dir(&src).unwrap().flatten().filter(|f| f.file_name() != "menu.rs") {
            let code = std::fs::read_to_string(f.path()).unwrap_or_default();
            assert!(!code.contains(concat!("Webview", "WindowBuilder")) && !code.contains(concat!("Webview", "Builder")),
                    "{:?}: only New Window (menu.rs) makes windows", f.path());
        }
    }
}
