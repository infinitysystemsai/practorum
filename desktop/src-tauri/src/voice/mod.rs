// Live voice: the user talks with an agent that answers at once. This folder holds the talk with the two services.
// Each service has a file that translates between its messages and ours (wire.rs), and does nothing else.

// nothing starts a talk yet: the session (talk.rs), which comes next, uses all of it
#![allow(dead_code)]

mod gemini;
mod wire;

#[cfg(test)]
mod fake;

#[cfg(test)]
mod tests {
    use super::fake::{serve, Step};
    use super::wire::{json, Hello, In, Out, Wire};
    use serde_json::{json, Value};
    use std::time::{Duration, Instant};
    use tungstenite::{Error, Message};

    type Socket = tungstenite::WebSocket<Box<dyn crate::ws::Stream>>;

    /// The next message, within 10 s; None when the server is gone.
    fn next(ws: &mut Socket) -> Option<Message> {
        let began = Instant::now();
        loop {
            match ws.read() {
                Ok(Message::Close(_)) => return None,
                Ok(m) => return Some(m),
                Err(Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    assert!(began.elapsed() < Duration::from_secs(10), "the server said nothing");
                }
                Err(_) => return None,
            }
        }
    }

    /// One service: its wire, what the fake server says after it heard so many messages, and what the service must get.
    struct Row { name: &'static str, wire: Box<dyn Wire>, model: &'static str, script: Vec<Step>, gets: Vec<Value> }

    fn rows() -> Vec<Row> {
        let sound = crate::run_settings::base64(&[1, 0, 2, 0]);
        vec![Row {
            name: "gemini", wire: Box::<super::gemini::Gemini>::default(), model: "gemini-live-1",
            script: vec![
                Step::Hear(1),
                Step::Raw(Message::binary(json!({ "setupComplete": {} }).to_string().into_bytes())),   // it sends its JSON as bytes
                Step::Hear(1),
                Step::Say(json!({ "toolCall": { "functionCalls": [{ "id": "c1", "name": "look", "args": { "app": "Notes" } }] } })),
                Step::Hear(1),
                Step::Say(json!({ "serverContent": { "modelTurn": { "parts": [{ "inlineData": { "mimeType": "audio/pcm;rate=24000", "data": sound } }] } } })),
                Step::Say(json!({ "serverContent": { "turnComplete": true } })),
                Step::Quiet,
            ],
            gets: vec![
                json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=24000", "data": crate::run_settings::base64(&[7, 0]) } } }),
                json!({ "toolResponse": { "functionResponses": [{ "id": "c1", "name": "look", "response": { "ok": true } }] } }),
            ],
        }]
    }

    #[test]
    fn each_service_says_hello_hears_sound_calls_and_takes_the_answer_over_a_real_socket() {
        for mut row in rows() {
            let name = row.name;
            let (base, server) = serve(std::mem::take(&mut row.script));
            let (url, headers) = row.wire.address(Some(&base), row.model, "the-saved-one").unwrap();
            let mut ws = crate::ws::connect(&url, &headers).unwrap();
            let hello = Hello { model: row.model.into(), instructions: "Be short.".into(), tools: vec![] };
            for m in row.wire.hello(&hello) {
                ws.send(Message::text(m.to_string())).unwrap();
            }
            let mut seen = Vec::new();
            while !seen.contains(&In::TurnOver) {
                let m = next(&mut ws).unwrap_or_else(|| panic!("{name}: the server is gone after {seen:?}"));
                let heard = json(&m).map(|v| row.wire.read(&v)).unwrap_or_default();
                let mut send = row.wire.due();
                for i in &heard {
                    match i {
                        In::Ready => send.extend(row.wire.write(Out::Sound(vec![7, 0]))),
                        In::Call { id, name, .. } => send.extend(row.wire.write(Out::Answer { id: id.clone(), name: name.clone(), reply: json!({ "ok": true }) })),
                        _ => {}
                    }
                }
                seen.extend(heard);
                for m in send {
                    ws.send(Message::text(m.to_string())).unwrap();
                }
            }
            drop(ws);
            let got = server.join().unwrap();
            assert_eq!(got.said[1..], row.gets, "{name}");
            assert!(!format!("{:?}{:?}", got.path, got.headers).contains("the-saved-one"), "{name}: a server on this computer never gets the saved key");
            let order: Vec<In> = seen.into_iter().filter(|i| !matches!(i, In::Used(_))).collect();
            let calls = order.iter().position(|i| matches!(i, In::Call { name, args, .. } if name == "look" && args["app"] == "Notes"));
            assert!(order[0] == In::Ready && calls == Some(1) && order.contains(&In::Sound(vec![1, 0, 2, 0])), "{name}: {order:?}");
        }
    }

    fn hello_server(script: Vec<Step>) -> (Socket, std::thread::JoinHandle<super::fake::Got>) {
        let (base, server) = serve(script);
        (crate::ws::connect(&base, &[("x-test", "1".into())]).unwrap(), server)
    }

    #[test]
    fn the_fake_server_follows_its_script_records_what_it_got_closes_early_stays_silent_and_answers_slowly() {
        let (mut ws, server) = hello_server(vec![Step::Hear(1), Step::Say(json!({ "n": 1 })), Step::Rest(Duration::from_millis(300)), Step::Say(json!({ "n": 2 }))]);
        ws.send(Message::text(r#"{"hi":1}"#)).unwrap();
        assert_eq!(next(&mut ws).and_then(|m| json(&m)), Some(json!({ "n": 1 })));
        let asked = Instant::now();
        assert_eq!(next(&mut ws).and_then(|m| json(&m)), Some(json!({ "n": 2 })));
        assert!(asked.elapsed() >= Duration::from_millis(200), "it took its time");
        assert!(next(&mut ws).is_none(), "its script is over: it is gone");
        let got = server.join().unwrap();
        assert_eq!((got.path.as_str(), got.said), ("/", vec![json!({ "hi": 1 })]));
        assert!(got.headers.contains(&("x-test".into(), "1".into())));

        let (mut ws, server) = hello_server(vec![Step::Quiet]);
        let quiet = ws.read();
        assert!(matches!(&quiet, Err(Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)), "{quiet:?}");
        drop(ws);
        server.join().unwrap();
    }

    #[test]
    fn a_message_of_20_mb_ends_the_talk_and_not_the_app() {
        let (mut ws, server) = hello_server(vec![Step::Raw(Message::binary(vec![b' '; 20 << 20]))]);
        assert!(next(&mut ws).is_none());
        drop(ws);
        server.join().unwrap();
    }
}
