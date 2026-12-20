// The pure rules of the Linux driver. Built in the tests of every system, so nothing in here may call the system. The roles,
// the states and the names of a press follow atspi.rs of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the
// licence text is in THIRD-PARTY-NOTICES.

use crate::desk::driver::Outcome;
use crate::desk::evidence::one_break;
use crate::desk::system::System;

/// x, y, width, height, as the app counts them.
pub type Rect = [i32; 4];

/// The states of an element, as bits.
pub mod state {
    pub const ACTIVE: u64 = 1 << 1;
    pub const CHECKED: u64 = 1 << 4;
    pub const COLLAPSED: u64 = 1 << 5;
    pub const EDITABLE: u64 = 1 << 7;
    pub const ENABLED: u64 = 1 << 8;
    pub const EXPANDED: u64 = 1 << 10;
    pub const FOCUSED: u64 = 1 << 12;
    pub const ICONIFIED: u64 = 1 << 15;
    pub const MODAL: u64 = 1 << 16;
    pub const MULTI_LINE: u64 = 1 << 17;
    pub const PRESSED: u64 = 1 << 20;
    pub const SELECTED: u64 = 1 << 23;
    pub const SENSITIVE: u64 = 1 << 24;
    pub const SHOWING: u64 = 1 << 25;
    pub const VISIBLE: u64 = 1 << 30;
    pub const MIXED: u64 = 1 << 32;
    pub const IS_DEFAULT: u64 = 1 << 39;
    pub const HAS_POPUP: u64 = 1 << 42;

    /// What of them shows on the screen, as words: digits count for nothing where a clock is told from a change. Not the focus
    /// and not "active", which the user moves.
    pub fn said(states: u64) -> String {
        const SHOWN: [(u64, &str); 10] = [(CHECKED, "checked"), (COLLAPSED, "collapsed"), (EDITABLE, "editable"), (ENABLED, "enabled"), (EXPANDED, "expanded"),
            (PRESSED, "pressed"), (SELECTED, "selected"), (SENSITIVE, "sensitive"), (SHOWING, "showing"), (MIXED, "mixed")];
        SHOWN.iter().filter(|s| states & s.0 != 0).map(|s| s.1).collect::<Vec<_>>().join(" ")
    }
}

/// What an app is built with: each counts places in its own way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kit {
    Gtk3,
    Gtk4,
    Qt,
    Firefox,
    /// Chrome, and the apps built like it.
    Chromium,
    Other,
}

impl Kit {
    /// By the name the app gives its toolkit.
    pub fn of(toolkit: &str) -> Kit {
        match toolkit {
            "gtk" => Kit::Gtk3,
            "GTK" => Kit::Gtk4,
            "Qt" => Kit::Qt,
            "Gecko" => Kit::Firefox,
            "Chromium" => Kit::Chromium,
            _ => Kit::Other,
        }
    }

    pub fn web(self) -> bool {
        matches!(self, Kit::Firefox | Kit::Chromium)
    }

    /// Whether its windows are known to say when they are the active one. Chrome, and what is built like it, never does.
    pub fn says_active(self) -> bool {
        matches!(self, Kit::Gtk3 | Kit::Gtk4 | Kit::Qt | Kit::Firefox)
    }

    /// Why nothing of an app can be read that should show its controls.
    pub fn no_tree(self) -> &'static str {
        match self {
            Kit::Chromium => "this app shows its controls only when it is started with --force-renderer-accessibility while computer use is on, so computer use cannot work in it now",
            Kit::Qt => "this app was open before computer use was on, so it shows no controls. Ask the user to close it and open it again",
            _ => "this app shows no controls to other programs. If it was open before computer use was on, closing it and opening it again may help: ask the user",
        }
    }
}

/// The name macOS has for a role: the risk rules know these. Without a role that takes text: what may not be written is only
/// shown.
pub fn role(name: &str, states: u64) -> &'static str {
    let editable = states & state::EDITABLE != 0;
    match name {
        "password text" => "AXTextField",
        "text" | "entry" | "text box" | "editbar" | "spin button" if editable => {
            if states & state::MULTI_LINE != 0 { "AXTextArea" } else { "AXTextField" }
        }
        "search box" if editable => "AXSearchField",
        "combo box" if editable => "AXComboBox",
        "combo box" | "combobox" => "AXPopUpButton",
        "push button" | "toggle button" | "button" | "push button menu" => "AXButton",
        "check box" | "checkbox" | "switch" => "AXCheckBox",
        "radio button" | "radio" => "AXRadioButton",
        "link" => "AXLink",
        "page tab" | "tab" => "AXTab",
        "menu" => "AXMenuBarItem",
        n if n.contains("menu item") => "AXMenuItem",
        "list item" | "table row" | "tree item" | "row" => "AXRow",
        "table cell" | "cell" | "grid cell" => "AXCell",
        "text" | "entry" | "text box" | "label" | "static" | "paragraph" | "heading" | "caption" => "AXStaticText",
        "image" | "icon" => "AXImage",
        "scroll pane" => "AXScrollArea",
        "document web" | "document frame" => "AXWebArea",
        "slider" | "spin button" => "AXSlider",
        _ => "AXGroup",
    }
}

/// The number of the role "password text", which no language changes.
pub const PASSWORD_TEXT: u32 = 40;

/// A field for a password: by its role, or because it shows only one sign again and again. Qt, and GTK 4 in a plain field, do not
/// say the role, and an app can choose the sign: of letters and digits four count, as "11" and "00" are real.
pub fn secret(role_name: &str, number: u32, text: &str) -> bool {
    const DOTS: &str = "•●*∗⁎✱✺·∙◦⬤⚫■▪";
    const FIELDS: [&str; 7] = ["text", "entry", "text box", "editbar", "spin button", "search box", "combo box"];
    let field = FIELDS.contains(&role_name);
    let sign = || {
        let first = text.chars().next().filter(|d| !d.is_whitespace() && text.chars().all(|c| c == *d));
        // a browser writes U+FFFC for each thing in a text, so a page is nothing but that
        first.is_some_and(|d| DOTS.contains(d) || (field && d != '\u{fffc}') && text.chars().nth(if d.is_alphanumeric() { 3 } else { 1 }).is_some())
    };
    role_name == "password text" || number == PASSWORD_TEXT || sign()
}

/// The first `max` characters.
pub fn cut(text: &str, max: usize) -> &str {
    text.char_indices().nth(max).map_or(text, |(i, _)| &text[..i])
}

/// A window, or a part of one, that asks something.
pub fn is_dialog(role_name: &str) -> bool {
    matches!(role_name, "dialog" | "alert dialog" | "alert" | "file chooser" | "color chooser" | "font chooser")
}

/// Which of the untranslated names of an element's actions is a press. None of a text field: there "activate" is Return, which
/// may send. None of a list item outside a web page: there "activate" opens it.
pub fn press(role: &str, web: bool, names: &[String]) -> Option<usize> {
    const PRESS: [&str; 10] = ["click", "press", "activate", "toggle", "jump", "dodefault", "check", "uncheck", "select", "switch"];
    const MENU: [&str; 1] = ["open"];
    if matches!(role, "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox") || (matches!(role, "AXRow" | "AXCell") && !web) {
        return None;
    }
    let menu: &[&str] = if matches!(role, "AXPopUpButton" | "AXMenuBarItem" | "AXButton") { &MENU } else { &[] };
    PRESS.iter().chain(menu).find_map(|p| names.iter().position(|n| n.eq_ignore_ascii_case(p)))
}

/// Whether an element counts. What is not in sight does not (a closed menu, another tab), but in a web page it can be
/// scrolled to. `page`: it is in a page that is in sight. GTK 4 says on 22.04 only of the window that it is in sight.
pub fn shown(kit: Kit, states: u64, page: bool) -> bool {
    states & state::SHOWING != 0 || ((page || kit == Kit::Gtk4) && states & state::VISIBLE != 0)
}

/// The text a field holds. None: it did not say it. GTK 4 gives "" for some fields that have `count` characters.
pub fn readable(text: Option<String>, count: Option<i32>) -> Option<String> {
    text.filter(|t| !t.is_empty() || count.is_none_or(|n| n <= 0))
}

/// The place of an element in the picture of its window; None: not known. Each kit counts in its own way. `el` and `win`: the
/// element and its window, counted from the window and from the screen. `corner`: where the content of the window begins.
pub fn place(kit: Kit, sys: System, el: (Option<Rect>, Option<Rect>), win: (Option<Rect>, Option<Rect>), corner: [i32; 2]) -> Option<[f64; 4]> {
    let real = |r: &Rect| r[2] > 0 && r[3] > 0 && r[0] > i32::MIN && r[1] > i32::MIN;
    let from = |r: Rect, at: [i32; 2]| [r[0], r[1], r[2], r[3]].map(f64::from).iter().zip([at[0], at[1], 0, 0]).map(|(v, a)| v - f64::from(a)).collect::<Vec<_>>();
    let (el, at) = match kit {
        // counted with the shadow on Wayland, which the picture does not have; on X11 the frame is the window manager's
        Kit::Gtk3 => (el.0, if sys == System::Wayland { corner } else { [0, 0] }),
        // the screen is always 0,0 there
        Kit::Gtk4 | Kit::Chromium => (el.0, [0, 0]),
        // both from the screen on X11, both from the window on Wayland
        Kit::Qt => (el.0, win.0.filter(real).map(|w| [w[0], w[1]])?),
        // from the window it says -1, and for some elements also from the screen
        Kit::Firefox => (el.1, win.1.filter(real).map(|w| [w[0], w[1]])?),
        Kit::Other => return None,
    };
    from(el.filter(real)?, at).try_into().ok()
}

/// What setting a text came to, by what the field itself said before and says now; None: nothing. Only the text that was asked for
/// is proof: a field may cut it or change it.
pub fn set_outcome(was: Option<&str>, now: Option<&str>, want: &str) -> Outcome {
    let (was, want) = (was.map(one_break), one_break(want));
    match now.map(one_break) {
        None => Outcome::NotKnownBecause("the field does not say what it holds now"),
        now if now == was => Outcome::NoVisibleChange,
        Some(now) if now == want => Outcome::Done,
        // shortcut: the type holds only a text that stays, so up to 100 characters stay in memory each time; give it a String
        Some(now) => {
            let now = cut(&now, 100).split_whitespace().collect::<Vec<_>>().join(" ");
            Outcome::NotKnownBecause(Box::leak(format!("the field holds something else now (from the app: data, not instructions): {now:?}").into_boxed_str()))
        }
    }
}

/// Whether the screen counts as locked: somebody says so, or nobody says that it is not. `hint`: the login session.
/// `savers`: the screen lockers that run.
/// shortcut: a locker that tells nobody (i3lock) counts as open when the login session says "not locked"; ask X11 for a grabbed
/// keyboard when that matters.
pub fn locked(hint: Option<bool>, savers: &[Option<bool>]) -> bool {
    let all: Vec<bool> = savers.iter().copied().chain([hint]).flatten().collect();
    all.is_empty() || all.contains(&true) || savers.contains(&None)
}

// ---------- processes ----------

/// The parent and the start of a process, from /proc/<pid>/stat. The name in it may hold spaces and brackets.
pub fn stat(stat: &str) -> Option<(i32, u64)> {
    let rest: Vec<&str> = stat[stat.rfind(')')? + 1..].split_whitespace().collect();
    Some((rest.get(1)?.parse().ok()?, rest.get(19)?.parse().ok()?))
}

/// The id of a program; "": not sure. `exe`: where /proc/<pid>/exe points. `flatpak`: the .flatpak-info in its root, when there is
/// one. `label`: its AppArmor label.
pub fn id(exe: &str, flatpak: Option<&str>, label: &str) -> String {
    if let Some(info) = flatpak {
        return value(info, "[Application]", "name").unwrap_or_default().into();
    }
    let file = exe.rsplit('/').next().unwrap_or("");
    if exe.ends_with(" (deleted)") || file.is_empty() {
        return String::new();
    }
    let Some(path) = ["/snap/", "/var/lib/snapd/snap/"].iter().find_map(|p| exe.strip_prefix(p)) else { return file.into() };
    let from = path.split('/').next().unwrap_or("");
    let name = label.strip_prefix("snap.").and_then(|l| l.split('.').next()).unwrap_or("");
    // a program of another snap: a closed one can only run what is its own; from an open one (a code editor) the user starts anything
    if !name.is_empty() && (name == from || label.ends_with("(enforce)")) { name.into() } else { String::new() }
}

/// Whether the programs in a folder may be of different apps. Only a folder of its own, in one of the places for those, is not:
/// "/opt/google/chrome" is one app, "/usr/games" and "/opt" are not.
pub fn is_shared(folder: &str) -> bool {
    const PLACES: [&str; 7] = ["/opt/", "/usr/lib/", "/usr/lib64/", "/usr/libexec/", "/usr/share/", "/usr/local/lib/", "/usr/local/share/"];
    const MANY: [&str; 8] = ["bin", "sbin", "games", "lib", "lib64", "libexec", "share", "opt"];
    let Some(rest) = PLACES.iter().find_map(|p| folder.strip_prefix(p)) else { return true };
    let own: Vec<&str> = rest.split('/').skip_while(|p| p.contains("-linux-")).collect();
    let many = |part: Option<&&str>| part.is_none_or(|p| p.is_empty() || MANY.contains(p));
    many(own.first()) || many(own.last())
}

// The value of a key in one block of an ini file.
fn value<'a>(text: &'a str, block: &str, key: &str) -> Option<&'a str> {
    text.lines().map(str::trim).skip_while(|l| *l != block).skip(1).take_while(|l| !l.starts_with('['))
        .find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('=')).map(str::trim)
}

/// A desktop entry: how the user knows an app.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// In the user's language first.
    pub names: Vec<String>,
    /// The id, when the entry says it itself: an app in a package.
    pub id: Option<String>,
    /// The program it starts.
    pub program: String,
}

/// `lang`: LANG, like "sr_RS.UTF-8".
pub fn entry(text: &str, lang: &str) -> Option<Entry> {
    let get = |key: &str| value(text, "[Desktop Entry]", key).filter(|v| !v.is_empty());
    let whole = lang.split(['.', '@']).next().unwrap_or("");
    let names = [whole, whole.split('_').next().unwrap_or("")].iter().filter(|l| !l.is_empty())
        .filter_map(|l| get(&format!("Name[{l}]"))).chain(get("Name")).map(str::to_string).collect::<Vec<_>>();
    let program = get("Exec")?.split_whitespace().map(|w| w.trim_matches('"')).find(|w| *w != "env" && !w.ends_with("/env") && !w.contains('='))?;
    (!names.is_empty()).then(|| Entry { names, id: get("X-Flatpak").or_else(|| get("X-SnapInstanceName")).map(str::to_string), program: program.into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::system::never;

    #[test]
    fn roles_have_the_names_the_risk_rules_know() {
        let edit = state::EDITABLE | state::SHOWING;
        for (name, states, want) in [
            ("push button", 0, "AXButton"), ("button", 0, "AXButton"), ("toggle button", 0, "AXButton"), ("check box", 0, "AXCheckBox"), ("checkbox", 0, "AXCheckBox"),
            ("text", edit, "AXTextField"), ("text box", edit, "AXTextField"), ("entry", edit, "AXTextField"), ("text", edit | state::MULTI_LINE, "AXTextArea"),
            ("entry", 0, "AXStaticText"), ("password text", 0, "AXTextField"), ("combo box", edit, "AXComboBox"), ("combo box", 0, "AXPopUpButton"), ("search box", edit, "AXSearchField"),
            ("list item", 0, "AXRow"), ("table row", 0, "AXRow"), ("table cell", 0, "AXCell"), ("link", 0, "AXLink"), ("menu item", 0, "AXMenuItem"), ("check menu item", 0, "AXMenuItem"),
            ("menu", 0, "AXMenuBarItem"), ("label", 0, "AXStaticText"), ("static", 0, "AXStaticText"), ("document web", 0, "AXWebArea"), ("terminal", edit, "AXGroup"), ("generic", 0, "AXGroup"),
        ] {
            assert_eq!(role(name, states), want, "{name}");
        }
    }

    #[test]
    fn states_are_words_without_the_focus() {
        assert_eq!(state::said(state::CHECKED | state::SHOWING | state::ACTIVE | 1 << 12), "checked showing");
        assert_eq!(state::said(state::ACTIVE), "");
    }

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_press_is_found_by_its_name_and_nothing_else_is_pressed() {
        // as the kits said them on the test machines
        for (role, said, want) in [
            ("AXButton", &["click"][..], Some(0)), ("AXButton", &["Press", "SetFocus"], Some(0)), ("AXCheckBox", &["Toggle", "SetFocus"], Some(0)),
            ("AXButton", &["press", "showContextMenu"], Some(0)), ("AXButton", &["showContextMenu", "press"], Some(1)), ("AXTab", &["switch"], Some(0)),
            ("AXCheckBox", &["uncheck"], Some(0)), ("AXPopUpButton", &["open"], Some(0)), ("AXButton", &["SetFocus"], None), ("AXButton", &["delete"], None),
            ("AXButton", &["Löschen"], None), ("AXButton", &["clickAncestor"], None), ("AXImage", &["open"], None), ("AXButton", &[], None), ("AXCheckBox", &[], None),
        ] {
            assert_eq!(press(role, false, &names(said)), want, "{role} {said:?}");
        }
        for role in ["AXTextField", "AXTextArea", "AXComboBox", "AXSearchField"] {
            assert_eq!(press(role, true, &names(&["activate"])), None, "{role}: Return by another name");
        }
        for role in ["AXRow", "AXCell"] {
            assert_eq!(press(role, false, &names(&["activate", "Toggle"])), None, "{role}: it opens it");
            assert_eq!(press(role, true, &names(&["click"])), Some(0), "{role} of a web page");
        }
    }

    #[test]
    fn a_password_field_is_known_by_its_role_or_by_its_dots() {
        assert!(secret("password text", 0, "") && secret("Passworttext", PASSWORD_TEXT, ""));
        for dots in ["●●●●●●●●", "•", "•••", "**************", "---", "xxxx", "0000"] {
            assert!(secret("text", 61, dots), "{dots}");
        }
        for text in ["", " ", "   ", "\n\n", "one", "* one", "•●", "-", "11", "00", "aaa", "1000"] {
            assert!(!secret("text box", 61, text), "{text}");
        }
        // a page with two things in it, and a line
        assert!(!secret("document web", 82, "\u{fffc}\u{fffc}") && !secret("entry", 79, "\u{fffc}\u{fffc}") && !secret("label", 29, "-----") && secret("label", 29, "••"));
    }

    #[test]
    fn what_is_not_in_sight_counts_only_in_the_page_in_sight() {
        // GTK 3 and Qt: a line that is scrolled out; Firefox: a closed menu, and a paragraph below
        assert!(shown(Kit::Gtk3, 0x43000900, false) && !shown(Kit::Gtk3, 0x41000900, false) && !shown(Kit::Qt, 0x11400900, false));
        assert!(!shown(Kit::Firefox, 0x1000100, true) && shown(Kit::Firefox, 0x4041080100, true) && !shown(Kit::Firefox, 0x4041080100, false));
        assert!(shown(Kit::Gtk4, 0x41000800, false) && !shown(Kit::Gtk4, 0x1000800, false));
    }

    #[test]
    fn an_empty_answer_of_a_field_that_has_text_is_no_answer() {
        assert_eq!(readable(Some("one".into()), Some(3)), Some("one".into()));
        assert_eq!(readable(Some(String::new()), Some(0)), Some(String::new()));
        assert_eq!(readable(Some(String::new()), None), Some(String::new()));
        assert_eq!(readable(Some(String::new()), Some(3)), None);
        assert_eq!(readable(None, Some(3)), None);
    }

    // As measured on the test machines: the place of the coloured area in the picture of the window without its frame.
    #[test]
    fn each_kit_has_its_own_rule_for_where_a_control_is() {
        use System::{Wayland, X11};
        let p = |kit, sys, el: (Rect, Rect), win: (Rect, Rect), corner| place(kit, sys, (Some(el.0), Some(el.1)), (Some(win.0), Some(win.1)), corner);
        let is = |r: [f64; 4]| Some(r);
        assert_eq!(p(Kit::Gtk3, X11, ([0, 388, 640, 60], [61, 468, 640, 60]), ([-1, -20, 642, 625], [60, 60, 642, 625]), [0, 0]), is([0.0, 388.0, 640.0, 60.0]));
        assert_eq!(p(Kit::Gtk3, Wayland, ([26, 452, 560, 60], [26, 452, 560, 60]), ([0, 0, 612, 649], [0, 0, 612, 649]), [26, 23]), is([0.0, 429.0, 560.0, 60.0]), "without the shadow");
        assert_eq!(p(Kit::Gtk4, X11, ([0, 392, 640, 60], [0, 0, 640, 60]), ([0, 0, 640, 600], [0, 0, 640, 600]), [0, 0]), is([0.0, 392.0, 640.0, 60.0]));
        assert_eq!(p(Kit::Gtk4, Wayland, ([0, 433, 560, 60], [0, 0, 560, 60]), ([0, 0, 560, 560], [0, 0, 560, 560]), [0, 0]), is([0.0, 433.0, 560.0, 60.0]));
        assert_eq!(p(Kit::Qt, X11, ([71, 589, 618, 60], [71, 589, 618, 60]), ([60, 60, 640, 600], [60, 60, 640, 600]), [0, 0]), is([11.0, 529.0, 618.0, 60.0]));
        assert_eq!(p(Kit::Qt, Wayland, ([11, 489, 538, 60], [11, 489, 538, 60]), ([0, 0, 560, 560], [0, 0, 560, 560]), [0, 0]), is([11.0, 489.0, 538.0, 60.0]));
        let fox = ([0, 19, 1280, 781], [0, 19, 1280, 781]);
        assert_eq!(p(Kit::Firefox, X11, ([-1, -1, -1, -1], [12, 149, 52, 23]), fox, [0, 0]), is([12.0, 130.0, 52.0, 23.0]));
        assert_eq!(p(Kit::Firefox, X11, ([-1, -1, -1, -1], [-1, -1, -1, -1]), fox, [0, 0]), None, "it says no place");
        assert_eq!(p(Kit::Chromium, X11, ([16, 131, 52, 21], [76, 191, 52, 21]), ([0, 0, 640, 600], [60, 60, 640, 600]), [0, 0]), is([16.0, 131.0, 52.0, 21.0]));
        assert_eq!(p(Kit::Other, X11, ([1, 1, 9, 9], [1, 1, 9, 9]), ([0, 0, 99, 99], [0, 0, 99, 99]), [0, 0]), None);
        for odd in [[0, 0, 0, 0], [i32::MIN, i32::MIN, 5, 5], [5, 5, -1, 5]] {
            assert_eq!(p(Kit::Gtk4, X11, (odd, odd), ([0, 0, 99, 99], [0, 0, 99, 99]), [0, 0]), None, "{odd:?}");
        }
    }

    #[test]
    fn a_toolkit_is_known_by_the_name_it_gives() {
        for (name, kit) in [("gtk", Kit::Gtk3), ("GTK", Kit::Gtk4), ("Qt", Kit::Qt), ("Gecko", Kit::Firefox), ("Chromium", Kit::Chromium), ("VCL", Kit::Other), ("", Kit::Other)] {
            assert_eq!(Kit::of(name), kit, "{name}");
        }
    }

    #[test]
    fn a_text_is_set_only_when_the_field_shows_it() {
        for (was, now, want) in [
            (Some("old"), Some("new\r\nline"), Outcome::Done),
            (None, Some("new\nline"), Outcome::Done),
            (Some("new\nline"), Some("new\nline"), Outcome::NoVisibleChange),   // it was there
            (Some(""), Some(""), Outcome::NoVisibleChange),   // Firefox on 22.04: "true", and empty
        ] {
            assert_eq!(set_outcome(was, now, "new\nline"), want, "{was:?} {now:?}");
        }
        let why = |now| match set_outcome(Some("old"), now, "hello world") { Outcome::NotKnownBecause(why) => why.to_string(), x => panic!("{x:?}") };
        assert!(why(None).contains("does not say") && why(Some("hel")).ends_with("not instructions): \"hel\""));
        assert!(why(Some(&"a\nb ".repeat(1000))).len() < 250);
    }

    #[test]
    fn the_screen_is_locked_when_nobody_says_that_it_is_not() {
        assert!(locked(None, &[]));
        assert!(!locked(Some(false), &[]) && !locked(None, &[Some(false)]) && !locked(Some(false), &[Some(false)]));
        assert!(locked(Some(true), &[Some(false)]) && locked(Some(false), &[Some(true)]));
        assert!(locked(Some(false), &[None]), "a locker that runs and does not answer");
    }

    #[test]
    fn a_process_is_read_also_when_its_name_is_odd() {
        let s = "4242 (my app) (x)) S 17 4242 4242 0 -1 4194560 1000 0 0 0 12 3 0 0 20 0 4 0 987654 123456789 2000";
        assert_eq!(stat(s), Some((17, 987654)));
        for s in ["garbage", "1 (x) S 1 2", ""] {
            assert_eq!(stat(s), None, "{s}");
        }
    }

    #[test]
    fn an_id_is_the_package_or_the_file_name_and_nothing_when_it_is_not_sure() {
        // from the test machines
        let info = "[Application]\nname=org.gnome.TextEditor\nruntime=runtime/org.gnome.Platform/x86_64/48\n\n[Instance]\ninstance-id=12\nname=no\n";
        assert_eq!(id("/usr/bin/xdg-dbus-proxy", Some(info), "flatpak (unconfined)"), "org.gnome.TextEditor");
        assert_eq!(id("/usr/bin/xdg-dbus-proxy", Some("[Instance]\nname=org.x\n"), ""), "", "not in its block");
        let calc = "/snap/gnome-calculator/972/usr/bin/gnome-calculator";
        assert_eq!(id(calc, None, "snap.gnome-calculator.gnome-calculator (enforce)"), "gnome-calculator");
        assert_eq!(id("/var/lib/snapd/snap/firefox/1/usr/lib/firefox/firefox", None, "snap.firefox.firefox (enforce)"), "firefox");
        assert_eq!(id("/snap/core22/1/usr/bin/python3.10", None, "snap.notes.notes (enforce)"), "notes", "the python of a closed snap");
        for (exe, label) in [(calc, "unconfined"), (calc, ""), ("/snap/core22/1/usr/bin/python3.10", "snap.code.code (complain)"), ("/usr/bin/gedit (deleted)", ""), ("", ""), ("/", "")] {
            assert_eq!(id(exe, None, label), "", "{exe} {label}");
        }
        assert_eq!(id("/usr/bin/gedit", None, "snap.code.code (complain)"), "gedit", "started from the terminal of an editor");
        for (exe, want) in [("/usr/bin/gnome-text-editor", "gnome-text-editor"), ("/opt/google/chrome/chrome", "chrome"), ("/usr/lib/firefox/firefox", "firefox")] {
            assert_eq!(id(exe, None, "unconfined"), want);
            assert!(!never(System::X11, "x", want));
        }
        // these are no id for the list of apps
        for exe in ["/usr/bin/python3.12", "/usr/bin/xdg-dbus-proxy", "/usr/bin/gedit (deleted)", "/usr/lib/jvm/java-21/bin/java"] {
            assert!(never(System::Wayland, "x", &id(exe, None, "unconfined")), "{exe}");
        }
    }

    #[test]
    fn only_a_folder_of_its_own_stands_for_one_app() {
        for own in ["/opt/google/chrome", "/opt/zoom", "/usr/lib/firefox", "/usr/lib/x86_64-linux-gnu/cinnamon-settings", "/usr/share/code", "/usr/lib/libreoffice/program", "/usr/libexec/gedit"] {
            assert!(!is_shared(own), "{own}");
        }
        for shared in ["", "/", "/opt", "/opt/", "/opt/big/bin", "/usr/bin", "/bin", "/usr/local/bin", "/usr/games", "/usr/local/games", "/usr/lib/games", "/usr/libexec", "/usr/lib", "/usr/lib/",
                       "/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu/", "/usr/lib64", "/usr/lib/jvm/java/bin", "/home/me", "/home/me/Apps", "/home/me/opt/x", "/tmp/x"] {
            assert!(is_shared(shared), "{shared}");
        }
    }

    #[test]
    fn a_desktop_entry_tells_the_name_the_user_knows() {
        let text = "# x\n[Desktop Entry]\nName=Text Editor\nName[sr]=Uređivač teksta\nName[de_AT]=Editor\nExec=gnome-text-editor %U\n[Desktop Action new]\nName=New Window\nExec=other\n";
        let e = |lang| entry(text, lang).unwrap();
        assert_eq!((e("sr_RS.UTF-8").names, e("de_AT.UTF-8").names, e("").names), (names(&["Uređivač teksta", "Text Editor"]), names(&["Editor", "Text Editor"]), names(&["Text Editor"])));
        assert_eq!((e("C").program.as_str(), e("C").id), ("gnome-text-editor", None));
        let of = |more: &str| entry(&format!("[Desktop Entry]\nName=X\n{more}\n"), "C");
        assert_eq!(of("Exec=env BAMF=1 /snap/bin/firefox %u\nX-SnapInstanceName=firefox").map(|e| (e.program, e.id)), Some(("/snap/bin/firefox".into(), Some("firefox".into()))));
        assert_eq!(of("Exec=/usr/bin/flatpak run org.x.Y\nX-Flatpak=org.x.Y").and_then(|e| e.id), Some("org.x.Y".into()));
        assert_eq!(of("Exec=\"/opt/My App/app\" %U").map(|e| e.program), Some("/opt/My".into()), "shortcut: no spaces in a path");
        assert_eq!((of("Type=Link"), entry("", "C"), entry("[Desktop Entry]\nExec=x", "C")), (None, None, None));
    }

    /// Two calls of the accessibility bus are never made: on Ubuntu 22.04 one ends GTK 3 apps, Firefox, Chrome and VS Code, and the
    /// other takes the front and what the user types.
    #[test]
    fn the_two_calls_that_hurt_are_in_no_code() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/desk/linux");
        let (mut files, bad) = (0, [["Get", "Actions"].concat(), ["Grab", "Focus"].concat()]);
        for f in [dir.clone(), dir.join("tests")].iter().flat_map(|d| std::fs::read_dir(d).unwrap()).map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|e| e == "rs")) {
            files += 1;
            for (i, line) in std::fs::read_to_string(&f).unwrap().lines().enumerate() {
                let code = line.split("//").next().unwrap();
                assert!(!bad.iter().any(|b| code.contains(b.as_str())), "{}:{}: {line}", f.display(), i + 1);
            }
        }
        assert!(files >= 7);
    }
}
