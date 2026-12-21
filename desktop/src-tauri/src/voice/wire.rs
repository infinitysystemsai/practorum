// What both voice services have in common: our words for what goes out and what comes in. A `Wire` only translates. It
// has no thread and no clock, and it remembers only what a message needs of the ones before it.
// All sound is PCM, 16 bit, little-endian, one channel, 24 kHz.

use serde_json::Value;
use tungstenite::Message;
use url::Url;

/// How a talk starts. A tool is {"name", "description", "parameters": <JSON Schema of an object>}.
pub struct Hello {
    pub model: String,
    pub instructions: String,
    pub tools: Vec<Value>,
}

pub enum Out {
    Sound(Vec<u8>),
    Picture { jpeg: Vec<u8>, about: String },
    /// Something the model should know. It does not answer to it.
    Note(String),
    Answer { id: String, name: String, reply: Value },
    /// The answer that plays was cut after so many ms of its sound.
    Cut { played_ms: u64 },
}

#[derive(Debug, Clone, PartialEq)]
pub enum In {
    Ready,
    Sound(Vec<u8>),
    /// The user's sentence so far; each one replaces the one before. A `whole` one may count as a stop. It is no yes:
    /// a late piece can still turn it around.
    Heard { text: String, whole: bool },
    /// The user's sentence, as far as the service can tell that it is over. A pause can split a sentence, so this may be
    /// only the end of one. Only this may become a yes, and only through `yes::Ear`, which looks at the time too.
    Settled(String),
    /// The user said something, and the service has no words for it, or did not send them in time.
    Unread,
    /// The next words of the agent.
    Said(String),
    Call { id: String, name: String, args: Value },
    /// The user begins to talk: the sound that waits must go.
    Interrupted,
    /// The first words of a sentence that began without `Interrupted`.
    Begins,
    TurnOver,
    Used(Used),
    /// The service closes soon.
    Ending,
    Failed(String),
}

/// Tokens of one answer. What was read from the service's cache is only in the `cached` fields.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Used {
    pub in_text: u64,
    pub in_sound: u64,
    pub in_picture: u64,
    pub cached_text: u64,
    pub cached_sound: u64,
    pub cached_picture: u64,
    pub out_text: u64,
    pub out_sound: u64,
    /// Sound that a second model wrote down, where the service bills that by its length.
    pub heard_ms: u64,
}

pub trait Wire: Send {
    /// Where to connect, and the headers with the key. `base` is for a fake server on this computer.
    fn address(&self, base: Option<&Url>, model: &str, key: &str) -> Result<(Url, Vec<(&'static str, String)>), String>;
    fn hello(&mut self, h: &Hello) -> Vec<Value>;
    fn write(&mut self, o: Out) -> Vec<Value>;
    fn read(&mut self, m: &Value) -> Vec<In>;
    /// What had to wait for the service. Ask after each `read`, and send it.
    fn due(&mut self) -> Vec<Value>;
}

/// The service's own address; or the same on a server of this computer, which gets the word `test` and never the key.
pub(super) fn place(own: &str, base: Option<&Url>, key: &str) -> Result<(Url, String), String> {
    let mut url = Url::parse(own).map_err(|e| e.to_string())?;
    let Some(b) = base else { return Ok((url, key.into())) };
    if (b.scheme(), b.host_str(), b.port().is_some()) != ("ws", Some("127.0.0.1"), true) {
        return Err("voice connects only to the service itself".into());
    }
    let moved = url.set_scheme("ws").and_then(|_| url.set_host(b.host_str()).map_err(|_| ())).and_then(|_| url.set_port(b.port()));
    moved.map_err(|_| "bad address".to_string())?;
    Ok((url, "test".into()))
}

/// The JSON of a message, at most 16 MB of it. One service sends it as text, the other as bytes.
pub fn json(m: &Message) -> Option<Value> {
    let b: &[u8] = match m { Message::Text(t) => t.as_bytes(), Message::Binary(b) => b, _ => return None };
    if b.len() > 16 << 20 { return None }
    serde_json::from_slice(b).ok()
}

/// The sound of a message, in whole samples; None when there is none.
pub(super) fn sound(base64: &str) -> Option<Vec<u8>> {
    let mut b = crate::account::b64url_decode(&base64.trim_end_matches('=').replace('+', "-").replace('/', "_"))?;
    b.truncate(b.len() & !1);
    (!b.is_empty()).then_some(b)
}

/// A count, at most so big that sums of them fit.
pub(super) fn number(v: &Value) -> u64 { v.as_u64().unwrap_or(0).min(1 << 40) }

/// The service's own words for what went wrong. They can quote the key, or a part of it.
pub(super) fn shown(text: &str) -> String {
    crate::diagnostics::redact(text, "").chars().take(300).collect()
}

pub(super) fn failed(text: &str) -> In { In::Failed(shown(text)) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_goes_only_to_the_service_itself() {
        let own = "wss://voice.example/v1/talk";
        assert_eq!(place(own, None, "k-1").unwrap(), (Url::parse(own).unwrap(), "k-1".into()));
        let here = Url::parse("ws://127.0.0.1:4123").unwrap();
        assert_eq!(place(own, Some(&here), "k-1").unwrap(), (Url::parse("ws://127.0.0.1:4123/v1/talk").unwrap(), "test".into()));
        for bad in ["wss://voice.example/v1/talk", "ws://localhost:1", "ws://127.0.0.1.example.com:1", "ws://127.0.0.1@example.com", "wss://127.0.0.1:1", "http://127.0.0.1:1",
                    "ws://10.0.0.1:1", "ws://[::1]:1", "ws://127.0.0.2:1", "ws://127.0.0.1"] {
            let e = place(own, Some(&Url::parse(bad).unwrap()), "k-1").unwrap_err();
            assert!(!e.contains("k-1"), "{bad}: {e}");
        }
    }

    #[test]
    fn sound_is_whole_samples_and_anything_else_is_nothing() {
        let b = |b: &[u8]| sound(&crate::run_settings::base64(b));
        assert_eq!(b(&[1, 2, 3, 4]), Some(vec![1, 2, 3, 4]));
        assert_eq!(b(&[251, 255, 254, 63]), Some(vec![251, 255, 254, 63]), "the signs + and / too");
        assert_eq!(b(&[1, 2, 3]), Some(vec![1, 2]), "half a sample goes");
        assert_eq!(b(&[0, 0]), Some(vec![0, 0]));
        assert_eq!((b(&[9]), b(&[]), sound("%%"), sound("a b")), (None, None, None, None));
    }

    #[test]
    fn only_json_of_a_normal_size_is_read() {
        assert_eq!(json(&Message::text(r#"{"a":1}"#)), Some(serde_json::json!({ "a": 1 })));
        assert_eq!(json(&Message::binary(br#"{"a":1}"#.to_vec())), Some(serde_json::json!({ "a": 1 })));
        for bad in [Message::text("not json"), Message::text(""), Message::binary(vec![0xff, 0xfe]), Message::Ping(Default::default()), Message::text("[".repeat(100_000)),
                    Message::text(format!("\"{}\"", "a".repeat(20 << 20)))] {
            assert_eq!(json(&bad), None);
        }
    }

    #[test]
    fn an_error_text_is_short_and_holds_no_key() {
        let key = format!("sk-{}", "Ab3dE5gH".repeat(5));
        let In::Failed(t) = failed(&format!("Incorrect key {key} given. {}", "x ".repeat(900))) else { panic!() };
        assert!(t.starts_with("Incorrect key") && !t.contains(&key) && t.chars().count() <= 300, "{t}");
    }
}
