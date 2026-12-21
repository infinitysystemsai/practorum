// Gemini Live: its messages, and ours (wire.rs). One message a time, JSON, the first is the setup.

use serde_json::{json, Value};
use url::Url;

use super::wire::{failed, number, place, sound, Hello, In, Out, Used, Wire};
use crate::run_settings::base64;

const OWN: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

#[derive(Default)]
pub struct Gemini {
    /// The user's sentence: it comes in pieces, also after the answer to it began.
    heard: String,
    /// The service answers to `heard`: the sentence is whole.
    answered: bool,
    /// What came of `heard` after the answer to it began.
    late: String,
    /// The caller knows that a sentence began.
    begun: bool,
    /// Words were seen whose final form did not come yet.
    soon: bool,
    /// The service makes an answer. It can talk on after a call.
    busy: bool,
    /// The user cut the answer: the end of that turn is not the end of their sentence.
    cut: bool,
    /// A call or a cut came where a sentence may go on, or a turn ended with words still to come: the next words may be only
    /// the rest, so they are never settled. Only the end of a turn that was not cut ends this.
    loose: bool,
    /// A note cuts an answer that is being made, so it waits, and a picture waits with its name.
    notes: Vec<Value>,
}

fn join(a: &str, more: &str) -> String {
    format!("{a} {}", more.trim()).trim().to_string()
}

impl Gemini {
    /// The sentence is whole now; told once.
    fn whole(&mut self, out: &mut Vec<In>) {
        if !self.answered && !self.heard.is_empty() {
            out.push(In::Heard { text: self.heard.clone(), whole: true });
        }
        self.answered = true;
    }

    fn forget(&mut self) {
        self.heard.clear();
        self.late.clear();
        (self.answered, self.begun) = (false, false);
    }

    fn words(&mut self, c: &Value, out: &mut Vec<In>) {
        let soon = c["interimInputTranscription"]["text"].as_str();
        let words = c["inputTranscription"]["text"].as_str().filter(|t| !t.trim().is_empty());
        if (soon.is_some() || words.is_some()) && !std::mem::replace(&mut self.begun, true) { out.push(In::Begins) }
        if let Some(t) = soon {
            self.soon |= !t.trim().is_empty();
            out.push(In::Heard { text: join(&self.heard, t), whole: false });
        }
        if let Some(t) = words {
            self.soon = false;
            if self.answered { self.late = join(&self.late, t) }
            self.heard = join(&self.heard, t);
            out.push(In::Heard { text: self.heard.clone(), whole: self.answered });
        }
    }

    fn note(&mut self, text: &str) {
        self.notes.push(json!({ "clientContent": { "turns": [{ "role": "user", "parts": [{ "text": text }] }], "turnComplete": false } }));
    }
}

impl Wire for Gemini {
    fn address(&self, base: Option<&Url>, _model: &str, key: &str) -> Result<(Url, Vec<(&'static str, String)>), String> {
        let (url, key) = place(OWN, base, key)?;
        Ok((url, vec![("x-goog-api-key", key)]))
    }

    fn hello(&mut self, h: &Hello) -> Vec<Value> {
        let tools: Vec<Value> = h.tools.iter().map(|t| json!({ "name": t["name"], "description": t["description"], "parametersJsonSchema": t["parameters"] })).collect();
        vec![json!({ "setup": {
            "model": format!("models/{}", h.model),
            "generationConfig": { "responseModalities": ["AUDIO"], "mediaResolution": "MEDIA_RESOLUTION_LOW" },
            "systemInstruction": { "parts": [{ "text": h.instructions }] },
            "tools": if tools.is_empty() { json!([]) } else { json!([{ "functionDeclarations": tools }]) },
            "inputAudioTranscription": {},
            "outputAudioTranscription": {},
            // old content goes, else each answer pays for the whole talk again. No `sessionResumption`: the service would keep the talk
            "contextWindowCompression": { "triggerTokens": "16000", "slidingWindow": { "targetTokens": "8000" } },
        } })]
    }

    fn write(&mut self, o: Out) -> Vec<Value> {
        match o {
            Out::Sound(b) => vec![json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=24000", "data": base64(&b) } } })],
            Out::Picture { jpeg, about } => {
                self.note(&about);
                self.notes.push(json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": base64(&jpeg) } } }));
                self.due()
            }
            Out::Note(text) => {
                self.note(&text);
                self.due()
            }
            Out::Answer { id, name, reply } => {
                let reply = if reply.is_object() { reply } else { json!({ "result": reply }) };
                vec![json!({ "toolResponse": { "functionResponses": [{ "id": id, "name": name, "response": reply }] } })]
            }
            Out::Cut { .. } => vec![],   // it knows by itself what it sent before the user talked
        }
    }

    fn read(&mut self, m: &Value) -> Vec<In> {
        let mut out = Vec::new();
        if m["setupComplete"].is_object() { out.push(In::Ready) }
        let c = &m["serverContent"];
        let interrupted = c["interrupted"] == true;
        if !interrupted { self.words(c, &mut out) }
        let sounds: Vec<In> = c["modelTurn"]["parts"].as_array().into_iter().flatten().map(|p| &p["inlineData"])
            .filter(|d| d["mimeType"].as_str().is_some_and(|t| t.starts_with("audio/")))
            .filter_map(|d| sound(d["data"].as_str()?)).map(In::Sound).collect();
        let said = c["outputTranscription"]["text"].as_str().filter(|t| !t.is_empty()).map(|t| In::Said(t.into()));
        if !sounds.is_empty() || said.is_some() {
            self.whole(&mut out);
            self.busy = true;
        }
        out.extend(sounds);
        out.extend(said);
        if interrupted {
            out.push(In::Interrupted);
            // the last words can be the start of the new sentence, and a stop must not get lost between the two
            if !self.late.is_empty() { out.push(In::Heard { text: self.late.clone(), whole: true }) }
            self.loose |= self.soon || !self.heard.is_empty();
            self.forget();
            (self.cut, self.begun, self.busy) = (true, true, false);
            self.words(c, &mut out);   // the user's words are the new sentence
        }
        for f in m["toolCall"]["functionCalls"].as_array().into_iter().flatten() {
            let (Some(id), Some(name)) = (f["id"].as_str(), f["name"].as_str()) else { continue };
            self.whole(&mut out);
            self.forget();   // the next words can be a stop, or the answer to a question about this call
            (self.loose, self.busy) = (true, true);
            out.push(In::Call { id: id.into(), name: name.into(), args: if f["args"].is_null() { json!({}) } else { f["args"].clone() } });
        }
        out.extend(used(&m["usageMetadata"]).map(In::Used));
        if c["turnComplete"] == true {
            self.busy = false;
            if !std::mem::take(&mut self.cut) {
                self.whole(&mut out);
                if !self.heard.is_empty() && !self.loose && !self.soon { out.push(In::Settled(self.heard.clone())) }
                self.forget();
                self.loose = self.soon;
            }
            out.push(In::TurnOver);
        }
        if m["goAway"].is_object() { out.push(In::Ending) }
        if let Some(e) = m["error"]["message"].as_str() { out.push(failed(e)) }
        out
    }

    fn due(&mut self) -> Vec<Value> {
        if self.busy { vec![] } else { std::mem::take(&mut self.notes) }
    }
}

/// Tokens by kind. A count without its parts is sound, the dearest kind, and a cache without its parts is none.
fn used(u: &Value) -> Option<Used> {
    let kind = |list: &str, kinds: &[&str]| u[list].as_array().into_iter().flatten()
        .filter(|d| d["modality"].as_str().is_some_and(|m| kinds.contains(&m))).map(|d| number(&d["tokenCount"])).sum::<u64>();
    let split = |list: &str, total: &str| {
        let (text, sound, picture) = (kind(list, &["TEXT"]), kind(list, &["AUDIO"]), kind(list, &["IMAGE", "VIDEO", "DOCUMENT"]));
        (text, sound + number(&u[total]).saturating_sub(text + sound + picture), picture)
    };
    let (text, sound, picture) = split("promptTokensDetails", "promptTokenCount");
    let (cached_text, cached_sound, cached_picture) = split("cacheTokensDetails", "");
    let (out_text, out_sound, _) = split("responseTokensDetails", "responseTokenCount");
    let used = Used {
        in_text: text.saturating_sub(cached_text) + number(&u["toolUsePromptTokenCount"]),
        in_sound: sound.saturating_sub(cached_sound),
        in_picture: picture.saturating_sub(cached_picture),
        cached_text: cached_text.min(text),
        cached_sound: cached_sound.min(sound),
        cached_picture: cached_picture.min(picture),
        out_text: out_text + number(&u["thoughtsTokenCount"]),   // thinking costs as text
        out_sound,
        heard_ms: 0,
    };
    (used != Used::default()).then_some(used)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(v: Value) -> Value { json!({ "serverContent": v }) }
    fn heard(text: &str, whole: bool) -> In { In::Heard { text: text.into(), whole } }
    fn part(b: &[u8]) -> Value { json!({ "inlineData": { "mimeType": "audio/pcm;rate=24000", "data": crate::run_settings::base64(b) } }) }

    #[test]
    fn the_key_is_in_a_header_and_never_in_the_address() {
        let (url, headers) = Gemini::default().address(None, "gemini-live-1", "k-1").unwrap();
        assert_eq!(url.as_str(), "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent");
        assert_eq!(headers, [("x-goog-api-key", "k-1".to_string())]);
        let here = Url::parse("ws://127.0.0.1:99").unwrap();
        assert_eq!(Gemini::default().address(Some(&here), "gemini-live-1", "k-1").unwrap().1, [("x-goog-api-key", "test".to_string())]);
    }

    #[test]
    fn the_first_message_is_the_saved_example() {
        let look = json!({ "name": "look", "description": "See a window", "parameters": { "type": "object", "properties": { "app": { "type": "string" } } } });
        let hello = |tools| Hello { model: "gemini-live-1".into(), instructions: "Be short.".into(), tools };
        assert_eq!(Gemini::default().hello(&hello(vec![look])), [json!({ "setup": {
            "model": "models/gemini-live-1",
            "generationConfig": { "responseModalities": ["AUDIO"], "mediaResolution": "MEDIA_RESOLUTION_LOW" },
            "systemInstruction": { "parts": [{ "text": "Be short." }] },
            "tools": [{ "functionDeclarations": [
                { "name": "look", "description": "See a window", "parametersJsonSchema": { "type": "object", "properties": { "app": { "type": "string" } } } },
            ] }],
            "inputAudioTranscription": {},
            "outputAudioTranscription": {},
            "contextWindowCompression": { "triggerTokens": "16000", "slidingWindow": { "targetTokens": "8000" } },
        } })]);
        assert_eq!(Gemini::default().hello(&hello(vec![]))[0]["setup"]["tools"], json!([]));
    }

    #[test]
    fn each_message_comes_out_in_our_words_and_in_order() {
        let call = |id: &str, name: &str| In::Call { id: id.into(), name: name.into(), args: json!({ "n": 1 }) };
        for (m, want) in [
            (json!({ "setupComplete": {} }), vec![In::Ready]),
            (content(json!({ "modelTurn": { "parts": [part(&[1, 0]), { "text": "thinking", "thought": true }, part(&[2, 0])] }, "outputTranscription": { "text": "Hel" } })),
             vec![In::Sound(vec![1, 0]), In::Sound(vec![2, 0]), In::Said("Hel".into())]),
            (json!({ "toolCall": { "functionCalls": [{ "id": "a", "name": "look", "args": { "n": 1 } }, { "id": "b", "name": "press", "args": { "n": 1 } }] } }), vec![call("a", "look"), call("b", "press")]),
            (json!({ "toolCall": { "functionCalls": [{ "id": "a", "name": "look" }, { "name": "no id" }] } }), vec![In::Call { id: "a".into(), name: "look".into(), args: json!({}) }]),
            (content(json!({ "interrupted": true })), vec![In::Interrupted]),
            (json!({ "goAway": { "timeLeft": "50s" } }), vec![In::Ending]),
            (json!({ "error": { "code": 429, "message": "Too many requests" } }), vec![In::Failed("Too many requests".into())]),
            (json!({ "serverContent": { "turnComplete": true, "interactionStatus": "IDLE" }, "usageMetadata": { "promptTokenCount": 5, "promptTokensDetails": [{ "modality": "TEXT", "tokenCount": 5 }] } }),
             vec![In::Used(Used { in_text: 5, ..Default::default() }), In::TurnOver]),
            // not ours
            (json!({ "toolCallCancellation": { "ids": ["a"] } }), vec![]),
            (json!({ "sessionResumptionUpdate": { "resumable": true } }), vec![]),
            (content(json!({ "generationComplete": true, "modelTurn": { "parts": [{ "inlineData": { "mimeType": "image/png", "data": "AAAA" } }] } })), vec![]),
            (json!({ "new": { "thing": [1] } }), vec![]),
        ] {
            assert_eq!(Gemini::default().read(&m), want, "{m}");
        }
    }

    #[test]
    fn broken_messages_give_nothing() {
        for m in [json!(null), json!([]), json!("x"), json!(7), content(json!(7)), content(json!({ "modelTurn": { "parts": 3 } })), content(json!({ "modelTurn": { "parts": [part(&[]), part(&[1]), 5] } })),
                  content(json!({ "modelTurn": { "parts": [{ "inlineData": { "mimeType": "audio/pcm", "data": "%" } }] }, "inputTranscription": "x", "turnComplete": "yes" })),
                  json!({ "toolCall": { "functionCalls": "x" } }), json!({ "toolCall": [] }), json!({ "usageMetadata": 4 })] {
            assert_eq!(Gemini::default().read(&m), [], "{m}");
        }
        assert_eq!(Gemini::default().read(&content(json!({ "modelTurn": { "parts": [part(&[0, 0])] } }))), [In::Sound(vec![0, 0])], "a tiny piece of silence");
    }

    #[test]
    fn usage_is_counted_by_kind_once_and_never_as_nothing() {
        let used = |m: Value| match Gemini::default().read(&json!({ "usageMetadata": m }))[..] { [In::Used(u)] => u, ref o => panic!("{o:?}") };
        assert_eq!(used(json!({
            "promptTokenCount": 1000, "cachedContentTokenCount": 600, "responseTokenCount": 60, "thoughtsTokenCount": 7, "toolUsePromptTokenCount": 11, "totalTokenCount": 1078,
            "promptTokensDetails": [{ "modality": "TEXT", "tokenCount": 300 }, { "modality": "AUDIO", "tokenCount": 420 }, { "modality": "IMAGE", "tokenCount": 180 }, { "modality": "VIDEO", "tokenCount": 100 }],
            "cacheTokensDetails": [{ "modality": "TEXT", "tokenCount": 300 }, { "modality": "AUDIO", "tokenCount": 200 }, { "modality": "VIDEO", "tokenCount": 100 }],
            "responseTokensDetails": [{ "modality": "AUDIO", "tokenCount": 50 }, { "modality": "TEXT", "tokenCount": 10 }],
            "toolUsePromptTokensDetails": [{ "modality": "TEXT", "tokenCount": 11 }],
        })), Used { in_text: 11, in_sound: 220, in_picture: 180, cached_text: 300, cached_sound: 200, cached_picture: 100, out_text: 17, out_sound: 50, heard_ms: 0 });
        // without its parts the dearest kind counts, and the cache does not
        assert_eq!(used(json!({ "promptTokenCount": 1000, "cachedContentTokenCount": 600, "responseTokenCount": 60 })), Used { in_sound: 1000, out_sound: 60, ..Default::default() });
        assert_eq!(Gemini::default().read(&json!({ "usageMetadata": { "totalTokenCount": 0 } })), []);
        let huge = used(json!({ "promptTokensDetails": [{ "modality": "IMAGE", "tokenCount": u64::MAX }, { "modality": "VIDEO", "tokenCount": 6 }], "responseTokenCount": u64::MAX, "thoughtsTokenCount": u64::MAX }));
        assert!(huge.in_picture > 1 << 30 && huge.out_sound > 1 << 30 && huge.out_text > 1 << 30, "{huge:?}");
    }

    #[test]
    fn words_that_come_with_interrupted_belong_to_the_answer_that_was_cut() {
        let mut g = Gemini::default();
        assert_eq!(g.read(&content(json!({ "interrupted": true, "outputTranscription": { "text": "the old one" }, "modelTurn": { "parts": [part(&[1, 0])] }, "inputTranscription": { "text": "wait" } }))),
                   [In::Sound(vec![1, 0]), In::Said("the old one".into()), In::Interrupted, heard("wait", false)]);
    }

    #[test]
    fn the_users_words_are_whole_only_when_the_service_answers() {
        let input = |t: &str| content(json!({ "inputTranscription": { "text": t } }));
        let answer = content(json!({ "outputTranscription": { "text": "Ok" } }));
        let over = content(json!({ "turnComplete": true }));
        let mut g = Gemini::default();
        assert_eq!(g.read(&content(json!({ "interimInputTranscription": { "text": "no" } }))), [In::Begins, heard("no", false)]);
        assert_eq!(g.read(&input("not")), [heard("not", false)]);
        assert_eq!(g.read(&content(json!({ "interimInputTranscription": { "text": "riv" } }))), [heard("not riv", false)]);
        assert_eq!(g.read(&input(" river")), [heard("not river", false)]);
        assert_eq!(g.read(&answer), [heard("not river", true), In::Said("Ok".into())]);
        assert_eq!(g.read(&answer), [In::Said("Ok".into())], "told once");
        assert_eq!(g.read(&input("please")), [heard("not river please", true)], "a late piece comes with the words before it");
        assert_eq!(g.read(&over), [In::Settled("not river please".into()), In::TurnOver]);
        assert_eq!(g.read(&input("Stop")), [In::Begins, heard("Stop", false)], "a new sentence");
        assert_eq!(g.read(&over), [heard("Stop", true), In::Settled("Stop".into()), In::TurnOver], "no answer to it");
        // the turn that was cut ends while the user still talks
        g.read(&content(json!({ "interrupted": true, "inputTranscription": { "text": "not" } })));
        assert_eq!(g.read(&over), [In::TurnOver]);
        assert_eq!(g.read(&input("river")), [heard("not river", false)]);
        // a call ends the sentence: what comes after it can be the answer to its question
        assert_eq!(g.read(&json!({ "toolCall": { "functionCalls": [{ "id": "a", "name": "look", "args": {} }] } }))[0], heard("not river", true));
        assert_eq!(g.read(&input("yes river")), [In::Begins, heard("yes river", false)]);
    }

    #[test]
    fn a_stop_just_before_the_cut_is_heard_alone() {
        let input = |t: &str| content(json!({ "inputTranscription": { "text": t } }));
        let cut = content(json!({ "interrupted": true }));
        let stops = |messages: &[Value]| {
            let mut g = Gemini::default();
            messages.iter().flat_map(|m| g.read(m)).any(|i| matches!(i, In::Heard { text, whole: true } if super::super::yes::is_stop(&text)))
        };
        let answer = content(json!({ "outputTranscription": { "text": "You have" } }));
        assert!(stops(&[input("Tell me of my runs"), answer.clone(), input("stop"), cut.clone()]));
        assert!(stops(&[input("Tell me of my runs"), answer.clone(), input("please"), input("stop"), cut.clone()]));
        assert!(!stops(&[input("Tell me of my runs"), answer.clone(), input("that stop"), input("the timer"), cut.clone()]));
        assert!(!stops(&[input("The word is stop"), answer, cut]), "said before the answer");
    }

    #[test]
    fn what_we_say_has_the_shape_of_the_service() {
        let mut g = Gemini::default();
        let b64 = crate::run_settings::base64;
        assert_eq!(g.write(Out::Sound(vec![1, 0])), [json!({ "realtimeInput": { "audio": { "mimeType": "audio/pcm;rate=24000", "data": b64(&[1, 0]) } } })]);
        let note = |t: &str| json!({ "clientContent": { "turns": [{ "role": "user", "parts": [{ "text": t }] }], "turnComplete": false } });
        let picture = json!({ "realtimeInput": { "video": { "mimeType": "image/jpeg", "data": b64(&[9]) } } });
        assert_eq!(g.write(Out::Picture { jpeg: vec![9], about: "Notes".into() }), [note("Notes"), picture.clone()]);
        assert_eq!(g.write(Out::Note("one".into())), [note("one")]);
        let answer = |reply: Value| json!({ "toolResponse": { "functionResponses": [{ "id": "a", "name": "look", "response": reply }] } });
        assert_eq!(g.write(Out::Answer { id: "a".into(), name: "look".into(), reply: json!({ "x": 1 }) }), [answer(json!({ "x": 1 }))]);
        assert_eq!(g.write(Out::Answer { id: "a".into(), name: "look".into(), reply: json!("no") }), [answer(json!({ "result": "no" }))], "it takes only an object");
        assert!(g.write(Out::Cut { played_ms: 5 }).is_empty(), "it knows by itself");
        // a note cuts an answer that is being made, so it waits
        g.read(&content(json!({ "outputTranscription": { "text": "I am" } })));
        assert!(g.write(Out::Note("two".into())).is_empty() && g.due().is_empty());
        assert!(g.write(Out::Picture { jpeg: vec![9], about: "Mail".into() }).is_empty(), "a picture waits with its name");
        g.read(&content(json!({ "turnComplete": true })));
        assert_eq!(g.due(), [note("two"), note("Mail"), picture]);
        assert!(g.due().is_empty());
        // after a call it can talk on in the same turn
        g.read(&json!({ "toolCall": { "functionCalls": [{ "id": "a", "name": "look", "args": {} }] } }));
        assert!(g.write(Out::Note("three".into())).is_empty() && g.due().is_empty());
        assert_eq!(g.write(Out::Answer { id: "a".into(), name: "look".into(), reply: json!({}) }), [answer(json!({}))], "a result does not wait");
        g.read(&content(json!({ "interrupted": true })));
        assert_eq!(g.due(), [note("three")], "nothing is being made now");
    }
}
