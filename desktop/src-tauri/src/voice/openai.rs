// OpenAI Realtime: its messages, and ours (wire.rs). One event a time, JSON, named by its `type`.

use std::collections::{HashMap, VecDeque};

use serde_json::{json, Value};
use url::Url;

use super::wire::{failed, number, place, shown, sound, Hello, In, Out, Used, Wire};
use crate::run_settings::base64;

const OWN: &str = "wss://api.openai.com/v1/realtime";
/// The event id of our `response.create`, to know its refusal.
const SPEAK: &str = "answer";
/// Each answer pays again for every picture in the talk.
const PICTURES: usize = 2;
/// So much later in the sound, in ms, words that did not come are given up, else no yes could count any more.
const GIVEN_UP: u64 = 60_000;

/// Sound that came for one item of the talk.
struct Played { item: String, response: String, bytes: u64 }

#[derive(Default)]
pub struct OpenAi {
    /// The service took the hello.
    ready: bool,
    /// The item and the words so far of the user's sentence.
    heard: (String, String),
    /// What the user said and no words came for yet, with where in the sound it began. True: it may be only the rest of the
    /// sentence before it.
    unread: HashMap<String, (bool, u64)>,
    /// The item of the last thing the user said.
    last: String,
    /// The last thing the user said has no finished answer.
    unanswered: bool,
    /// The user talks. The service answers by itself after that.
    talks: bool,
    /// The answer that is being made; empty while only asked for.
    answer: Option<String>,
    /// The last answer the user cut. What still comes of it goes.
    cut: Option<String>,
    /// All sound since the last `Out::Cut`.
    played: Vec<Played>,
    /// Calls whose result is not in the talk yet, with the answer they came in.
    calls: HashMap<String, String>,
    /// Results are in the talk that no answer knows yet.
    untold: bool,
    pictures: VecDeque<String>,
    picture: u64,
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str { v[k].as_str().unwrap_or("") }

fn message(content: Value) -> Value {
    json!({ "type": "message", "role": "user", "content": content })
}

fn add(item: Value) -> Value {
    json!({ "type": "conversation.item.create", "item": item })
}

impl OpenAi {
    fn is_cut(&self, response: &Value) -> bool {
        self.cut.is_some() && self.cut.as_deref() == response.as_str()
    }

    /// Nobody knows what it was, so all that waits can be the rest of it.
    fn no_words(&mut self) -> In {
        self.unread.values_mut().for_each(|(rest, _)| *rest = true);
        self.unanswered = true;
        In::Unread
    }

    fn heard(&self, whole: bool) -> Vec<In> {
        let text = self.heard.1.trim();
        if text.is_empty() { vec![] } else { vec![In::Heard { text: text.into(), whole }] }
    }

    /// An answer is over: its calls count now, when nothing cut it.
    fn done(&mut self, r: &Value) -> Vec<In> {
        self.answer = None;
        let mut out = Vec::new();
        // the service can call an answer complete that the user cut
        if r["status"] == "completed" && !self.is_cut(&r["id"]) {
            if !self.talks { self.unanswered = false }
            for c in r["output"].as_array().into_iter().flatten().filter(|c| c["type"] == "function_call" && c["status"] == "completed") {
                let (id, name) = (text(c, "call_id"), text(c, "name"));
                if id.is_empty() || name.is_empty() { continue }
                self.calls.insert(id.into(), text(r, "id").into());
                // broken arguments go on as a text: the gate refuses them in words the model can read
                let args = serde_json::from_str(text(c, "arguments")).unwrap_or_else(|_| c["arguments"].clone());
                out.push(In::Call { id: id.into(), name: name.into(), args });
            }
        }
        out.extend(used(&r["usage"]).map(In::Used));
        if r["status"] == "failed" {
            out.push(failed(r["status_details"]["error"]["message"].as_str().unwrap_or("the service gave no answer")));
        }
        out.push(In::TurnOver);
        out
    }

    fn error(&mut self, e: &Value) -> Vec<In> {
        if !self.ready || e["type"] != "invalid_request_error" {
            return vec![failed(e["message"].as_str().unwrap_or("the service gave an error"))];
        }
        // one message of ours was refused, and the session goes on
        eprintln!("{}", refused(e));
        if e["event_id"] == SPEAK && e["code"] != "conversation_already_has_active_response" {
            self.answer = None;
            self.untold = false;
        }
        vec![]
    }
}

impl Wire for OpenAi {
    fn address(&self, base: Option<&Url>, model: &str, key: &str) -> Result<(Url, Vec<(&'static str, String)>), String> {
        let (mut url, key) = place(OWN, base, key)?;
        url.query_pairs_mut().append_pair("model", model);
        Ok((url, vec![("Authorization", format!("Bearer {key}"))]))
    }

    fn hello(&mut self, h: &Hello) -> Vec<Value> {
        let tools: Vec<Value> = h.tools.iter().map(|t| json!({ "type": "function", "name": t["name"], "description": t["description"], "parameters": t["parameters"] })).collect();
        let pcm = json!({ "type": "audio/pcm", "rate": 24000 });
        vec![json!({ "type": "session.update", "session": {
            "type": "realtime",
            "output_modalities": ["audio"],
            "instructions": h.instructions,
            "tools": tools,
            "tool_choice": "auto",
            "audio": {
                "input": {
                    "format": pcm,
                    "transcription": { "model": "gpt-transcribe" },
                    "turn_detection": { "type": "server_vad", "create_response": true, "interrupt_response": true },
                },
                "output": { "format": pcm },
            },
            // old content goes, else each answer pays for the whole talk again
            "truncation": { "type": "retention_ratio", "retention_ratio": 0.8, "token_limits": { "post_instructions": 8000 } },
        } })]
    }

    fn write(&mut self, o: Out) -> Vec<Value> {
        match o {
            Out::Sound(b) => vec![json!({ "type": "input_audio_buffer.append", "audio": base64(&b) })],
            Out::Picture { jpeg, about } => {
                let mut v = Vec::new();
                while self.pictures.len() >= PICTURES {
                    v.extend(self.pictures.pop_front().map(|id| json!({ "type": "conversation.item.delete", "item_id": id })));
                }
                self.picture += 1;
                let id = format!("picture-{}", self.picture);
                let mut item = message(json!([
                    { "type": "input_text", "text": about },
                    { "type": "input_image", "image_url": format!("data:image/jpeg;base64,{}", base64(&jpeg)), "detail": "low" },
                ]));
                item["id"] = json!(id);
                self.pictures.push_back(id);
                v.push(add(item));
                v
            }
            Out::Note(t) => vec![add(message(json!([{ "type": "input_text", "text": t }])))],
            Out::Answer { id, reply, .. } => vec![add(json!({ "type": "function_call_output", "call_id": id, "output": reply.to_string() }))],
            Out::Cut { played_ms } => {
                let (mut left, mut v) = (played_ms, Vec::new());
                let all = std::mem::take(&mut self.played);
                for (i, p) in all.iter().enumerate() {
                    let ms = p.bytes / 48;
                    let heard = left.min(ms);
                    left -= heard;
                    // of an answer cut while it was made, the service has more than it sent
                    let more = i + 1 == all.len() && self.cut.as_ref() == Some(&p.response);
                    if heard < ms || more {
                        v.push(json!({ "type": "conversation.item.truncate", "item_id": p.item, "content_index": 0, "audio_end_ms": heard }));
                    }
                }
                v
            }
        }
    }

    fn read(&mut self, m: &Value) -> Vec<In> {
        match text(m, "type") {
            "session.updated" if !self.ready => {
                self.ready = true;
                vec![In::Ready]
            }
            "response.created" => {
                let Some(id) = m["response"]["id"].as_str() else { return vec![] };
                self.answer = Some(id.into());
                self.untold = false;   // it knows all that is in the talk by now
                if self.talks { self.cut = self.answer.clone() }   // asked for just before the user began
                vec![]
            }
            "response.output_audio.delta" if !self.is_cut(&m["response_id"]) => {
                let Some(b) = sound(text(m, "delta")) else { return vec![] };
                let (item, response) = (text(m, "item_id"), text(m, "response_id"));
                match self.played.last_mut() {
                    Some(p) if p.item == item => p.bytes += b.len() as u64,
                    _ => self.played.push(Played { item: item.into(), response: response.into(), bytes: b.len() as u64 }),
                }
                vec![In::Sound(b)]
            }
            "response.output_audio_transcript.delta" if !self.is_cut(&m["response_id"]) && !text(m, "delta").is_empty() => vec![In::Said(text(m, "delta").into())],
            "response.done" => self.done(&m["response"]),
            "input_audio_buffer.speech_started" => {
                self.talks = true;
                let (now, waited, mut out) = (number(&m["audio_start_ms"]), self.unread.len(), vec![In::Interrupted]);
                self.unread.retain(|_, (_, began)| now.saturating_sub(*began) < GIVEN_UP);
                if self.unread.len() < waited { out.push(self.no_words()) }
                self.last = text(m, "item_id").into();
                self.unread.insert(self.last.clone(), (self.unanswered, now));
                self.unanswered = true;
                if self.answer.is_some() { self.cut = self.answer.clone() }
                out
            }
            "input_audio_buffer.speech_stopped" => {
                self.talks = false;
                vec![]
            }
            "conversation.item.input_audio_transcription.delta" => {
                if self.heard.0 != text(m, "item_id") { self.heard = (text(m, "item_id").into(), String::new()) }
                self.heard.1 += text(m, "delta");
                self.heard(false)
            }
            "conversation.item.input_audio_transcription.failed" => {
                self.unread.remove(text(m, "item_id"));
                vec![self.no_words()]
            }
            "conversation.item.input_audio_transcription.completed" => {
                self.heard = (text(m, "item_id").into(), text(m, "transcript").into());
                let rest = self.unread.remove(&self.heard.0).is_none_or(|(rest, _)| rest);
                let words = self.heard.1.contains(char::is_alphanumeric);   // "…" is no word either
                let mut out = if words { self.heard(true) } else { vec![self.no_words()] };
                if words && !rest && self.unread.is_empty() && self.heard.0 == self.last { out.push(In::Settled(self.heard.1.trim().into())) }
                let heard_ms = (m["usage"]["seconds"].as_f64().unwrap_or(0.0) * 1000.0) as u64;
                if heard_ms > 0 { out.push(In::Used(Used { heard_ms, ..Default::default() })) }
                out
            }
            "conversation.item.added" if m["item"]["type"] == "function_call_output" => {
                let from = self.calls.remove(text(&m["item"], "call_id"));
                // the other calls of the same answer come first, so that it speaks once
                if !self.calls.values().any(|r| Some(r) == from.as_ref()) { self.untold = true }
                vec![]
            }
            "error" => self.error(&m["error"]),
            _ => vec![],
        }
    }

    fn due(&mut self) -> Vec<Value> {
        if !self.untold || self.talks || self.answer.is_some() { return vec![] }
        self.answer = Some(String::new());
        vec![json!({ "type": "response.create", "event_id": SPEAK })]
    }
}

fn refused(e: &Value) -> String {
    format!("voice: the service refused a message ({})", shown(text(e, "code")))
}

/// Tokens by kind. A count without its parts is sound, the dearest kind, and a cache without its parts is none.
fn used(u: &Value) -> Option<Used> {
    let (i, o) = (&u["input_token_details"], &u["output_token_details"]);
    let n = |v: &Value, k: &str| number(&v[k]);
    let split = |v: &Value, total: u64| {
        let (text, sound, picture) = (n(v, "text_tokens"), n(v, "audio_tokens"), n(v, "image_tokens"));
        (text, sound + total.saturating_sub(text + sound + picture), picture)
    };
    let (text, sound, picture) = split(i, n(u, "input_tokens"));
    let (out_text, out_sound, _) = split(o, n(u, "output_tokens"));
    let c = &i["cached_tokens_details"];
    let (cached_text, cached_sound, cached_picture) = (n(c, "text_tokens").min(text), n(c, "audio_tokens").min(sound), n(c, "image_tokens").min(picture));
    let used = Used {
        in_text: text - cached_text, in_sound: sound - cached_sound, in_picture: picture - cached_picture,
        cached_text, cached_sound, cached_picture, out_text, out_sound, heard_ms: 0,
    };
    (used != Used::default()).then_some(used)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run_settings::base64;

    fn ready() -> OpenAi {
        let mut o = OpenAi::default();
        assert_eq!(o.read(&json!({ "type": "session.updated" })), [In::Ready]);
        o
    }
    fn created(id: &str) -> Value { json!({ "type": "response.created", "response": { "id": id, "status": "in_progress" } }) }
    fn done(id: &str, status: &str, output: Value) -> Value { json!({ "type": "response.done", "response": { "id": id, "status": status, "output": output } }) }
    fn call(id: &str, status: &str) -> Value {
        json!({ "id": format!("item-{id}"), "type": "function_call", "status": status, "name": "look", "call_id": id, "arguments": "{\"n\":1}" })
    }
    fn called(id: &str) -> In { In::Call { id: id.into(), name: "look".into(), args: json!({ "n": 1 }) } }
    fn sound(response: &str, item: &str, ms: usize) -> Value {
        json!({ "type": "response.output_audio.delta", "response_id": response, "item_id": item, "content_index": 0, "delta": base64(&vec![1; ms * 48]) })
    }
    fn answer(id: &str) -> Out { Out::Answer { id: id.into(), name: "look".into(), reply: json!({ "ok": true }) } }
    /// The service took our answer to a call into the talk.
    fn took(id: &str) -> Value { json!({ "type": "conversation.item.added", "item": { "type": "function_call_output", "call_id": id } }) }
    fn speak() -> Vec<Value> { vec![json!({ "type": "response.create", "event_id": "answer" })] }
    fn started() -> Value { json!({ "type": "input_audio_buffer.speech_started", "item_id": "u1" }) }
    fn cut(item: &str, ms: u64) -> Value { json!({ "type": "conversation.item.truncate", "item_id": item, "content_index": 0, "audio_end_ms": ms }) }

    #[test]
    fn the_key_is_in_a_header_and_never_in_the_address() {
        let (url, headers) = OpenAi::default().address(None, "gpt-realtime-2.1", "k-1").unwrap();
        assert_eq!((url.as_str(), headers), ("wss://api.openai.com/v1/realtime?model=gpt-realtime-2.1", vec![("Authorization", "Bearer k-1".to_string())]));
        let here = Url::parse("ws://127.0.0.1:99").unwrap();
        let (url, headers) = OpenAi::default().address(Some(&here), "a b&c", "k-1").unwrap();
        assert_eq!((url.as_str(), headers), ("ws://127.0.0.1:99/v1/realtime?model=a+b%26c", vec![("Authorization", "Bearer test".to_string())]));
    }

    #[test]
    fn the_first_message_is_the_saved_example() {
        let look = json!({ "name": "look", "description": "See a window", "parameters": { "type": "object", "properties": {} } });
        assert_eq!(OpenAi::default().hello(&Hello { model: "gpt-realtime-2.1".into(), instructions: "Be short.".into(), tools: vec![look] }), [json!({ "type": "session.update", "session": {
            "type": "realtime",
            "output_modalities": ["audio"],
            "instructions": "Be short.",
            "tools": [{ "type": "function", "name": "look", "description": "See a window", "parameters": { "type": "object", "properties": {} } }],
            "tool_choice": "auto",
            "audio": {
                "input": {
                    "format": { "type": "audio/pcm", "rate": 24000 },
                    "transcription": { "model": "gpt-transcribe" },
                    "turn_detection": { "type": "server_vad", "create_response": true, "interrupt_response": true },
                },
                "output": { "format": { "type": "audio/pcm", "rate": 24000 } },
            },
            "truncation": { "type": "retention_ratio", "retention_ratio": 0.8, "token_limits": { "post_instructions": 8000 } },
        } })]);
    }

    #[test]
    fn each_message_comes_out_in_our_words_and_in_order() {
        for (m, want) in [
            (json!({ "type": "session.created", "session": {} }), vec![]),
            (sound("r", "i", 1), vec![In::Sound(vec![1; 48])]),
            (json!({ "type": "response.output_audio_transcript.delta", "response_id": "r", "item_id": "i", "delta": "Hel" }), vec![In::Said("Hel".into())]),
            (started(), vec![In::Interrupted]),
            (done("r", "completed", json!([{ "type": "message", "status": "completed" }, call("a", "completed"), call("b", "completed")])), vec![called("a"), called("b"), In::TurnOver]),
            (json!({ "type": "response.done", "response": { "id": "r", "status": "failed", "status_details": { "error": { "type": "server_error", "message": "No quota" } } } }),
             vec![In::Failed("No quota".into()), In::TurnOver]),
            (json!({ "type": "error", "error": { "type": "server_error", "message": "Broken" } }), vec![In::Failed("Broken".into())]),
            (json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "No such item" } }), vec![]),   // the session stays open
            // not ours
            (json!({ "type": "response.output_audio.done" }), vec![]),
            (json!({ "type": "rate_limits.updated", "rate_limits": [] }), vec![]),
            (json!({ "type": "something.new", "delta": "x" }), vec![]),
        ] {
            assert_eq!(ready().read(&m), want, "{m}");
        }
        let refused = json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "Unknown model" } });
        assert_eq!(OpenAi::default().read(&refused), [In::Failed("Unknown model".into())], "before the hello was taken there is no talk");
    }

    #[test]
    fn broken_messages_give_nothing() {
        for m in [json!(null), json!([]), json!("x"), json!({ "type": 4 }), json!({ "type": "response.output_audio.delta" }), json!({ "type": "response.output_audio.delta", "delta": "%" }),
                  json!({ "type": "response.output_audio.delta", "delta": base64(&[1]) }),
                  json!({ "type": "response.created" }), json!({ "type": "conversation.item.added" })] {
            assert_eq!(ready().read(&m), [], "{m}");
        }
        assert_eq!(ready().read(&json!({ "type": "response.done", "response": 4 })), [In::TurnOver]);
        assert_eq!(ready().read(&json!({ "type": "conversation.item.input_audio_transcription.completed", "transcript": 4 })), [In::Unread]);
        let mut bad = call("a", "completed");
        bad["arguments"] = json!("{\"n\":");
        assert_eq!(ready().read(&done("r", "completed", json!([bad])))[0], In::Call { id: "a".into(), name: "look".into(), args: json!("{\"n\":") }, "the gate refuses these, in words");
    }

    #[test]
    fn a_call_counts_only_when_it_is_complete_and_its_answer_was_not_cut() {
        assert_eq!(ready().read(&done("r", "completed", json!([call("a", "incomplete"), call("b", "completed")]))), [called("b"), In::TurnOver]);
        for status in ["cancelled", "incomplete"] {
            assert_eq!(ready().read(&done("r", status, json!([call("a", "completed")]))), [In::TurnOver], "{status}");
        }
        let half = json!({ "type": "response.output_item.done", "response_id": "r", "item": call("a", "completed") });
        assert_eq!(ready().read(&half), [], "its answer can still be cut");
    }

    #[test]
    fn no_call_of_a_cut_answer_runs_also_when_the_service_calls_it_complete() {
        let over = done("r1", "completed", json!([call("a", "completed")]));
        for before in [[started(), created("r1")], [created("r1"), started()]] {
            for stopped in [false, true] {
                let mut o = ready();
                before.iter().for_each(|m| { o.read(m); });
                if stopped { o.read(&json!({ "type": "input_audio_buffer.speech_stopped" })); }
                assert_eq!(o.read(&over), [In::TurnOver], "{before:?}");
            }
        }
        let mut o = ready();
        o.read(&created("r0"));
        o.read(&started());
        o.read(&done("r0", "cancelled", json!([])));
        o.read(&json!({ "type": "input_audio_buffer.speech_stopped" }));
        o.read(&created("r1"));
        assert_eq!(o.read(&over), [called("a"), In::TurnOver], "the next answer counts");
    }

    #[test]
    fn words_that_never_come_do_not_stop_every_yes() {
        let starts = |item: &str, ms: u64| json!({ "type": "input_audio_buffer.speech_started", "item_id": item, "audio_start_ms": ms });
        let says = |item: &str, t: &str| json!({ "type": "conversation.item.input_audio_transcription.completed", "item_id": item, "transcript": t });
        let stops = json!({ "type": "input_audio_buffer.speech_stopped" });
        let river = |whole: Vec<In>| [vec![In::Heard { text: "river".into(), whole: true }], whole].concat();
        let mut o = ready();
        for m in [starts("u1", 1000), stops.clone(), done("r", "completed", json!([]))] { o.read(&m); }
        assert_eq!(o.read(&starts("u2", 60_999)), [In::Interrupted]);
        o.read(&stops);
        assert_eq!(o.read(&says("u2", "river")), river(vec![]), "they can still come");
        o.read(&done("r", "completed", json!([])));
        assert_eq!(o.read(&starts("u3", 61_000)), [In::Interrupted, In::Unread], "given up, and told as other words");
        o.read(&stops);
        assert_eq!(o.read(&says("u3", "river")), river(vec![]), "it may be the rest of them");
        o.read(&done("r", "completed", json!([])));
        o.read(&starts("u4", 65_000));
        o.read(&stops);
        assert_eq!(o.read(&says("u4", "river")), river(vec![In::Settled("river".into())]));
    }

    #[test]
    fn a_refused_message_is_told_short_and_without_a_key() {
        let key = format!("sk-{}", "Ab3dE5gH".repeat(5));
        let line = refused(&json!({ "code": format!("no_such_item {key} {}", "x ".repeat(900)) }));
        assert!(line.contains("no_such_item") && !line.contains(&key) && line.chars().count() < 400, "{line}");
    }

    #[test]
    fn two_answers_close_together_let_the_service_speak_once() {
        let mut o = ready();
        o.read(&created("r1"));
        o.read(&done("r1", "completed", json!([call("a", "completed"), call("b", "completed")])));
        assert_eq!(o.write(answer("a")), [json!({ "type": "conversation.item.create", "item": { "type": "function_call_output", "call_id": "a", "output": "{\"ok\":true}" } })]);
        o.read(&took("a"));
        assert!(o.due().is_empty(), "the other call of the same answer still runs");
        o.write(answer("b"));
        assert!(o.due().is_empty(), "not in the talk yet");
        o.read(&took("b"));
        assert_eq!(o.due(), speak());
        assert!(o.due().is_empty(), "once");
    }

    #[test]
    fn the_service_is_not_asked_to_speak_while_it_makes_an_answer_or_the_user_talks() {
        let one_call = |o: &mut OpenAi, id: &str| { o.read(&created("r1")); o.read(&done("r1", "completed", json!([call(id, "completed")]))); o.write(answer(id)); };
        // an answer is being made: it does not know the result, so one more follows
        let mut o = ready();
        one_call(&mut o, "a");
        o.read(&created("r2"));
        o.read(&took("a"));
        assert!(o.due().is_empty());
        o.read(&done("r2", "completed", json!([])));
        assert_eq!(o.due(), speak());
        // an answer that began after the result was in the talk knows it
        let mut o = ready();
        one_call(&mut o, "a");
        o.read(&took("a"));
        o.read(&created("r2"));
        o.read(&done("r2", "completed", json!([])));
        assert!(o.due().is_empty());
        // the user talks: the service answers by itself after that
        let mut o = ready();
        one_call(&mut o, "a");
        o.read(&started());
        o.read(&took("a"));
        assert!(o.due().is_empty());
        o.read(&json!({ "type": "input_audio_buffer.speech_stopped" }));
        o.read(&created("r2"));
        o.read(&done("r2", "completed", json!([])));
        assert!(o.due().is_empty());
        // refused because an answer had just begun: asked again after it
        let refused = |code: &str| json!({ "type": "error", "error": { "type": "invalid_request_error", "code": code, "message": "no", "event_id": "answer" } });
        let mut o = ready();
        one_call(&mut o, "a");
        o.read(&took("a"));
        assert_eq!(o.due(), speak());
        assert_eq!(o.read(&refused("conversation_already_has_active_response")), []);
        assert!(o.due().is_empty());
        o.read(&done("r2", "completed", json!([])));
        assert_eq!(o.due(), speak());
        // refused for another reason: not asked for ever, and the next result is told
        assert_eq!(o.read(&refused("other")), []);
        assert!(o.due().is_empty());
        one_call(&mut o, "b");
        o.read(&took("b"));
        assert_eq!(o.due(), speak());
    }

    #[test]
    fn what_comes_after_the_cut_belongs_to_the_answer_that_was_cut() {
        let said = |r: &str| json!({ "type": "response.output_audio_transcript.delta", "response_id": r, "item_id": "i", "delta": "late" });
        let mut o = ready();
        o.read(&created("r1"));
        o.read(&sound("r1", "i1", 100));
        assert_eq!(o.read(&started()), [In::Interrupted]);
        assert_eq!((o.read(&sound("r1", "i1", 100)), o.read(&said("r1"))), (vec![], vec![]));
        assert_eq!(o.read(&done("r1", "cancelled", json!([]))), [In::TurnOver]);
        assert_eq!(o.read(&sound("r1", "i1", 100)), [], "even later");
        o.read(&json!({ "type": "input_audio_buffer.speech_stopped" }));
        o.read(&created("r2"));
        assert_eq!((o.read(&sound("r2", "i2", 1)).len(), o.read(&said("r2"))), (1, vec![In::Said("late".into())]));
    }

    #[test]
    fn a_cut_names_the_item_that_played_and_the_time_really_played() {
        let play = |o: &mut OpenAi| { o.read(&created("r1")); o.read(&sound("r1", "i1", 100)); o.read(&sound("r1", "i1", 50)); o.read(&sound("r1", "i2", 200)); };
        let mut o = ready();
        play(&mut o);
        o.read(&done("r1", "completed", json!([])));
        o.read(&started());
        assert_eq!(o.write(Out::Cut { played_ms: 120 }), [cut("i1", 120), cut("i2", 0)]);
        assert!(o.write(Out::Cut { played_ms: 10 }).is_empty(), "nothing plays");
        let mut o = ready();
        play(&mut o);
        o.read(&done("r1", "completed", json!([])));
        assert!(o.write(Out::Cut { played_ms: 350 }).is_empty(), "all of it was heard");
        play(&mut o);
        o.read(&started());
        assert_eq!(o.write(Out::Cut { played_ms: 9000 }), [cut("i2", 200)], "the service made more than it sent, and never longer than the sound was");
    }

    #[test]
    fn the_users_words_are_whole_only_when_the_service_says_so() {
        let delta = |item: &str, t: &str| json!({ "type": "conversation.item.input_audio_transcription.delta", "item_id": item, "delta": t });
        let heard = |t: &str, whole| vec![In::Heard { text: t.into(), whole }];
        let mut o = ready();
        o.read(&started());
        assert_eq!(o.read(&delta("u1", "not")), heard("not", false));
        assert_eq!(o.read(&delta("u1", " river")), heard("not river", false));
        assert_eq!(o.read(&delta("u2", "yes")), heard("yes", false), "another sentence");
        let whole = json!({ "type": "conversation.item.input_audio_transcription.completed", "item_id": "u1", "transcript": "Not river.", "usage": { "type": "duration", "seconds": 1.5 } });
        assert_eq!(o.read(&whole), [heard("Not river.", true), vec![In::Settled("Not river.".into()), In::Used(Used { heard_ms: 1500, ..Default::default() })]].concat());
        assert_eq!(o.read(&json!({ "type": "conversation.item.input_audio_transcription.completed", "item_id": "u3", "transcript": " ", "usage": { "type": "duration", "seconds": 2 } })), [In::Unread, In::Used(Used { heard_ms: 2000, ..Default::default() })], "it costs too");
        assert_eq!(o.read(&json!({ "type": "conversation.item.input_audio_transcription.failed", "item_id": "u4", "error": {} })), [In::Unread]);
    }

    #[test]
    fn usage_is_counted_by_kind_once_and_never_as_nothing() {
        let used = |u: Value| match ready().read(&json!({ "type": "response.done", "response": { "id": "r", "status": "completed", "output": [], "usage": u } }))[..] {
            [In::Used(u), In::TurnOver] => u, ref o => panic!("{o:?}") };
        assert_eq!(used(json!({ "total_tokens": 1253, "input_tokens": 1132, "output_tokens": 121,
            "input_token_details": { "text_tokens": 119, "audio_tokens": 13, "image_tokens": 1000, "cached_tokens": 564, "cached_tokens_details": { "text_tokens": 64, "audio_tokens": 0, "image_tokens": 500 } },
            "output_token_details": { "text_tokens": 30, "audio_tokens": 91 } })),
            Used { in_text: 55, in_sound: 13, in_picture: 500, cached_text: 64, cached_sound: 0, cached_picture: 500, out_text: 30, out_sound: 91, heard_ms: 0 });
        let huge = used(json!({ "input_tokens": u64::MAX, "input_token_details": { "text_tokens": u64::MAX, "audio_tokens": u64::MAX, "image_tokens": 7 } }));
        assert!(huge.in_text > 1 << 30 && huge.in_sound > 1 << 30, "{huge:?}");
        assert_eq!(used(json!({ "input_tokens": 100, "output_tokens": 9, "input_token_details": { "cached_tokens": 64 } })), Used { in_sound: 100, out_sound: 9, ..Default::default() });
    }

    #[test]
    fn what_we_say_has_the_shape_of_the_service_and_at_most_two_pictures_stay() {
        let mut o = ready();
        assert_eq!(o.write(Out::Sound(vec![1, 0])), [json!({ "type": "input_audio_buffer.append", "audio": base64(&[1, 0]) })]);
        assert_eq!(o.write(Out::Note("one".into())), [json!({ "type": "conversation.item.create", "item": { "type": "message", "role": "user", "content": [{ "type": "input_text", "text": "one" }] } })]);
        let mut picture = |about: &str| o.write(Out::Picture { jpeg: vec![9], about: about.into() });
        let new = |id: &str, about: &str| json!({ "type": "conversation.item.create", "item": { "id": id, "type": "message", "role": "user", "content": [
            { "type": "input_text", "text": about }, { "type": "input_image", "image_url": format!("data:image/jpeg;base64,{}", base64(&[9])), "detail": "low" }] } });
        let gone = |id: &str| json!({ "type": "conversation.item.delete", "item_id": id });
        assert_eq!(picture("Notes"), [new("picture-1", "Notes")]);
        assert_eq!(picture("Mail"), [new("picture-2", "Mail")]);
        assert_eq!(picture("Maps"), [gone("picture-1"), new("picture-3", "Maps")]);
        assert_eq!(picture("Mail"), [gone("picture-2"), new("picture-4", "Mail")]);
    }
}
