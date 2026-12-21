// What the drivers of all systems ask about a window they read: whether it is covered, and what the names of its controls
// say. Pure, so it is tested on every system.

/// x, y, width, height.
pub type Frame = [f64; 4];

/// Whether no part of `win` that lies on a screen is left uncovered by the windows above it.
pub fn covered(win: Frame, screens: &[Frame], above: &[Frame]) -> bool {
    let corners = |r: &Frame| [r[0], r[1], r[0] + r[2], r[1] + r[3]];
    let cut = |a: [f64; 4], b: [f64; 4]| [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    let some = |r: &[f64; 4]| r[2] - r[0] > 0.0 && r[3] - r[1] > 0.0;
    let mut left: Vec<[f64; 4]> = screens.iter().map(|s| cut(corners(&win), corners(s))).filter(some).collect();
    for b in above.iter().map(corners) {
        left = left.into_iter().flat_map(|r| {
            let c = cut(r, b);
            if !some(&c) {
                return vec![r];
            }
            // what is left over, under, beside the cut
            [[r[0], r[1], r[2], c[1]], [r[0], c[3], r[2], r[3]], [r[0], c[1], c[0], c[3]], [c[2], c[1], r[2], c[3]]]
                .into_iter().filter(some).collect()
        }).collect();
    }
    left.is_empty()
}

/// An identifier as words, since the risk rules read words: "sendButton" → "send button". "" when it says nothing.
pub fn words(id: &str) -> String {
    if id.starts_with("_NS:") {   // numbered by AppKit
        return String::new();
    }
    let c: Vec<char> = id.chars().collect();
    let mut out = String::new();
    for (i, x) in c.iter().enumerate() {
        let before = i.checked_sub(1).map(|j| c[j]);
        let camel = x.is_uppercase()
            && before.is_some_and(|b| b.is_lowercase() || (b.is_uppercase() && c.get(i + 1).is_some_and(|n| n.is_lowercase())));
        let number = before.is_some_and(|b| b.is_alphanumeric() && x.is_alphanumeric() && b.is_numeric() != x.is_numeric());
        if camel || number {
            out.push(' ');
        }
        if x.is_alphanumeric() { out.extend(x.to_lowercase()) } else { out.push(' ') }
    }
    let w: Vec<&str> = out.split_whitespace().collect();
    if w.iter().any(|w| w.chars().count() > 1 && !w.contains(char::is_numeric)) { w.join(" ") } else { String::new() }
}

/// A web page's code name as a label, as words: "sendButton", not "iPhone".
pub fn said(name: &str) -> String {
    let name = name.trim();
    let code = name.chars().all(char::is_alphanumeric)
        && name.chars().take(2).all(char::is_lowercase)
        && name.chars().any(char::is_uppercase);
    if code { words(name) } else { name.into() }
}

// Roles that only hold others: their value says nothing, and a point or the focus on one is on no known control.
const HOLDERS: &[&str] = &["AXApplication", "AXWindow", "AXSheet", "AXDrawer", "AXPopover", "AXGroup", "AXScrollArea", "AXWebArea",
    "AXSplitGroup", "AXLayoutArea", "AXToolbar", "AXTabGroup", "AXList", "AXTable", "AXOutline", "AXBrowser", "AXRow", "AXUnknown"];

pub fn is_holder(role: &str) -> bool {
    HOLDERS.contains(&role)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: [Frame; 1] = [[0.0, 0.0, 1000.0, 800.0]];

    #[test]
    fn a_window_is_covered_only_when_no_part_on_a_screen_is_left() {
        let win = [100.0, 100.0, 400.0, 300.0];
        let c = |above: &[Frame]| covered(win, &SCREEN, above);
        assert!(!c(&[]));
        assert!(c(&[win]));
        assert!(c(&[[0.0, 0.0, 1000.0, 800.0]]));
        assert!(!c(&[[100.0, 100.0, 399.0, 300.0]]), "one point of it shows");
        assert!(c(&[[100.0, 100.0, 200.0, 300.0], [300.0, 50.0, 300.0, 400.0]]), "two windows together");
        assert!(!c(&[[100.0, 100.0, 200.0, 300.0], [301.0, 50.0, 300.0, 400.0]]), "a gap between two windows");
        assert!(!c(&[[200.0, 150.0, 100.0, 100.0]]), "a hole in the middle leaves a frame");
        assert!(!c(&[[600.0, 100.0, 200.0, 300.0]]), "beside it");
        // the part off every screen does not show
        let half = [900.0, 100.0, 400.0, 300.0];
        assert!(covered(half, &SCREEN, &[[900.0, 0.0, 100.0, 800.0]]));
        assert!(!covered(half, &[SCREEN[0], [1000.0, 0.0, 1000.0, 800.0]], &[[900.0, 0.0, 100.0, 800.0]]));
    }

    #[test]
    fn an_identifier_is_read_as_words() {
        for (id, want) in [("sendButton", "send button"), ("send_button", "send button"), ("btn-delete-all", "btn delete all"),
                           ("SendButton", "send button"), ("URLField", "url field"), ("payNOW", "pay now"), ("toolbar.share", "toolbar share"),
                           ("send2Button", "send 2 button"), ("обришиСве", "обриши све")] {
            assert_eq!(words(id), want, "{id}");
        }
        // made by the system or a number: says nothing, so the control stays without a name
        for id in ["_NS:87", "42", "", "--", "a1", ":r1:"] {
            assert_eq!(words(id), "", "{id}");
        }
    }
}
