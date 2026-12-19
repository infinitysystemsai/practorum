// The plain types an app driver and the gate share.

#[derive(Clone, Debug, PartialEq)]
pub struct AppId {
    pub name: String,
    pub id: String,
    pub pid: i32,
    pub started: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub id: String,
    pub role: String,
    pub name: String,
    pub secure: bool,
    pub can_press: bool,
    pub frame: [f64; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Press(String),
    SetText(String, String),
    Click(f64, f64),
    Type(String),
    Key(String),
    Scroll(Option<String>, Dir, u8),
    Open,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    None,
    Send,
    Delete,
    Pay,
    Secret,
}

/// A key combination, parsed once; the gate and the driver get this value and nothing else parses a combo.
#[derive(Clone, Debug, PartialEq)]
pub struct Combo {
    pub cmd: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

/// Private-use characters: macOS reports function keys as these.
pub fn private_use(c: char) -> bool {
    matches!(c, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{ffffd}' | '\u{100000}'..='\u{10fffd}')
}

const MODS: [&str; 4] = ["ctrl", "alt", "shift", "cmd"];
const KEYS: &[&str] = &["enter", "tab", "space", "delete", "escape", "left", "right", "down", "up", "home", "end", "pageup",
    "pagedown", "forwarddelete", "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12"];

/// `cmd+Shift+T`, `enter+shift`: modifiers in any place, exactly one key that is a known name or one character.
/// The aliases are those of parse_combo in practorum/mac_mcp.py.
pub fn parse_combo(combo: &str) -> Option<Combo> {
    // only a plain space is dropped; any other white space stays in the part and makes it unknown
    let low = combo.to_lowercase().replace(' ', "");
    let mut mods = [false; 4];
    let mut key = None;
    for p in low.split('+').filter(|p| !p.is_empty()) {
        let p = match p {
            "command" | "⌘" => "cmd",
            "option" | "opt" | "⌥" => "alt",
            "control" | "⌃" => "ctrl",
            "⇧" => "shift",
            "return" => "enter",
            "esc" => "escape",
            "backspace" => "delete",
            "pgup" => "pageup",
            "pgdn" => "pagedown",
            p => p,
        };
        match MODS.iter().position(|m| *m == p) {
            Some(i) => mods[i] = true,
            None if key.is_none() => key = Some(p.to_string()),
            None => return None,
        }
    }
    let one = |k: &str| {
        let mut it = k.chars();
        matches!((it.next(), it.next()), (Some(c), None) if !c.is_control() && !c.is_whitespace() && !private_use(c))
    };
    let key = key.filter(|k| one(k) || KEYS.contains(&k.as_str()))?;
    Some(Combo { ctrl: mods[0], alt: mods[1], shift: mods[2], cmd: mods[3], key })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combo(c: &str) -> Combo {
        parse_combo(c).unwrap_or_else(|| panic!("{c}"))
    }

    #[test]
    fn combos_parse_with_aliases_and_any_order() {
        let c = combo("enter+shift");
        assert_eq!((c.key.as_str(), c.shift, c.cmd, c.ctrl, c.alt), ("enter", true, false, false, false));
        let c = combo("⌘ + Return");
        assert_eq!((c.key.as_str(), c.cmd), ("enter", true));
        let c = combo("Option+Control+Esc");
        assert_eq!((c.key.as_str(), c.alt, c.ctrl, c.cmd), ("escape", true, true, false));
        assert_eq!(combo("backspace").key, "delete");
        assert_eq!(combo("PgDn").key, "pagedown");
        assert_eq!(combo("cmd+shift+Z"), Combo { cmd: true, ctrl: false, alt: false, shift: true, key: "z".into() });
        assert_eq!(combo("shift+cmd+z"), combo("cmd+shift+z"));
        assert_eq!(combo("f5").key, "f5");
        assert_eq!(combo("a").key, "a");
    }

    #[test]
    fn a_control_white_space_or_private_use_character_is_not_a_key() {
        for c in ["\n", "\r", "\t", "\u{3}", "\u{f700}", "\u{f8ff}", "\u{a0}", "\u{2028}", "cmd+\n", "\u{85}", "\u{7f}",
                  "enter\n", "\u{e000}", "\u{f0000}"] {
            assert_eq!(parse_combo(c), None, "{c:?}");
        }
        // only a plain space around "+" is dropped
        assert_eq!(combo(" cmd + a ").key, "a");
        assert_eq!(parse_combo("cmd+\u{a0}"), None);
        assert_eq!(parse_combo("cmd\t+a"), None);
    }

    #[test]
    fn combos_that_are_not_one_known_key_do_not_parse() {
        for c in ["", "+", "cmd", "cmd+shift", "a+b", "enter+tab", "banana", "cmd+banana", "ab", "f13"] {
            assert_eq!(parse_combo(c), None, "{c:?}");
        }
    }
}
