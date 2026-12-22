// This Mac's listening TCP ports that look like local dev servers, for the Browser panel's Ports list.
//
// `lsof` (shipped with macOS) lists the listeners; only loopback and any-address ones are kept, minus ports
// known not to be web servers, the dynamic range (other apps' helpers and practorum's own preview proxies live
// there), and this app's own listeners. One small GET / per server, kept while it runs, keeps those that answer with a
// web page (HTML or a redirect) and gives the page's title, and lists apart the dev servers (a process of a dev runtime:
// node, python …) that answer HTTP with something else (a JSON API); another app's local API or a non-HTTP service is
// left out.

use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpStream};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use crate::grants::NoGrants as _;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Port {
    pub port: u16,
    pub pid: u32,
    pub process: String,
    pub title: String,
    /// A dev server that answers with something other than a page (a JSON API).
    pub api: bool,
}

/// What a listener answered to GET /.
#[derive(Clone, Debug, PartialEq)]
enum Answer { Page(String), Http }

/// Processes of dev runtimes and dev containers (lsof gives at most 15 characters of the name): their HTTP answer is a
/// dev server's API even when it is not a page.
const DEV_RUNTIMES: &[&str] = &["node", "deno", "bun", "python", "ruby", "php", "java", "go", "dotnet", "uvicorn", "gunicorn",
    "hypercorn", "flask", "rails", "puma", "beam.smp", "elixir", "erl", "perl", "next-server", "vite", "tsx", "nodemon",
    "com.docker.", "docker", "vpnkit", "OrbStack", "podman", "gvproxy", "wrangler", "workerd", "air", "cargo-watch"];

/// How a listener shows in the list: its title and whether it is an API; None when it is left out.
fn shown(process: &str, a: &Answer) -> Option<(String, bool)> {
    match a {
        Answer::Page(t) => Some((t.clone(), false)),
        Answer::Http => DEV_RUNTIMES.iter().any(|d| {
            let p = process.to_ascii_lowercase();
            let d = d.to_ascii_lowercase();
            // "python3.12", "com.docker.back": a version or a cut name after the runtime's own
            p == d || (p.starts_with(&d) && (d.ends_with('.') || p[d.len()..].chars().next().is_some_and(|c| c.is_ascii_digit() || c == '.')))
        }).then(|| (String::new(), true)),
    }
}

/// Databases, mail, file sharing, name services and the like: listening, but never a page to show.
const NOT_WEB: &[u16] = &[22, 25, 53, 88, 111, 135, 137, 138, 139, 445, 548, 631, 1433, 1521, 2049, 3306, 5432, 5900, 6379, 11211, 27017];
/// macOS services that listen on ports dev servers also use (AirPlay on 5000 and 7000).
const NOT_WEB_APPS: &[&str] = &["ControlCenter", "rapportd", "sharingd", "launchd", "mDNSResponder", "cupsd"];
const DYNAMIC: u16 = 49152;

/// `lsof -Fpcn` output as (pid, process, port) for loopback and any-address listeners.
fn parse(out: &str) -> Vec<(u32, String, u16)> {
    let (mut pid, mut cmd, mut found) = (0u32, String::new(), Vec::new());
    for line in out.lines() {
        let (tag, v) = line.split_at(line.len().min(1));
        match tag {
            "p" => { pid = v.parse().unwrap_or(0); cmd.clear() }
            "c" => cmd = v.to_string(),
            "n" => {
                let Some((addr, port)) = v.rsplit_once(':') else { continue };
                let local = matches!(addr, "*" | "127.0.0.1" | "0.0.0.0" | "[::1]" | "[::]" | "localhost");
                if let (true, Ok(port)) = (local, port.parse::<u16>()) { found.push((pid, cmd.clone(), port)) }
            }
            _ => {}
        }
    }
    found
}

/// The listeners worth showing, one per port, lowest port first.
fn web_ports(found: Vec<(u32, String, u16)>, own: &[u16], own_pid: Option<u32>) -> Vec<(u32, String, u16)> {
    let mut out: Vec<(u32, String, u16)> = Vec::new();
    // by port, not by process: a program this app is just starting holds a copy of its listeners for a moment
    let mine: Vec<u16> = found.iter().filter(|x| Some(x.0) == own_pid).map(|x| x.2).collect();
    for (pid, cmd, port) in found {
        let skip = port >= DYNAMIC || NOT_WEB.contains(&port) || own.contains(&port) || mine.contains(&port)
            || NOT_WEB_APPS.iter().any(|a| cmd == *a) || out.iter().any(|x| x.2 == port);
        if !skip { out.push((pid, cmd, port)) }
    }
    out.sort_by_key(|x| x.2);
    out
}

/// (port, pid) → the page's title, None when the server is not a web page; one GET per server while it runs.
static TITLES: LazyLock<Mutex<HashMap<(u16, u32), Option<Answer>>>> = LazyLock::new(Default::default);

/// GET / on this port: Some(page_of the answer), or None when nothing came back yet (a dev server still compiling
/// its first page is asked again on the next listing). At most about a second in all, however slowly it answers.
fn probe(port: u16) -> Option<Option<Answer>> {
    probe_for(port, Duration::from_millis(1000))
}

fn probe_for(port: u16, limit: Duration) -> Option<Option<Answer>> {
    let end = Instant::now() + limit;
    let mut s = [Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()].into_iter()
        .find_map(|ip: IpAddr| TcpStream::connect_timeout(&(ip, port).into(), limit.mul_f32(0.3)).ok())?;
    // in one write: a server that answers the first piece and hangs up would fail the next one
    s.write_all(format!("GET / HTTP/1.0\r\nHost: localhost:{port}\r\nAccept: text/html\r\n\r\n").as_bytes()).ok()?;
    let (mut buf, mut chunk, mut closed) = (Vec::new(), [0u8; 8192], false);
    while buf.len() < 64 * 1024 {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || s.set_read_timeout(Some(left)).is_err() { break }
        match s.read(&mut chunk) {
            Ok(0) => { closed = true; break }
            Err(e) => { closed = e.kind() == std::io::ErrorKind::ConnectionReset; break }  // a hang-up with our request unread
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    (closed || !buf.is_empty()).then(|| page_of(&String::from_utf8_lossy(&buf)))
}

/// An HTTP answer as a web page with its title ("" without one: HTML, or a redirect to a sign-in page, say) or another
/// HTTP answer; None when it is not HTTP.
fn page_of(answer: &str) -> Option<Answer> {
    let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((answer, ""));
    let head = head.to_ascii_lowercase();
    let redirect = head.starts_with("http/") && head.split(' ').nth(1).is_some_and(|code| code.starts_with('3'));
    let html = head.lines().any(|l| l.starts_with("content-type:") && l.contains("text/html"));
    if redirect || html { return Some(Answer::Page(title_of(body))) }
    head.starts_with("http/").then_some(Answer::Http)
}

/// The first <title> outside a script, style or comment (which may hold the text "<title"): plain text, at most 120
/// characters; "" when there is none.
fn title_of(page: &str) -> String {
    let low = page.to_ascii_lowercase();
    let mut at = 0;
    loop {
        let next = [("<title", ""), ("<script", "</script"), ("<style", "</style"), ("<!--", "-->")].into_iter()
            .filter_map(|(open, close)| low[at..].find(open).map(|i| (at + i, close))).min_by_key(|x| x.0);
        match next {
            None => return String::new(),
            Some((a, "")) => {
                let Some(b) = low[a..].find('>').map(|i| a + i + 1) else { return String::new() };
                let Some(e) = low[b..].find("</title").map(|i| b + i) else { return String::new() };
                return page[b..e].split_whitespace().collect::<Vec<_>>().join(" ").replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").chars().take(120).collect();
            }
            Some((a, close)) => match low[a..].find(close) { Some(i) => at = a + i + close.len(), None => return String::new() },
        }
    }
}

fn list(own_pid: Option<u32>) -> Result<Vec<Port>, String> {
    // lsof lives in /usr/sbin on macOS and /usr/bin on Linux (an absolute path: the login shell's PATH is not trusted)
    let lsof = if cfg!(target_os = "macos") { "/usr/sbin/lsof" } else { "/usr/bin/lsof" };
    let mut cmd = std::process::Command::new(lsof);
    cmd.args(["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpcn"]);
    let out = crate::wsl::inside(cmd).no_grants().output().map_err(|e| format!("could not list ports: {e}"))?;
    if cfg!(windows) && out.status.code() == Some(127) {
        return Err("lsof is not installed in WSL: run `wsl sudo apt install -y lsof` in PowerShell".into());
    }
    let ports = web_ports(parse(&String::from_utf8_lossy(&out.stdout)), &crate::preview::own_ports(), own_pid);
    let known = TITLES.lock().map(|t| t.clone()).unwrap_or_default();
    let fresh: Vec<_> = ports.iter().filter(|p| !known.contains_key(&(p.2, p.0)))
        .map(|p| { let port = p.2; (p.2, p.0, std::thread::spawn(move || probe(port))) }).collect();
    let got: Vec<_> = fresh.into_iter().filter_map(|(port, pid, h)| Some(((port, pid), h.join().ok()??))).collect();
    let mut titles = TITLES.lock().map_err(|e| e.to_string())?;
    titles.extend(got);
    titles.retain(|k, _| ports.iter().any(|p| (p.2, p.0) == *k));  // a stopped server's answer goes
    Ok(ports.into_iter().filter_map(|(pid, process, port)| {
        let (title, api) = shown(&process, titles.get(&(port, pid))?.as_ref()?)?;
        Some(Port { title, api, port, pid, process })
    }).collect())
}

/// This Mac's listening dev-server ports. The panel asks only while the window has focus.
#[tauri::command(async)]
pub fn list_ports() -> Result<Vec<Port>, String> {
    list(Some(std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lsof_output_and_drops_non_web_and_own_proxy_ports() {
        let out = "p780\ncrapportd\nf11\nn*:64232\np793\ncControlCenter\nf12\nn*:5000\np931\ncredis-server\nf6\nn127.0.0.1:6379\n\
                   p100\ncnode\nf3\nn127.0.0.1:5173\nf4\nn[::1]:5173\np101\ncpython3\nf3\nn*:8000\np102\ncnode\nf3\nn192.168.1.5:3000\n\
                   p103\ncruby\nf3\nn[::]:4000\np104\ncpractorum\nf3\nn127.0.0.1:4100\np106\ncpractorum\nf3\nn127.0.0.1:4100\np105\ncdeno\nf3\nn127.0.0.1:8080\n";
        let found = parse(out);
        assert!(found.contains(&(100, "node".into(), 5173)) && found.contains(&(103, "ruby".into(), 4000)));
        assert!(!found.iter().any(|x| x.2 == 3000), "a listener on another interface is not local");
        let kept: Vec<u16> = web_ports(found, &[8080], Some(104)).into_iter().map(|x| x.2).collect();
        assert_eq!(kept, vec![4000, 5173, 8000], "no AirPlay, redis, dynamic port, own proxy (8080) or own listener (4100, also held by a program just starting)");
        assert_eq!(title_of("HTTP/1.1 200 OK\r\n\r\n<html><head><TITLE>\n  My  app &amp; co </title>"), "My app & co");
        assert_eq!(title_of("no title here"), "");
    }

    #[test]
    fn a_title_inside_a_script_style_or_comment_is_not_the_pages() {
        let page = "<head><script>// below: parses <title> tags</script><style>/* <title>x</title> */</style><!-- <title>old</title> -->\
                    <title>Real app</title><script>'<title>later</title>'</script>";
        assert_eq!(title_of(page), "Real app");
        assert_eq!(title_of("<script>const t = '<title>No</title>'</script>"), "", "only a script's text: no title");
        assert_eq!(title_of("<script>never closed <title>No</title>"), "");
    }

    #[test]
    fn only_an_html_answer_or_a_redirect_is_a_web_page() {
        assert_eq!(page_of("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<title>App</title>"), Some(Answer::Page("App".into())));
        assert_eq!(page_of("HTTP/1.1 302 Found\r\nLocation: /login\r\n\r\n"), Some(Answer::Page("".into())), "a redirect (a sign-in page)");
        for http in ["HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"a\":\"<title>x</title>\"}", "HTTP/1.0 403 Forbidden\r\ncontent-length: 0\r\n\r\n"] {
            assert_eq!(page_of(http), Some(Answer::Http), "{http:?}: an API, listed only for a dev runtime");
        }
        for not in ["OKAY0000", ""] { assert_eq!(page_of(not), None, "{not:?}: not HTTP") }
    }

    #[test]
    fn a_dev_runtimes_json_answer_is_an_api_and_an_apps_own_helper_is_left_out() {
        let json = page_of("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{}");
        assert_eq!(json, Some(Answer::Http));
        for dev in ["node", "deno", "bun", "python3", "python3.12", "Python", "ruby", "uvicorn", "java", "php", "com.docker.back"] {
            assert_eq!(shown(dev, &Answer::Http), Some((String::new(), true)), "{dev}: a dev server's API");
        }
        for app in ["Viber", "adb", "OneDrive", "figma_agent", "Dropbox", "nodejs-helper"] {
            assert_eq!(shown(app, &Answer::Http), None, "{app}: an app's local service stays out");
        }
        assert_eq!(shown("Viber", &Answer::Page("Hi".into())), Some(("Hi".into(), false)), "a page is listed whoever serves it");
        assert_eq!(page_of("OKAY0000"), None, "not HTTP at all");
    }

    #[test]
    fn a_listener_that_is_not_a_web_page_is_left_out() {
        let serve = |answer: &'static [u8]| {
            let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = l.local_addr().unwrap().port();
            std::thread::spawn(move || for mut c in l.incoming().flatten() {
                let _ = c.read(&mut [0u8; 1024]);
                let _ = c.write_all(answer);
            });
            port
        };
        // ports in the dynamic range are never listed, so the probe is asked directly; a busy machine gets its time
        let probe_in_time = |port| probe_for(port, Duration::from_secs(20));
        assert_eq!(probe_in_time(serve(b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{}")), Some(Some(Answer::Http)), "a local API");
        assert_eq!(probe_in_time(serve(b"")), Some(None), "a service that hangs up on HTTP");
        assert_eq!(probe_in_time(serve(b"HTTP/1.0 200 OK\r\nContent-Type: text/html\r\n\r\n<title>Hi</title>")), Some(Some(Answer::Page("Hi".into()))));
        let silent = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        assert_eq!(probe(silent.local_addr().unwrap().port()), None, "no answer yet: asked again on the next listing");
    }

    #[test]
    #[cfg_attr(windows, ignore = "its listener is on Windows, the list is WSL's")]
    fn finds_a_listener_with_its_title() {
        let l = (41000..42000).find_map(|p| std::net::TcpListener::bind(("127.0.0.1", p)).ok()).unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut b = [0u8; 1024];
                let _ = c.read(&mut b);
                let _ = c.write_all(b"HTTP/1.0 200 OK\r\nContent-Type: text/html\r\n\r\n<title>Test server</title>");
            }
        });
        // a server that has not answered yet is asked again on the next listing, as the panel does
        let mut got = list(None).unwrap();
        for _ in 0..20 { if got.iter().any(|p| p.port == port) { break } got = list(None).unwrap(); }
        let me = got.iter().find(|p| p.port == port).unwrap_or_else(|| panic!("{port} not in {got:?}"));
        assert_eq!((me.pid, me.title.as_str()), (std::process::id(), "Test server"));
        assert!(list(Some(std::process::id())).unwrap().iter().all(|p| p.port != port), "the app's own listeners are left out");
    }
}
