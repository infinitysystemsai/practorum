// A voice service for tests, on 127.0.0.1: it follows a script and writes down what it got.

use std::net::TcpListener;
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::Value;
use tungstenite::handshake::server::Request;
use tungstenite::Message;

pub enum Step {
    /// Wait for so many messages of the app.
    Hear(usize),
    Say(Value),
    Raw(Message),
    Rest(Duration),
    /// Say nothing until the app is gone.
    Quiet,
}

/// What the app sent.
#[derive(Default)]
pub struct Got {
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub said: Vec<Value>,
}

/// Starts the server for one connection. After its script it closes, so a short script is a server that goes away early.
pub fn serve(script: Vec<Step>) -> (url::Url, JoinHandle<Got>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = url::Url::parse(&format!("ws://{}", listener.local_addr().unwrap())).unwrap();
    let server = std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();   // a broken test ends
        let mut got = Got::default();
        #[allow(clippy::result_large_err)]   // the library's own type
        let mut ws = tungstenite::accept_hdr(tcp, |req: &Request, res| {
            got.path = req.uri().to_string();
            got.headers = req.headers().iter().map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
            Ok(res)
        }).unwrap();
        let mut hear = |ws: &mut tungstenite::WebSocket<std::net::TcpStream>| match ws.read() {
            Ok(m) => { got.said.extend(super::wire::json(&m)); true }
            Err(_) => false,
        };
        for step in script {
            let on = match step {
                Step::Hear(n) => (0..n).all(|_| hear(&mut ws)),
                Step::Say(v) => ws.send(Message::text(v.to_string())).is_ok(),
                Step::Raw(m) => ws.send(m).is_ok(),
                Step::Rest(t) => { std::thread::sleep(t); true }
                Step::Quiet => { while hear(&mut ws) {} false }
            };
            if !on { break }
        }
        got
    });
    (base, server)
}
