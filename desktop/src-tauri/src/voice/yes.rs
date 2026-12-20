// What the user said, as a yes or a stop. The app compares the words itself; the model never decides that the user agreed.
// A yes goes only through `Ear`: no service tells for sure that a sentence is over, so `Ear` also wants quiet around it, and
// in doubt there is no yes. `is_stop` is for a whole `In::Heard` (wire.rs): a stop may come too early, a yes may not.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::wire::In;

/// Short words that sound like no other one here, and like no yes, no or stop.
const WORDS: [&str; 200] = [
    "acorn", "almond", "amber", "anchor", "apple", "apron", "arrow", "autumn", "bacon", "badge", "bagel", "balloon", "bamboo", "banana", "basket",
    "beach", "beetle", "bicycle", "biscuit", "blanket", "bottle", "branch", "bridge", "bronze", "brush", "bubble", "bucket", "butter", "button",
    "cabin", "cactus", "camera", "candle", "canyon", "carpet", "carrot", "castle", "cedar", "cherry", "chimney", "circle", "clock", "cloud", "clover",
    "coconut", "comet", "copper", "coral", "cotton", "cradle", "crayon", "cricket", "crystal", "curtain", "daisy", "dancer", "desert", "diamond",
    "dolphin", "donkey", "dragon", "drawer", "eagle", "elbow", "emerald", "engine", "falcon", "feather", "ferry", "fiddle", "finger", "flute",
    "forest", "fossil", "fountain", "garden", "garlic", "ginger", "giraffe", "glove", "goose", "granite", "grape", "guitar", "hammer", "harbor",
    "harvest", "hazel", "helmet", "honey", "hotel", "igloo", "island", "ivory", "jacket", "jaguar", "jasmine", "jelly", "jigsaw", "jungle", "kayak",
    "kettle", "kitchen", "kitten", "ladder", "lagoon", "lantern", "laptop", "lemon", "leopard", "lettuce", "library", "lizard", "lobster", "magnet",
    "mango", "maple", "marble", "meadow", "melon", "mirror", "mitten", "monkey", "mountain", "muffin", "museum", "mustard", "napkin", "nectar",
    "needle", "nickel", "noodle", "nutmeg", "ocean", "olive", "onion", "orange", "orchard", "otter", "oyster", "paddle", "palace", "panda", "parrot",
    "peanut", "pebble", "pelican", "pencil", "penguin", "pepper", "piano", "pillow", "planet", "pocket", "potato", "pumpkin", "puzzle", "rabbit",
    "radio", "rainbow", "raven", "ribbon", "river", "robin", "rocket", "saddle", "salmon", "sandal", "saturn", "scarf", "shadow", "silver", "spider",
    "spoon", "squirrel", "sunset", "teapot", "temple", "thunder", "tiger", "tomato", "tractor", "trumpet", "tulip", "tunnel", "turtle", "umbrella",
    "vanilla", "velvet", "violin", "volcano", "walnut", "whistle", "willow", "window", "winter", "wizard", "yogurt", "zebra", "zipper",
];

/// The word for one question. Only the window shows it: it must reach no tool answer, note, picture or log, and not the
/// service's list of words to expect.
pub fn word() -> &'static str {
    static LAST: Mutex<usize> = Mutex::new(0);
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    let random = crate::account::random_bytes().map_or(0, u32::from_le_bytes) as usize;
    *last = (*last + 1 + random % (WORDS.len() - 1)) % WORDS.len();   // a step of 1 to 199 never ends where it began
    WORDS[*last]
}

fn words(heard: &str) -> Vec<String> {
    heard.to_lowercase().split(|c: char| !(c.is_alphanumeric() || matches!(c, '\'' | '’' | '-'))).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// Whether the sentence is a yes with the word of the question: at most four words, and besides the word only a yes. So a
/// no in any language is none.
fn agrees(heard: &str, word: &str) -> bool {
    let said = words(heard);
    said.len() <= 4 && said.iter().any(|w| w == word) && only_yes(&said, word)
}

fn only_yes(said: &[String], word: &str) -> bool {
    const YES: [&str; 7] = ["yes", "yeah", "yep", "ok", "okay", "sure", "please"];
    !said.is_empty() && said.iter().all(|w| w == word || YES.contains(&w.as_str()))
}

/// A pause can split a sentence and its end can come late, so a yes needs this long without other words before the user
/// began to say it, and after it was settled. Other words count from when they were read, which is later than they were said.
const QUIET: Duration = Duration::from_secs(2);

/// Listens for the yes to one question, from the moment it is asked. It gets every message of the service.
pub struct Ear {
    word: &'static str,
    /// When other words than a yes were last heard.
    other: Instant,
    /// When the user began the last sentence. None: before the question.
    began: Option<Instant>,
    yes: Option<Instant>,
}

impl Ear {
    pub fn new(word: &'static str, now: Instant) -> Self {
        Ear { word, other: now, began: None, yes: None }   // the end of the request can still come
    }

    pub fn hear(&mut self, i: &In, now: Instant) {
        match i {
            In::Heard { text, whole } => {
                self.yes = None;
                if *whole && !only_yes(&words(text), self.word) { self.other = now }
            }
            In::Settled(text) if agrees(text, self.word) => {
                self.yes = self.began.is_some_and(|b| b.saturating_duration_since(self.other) >= QUIET).then_some(now);
            }
            In::Settled(text) => {
                self.yes = None;
                if !only_yes(&words(text), self.word) { self.other = now }
            }
            In::Unread => (self.yes, self.other) = (None, now),
            In::Interrupted | In::Begins => (self.yes, self.began) = (None, Some(now)),
            _ => {}
        }
    }

    /// Ask again and again: it gets true by time, not by a message.
    pub fn agreed(&self, now: Instant) -> bool {
        self.yes.is_some_and(|t| now - t >= QUIET)
    }
}

/// Whether the whole sentence says stop, and nothing else to stop than the agent.
pub fn is_stop(heard: &str) -> bool {
    let said = words(heard);
    said.iter().any(|w| w == "stop") && said.iter().all(|w| ["stop", "it", "that", "now", "please"].contains(&w.as_str()))
}

#[cfg(test)]
mod tests {
    use super::super::{wire, Service};
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn only_a_short_yes_with_the_word_agrees() {
        for yes in ["yes river", "Yes, river.", "river", "RIVER!", " river ", "Yes, river, please", "ok river", "yes yes river", "“Yes, river.”"] {
            assert!(agrees(yes, "river"), "{yes}");
        }
        for no in ["yes", "no river", "not river", "don't, river", "don’t river", "dont river", "rivers", "yes rivers", "so then the big river", "yes yes yes yes river", "", " . ", "never river",
                   "nein river", "non, river", "stop river", "cancel river", "wait river", "which river", "river no", "riverbank", "ri ver", "yes lemon", "river-boat", "yesriver"] {
            assert!(!agrees(no, "river"), "{no}");
        }
        for nothing in ["", " ", "yes"] {
            assert!(!agrees(nothing, "") && !agrees(nothing, " "), "no word, no yes");
        }
    }

    #[test]
    fn only_a_whole_stop_stops() {
        for stop in ["stop", "Stop!", "stop it", "Stop, please.", "please stop", "stop stop stop", "STOP NOW", "stop that"] {
            assert!(is_stop(stop), "{stop}");
        }
        for go_on in ["stop the timer", "don't stop", "don’t stop", "never stop", "it", "please", "now", "", "stopped", "nonstop", "stop the run please"] {
            assert!(!is_stop(go_on), "{go_on}");
        }
    }

    #[test]
    fn the_words_are_200_clear_ones_and_none_comes_twice_in_a_row() {
        let set: std::collections::HashSet<&str> = WORDS.iter().copied().collect();
        assert_eq!((WORDS.len(), set.len()), (200, 200));
        for w in WORDS {
            assert!((4..=8).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_lowercase()), "{w}");
            assert!(agrees(w, w) && agrees(&format!("Yes, {w}."), w) && !agrees(&format!("No, {w}."), w) && !agrees("yes", w) && !is_stop(w), "{w}");
            assert!(!WORDS.iter().any(|o| *o != w && o.starts_with(w)), "{w} is the start of another one");
        }
        let many: Vec<&str> = (0..2000).map(|_| word()).collect();
        assert!(many.windows(2).all(|p| p[0] != p[1]) && many.iter().all(|w| set.contains(w)));
        assert!(many.iter().collect::<std::collections::HashSet<_>>().len() > 150, "all of them come");
    }

    /// Words that arrive in pieces: only the whole sentence may count, for both services, also when a piece comes late.
    #[test]
    fn pieces_of_a_sentence_are_never_a_yes() {
        let gemini = |t: &str| json!({ "serverContent": { "inputTranscription": { "text": t } } });
        let starts = || json!({ "type": "input_audio_buffer.speech_started", "item_id": "u" });
        let openai = |t: &str| json!({ "type": "conversation.item.input_audio_transcription.delta", "item_id": "u", "delta": t });
        let whole = |said: &str| json!({ "type": "conversation.item.input_audio_transcription.completed", "item_id": "u", "transcript": said });
        let answer = || json!({ "serverContent": { "outputTranscription": { "text": "Ok" } } });
        let call = || json!({ "toolCall": { "functionCalls": [{ "id": "a", "name": "look", "args": {} }] } });
        let over = || json!({ "serverContent": { "turnComplete": true } });
        let agreed = |service, messages: Vec<Value>| {
            let mut w = wire(service);
            messages.iter().flat_map(|m| w.read(m)).any(|i| matches!(i, In::Settled(text) if agrees(&text, "river")))
        };
        for ([a, b], want) in [(["not", " river"], false), (["yes", " river"], true), (["river", " is not what I want"], false), (["do", "n't river"], false)] {
            assert_eq!(agreed(Service::OpenAi, vec![starts(), openai(a), openai(b), whole(&format!("{a}{b}"))]), want, "{a}{b}");
            assert!(!agreed(Service::OpenAi, vec![starts(), openai(a), openai(b)]) && !agreed(Service::Gemini, vec![gemini(a), gemini(b), answer()]), "no end, no yes: {a}{b}");
            assert_eq!(agreed(Service::Gemini, vec![gemini(a), gemini(b), answer(), over()]), want, "{a}{b}");
            assert_eq!(agreed(Service::Gemini, vec![gemini(a), answer(), gemini(b), answer(), over()]), want, "the rest came late: {a}{b}");
            assert!(!agreed(Service::Gemini, vec![gemini(a), call(), gemini(b), answer(), over()]), "a call came between, so nobody knows: {a}{b}");
        }
        // the question comes with a call: the yes to it is a sentence of its own, after the turn of the call
        let cut = || json!({ "serverContent": { "interrupted": true } });
        assert!(agreed(Service::Gemini, vec![gemini("Press it"), call(), over(), gemini("yes river"), answer(), over()]));
        assert!(!agreed(Service::Gemini, vec![gemini("yes river"), answer(), cut(), over()]), "cut before it was settled");
        for before in [vec![answer(), gemini("not")], vec![gemini("not")], vec![gemini("Press it"), call(), gemini("not")],
                       vec![gemini("not"), call()], vec![gemini("not"), answer()], vec![gemini("not"), cut()], vec![gemini("not"), cut(), over()]] {
            let after = vec![cut(), over(), gemini("river"), answer(), over()];
            assert!(!agreed(Service::Gemini, [before.clone(), after].concat()), "the cut came in the middle of the sentence: {before:?}");
            let again = vec![cut(), over(), gemini("river"), answer(), over(), gemini("yes river"), answer(), over()];
            assert!(agreed(Service::Gemini, [before, again].concat()), "said again it counts");
        }
    }

    /// One sentence that a pause split into two items, for the service that tells each item's words on its own.
    #[test]
    fn the_rest_of_a_split_sentence_is_never_a_yes() {
        let ev = |t: &str, item: &str| json!({ "type": t, "item_id": item });
        let starts = |item| ev("input_audio_buffer.speech_started", item);
        let stops = |item| ev("input_audio_buffer.speech_stopped", item);
        let fails = |item| ev("conversation.item.input_audio_transcription.failed", item);
        let says = |item: &str, t: &str| json!({ "type": "conversation.item.input_audio_transcription.completed", "item_id": item, "transcript": t });
        let done = |status: &str| json!({ "type": "response.done", "response": { "id": "r", "status": status, "output": [] } });
        let created = || json!({ "type": "response.created", "response": { "id": "r" } });
        let agreed = |messages: &[Value]| {
            let mut w = wire(Service::OpenAi);
            messages.iter().flat_map(|m| w.read(m)).any(|i| matches!(i, In::Settled(text) if agrees(&text, "river")))
        };
        let (a, b) = ([starts("a"), stops("a")], [starts("b"), stops("b")]);
        for (name, rest) in [
            ("in order", [vec![says("a", "not")], b.to_vec(), vec![says("b", "river")]].concat()),
            ("the second first", [b.to_vec(), vec![says("b", "river"), says("a", "not")]].concat()),
            ("the first is unreadable", [vec![fails("a")], b.to_vec(), vec![says("b", "river")]].concat()),
            ("the first gets unreadable late", [vec![done("completed")], b.to_vec(), vec![fails("a"), says("b", "river")]].concat()),
            ("the first has no words", [vec![done("completed")], b.to_vec(), vec![says("a", " "), says("b", "river")]].concat()),
            ("the first is only a dot", [vec![done("completed")], b.to_vec(), vec![says("a", "."), says("b", "river")]].concat()),
            ("the first is only dots", [vec![done("completed")], b.to_vec(), vec![says("a", " … "), says("b", "river")]].concat()),
            ("the answer between was cut", [vec![says("a", "not"), starts("b"), done("cancelled"), stops("b"), says("b", "river")]].concat()),
            ("the answer between was cut and still ended well", [vec![says("a", "not"), created(), starts("b"), stops("b"), done("completed"), starts("c"), stops("c"), says("b", "yes"), says("c", "river")]].concat()),
            ("the first is still unread after its answer", [vec![done("completed")], b.to_vec(), vec![says("b", "river"), says("a", "not")]].concat()),
        ] {
            assert!(!agreed(&[a.to_vec(), rest].concat()), "{name}");
        }
        assert!(!agreed(&[starts("a"), done("completed"), stops("a"), says("a", "not"), starts("b"), stops("b"), says("b", "river")]), "that answer was to older words");
        assert!(!agreed(&[starts("a"), stops("a"), starts("b"), says("a", "river")]), "they already talk on");
        assert!(!agreed(&[says("a", "river")]), "nobody heard it begin");
        assert!(agreed(&[a.to_vec(), vec![says("a", "Press it"), done("completed")], b.to_vec(), vec![says("b", "yes river")]].concat()));
        assert!(agreed(&[a.to_vec(), vec![done("completed"), says("a", "Press it")], b.to_vec(), vec![says("b", "yes river")]].concat()), "the words of the request came late");
    }

    /// Messages with the time they come at, in ms. The question is asked at `question`, and the app looks for a yes all the time.
    fn agreed(service: Service, question: u64, messages: &[(u64, Value)]) -> bool {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let (mut w, mut ear, mut yes) = (wire(service), Ear::new("river", at(question)), false);
        for (ms, m) in messages {
            yes |= ear.agreed(at(*ms));
            for i in w.read(m) {
                if *ms >= question { ear.hear(&i, at(*ms)) }
            }
        }
        yes || ear.agreed(at(messages.last().unwrap().0) + QUIET)
    }

    #[test]
    fn the_quiet_before_a_yes_ends_where_the_user_began_to_say_it() {
        let says = |t: &str| json!({ "serverContent": { "inputTranscription": { "text": t } } });
        let answer = || json!({ "serverContent": { "outputTranscription": { "text": "Ok" } } });
        let over = || json!({ "serverContent": { "turnComplete": true } });
        let talk = |question, first: &str, began| agreed(Service::Gemini, question, &[(5000, says(first)), (5200, over()), (began, says("river")), (began + 900, answer()), (began + 4000, over())]);
        assert!(!talk(0, "not", 6000), "the answer to it took the rest of the time");
        assert!(talk(0, "Press it", 7200));
        assert!(!talk(7500, "Press it", 7200), "they began before the question");

        let ev = |t: &str, item: &str| json!({ "type": format!("input_audio_buffer.{t}"), "item_id": item });
        let words = |t: &str, item: &str, k: &str, said: &str| json!({ "type": format!("conversation.item.input_audio_transcription.{t}"), "item_id": item, k: said });
        let done = || json!({ "type": "response.done", "response": { "id": "r", "status": "completed", "output": [] } });
        let talk = |question, first: &Value, began| agreed(Service::OpenAi, question, &[
            (5000, ev("speech_started", "a")), (5800, ev("speech_stopped", "a")), (6100, first.clone()), (6600, done()),
            (began, ev("speech_started", "b")), (began + 700, ev("speech_stopped", "b")), (began + 4000, words("completed", "b", "transcript", "river"))]);
        let not = words("completed", "a", "transcript", "not");
        for first in [&not, &words("failed", "a", "error", ""), &words("completed", "a", "transcript", "…")] {
            assert!(!talk(0, first, 7000), "{first}");
            assert!(talk(0, first, 8100), "{first}");
        }
        assert!(!talk(8200, &not, 8100), "they began before the question");
        // the words of the first one come while the second one is said, and the words of that one late
        assert!(!agreed(Service::OpenAi, 0, &[(5000, ev("speech_started", "a")), (5500, ev("speech_stopped", "a")), (5600, done()), (5900, ev("speech_started", "b")), (6100, not.clone()),
            (6500, ev("speech_stopped", "b")), (8500, words("delta", "b", "delta", "river")), (8600, words("completed", "b", "transcript", "river"))]));
        // a third one began later and its words came first: the quiet before it is not the quiet before the second one
        assert!(!agreed(Service::OpenAi, 0, &[(4000, ev("speech_started", "a")), (4500, ev("speech_stopped", "a")), (5000, not.clone()), (5100, done()), (5500, ev("speech_started", "b")), (6000, ev("speech_stopped", "b")),
            (8000, ev("speech_started", "c")), (8500, ev("speech_stopped", "c")), (9000, words("completed", "c", "transcript", "yes")), (9100, words("completed", "b", "transcript", "river"))]));
    }

    #[test]
    fn words_still_on_the_way_are_no_yes() {
        let content = |v: Value| json!({ "serverContent": v });
        let says = |t: &str| content(json!({ "inputTranscription": { "text": t } }));
        let soon = |t: &str| content(json!({ "interimInputTranscription": { "text": t } }));
        let (answer, over, cut) = (content(json!({ "outputTranscription": { "text": "Ok" } })), content(json!({ "turnComplete": true })), content(json!({ "interrupted": true })));
        let settled = |messages: &[&Value]| {
            let mut w = wire(Service::Gemini);
            messages.iter().flat_map(|m| w.read(m)).any(|i| matches!(i, In::Settled(text) if agrees(&text, "river")))
        };
        let river = says("river");
        assert!(settled(&[&soon("riv"), &river, &answer, &over]));
        for before in [vec![&river, &answer, &soon("is not what I want"), &over], vec![&soon("not"), &over, &river, &answer, &over], vec![&soon("not"), &cut, &over, &river, &answer, &over]] {
            assert!(!settled(&before), "{before:?}");
            assert!(settled(&[before.clone(), vec![&river, &answer, &over, &river, &answer, &over]].concat()), "said again it counts: {before:?}");
        }
        assert!(!agreed(Service::Gemini, 0, &[(5000, river.clone()), (5500, answer.clone()), (5900, soon("is not what I want")), (6000, over.clone()), (8500, says("is not what I want"))]), "its final words took too long");
    }

    #[test]
    fn a_yes_needs_quiet_before_and_after_it() {
        let whole = |t: &str| In::Heard { text: t.into(), whole: true };
        let part = |t: &str| In::Heard { text: t.into(), whole: false };
        let yes = || In::Settled("Yes, river.".into());
        // messages with the second they come in after the question; a yes begins and is settled in the same second; asked one
        // quiet time after the last one
        let agreed = |messages: &[(u64, In)], wait: Duration| {
            let start = Instant::now();
            let at = |s: u64| start + Duration::from_secs(s);
            let mut ear = Ear::new("river", start);
            for (s, i) in messages {
                if matches!(i, In::Settled(_)) { ear.hear(&In::Begins, at(*s)) }
                ear.hear(i, at(*s));
            }
            ear.agreed(at(messages.last().unwrap().0) + wait)
        };
        assert!(agreed(&[(9, part("ri")), (9, part("river")), (9, whole("river")), (9, In::Settled("river".into())), (9, In::TurnOver)], QUIET));
        assert!(!agreed(&[(9, yes())], QUIET - Duration::from_millis(1)), "too early to know");
        assert!(!agreed(&[(9, whole("yes river"))], QUIET), "not settled");
        for late in [part("is"), whole("is not what I want"), In::Settled("no".into()), whole("…"), In::Settled(".".into()), In::Unread, In::Interrupted, In::Begins] {
            assert!(!agreed(&[(9, yes()), (10, late)], QUIET), "more came after it");
        }
        for before in [whole("not"), In::Settled("not".into()), whole("…"), In::Settled(".".into()), In::Unread] {
            assert!(!agreed(&[(8, before.clone()), (9, yes())], QUIET), "other words just before it");
            assert!(agreed(&[(8, before), (12, yes())], QUIET), "a sentence of its own");
        }
        assert!(!agreed(&[(1, yes())], QUIET), "the question is too new");
        assert!(agreed(&[(8, whole("yes")), (9, yes())], QUIET), "a yes is no other word");
        assert!(!agreed(&[(9, In::Settled("yes lemon".into()))], QUIET));
    }
}
