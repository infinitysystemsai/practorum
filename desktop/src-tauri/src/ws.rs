// One WebSocket as a client: the relay's, and the voice services'. The caller gives the address and the headers; a key
// goes in a header, never in the address, so that no error text can hold it.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use tungstenite::client::IntoClientRequest as _;
use tungstenite::handshake::client::Request;
use tungstenite::http::{HeaderName, HeaderValue};
use tungstenite::WebSocket;

pub trait Stream: Read + Write + Send {
    /// The socket it reads from: on Windows a read timeout set on a clone of it does not count.
    fn tcp(&self) -> &TcpStream;
}
impl Stream for TcpStream {
    fn tcp(&self) -> &TcpStream { self }
}
impl Stream for rustls::StreamOwned<rustls::ClientConnection, TcpStream> {
    fn tcp(&self) -> &TcpStream { &self.sock }
}

#[allow(deprecated)]   // ring, as preview.rs: already in the app through the updater
fn tls() -> Result<Arc<rustls::ClientConfig>, String> {
    use rustls_platform_verifier::BuilderVerifierExt as _;
    static CFG: LazyLock<Result<Arc<rustls::ClientConfig>, String>> = LazyLock::new(|| {
        let p = Arc::new(rustls::crypto::ring::default_provider());
        let c = rustls::ClientConfig::builder_with_provider(p).with_safe_default_protocol_versions().map_err(|e| e.to_string())?
            .with_platform_verifier().map_err(|e| e.to_string())?.with_no_client_auth();
        Ok(Arc::new(c))
    });
    CFG.clone()
}

/// The headers are marked, so that a debug text of the request does not show a key. The socket library still writes the whole
/// request at its log level `trace`: never switch that on.
fn request(url: &url::Url, headers: &[(&str, String)]) -> Result<Request, String> {
    let mut req = url.as_str().into_client_request().map_err(|e| e.to_string())?;
    for (name, value) in headers {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| "a header has a bad name")?;
        let mut value = HeaderValue::from_str(value).map_err(|_| "a key or session holds characters that cannot be sent")?;
        value.set_sensitive(true);
        req.headers_mut().insert(name, value);
    }
    Ok(req)
}

/// An open socket to a wss or ws address. A read of it waits a second at most.
pub fn connect(url: &url::Url, headers: &[(&str, String)]) -> Result<WebSocket<Box<dyn Stream>>, String> {
    let host = url.host_str().ok_or("bad server address")?.to_string();
    let mut addrs = (host.as_str(), url.port_or_known_default().unwrap_or(443)).to_socket_addrs().map_err(|e| e.to_string())?;
    let req = request(url, headers)?;
    // each address in turn: a name often has an IPv6 one that leads nowhere from here
    let mut why = "the server has no address".to_string();
    let tcp = addrs.find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(10)).map_err(|e| why = e.to_string()).ok()).ok_or(why)?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(20)));   // the handshake
    let stream: Box<dyn Stream> = if url.scheme() == "wss" {
        let name = rustls::pki_types::ServerName::try_from(host).map_err(|e| e.to_string())?;
        Box::new(rustls::StreamOwned::new(rustls::ClientConnection::new(tls()?, name).map_err(|e| e.to_string())?, tcp))
    } else {
        Box::new(tcp)
    };
    let (ws, _) = tungstenite::client(req, stream).map_err(|e| format!("could not connect: {e}"))?;
    let _ = ws.get_ref().tcp().set_read_timeout(Some(Duration::from_secs(1)));   // from now on a read waits a second at most
    Ok(ws)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_key_is_not_in_the_debug_text_of_the_request() {
        let req = super::request(&url::Url::parse("wss://voice.example/talk").unwrap(), &[("x-key", "made-up-1".into())]).unwrap();
        assert_eq!(req.headers()["x-key"], "made-up-1");
        assert!(!format!("{req:?}").contains("made-up-1"), "{req:?}");
    }

    /// On most computers "localhost" is ::1 first, where nobody listens here.
    #[test]
    fn an_address_that_leads_nowhere_is_not_the_end() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = url::Url::parse(&format!("ws://localhost:{}/x", l.local_addr().unwrap().port())).unwrap();
        std::thread::spawn(move || tungstenite::accept(l.accept().unwrap().0).map(|_| ()).unwrap_or_default());
        super::connect(&url, &[]).unwrap();
    }
}
