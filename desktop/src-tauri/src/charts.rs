// The page server for scripted charts (ui components/script-chart.tsx): a loopback HTTP server that serves each stored
// page under an unguessable id, with a policy that lets its script run and reach nothing. The app frames a wrapper
// (`/w/<id>`) whose own policy lets its one frame load only that chart (`/c/<id>`): a navigation the chart starts is
// refused before any request leaves (the app's own policy lets frames load any local address, for dev servers). Not a custom protocol: the
// webview's IPC takes every app-registered protocol as the app's own, while a 127.0.0.1 page is a remote origin to it.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const MAX_PAGE: usize = 512 * 1024;
const KEEP: usize = 64;   // pages kept; an older one is dropped (its chart shows again when the reply is drawn again)
// the same policy the page carries in a meta tag, plus `sandbox`: opened on its own, the page still has no origin
pub const CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; \
font-src data:; base-uri 'none'; form-action 'none'; webrtc 'block'; sandbox allow-scripts";

pub struct Pages {
    port: u16,
    pages: Mutex<VecDeque<(String, Vec<u8>)>>,
}

static SERVER: OnceLock<Option<&'static Pages>> = OnceLock::new();

/// Store a chart's page and return the address the frame loads it from.
#[tauri::command]
pub fn chart_page(html: String) -> Result<String, String> {
    let pages = SERVER.get_or_init(|| start().ok()).ok_or("could not start the chart page server")?;
    pages.store(html.into_bytes())
}

fn start() -> std::io::Result<&'static Pages> {
    let l = TcpListener::bind("127.0.0.1:0")?;
    let pages: &'static Pages = Box::leak(Box::new(Pages { port: l.local_addr()?.port(), pages: Mutex::new(VecDeque::new()) }));
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            std::thread::spawn(move || { let _ = serve(pages, c); });
        }
    });
    Ok(pages)
}

fn new_id() -> Result<String, String> {
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| e.to_string())?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

impl Pages {
    fn store(&self, page: Vec<u8>) -> Result<String, String> {
        if page.len() > MAX_PAGE {
            return Err(format!("a scripted chart is at most {} KB", MAX_PAGE / 1024));
        }
        let id = new_id()?;
        let mut all = self.pages.lock().map_err(|_| "the chart page server failed")?;
        all.push_back((id.clone(), page));
        while all.len() > KEEP {
            all.pop_front();
        }
        Ok(format!("http://127.0.0.1:{}/w/{id}", self.port))
    }

    /// The whole response to a request head: only GET of a stored page, only by this server's own address.
    fn respond(&self, head: &str) -> Vec<u8> {
        let mut lines = head.split("\r\n");
        let first: Vec<&str> = lines.next().unwrap_or("").split(' ').collect();
        let host = lines.filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case("host")).map(|(_, v)| v.trim());
        let plain = |code: &str| format!("HTTP/1.1 {code}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes();
        if host != Some(format!("127.0.0.1:{}", self.port).as_str()) {
            return plain("421 Misdirected Request");   // another name for this address (DNS rebinding) gets nothing
        }
        if first.first() != Some(&"GET") {
            return plain("405 Method Not Allowed");
        }
        let path = first.get(1).copied().unwrap_or("");
        let (wrap, id) = match (path.strip_prefix("/w/"), path.strip_prefix("/c/")) {
            (Some(id), _) => (true, id),
            (_, Some(id)) => (false, id),
            _ => return plain("404 Not Found"),
        };
        let page = self.pages.lock().ok().and_then(|all| all.iter().find(|(k, _)| k == id).map(|(_, v)| v.clone()));
        let Some(page) = page.filter(|_| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())) else { return plain("404 Not Found") };
        let (csp, page) = if wrap {
            (format!("default-src 'none'; style-src 'unsafe-inline'; frame-src http://127.0.0.1:{}/c/{id}; sandbox allow-scripts", self.port),
             format!("<!doctype html><meta charset=\"utf-8\"><style>html,body{{margin:0;height:100%}}iframe{{border:0;width:100%;height:100%;display:block}}</style>\
<iframe title=\"chart\" sandbox=\"allow-scripts\" src=\"/c/{id}\"></iframe>").into_bytes())
        } else {
            (CSP.to_string(), page)
        };
        let mut out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
Content-Security-Policy: {csp}\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\n\
Connection: close\r\n\r\n", page.len()).into_bytes();
        out.extend(page);
        out
    }
}

fn serve(pages: &Pages, mut c: TcpStream) -> std::io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(5)))?;
    let (mut buf, mut n) = (vec![0u8; 8192], 0);
    while n < buf.len() {
        let got = c.read(&mut buf[n..])?;
        if got == 0 {
            break;
        }
        n += got;
        if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let head = String::from_utf8_lossy(&buf[..n]);
    c.write_all(&pages.respond(head.split("\r\n\r\n").next().unwrap_or("")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages() -> Pages {
        Pages { port: 4321, pages: Mutex::new(VecDeque::new()) }
    }
    fn get(p: &Pages, path: &str, host: &str) -> String {
        String::from_utf8_lossy(&p.respond(&format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nAccept: */*"))).into_owned()
    }

    #[test]
    fn a_stored_page_is_served_with_its_policy_and_nothing_else_is() {
        let p = pages();
        let url = p.store(b"<p>chart</p>".to_vec()).unwrap();
        let wrapper = url.strip_prefix("http://127.0.0.1:4321").unwrap();
        let id = wrapper.strip_prefix("/w/").unwrap();
        let w = get(&p, wrapper, "127.0.0.1:4321");
        assert!(w.contains(&format!("frame-src http://127.0.0.1:4321/c/{id};")) && w.contains("default-src 'none'"), "{w}");
        assert!(w.contains(&format!("<iframe title=\"chart\" sandbox=\"allow-scripts\" src=\"/c/{id}\">")) && !w.contains("<p>chart</p>"));
        let path = &format!("/c/{id}");
        let ok = get(&p, path, "127.0.0.1:4321");
        assert!(ok.starts_with("HTTP/1.1 200") && ok.ends_with("<p>chart</p>"), "{ok}");
        assert!(ok.contains(&format!("Content-Security-Policy: {CSP}")) && CSP.contains("default-src 'none'") && CSP.contains("sandbox allow-scripts"));
        assert!(ok.contains("nosniff") && ok.contains("no-store"));
        assert!(get(&p, path, "evil.example:4321").starts_with("HTTP/1.1 421"), "a rebound name");
        assert!(get(&p, path, "localhost:4321").starts_with("HTTP/1.1 421"));
        assert!(get(&p, "/c/00000000000000000000000000000000", "127.0.0.1:4321").starts_with("HTTP/1.1 404"));
        assert!(get(&p, "/c/../../etc/passwd", "127.0.0.1:4321").starts_with("HTTP/1.1 404"));
        assert!(get(&p, "/", "127.0.0.1:4321").starts_with("HTTP/1.1 404"));
        let post = String::from_utf8_lossy(&p.respond(&format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1:4321"))).into_owned();
        assert!(post.starts_with("HTTP/1.1 405"));
    }

    #[test]
    fn a_page_over_the_cap_is_refused_and_old_pages_make_room() {
        let p = pages();
        assert!(p.store(vec![b'x'; MAX_PAGE + 1]).unwrap_err().contains("512 KB"));
        let first = p.store(b"one".to_vec()).unwrap();
        for _ in 0..KEEP {
            p.store(b"more".to_vec()).unwrap();
        }
        let path = first.strip_prefix("http://127.0.0.1:4321").unwrap();
        assert!(get(&p, path, "127.0.0.1:4321").starts_with("HTTP/1.1 404"), "the oldest went");
        assert!(get(&p, &path.replace("/w/", "/c/"), "127.0.0.1:4321").starts_with("HTTP/1.1 404"));
        assert_ne!(p.store(b"a".to_vec()).unwrap(), p.store(b"a".to_vec()).unwrap(), "every page its own id");
    }

    #[test]
    fn the_page_and_the_header_carry_the_same_policy() {
        let ts = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../ui/src/components/script-chart.tsx")).unwrap();
        let ui = ts.split("export const CHART_CSP = \"").nth(1).unwrap().split('"').next().unwrap();
        assert_eq!(format!("{ui}; sandbox allow-scripts"), CSP);
    }

    #[test]
    fn the_server_answers_on_loopback_only() {
        let url = chart_page("<b>hi</b>".into()).unwrap();
        assert!(url.starts_with("http://127.0.0.1:"));
        let addr = url.trim_start_matches("http://").split('/').next().unwrap().to_string();
        let mut c = TcpStream::connect(&addr).unwrap();
        write!(c, "GET /{} HTTP/1.1\r\nHost: {addr}\r\n\r\n", url.splitn(4, '/').nth(3).unwrap()).unwrap();
        let mut got = String::new();
        c.read_to_string(&mut got).unwrap();
        assert!(got.starts_with("HTTP/1.1 200") && got.contains("<iframe"), "{got}");
    }
}
