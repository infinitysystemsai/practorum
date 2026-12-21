// Live voice: the user talks with an agent that answers at once. This folder holds the talk with the two services.
// Each service has a file that translates between its messages and ours (wire.rs), and does nothing else.

// nothing starts a talk yet: the session (talk.rs) and the question with a spoken word (desk/session.rs, `Desk::heard`),
// which come next, use all of it
#![allow(dead_code)]

mod cost;
mod gemini;
mod openai;
mod wire;
mod yes;

#[cfg(test)]
mod fake;

use serde_json::{json, Value};

use crate::keychain::Keychain;

#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service { Gemini, OpenAi }

impl Service {
    pub const ALL: [Service; 2] = [Service::Gemini, Service::OpenAi];
    /// As settings, commands and the key store write it.
    pub fn id(self) -> &'static str { match self { Service::Gemini => "gemini", Service::OpenAi => "openai" } }
    pub fn name(self) -> &'static str { match self { Service::Gemini => "Gemini", Service::OpenAi => "OpenAI" } }
}

pub fn wire(s: Service) -> Box<dyn wire::Wire> {
    match s {
        Service::Gemini => Box::<gemini::Gemini>::default(),
        Service::OpenAi => Box::<openai::OpenAi>::default(),
    }
}

pub(crate) fn kc() -> &'static dyn Keychain {
    #[cfg(not(test))]
    {
        static KC: std::sync::LazyLock<crate::keychain::SystemKeychain> =
            std::sync::LazyLock::new(|| crate::keychain::SystemKeychain { service: crate::keychain::VOICE_SERVICE.into() });
        &*KC
    }
    #[cfg(test)]
    {
        static KC: std::sync::LazyLock<crate::keychain::MemKeychain> = std::sync::LazyLock::new(Default::default);
        &*KC
    }
}

fn account(s: Service) -> String { crate::keychain::provider_account(s.id()) }

pub(crate) fn saved_key(kc: &dyn Keychain, s: Service) -> Result<Option<String>, String> {
    Ok(kc.get(&account(s))?.filter(|k| !k.is_empty()))
}

/// Saves what can be a key: it goes into a header, so one word of plain characters.
pub(crate) fn save_key(kc: &dyn Keychain, s: Service, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() { return Err("give the key".into()) }
    if key.len() > 500 { return Err("this is too long for a key".into()) }
    if !key.bytes().all(|b| b.is_ascii_graphic()) { return Err("a key is one line, without spaces or special characters".into()) }
    kc.set(&account(s), key)
}

pub(crate) fn delete_key(kc: &dyn Keychain, s: Service) -> Result<(), String> {
    kc.delete(&account(s))
}

fn keys_in(kc: &dyn Keychain) -> Value {
    Service::ALL.iter().map(|&s| (s.id().to_string(), json!(saved_key(kc, s).ok().flatten().is_some()))).collect::<serde_json::Map<_, _>>().into()
}

/// Which keys are saved: {"gemini": bool, "openai": bool}.
#[tauri::command(async)]
pub fn voice_keys() -> Value {
    keys_in(kc())
}

/// Save one key. Returns what `voice_keys` returns; Settings → Secrets removes a key.
#[tauri::command(async)]
pub fn set_voice_key(service: Service, key: String) -> Result<Value, String> {
    save_key(kc(), service, &key)?;
    Ok(keys_in(kc()))
}

#[cfg(test)]
mod tests {
    use super::fake::{serve, Step};
    use super::wire::{json, Hello, In, Out};
    use super::*;
    use crate::keychain::MemKeychain;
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
    struct Row { service: Service, model: &'static str, script: Vec<Step>, gets: Vec<Value> }

    fn rows() -> Vec<Row> {
        let sound = crate::run_settings::base64(&[1, 0, 2, 0]);
        vec![Row {
            service: Service::Gemini, model: "gemini-live-1",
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
        }, Row {
            service: Service::OpenAi, model: "gpt-realtime-2.1",
            script: vec![
                Step::Say(json!({ "type": "session.created", "session": {} })),
                Step::Hear(1),
                Step::Say(json!({ "type": "session.updated", "session": {} })),
                Step::Hear(1),
                Step::Say(json!({ "type": "response.created", "response": { "id": "r1" } })),
                Step::Say(json!({ "type": "response.done", "response": { "id": "r1", "status": "completed", "output": [
                    { "type": "function_call", "status": "completed", "call_id": "c1", "name": "look", "arguments": "{\"app\":\"Notes\"}" }] } })),
                Step::Hear(1),
                Step::Say(json!({ "type": "conversation.item.added", "item": { "type": "function_call_output", "call_id": "c1" } })),
                Step::Hear(1),
                Step::Say(json!({ "type": "response.created", "response": { "id": "r2" } })),
                Step::Say(json!({ "type": "response.output_audio.delta", "response_id": "r2", "item_id": "i2", "delta": sound })),
                Step::Say(json!({ "type": "response.done", "response": { "id": "r2", "status": "completed", "output": [] } })),
                Step::Quiet,
            ],
            gets: vec![
                json!({ "type": "input_audio_buffer.append", "audio": crate::run_settings::base64(&[7, 0]) }),
                json!({ "type": "conversation.item.create", "item": { "type": "function_call_output", "call_id": "c1", "output": "{\"ok\":true}" } }),
                json!({ "type": "response.create", "event_id": "answer" }),
            ],
        }]
    }

    #[test]
    fn each_service_says_hello_hears_sound_calls_and_takes_the_answer_over_a_real_socket() {
        for row in rows() {
            let name = row.service.name();
            let mut wire = wire(row.service);
            let (base, server) = serve(row.script);
            let (url, headers) = wire.address(Some(&base), row.model, "the-saved-one").unwrap();
            let mut ws = crate::ws::connect(&url, &headers).unwrap();
            let hello = Hello { model: row.model.into(), instructions: "Be short.".into(), tools: vec![] };
            for m in wire.hello(&hello) {
                ws.send(Message::text(m.to_string())).unwrap();
            }
            let mut seen = Vec::new();
            while !(seen.contains(&In::Sound(vec![1, 0, 2, 0])) && seen.last() == Some(&In::TurnOver)) {
                let m = next(&mut ws).unwrap_or_else(|| panic!("{name}: the server is gone after {seen:?}"));
                let heard = json(&m).map(|v| wire.read(&v)).unwrap_or_default();
                let mut send = wire.due();
                for i in &heard {
                    match i {
                        In::Ready => send.extend(wire.write(Out::Sound(vec![7, 0]))),
                        In::Call { id, name, .. } => send.extend(wire.write(Out::Answer { id: id.clone(), name: name.clone(), reply: json!({ "ok": true }) })),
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
            assert!(order[0] == In::Ready && calls == Some(1), "{name}: {order:?}");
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

    #[test]
    fn a_key_is_saved_and_replaced_and_only_its_being_there_is_told() {
        assert_eq!(crate::keychain::VOICE_SERVICE, "practorum.voice", "saved keys are found again by a newer app");
        let kc = MemKeychain::default();
        assert_eq!(keys_in(&kc), json!({ "gemini": false, "openai": false }));
        save_key(&kc, Service::Gemini, " made-up-1\n").unwrap();
        save_key(&kc, Service::Gemini, "made-up-2").unwrap();
        assert_eq!(saved_key(&kc, Service::Gemini).unwrap().as_deref(), Some("made-up-2"));
        assert_eq!(keys_in(&kc), json!({ "gemini": true, "openai": false }));
        assert_eq!(saved_key(&kc, Service::OpenAi).unwrap(), None);
        for bad in ["", "  ", "two\nlines", "two\r\nlines", "two words", "clé", "nul\0", &"a".repeat(501)] {
            let e = save_key(&kc, Service::Gemini, bad).unwrap_err();
            assert!(bad.trim().is_empty() || !e.contains(bad), "{e}");
        }
        assert_eq!(saved_key(&kc, Service::Gemini).unwrap().as_deref(), Some("made-up-2"), "a refused key changes nothing");
        delete_key(&kc, Service::Gemini).unwrap();
        delete_key(&kc, Service::Gemini).unwrap();
        assert_eq!(keys_in(&kc), json!({ "gemini": false, "openai": false }));
    }

    #[test]
    fn a_voice_key_reaches_no_engine_and_no_reply_of_a_command() {
        let key = "made-up-voice-key-7";
        let reply = set_voice_key(Service::OpenAi, key.into()).unwrap();
        assert_eq!(reply["openai"], true);
        let env = crate::engine_env(None);
        let mcp = env.mcp.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        for text in [reply.to_string(), voice_keys().to_string(), env.providers.clone().unwrap_or_default(), mcp] {
            assert!(!text.contains(key), "{text}");
        }
        assert!(crate::secrets::list_secrets().unwrap().iter().all(|r| !r.to_string().contains(key)));
        assert!(serde_json::from_str::<Service>("\"other\"").is_err(), "only the two services");
    }
}
