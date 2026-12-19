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
