// Whether an act did something, judged from readings before and after it. "Done" needs a change that was read and that the
// app does not make by itself; what is not known is said to be not known.

use std::collections::HashMap;
use std::hash::Hash;

use crate::desk::driver::Outcome;
use crate::desk::risk::line_break;

/// `changed`: None when nothing could be read back. A covered Chromium or Electron window reports old text.
pub fn outcome(changed: Option<bool>, covered_web: bool) -> Outcome {
    match changed {
        Some(true) => Outcome::Done,
        Some(false) if !covered_web => Outcome::NoVisibleChange,
        _ => Outcome::NotKnown,
    }
}

/// What an act changed. `then`: readings from before the one just before the act. A line that changed between those changes
/// by itself and proves nothing; None when only such lines changed. A line that is None in a reading was not readable
/// there and is no change. The limit: something that moves by itself but stood
/// still since the last look (a clock that ticks once a minute, a list that grows) can tick now and look like the act's work.
pub fn evidence<K: Hash + Eq>(then: &[Lines<K>], before: &Lines<K>, after: &Lines<K>) -> Option<bool> {
    let odd = |k: &K| [before, after].iter().any(|r| matches!(r.get(k), Some(None)));
    let new = after.keys().filter(|k| !before.contains_key(k));
    let gone_or_other = before.iter().filter(|(k, v)| after.get(k) != Some(v)).map(|(k, _)| k);
    let mut changed = gone_or_other.chain(new).filter(|k| !odd(k)).peekable();
    if changed.peek().is_none() {
        return Some(false);
    }
    changed.any(|k| then.iter().all(|t| t.get(k) == before.get(k))).then_some(true)
}

/// Whether two answers differ. None: not readable, which is no change.
pub fn differ<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a != b)
}

pub fn one_break(t: &str) -> String {
    t.replace("\r\n", "\n").replace('\r', "\n")
}

pub type Lines<K> = HashMap<K, Option<String>>;

/// In the line of an element: what comes after it is the element's value.
pub const VALUE: char = '\0';

/// A line without its numbers: no clock or counter, no place or size.
pub fn words_of(line: &str) -> String {
    line.replace(|c: char| c.is_numeric() || "-.".contains(c), "")
}

pub fn bare<K: Hash + Eq + Clone>(lines: &Lines<K>) -> Lines<K> {
    lines.iter().map(|(k, l)| (k.clone(), l.as_deref().map(words_of))).collect()
}

/// `now` with the keys of `before`: a web page makes an element anew to change its text, or without any change.
pub fn renamed<K: Hash + Eq + Clone>(before: &Lines<K>, mut now: Lines<K>) -> Lines<K> {
    for line in [str::to_string, words_of] {   // the very same line first
        let mut gone: HashMap<String, Vec<K>> = HashMap::new();
        for (k, l) in before.iter().filter(|(k, _)| !now.contains_key(k)) {
            if let Some(l) = l { gone.entry(line(l)).or_default().push(k.clone()) }
        }
        let new: Vec<(K, String)> = now.iter().filter(|(k, _)| !before.contains_key(k))
            .filter_map(|(k, l)| Some((k.clone(), line(l.as_ref()?)))).collect();
        for (k, l) in new {
            if let Some(old) = gone.get_mut(&l).and_then(Vec::pop) {
                let l = now.remove(&k).flatten();
                now.insert(old, l);
            }
        }
    }
    now
}

/// `now` without the lines that changed since `then`.
pub fn at_rest<K: Hash + Eq>(then: &Lines<K>, mut now: Lines<K>) -> Lines<K> {
    now.iter_mut().filter(|(k, l)| then.get(k) != Some(l)).for_each(|(_, l)| *l = None);
    now
}

/// None: the field holds something else than was asked for, the app changed it.
pub fn set_changed(was: &str, now: &str, want: &str) -> Option<bool> {
    let [was, now, want] = [was, now, want].map(one_break);
    if now == want || now == was { Some(now != was) } else { None }
}

/// The old text with the new one where the caret or the selection was (counted in UTF-16 units). None: something else, or
/// the old text after a line break, which may have sent the new one.
pub fn typed_changed(was: &str, caret: Option<(usize, usize)>, now: &str, text: &str) -> Option<bool> {
    let [old, new, text] = [was, now, text].map(one_break);
    if old == new {
        return if text.chars().any(line_break) { None } else { Some(false) };
    }
    let (at, len) = caret?;
    let units: Vec<u16> = was.encode_utf16().collect();
    let (before, after) = (units.get(..at)?, units.get(at.checked_add(len)?..)?);
    let want = one_break(&String::from_utf16_lossy(before)) + &text + &one_break(&String::from_utf16_lossy(after));
    (new == want).then_some(true)
}

/// Typed where no field can be read back: the value of an element that was there and stood still now holds the text.
/// Nothing else is proof, and a text as short as a clock's or a counter's shows up by itself.
pub fn shows<K: Hash + Eq + Clone>(then: &[Lines<K>], before: &Lines<K>, after: Lines<K>, text: &str) -> Option<bool> {
    let text = one_break(text);
    if text.trim().chars().count() < 4 || !text.chars().any(char::is_alphabetic) {
        return None;
    }
    let has = |l: &Option<String>| Some(one_break(l.as_ref()?.split_once(VALUE)?.1).contains(&text));
    let new = |k: &K, l| has(l) == Some(true) && before.get(k).and_then(has) == Some(false);
    renamed(before, after).iter().any(|(k, l)| new(k, l) && then.iter().all(|t| t.get(k) == before.get(k))).then_some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn done_needs_a_change_that_was_read() {
        assert_eq!(outcome(Some(true), false), Outcome::Done);
        assert_eq!(outcome(Some(true), true), Outcome::Done);
        assert_eq!(outcome(Some(false), false), Outcome::NoVisibleChange);
        assert_eq!(outcome(Some(false), true), Outcome::NotKnown, "a covered web window reports old text");
        assert_eq!(outcome(None, false), Outcome::NotKnown);
        assert_eq!(outcome(None, true), Outcome::NotKnown);
    }

    #[test]
    fn only_a_line_that_stood_still_before_the_act_is_evidence() {
        // "?": there, but it did not say what it shows
        let m = |v: &[(i32, &str)]| v.iter().map(|(k, t)| (*k, (*t != "?").then(|| t.to_string()))).collect::<HashMap<i32, Option<String>>>();
        let one = |then: &HashMap<i32, Option<String>>, before: &_, after: &_| evidence(std::slice::from_ref(then), before, after);
        let still = m(&[(1, "label"), (2, "10:01")]);
        assert_eq!(one(&still, &still, &still), Some(false));
        assert_eq!(one(&still, &still, &m(&[(1, "pressed"), (2, "10:01")])), Some(true));
        assert_eq!(one(&still, &still, &m(&[(1, "label"), (2, "10:01"), (3, "new")])), Some(true));
        assert_eq!(one(&still, &still, &m(&[(1, "label")])), Some(true), "gone");
        // a clock that ticks between the readings before the act says nothing after it
        let ticked = m(&[(1, "label"), (2, "10:02")]);
        assert_eq!(one(&still, &ticked, &m(&[(1, "label"), (2, "10:03")])), None);
        assert_eq!(one(&still, &ticked, &ticked), Some(false));
        assert_eq!(one(&still, &ticked, &m(&[(1, "pressed"), (2, "10:03")])), Some(true));
        assert_eq!(one(&m(&[(1, "label")]), &still, &m(&[(1, "label")])), None, "it came and went");
        // it stood still since the target was asked for, but not since the look
        assert_eq!(evidence(&[still.clone(), ticked.clone()], &ticked, &m(&[(1, "label"), (2, "10:03")])), None);
        assert_eq!(evidence(&[], &ticked, &m(&[(1, "pressed"), (2, "10:02")])), Some(true));
        // an odd answer is no change, whenever it comes
        let odd = m(&[(1, "label"), (2, "?")]);
        assert_eq!(one(&still, &still, &odd), Some(false));
        assert_eq!(one(&still, &odd, &still), Some(false));
        assert_eq!(one(&odd, &still, &ticked), None, "it may have ticked before");
        assert_eq!(one(&odd, &odd, &m(&[(1, "pressed"), (2, "?")])), Some(true), "the others still count");
    }

    #[test]
    fn numbers_that_go_on_changing_are_no_evidence() {
        let m = |v: &[(i32, &str)]| v.iter().map(|(k, t)| (*k, Some(t.to_string()))).collect::<HashMap<_, _>>();
        let before = m(&[(1, "Pressed 1"), (2, "10:59:59")]);
        let clock = m(&[(1, "Pressed 1"), (2, "11:00:00")]);
        let both = m(&[(1, "Pressed 2"), (2, "11:00:00")]);
        let words = |after: &_| evidence(&[], &bare(&before), &bare(after));
        assert_eq!((words(&clock), words(&both)), (Some(false), Some(false)));
        assert_eq!(words(&m(&[(1, "Saved"), (2, "11:00:00")])), Some(true));
        assert_eq!(words(&m(&[(1, "Pressed 1"), (2, "11:00:00"), (3, "7")])), Some(true), "something new");
        let later = m(&[(1, "Pressed 2"), (2, "11:00:01")]);
        assert_eq!(evidence(&[], &before, &at_rest(&both, later.clone())), Some(true), "the first one stood still again");
        assert_ne!(evidence(&[], &before, &at_rest(&clock, m(&[(1, "Pressed 1"), (2, "11:00:01")]))), Some(true));
    }

    #[test]
    fn an_element_made_anew_is_the_one_it_replaces() {
        let m = |v: &[(i32, &str)]| v.iter().map(|(k, t)| (*k, Some(t.to_string()))).collect::<HashMap<_, _>>();
        let before = m(&[(1, "Row"), (2, "10:01"), (3, "10:02")]);
        // a web page replaces the text of its clock, or all of a list
        assert_eq!(renamed(&before, m(&[(1, "Row"), (2, "10:01"), (9, "10:03")])), m(&[(1, "Row"), (2, "10:01"), (3, "10:03")]));
        assert_eq!(renamed(&before, m(&[(7, "10:02"), (8, "10:01"), (9, "Row")])), before, "the same line goes before a like one");
        let other = m(&[(1, "Row"), (2, "10:01"), (9, "Saved")]);
        assert_eq!(renamed(&before, other.clone()), other);
    }

    #[test]
    fn set_text_is_done_only_with_the_text_that_was_asked_for() {
        assert_eq!(set_changed("old", "new", "new"), Some(true));
        assert_eq!(set_changed("old", "a\nb\nc", "a\r\nb\rc"), Some(true), "line ends differ between systems");
        assert_eq!(set_changed("old", "old", "new"), Some(false));
        assert_eq!(set_changed("new", "new", "new"), Some(false), "it was there before");
        assert_eq!(set_changed("old", "NEW", "new"), None, "the app made something else of it");
        assert_eq!(set_changed("old", "", "new"), None);
    }

    #[test]
    fn typing_is_done_only_when_all_of_it_is_where_the_caret_was() {
        assert_eq!(typed_changed("ab", Some((1, 0)), "aXYb", "XY"), Some(true));
        assert_eq!(typed_changed("a👍b", Some((3, 1)), "a👍X", "X"), Some(true), "the selection is replaced, counted as the system counts");
        assert_eq!(typed_changed("ab", Some((2, 0)), "ab\nc", "\r\nc"), Some(true));
        assert_eq!(typed_changed("ab", Some((2, 0)), "ab", "XY"), Some(false));
        assert_eq!(typed_changed("ab", Some((2, 0)), "abY", "XY"), None, "a part was lost");
        assert_eq!(typed_changed("ab", Some((2, 0)), "XYab", "XY"), None, "somewhere else");
        assert_eq!(typed_changed("ab", None, "abXY", "XY"), None);
        assert_eq!(typed_changed("ab", Some((9, 9)), "abXY", "XY"), None);
        // a chat field is empty before and after sending: an agent told "no change" would send again
        assert_eq!(typed_changed("", Some((0, 0)), "", "hello\n"), None);
        assert_eq!(typed_changed("", Some((0, 0)), "", "hello\u{2028}"), None);
    }

    #[test]
    fn only_two_answers_that_were_read_can_differ() {
        assert!(differ(&Some(1), &Some(2)));
        assert!(!differ(&Some(1), &Some(1)));
        assert!(!differ(&Some(1), &None) && !differ(&None, &Some(1)) && !differ::<i32>(&None, &None));
    }

    #[test]
    fn typing_in_an_unknown_field_is_done_only_when_the_text_shows_up() {
        // (which, where and how it is called, what it holds)
        let m = |v: &[(i32, &str, &str)]| v.iter().map(|(k, l, t)| (*k, Some(format!("{l}{VALUE}{t}")))).collect::<HashMap<_, _>>();
        let before = m(&[(1, "area 45", "start"), (2, "clock", "10:01")]);
        let show = |after, text| shows(std::slice::from_ref(&before), &before, after, text);
        assert_eq!(show(m(&[(1, "area 45", "startab\r\ncd"), (2, "clock", "10:01")]), "ab\ncd"), Some(true));
        assert_eq!(show(m(&[(1, "area 45", "startabcd"), (2, "clock", "10:02")]), "ab\ncd"), None);
        assert_eq!(show(before.clone(), "start"), None, "it was there before");
        assert_eq!(show(m(&[(7, "area 45", "start"), (2, "clock", "10:01")]), "start"), None, "the same one made anew");
        // a clock, a place, a name and something new show it too
        assert_eq!(show(m(&[(1, "area 45", "start"), (2, "clock", "10:02")]), "2"), None);
        assert_eq!(show(m(&[(1, "area 45", "start"), (2, "clock", "12:34.5")]), "12:34.5"), None, "only digits and signs");
        assert_eq!(show(m(&[(1, "area 45", "startabc"), (2, "clock", "10:01")]), "abc"), None, "too short");
        assert_eq!(show(m(&[(1, "area hello", "start"), (2, "clock", "10:01")]), "hello"), None);
        assert_eq!(show(m(&[(1, "area 45", "start"), (2, "clock", "10:01"), (3, "label", "hello")]), "hello"), None);
        // one that moved by itself before, and one that did not say what it held
        let other = m(&[(1, "area 45", "stop"), (2, "clock", "10:01")]);
        let after = m(&[(1, "area 45", "starthello"), (2, "clock", "10:01")]);
        assert_eq!(shows(&[other], &before, after.clone(), "hello"), None);
        assert_eq!(shows(&[], &HashMap::from([(1, None)]), after, "hello"), None);
    }
}
