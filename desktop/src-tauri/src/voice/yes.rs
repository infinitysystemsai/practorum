// What the user said, as a yes or a stop. The app compares the words itself; the model never decides that the user agreed.
// The caller asks `agrees` only about `In::Settled`, and `is_stop` only about a whole `In::Heard` (wire.rs): a stop may come
// too early, a yes may not.

use std::sync::{Mutex, PoisonError};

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
pub fn agrees(heard: &str, word: &str) -> bool {
    const YES: [&str; 7] = ["yes", "yeah", "yep", "ok", "okay", "sure", "please"];
    let said = words(heard);
    said.len() <= 4 && said.iter().any(|w| w == word) && said.iter().all(|w| w == word || YES.contains(&w.as_str()))
}

/// Whether the whole sentence says stop, and nothing else to stop than the agent.
pub fn is_stop(heard: &str) -> bool {
    let said = words(heard);
    said.iter().any(|w| w == "stop") && said.iter().all(|w| ["stop", "it", "that", "now", "please"].contains(&w.as_str()))
}

#[cfg(test)]
mod tests {
    use super::super::{wire, wire::In, Service};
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
            assert_eq!(agreed(Service::OpenAi, vec![openai(a), openai(b), whole(&format!("{a}{b}"))]), want, "{a}{b}");
            assert!(!agreed(Service::OpenAi, vec![openai(a), openai(b)]) && !agreed(Service::Gemini, vec![gemini(a), gemini(b), answer()]), "no end, no yes: {a}{b}");
            assert_eq!(agreed(Service::Gemini, vec![gemini(a), gemini(b), answer(), over()]), want, "{a}{b}");
            assert_eq!(agreed(Service::Gemini, vec![gemini(a), answer(), gemini(b), answer(), over()]), want, "the rest came late: {a}{b}");
            assert!(!agreed(Service::Gemini, vec![gemini(a), call(), gemini(b), answer(), over()]), "a call came between, so nobody knows: {a}{b}");
        }
        // the question comes with a call: the yes to it is a sentence of its own, after the turn of the call or a cut
        let cut = || json!({ "serverContent": { "interrupted": true } });
        assert!(agreed(Service::Gemini, vec![gemini("Press it"), call(), over(), gemini("yes river"), answer(), over()]));
        assert!(agreed(Service::Gemini, vec![gemini("Press it"), call(), cut(), over(), gemini("yes river"), answer(), over()]));
        assert!(!agreed(Service::Gemini, vec![gemini("yes river"), answer(), cut(), over()]), "cut before it was settled");
        for before in [vec![answer(), gemini("not")], vec![gemini("not")], vec![gemini("Press it"), call(), gemini("not")]] {
            let after = vec![cut(), over(), gemini("river"), answer(), over()];
            assert!(!agreed(Service::Gemini, [before.clone(), after].concat()), "the cut came in the middle of the sentence: {before:?}");
        }
    }
}
