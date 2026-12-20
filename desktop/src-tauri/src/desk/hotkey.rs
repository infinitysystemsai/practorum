// The keys that stop every agent in the user's apps, from any app. They are registered with the system only while a chat has
// computer use on or an agent has an app. The choice comes from Settings → Shortcuts and is kept in the state folder, so it
// counts before a window has loaded. Not on Windows yet.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::lock;
use crate::menu::accelerator;

/// As the window names keys (shortcuts.ts).
const DEFAULT: &str = "ctrl+alt+.";
/// While the user records a new shortcut the keys do nothing. The window says so again all the time; one that went away
/// does not, and the keys come back.
const PAUSE: Duration = Duration::from_secs(12);

#[derive(Clone, Debug, PartialEq)]
struct Choice {
    on: bool,
    keys: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Now {
    /// Not registered: nothing to stop, turned off, or a shortcut is being recorded.
    Idle,
    Works,
    /// Another app has these keys for itself alone.
    Taken,
    Failed,
    /// Wayland: the desktop gives no app keys everywhere, or the user said no there.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Refused,
}

/// What the window is told.
#[derive(Clone, PartialEq)]
struct Said {
    now: Now,
    /// The keys as the user presses them on this keyboard, and the choice they stand for.
    shown: String,
    choice: String,
    /// `shown` is what the desktop calls its keys, not a name of ours.
    words: bool,
}

static CHOICE: Mutex<Option<Choice>> = Mutex::new(None);
static PAUSED: Mutex<Option<Instant>> = Mutex::new(None);
static SAID: Mutex<Said> = Mutex::new(Said { now: Now::Idle, shown: String::new(), choice: String::new(), words: false });
static WAKE: OnceLock<Sender<()>> = OnceLock::new();

/// Keys that can be registered for every app: with Control, Option or Command, and a key the system can name. The same rule
/// as `clashOf` in shortcuts.ts; tests/stop-keys.json holds cases for both.
fn fit(keys: &str) -> bool {
    let Some((mods, key)) = keys.rsplit_once('+') else { return false };
    let has = |m: &str| mods.split('+').any(|x| x == m);
    let (ctrl, alt, meta) = (has("ctrl"), has("alt"), has("meta"));
    // Option with a letter or sign types a character, another one on each keyboard
    let types = key.chars().count() == 1 && alt && !ctrl && !meta;
    // Control and a letter, and Command or Option and an arrow or Backspace, edit text in every app
    let letter = key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic();
    let moves = key.starts_with("Arrow") || matches!(key, "Backspace" | "Delete");
    let edits = !(ctrl && alt) && ((ctrl && !meta && letter) || ((meta || alt) && moves));
    let no_number = matches!(key, "F21" | "F22" | "F23" | "F24");
    (ctrl || alt || meta) && !types && !edits && !no_number && accelerator(keys).is_some()
}

/// The characters of a US keyboard, each at the number of its key; "\0": a key with no character there.
const US: &str = "asdfhgzxcv\0bqweryt123465=97-80]ou[ip\0lj'k;\\,/nm.\0\0`";

/// The number of a key, by its name or its character on a US keyboard.
#[cfg(target_os = "macos")]
fn code(key: &str) -> Option<u32> {
    const F13: [u32; 8] = [105, 107, 113, 106, 64, 79, 80, 90];
    if key.len() == 1 {
        return US.find(&key.to_lowercase()).map(|n| n as u32);
    }
    let name = match key {
        "Backspace" => "delete".into(),
        "Delete" => "forwarddelete".into(),
        k => k.trim_start_matches("Arrow").to_lowercase(),
    };
    let f = || name.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()).and_then(|n| F13.get(n.checked_sub(13)?).copied());
    super::mac::named_key(&name).map(u32::from).or_else(f)
}

/// Keys on the user's keyboard.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    /// What is registered: the system takes a key by its place, named by the character a US keyboard has there.
    keys: String,
    /// What the user presses.
    shown: String,
}

/// `types`: the character the key with this number types, with Shift or not, with Command or not; "" for none. A sign that only
/// Shift types is pressed with Shift. With Command the keys of some layouts are others. None: this keyboard does not type it.
fn place(keys: &str, types: impl Fn(u16, bool, bool) -> String) -> Option<Place> {
    let Some((mods, key)) = keys.rsplit_once('+').filter(|k| k.1.chars().count() == 1) else {
        return Some(Place { keys: keys.into(), shown: keys.into() });
    };
    let has = |m: &str| mods.split('+').any(|x| x == m);
    let (cmd, capital) = (has("meta"), key.to_ascii_uppercase());
    let us = |n: u16| US.chars().nth(n.into()).filter(|c| *c != '\0');
    let typed = |key: &str, shift: bool| (0..US.len() as u16).filter(|n| types(*n, shift, cmd) == key).find_map(us);
    let at = |mods: &str, us: char| Place { keys: format!("{mods}+{us}"), shown: format!("{mods}+{key}") };
    // with a chosen Shift the window took the letter for the capital: "I" is at the key of "ı" on a Turkish keyboard, not of "i"
    let shifted = (has("shift") && capital != key).then(|| typed(&capital, true)).flatten();
    if let Some(c) = shifted.or_else(|| typed(key, false)) {
        return Some(at(mods, c));
    }
    if let Some(c) = typed(key, true) {
        let shift = if has("shift") { "" } else { "+shift" };
        return Some(at(&format!("{mods}{shift}"), c));
    }
    // a keyboard without Latin letters (Cyrillic, Greek): macOS itself goes by the place on a US keyboard there; with Command
    // such a layout has them, so nothing is guessed
    let plain: Vec<String> = (0..US.len() as u16).map(|n| types(n, false, false)).collect();
    let other = !cmd && plain.iter().any(|t| !t.is_empty()) && !plain.iter().any(|t| t.len() == 1 && t.as_bytes()[0].is_ascii_alphabetic());
    other.then(|| Place { keys: keys.into(), shown: keys.into() })
}

/// The keys in the system; a fake in the tests.
trait Keys {
    fn add(&mut self, keys: &str) -> Now;
    fn remove(&mut self, keys: &str);
}

/// Makes what is registered (`has`) what is wanted.
fn settle(system: &mut impl Keys, has: &mut Option<String>, want: Option<String>) -> Now {
    if *has != want && let Some(old) = has.take() {
        system.remove(&old);
    }
    let Some(keys) = want else { return Now::Idle };
    if has.is_some() {
        return Now::Works;
    }
    let now = system.add(&keys);
    *has = Some(keys).filter(|_| now == Now::Works);
    now
}

/// One look at what is wanted now. `place`: the choice on this keyboard.
fn look(system: &mut impl Keys, has: &mut Option<String>, c: &Choice, place: Option<&Place>, used: bool, paused: bool) -> Now {
    let now = settle(system, has, place.filter(|_| c.on && used && !paused).map(|p| p.keys.clone()));
    if c.on && place.is_none() { Now::Failed } else { now }
}

/// The keys a desktop on Wayland gives. It may ask the user, so what was refused is not asked for again before the choice changes.
struct Given<T, F> {
    ask: F,
    keys: Option<T>,
    refused: Option<String>,
}

impl<T, F: FnMut(&str) -> Option<T>> Keys for Given<T, F> {
    fn add(&mut self, keys: &str) -> Now {
        if self.refused.as_deref() != Some(keys) {
            self.keys = (self.ask)(keys);
            self.refused = self.keys.is_none().then(|| keys.into());
        }
        if self.refused.is_none() { Now::Works } else { Now::Refused }
    }
    fn remove(&mut self, _: &str) {
        self.keys = None;
    }
}

/// What the texts may say. `fresh`: the keyboard layout has just changed, and the app may still read the old one.
fn promised(now: Now, fresh: bool) -> Now {
    if fresh && now == Now::Works { Now::Idle } else { now }
}

fn file() -> PathBuf {
    crate::state_dir().join("stop-keys.json")
}

/// What is not a choice that works counts as the default: the keys are not lost to a broken file.
fn load(file: &Path) -> Choice {
    let v = super::read_plain(file, 4096).unwrap_or_default();
    let keys = v["keys"].as_str().filter(|k| fit(k)).unwrap_or(DEFAULT);
    Choice { on: v["on"] != false, keys: keys.into() }
}

fn choice() -> Choice {
    lock(&CHOICE).get_or_insert_with(|| load(&file())).clone()
}

fn paused() -> bool {
    lock(&PAUSED).is_some_and(|t| t.elapsed() < PAUSE)
}

pub(super) fn wake() {
    if let Some(w) = WAKE.get() {
        let _ = w.send(());
    }
}

fn choose(file: &Path, on: bool, keys: Option<String>) -> Result<(), String> {
    let next = Choice { on, keys: keys.unwrap_or_else(|| DEFAULT.into()) };
    if !fit(&next.keys) {
        return Err("These keys cannot stop the agents from any app. Use Control, Option or Command with a key".into());
    }
    if lock(&CHOICE).replace(next.clone()).as_ref() != Some(&next) {
        wake();
    }
    // not "the choice is the same": the last time it may not have been saved
    if load(file) == next {
        return Ok(());
    }
    crate::permissions::write_json(file, &json!({ "on": next.on, "keys": next.keys }))
}

/// Does `f`, unless a call with a higher number was first: calls of the window can overtake each other. A number that is much
/// lower is no late call: the clock the numbers come from was put back.
fn in_order<T>(last: &Mutex<u64>, n: u64, f: impl FnOnce() -> T) -> Option<T> {
    let mut last = lock(last);
    if n <= *last && *last - n < 60_000 {
        return None;
    }
    *last = n;
    Some(f())
}

// ---------- commands ----------

/// Settings → Shortcuts changed. `keys`: None for the default. `n`: goes up with each call, in all windows.
#[tauri::command(async)]
pub fn set_stop_keys(on: bool, keys: Option<String>, n: u64) -> Result<(), String> {
    static LAST: Mutex<u64> = Mutex::new(0);
    in_order(&LAST, n, || choose(&file(), on, keys)).unwrap_or(Ok(()))
}

/// A shortcut is being recorded in Settings, or no longer.
#[tauri::command(async)]
pub fn pause_stop_keys(on: bool, n: u64) {
    static LAST: Mutex<u64> = Mutex::new(0);
    in_order(&LAST, n, || *lock(&PAUSED) = on.then(Instant::now));
    wake();
}

/// `{keys, now, choice, words}`: the keys as they are pressed on this keyboard, the choice they stand for, and whether they stop the
/// agents from any app now: "works", "taken", "failed", "refused" or "idle". `words`: `keys` is a text of the desktop.
#[tauri::command(async)]
pub fn stop_keys() -> Value {
    let said = lock(&SAID).clone();
    let now = match said.now {
        Now::Idle => "idle",
        Now::Works => "works",
        Now::Taken => "taken",
        Now::Failed => "failed",
        Now::Refused => "refused",
    };
    json!({ "keys": said.shown, "now": now, "choice": said.choice, "words": said.words })
}

// ---------- the system ----------

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub use system::start;

#[cfg(target_os = "macos")]
mod system {
    use std::ffi::c_void;
    use std::sync::mpsc::channel;

    use tauri::{AppHandle, Emitter as _, Listener as _, Manager as _, Wry};
    use tauri_plugin_global_shortcut::{Builder, GlobalShortcut, ShortcutState};

    use super::*;
    use crate::desk::mac::ax;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeyId {
        signature: u32,
        id: u32,
    }

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> *mut c_void;
        fn RegisterEventHotKey(code: u32, mods: u32, id: KeyId, target: *mut c_void, options: u32, out: *mut *mut c_void) -> i32;
        fn UnregisterEventHotKey(key: *mut c_void) -> i32;
    }

    /// Whether no other app has these keys for itself alone. The system registers them for us also then, and never tells us
    /// of a press; only asking for the same right shows it. On the main thread.
    /// shortcut: an app that takes them for itself after us is not seen until the keys are registered again: beside our own
    /// registration the question always says "taken", also when nobody else has them.
    pub(super) fn free(code: u32, mods: u32) -> bool {
        const EXISTS: i32 = -9878;
        hold(code, mods).map(let_go) != Err(EXISTS)
    }

    pub(super) fn hold(code: u32, mods: u32) -> Result<*mut c_void, i32> {
        const EXCLUSIVE: u32 = 1;
        let mut key = std::ptr::null_mut();
        let id = KeyId { signature: u32::from_be_bytes(*b"stop"), id: 1 };
        let r = unsafe { RegisterEventHotKey(code, mods, id, GetApplicationEventTarget(), EXCLUSIVE, &mut key) };
        if r == 0 { Ok(key) } else { Err(r) }
    }

    pub(super) fn let_go(key: *mut c_void) {
        unsafe { UnregisterEventHotKey(key) };
    }

    /// The modifiers as Carbon counts them.
    pub(super) fn bits(keys: &str) -> u32 {
        keys.split('+').map(|m| match m { "meta" => 256, "shift" => 512, "alt" => 2048, "ctrl" => 4096, _ => 0 }).sum()
    }

    struct Mac(AppHandle);

    impl Mac {
        /// Waits for the main thread, with no lock held.
        fn on_main<T: Send + 'static>(&self, f: impl FnOnce(&GlobalShortcut<Wry>) -> T + Send + 'static) -> Option<T> {
            let (send, done) = channel();
            let app = self.0.clone();
            self.0.run_on_main_thread(move || _ = app.try_state::<GlobalShortcut<Wry>>().map(|g| send.send(f(&g)))).ok()?;
            done.recv().ok()
        }
    }

    impl Keys for Mac {
        fn add(&mut self, keys: &str) -> Now {
            let Some((code, name)) = keys.rsplit_once('+').and_then(|k| code(k.1)).zip(accelerator(keys)) else { return Now::Failed };
            let mods = bits(keys);
            self.on_main(move |g| match free(code, mods) {
                false => Now::Taken,
                true if g.register(name.as_str()).is_ok() => Now::Works,
                true => Now::Failed,
            }).unwrap_or(Now::Failed)
        }
        fn remove(&mut self, _: &str) {
            self.on_main(|g| _ = g.unregister_all());
        }
    }

    /// Called once, when the app starts.
    pub fn start(app: &AppHandle) {
        // the event comes on the main thread, whatever the driver does
        let plugin = Builder::new().with_handler(|app: &AppHandle, _, e| {
            if e.state == ShortcutState::Pressed && !paused() {
                crate::shell::stop_agents(app, None, true);
            }
        }).build();
        let _ = app.plugin(plugin);   // without it `add` says that the keys do not work
        let (send, woken) = channel();
        let _ = WAKE.set(send.clone());
        app.listen_any("desk-changed", move |_| _ = send.send(()));
        let app = app.clone();
        std::thread::spawn(move || {
            let (mut mac, mut has) = (Mac(app.clone()), None);
            loop {
                let c = choice();
                let layout = ax::layout(Duration::MAX);   // a busy main thread is no reason to take the keys away
                let place = place(&c.keys, |n, shift, cmd| layout.as_ref().map_or("", |l| l.types(n, shift, cmd)).into());
                let fresh = ax::layout_changed();
                let now = look(&mut mac, &mut has, &c, place.as_ref(), crate::desk::in_use(), paused());
                let said = Said { now: promised(now, fresh), shown: place.map_or(c.keys.clone(), |p| p.shown), choice: c.keys, words: false };
                if std::mem::replace(&mut *lock(&SAID), said.clone()) != said {
                    let _ = app.emit("stop-keys-changed", ());
                }
                // the end of a pause that nobody ended, keys another app had, and a layout that was read too early
                let again = if fresh || paused() { 1 } else if now == Now::Taken { 5 } else { 30 };
                let _ = woken.recv_timeout(Duration::from_secs(again));
                woken.try_iter().for_each(drop);
            }
        });
    }
}

/// On X11 the X server, on Wayland the desktop. X11 takes a key by its number, so the choice is looked up on each layout of the
/// keyboard of now; while another app has a menu open it gets every key.
#[cfg(target_os = "linux")]
mod system {
    use std::sync::mpsc::{channel, Receiver};

    use tauri::{AppHandle, Emitter as _, Listener as _};

    use super::*;
    use crate::desk::linux::portal;
    use crate::desk::linux::x11::{StopKeys, Took};
    use crate::desk::system::System;

    // the keys as `Place` has them: the number of each key and of those held with it
    fn numbers(keys: &str) -> Option<Vec<(u8, u16)>> {
        keys.split(',').map(|k| k.split_once(' ')).map(|k| Some((k?.0.parse().ok()?, k?.1.parse().ok()?))).collect()
    }

    impl Keys for StopKeys {
        fn add(&mut self, keys: &str) -> Now {
            match numbers(keys).map(|k| self.take(&k)) {
                Some(Took::Yes) => Now::Works,
                Some(Took::Theirs) => Now::Taken,
                _ => Now::Failed,
            }
        }
        fn remove(&mut self, keys: &str) {
            if let Some(k) = numbers(keys) {
                self.let_go(&k);
            }
        }
    }

    /// Called once, when the app starts.
    pub fn start(app: &AppHandle) {
        let (send, woken) = channel();
        let _ = WAKE.set(send.clone());
        app.listen_any("desk-changed", move |_| _ = send.send(()));
        if System::here() == System::Wayland {
            return start_wayland(app, woken);
        }
        let app = app.clone();
        std::thread::spawn(move || {
            let stop = app.clone();
            let pressed = move || if !paused() { crate::shell::stop_agents(&stop, None, true) };
            let Some(mut x) = StopKeys::new(pressed, wake) else { return };
            let mut has = None;
            loop {
                let c = choice();
                let keys: Vec<String> = x.place(&c.keys).iter().map(|(key, mods)| format!("{key} {mods}")).collect();
                let place = (!keys.is_empty()).then(|| Place { keys: keys.join(","), shown: c.keys.clone() });
                let now = look(&mut x, &mut has, &c, place.as_ref(), crate::desk::in_use(), paused());
                say(&app, Said { now, shown: c.keys.clone(), choice: c.keys, words: false });
                // the end of a pause that nobody ended, and keys another app had
                let again = if paused() { 1 } else if now == Now::Taken { 5 } else { 30 };
                let _ = woken.recv_timeout(Duration::from_secs(again));
                woken.try_iter().for_each(drop);
            }
        });
    }

    fn say(app: &AppHandle, said: Said) {
        if std::mem::replace(&mut *lock(&SAID), said.clone()) != said {
            let _ = app.emit("stop-keys-changed", ());
        }
    }

    fn start_wayland(app: &AppHandle, woken: Receiver<()>) {
        let (app, stop) = (app.clone(), app.clone());
        std::thread::spawn(move || {
            let pressed = move || if !paused() { crate::shell::stop_agents(&stop, None, true) };
            let ask = |keys: &str| {
                // nobody needs them any more while the user is asked
                let over = || !crate::desk::in_use() || choice().keys != keys;
                portal::keys(None, &portal::trigger(keys)?, pressed.clone(), &over)
            };
            let (mut given, mut has) = (Given { ask, keys: None, refused: None }, None);
            loop {
                let c = choice();
                if !c.on {
                    given.refused = None;
                }
                // the desktop took them back
                if given.keys.as_ref().is_some_and(|k: &portal::Keys| !k.there()) {
                    (given.keys, has) = (None, None);
                }
                let place = Place { keys: c.keys.clone(), shown: c.keys.clone() };
                // a pause is looked at when they are pressed: to give them back and ask again might ask the user
                let now = look(&mut given, &mut has, &c, Some(&place), crate::desk::in_use(), false);
                let words = given.keys.as_ref().map(|k| k.shown.clone());
                say(&app, Said { now, words: words.is_some(), shown: words.unwrap_or_else(|| c.keys.clone()), choice: c.keys });
                let _ = woken.recv_timeout(Duration::from_secs(30));
                woken.try_iter().for_each(drop);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("practorum-stop-keys-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("stop-keys.json")
    }

    /// The same cases as in the window's check (tests/checks/desk-stop-keys.mjs): "" for keys that can be chosen.
    #[test]
    fn keys_are_refused_by_the_rule_the_window_has() {
        let cases: Vec<(String, String)> = serde_json::from_str(include_str!("../../../tests/stop-keys.json")).unwrap();
        for (keys, why) in &cases {
            assert_eq!(fit(keys), why.is_empty(), "{keys}");
        }
        assert!(cases.len() > 20 && fit(DEFAULT));
        for bad in ["", "ctrl+", "ctrl+alt++", "ctrl+Dead", "hyper+k", "ctrl+k+j", "ctrl+alt"] {
            assert!(!fit(bad), "{bad}");
        }
    }

    #[derive(Default)]
    struct Fake {
        says: Vec<Now>,
        log: Vec<String>,
    }

    impl Keys for Fake {
        fn add(&mut self, keys: &str) -> Now {
            self.log.push(format!("+{keys}"));
            self.says.pop().unwrap_or(Now::Works)
        }
        fn remove(&mut self, keys: &str) {
            self.log.push(format!("-{keys}"));
        }
    }

    #[test]
    fn the_keys_are_registered_only_while_there_is_something_to_stop() {
        let (mut f, mut has) = (Fake::default(), None);
        let c = Choice { on: true, keys: DEFAULT.into() };
        let mut step = |c: &Choice, used, paused| (look(&mut f, &mut has, c, place(&c.keys, types(ENGLISH)).as_ref(), used, paused), std::mem::take(&mut f.log));
        let no: Vec<String> = vec![];
        assert_eq!(step(&c, false, false), (Now::Idle, no.clone()));
        assert_eq!(step(&c, true, false), (Now::Works, vec!["+ctrl+alt+.".into()]));
        assert_eq!(step(&c, true, false), (Now::Works, no.clone()), "once");
        assert_eq!(step(&c, true, true), (Now::Idle, vec!["-ctrl+alt+.".into()]), "a new shortcut is being recorded");
        assert_eq!(step(&c, true, false), (Now::Works, vec!["+ctrl+alt+.".into()]));
        let new = Choice { keys: "meta+F6".into(), ..c.clone() };
        assert_eq!(step(&new, true, false), (Now::Works, vec!["-ctrl+alt+.".into(), "+meta+F6".into()]), "the old ones first");
        assert_eq!(step(&Choice { on: false, ..new.clone() }, true, false), (Now::Idle, vec!["-meta+F6".into()]), "turned off");
        assert_eq!(step(&new, false, false), (Now::Idle, no));
    }

    #[test]
    fn keys_the_desktop_refused_are_not_asked_for_again() {
        let (asked, says) = (std::cell::RefCell::new(vec![]), std::cell::Cell::new(None));
        let mut g = Given { ask: |k: &str| { asked.borrow_mut().push(k.to_string()); says.get() }, keys: None, refused: None };
        let mut has = None;
        let mut want = |g: &mut _, k: Option<&str>| settle(g, &mut has, k.map(String::from));
        assert_eq!((want(&mut g, Some("ctrl+F6")), want(&mut g, Some("ctrl+F6"))), (Now::Refused, Now::Refused));
        assert_eq!((want(&mut g, None), want(&mut g, Some("ctrl+F6"))), (Now::Idle, Now::Refused), "also after a pause in the work");
        says.set(Some(1));
        assert_eq!((want(&mut g, Some("ctrl+F7")), want(&mut g, Some("ctrl+F7"))), (Now::Works, Now::Works));
        assert_eq!(*asked.borrow(), ["ctrl+F6", "ctrl+F7"]);
        assert_eq!((want(&mut g, None), g.keys), (Now::Idle, None), "given back");
    }

    #[test]
    fn keys_another_app_has_are_said_so_and_tried_again() {
        let (mut f, mut has) = (Fake { says: vec![Now::Works, Now::Taken], ..Default::default() }, None);
        assert_eq!(settle(&mut f, &mut has, Some(DEFAULT.into())), Now::Taken);
        assert_eq!(has, None, "nothing to take away");
        assert_eq!(settle(&mut f, &mut has, Some(DEFAULT.into())), Now::Works);
        assert_eq!(f.log, ["+ctrl+alt+.", "+ctrl+alt+."]);
    }

    #[test]
    fn the_choice_is_kept_and_a_broken_file_leaves_the_default() {
        let f = tmp("keep");
        let _ = std::fs::remove_file(&f);
        let default = Choice { on: true, keys: DEFAULT.into() };
        assert_eq!(load(&f), default);
        choose(&f, false, Some("meta+shift+k".into())).unwrap();
        assert_eq!(load(&f), Choice { on: false, keys: "meta+shift+k".into() });
        assert!(choose(&f, true, Some("shift+k".into())).is_err(), "checked here too, whatever the window sent");
        assert_eq!(load(&f).keys, "meta+shift+k", "a refused one changes nothing");
        choose(&f, true, None).unwrap();
        assert_eq!(load(&f), default);
        for bad in ["{", "[]", r#"{"on": 1, "keys": 5}"#, r#"{"keys": "k"}"#] {
            std::fs::write(&f, bad).unwrap();
            assert_eq!(load(&f), default, "{bad}");
        }
        std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
    }

    /// What each key types plain and with Shift, as macOS has it for these keyboards; "~": nothing, or an accent that waits.
    type Keyboard = [&'static str; 2];
    const ENGLISH: Keyboard = ["asdfhgzxcv§bqweryt123465=97-80]ou[ip~lj'k;\\,/nm.~~`", "ASDFHGZXCV±BQWERYT!@#$^%+(&_*)}OU{IP~LJ\"K:|<?NM>~~~"];
    const FRENCH: Keyboard = ["qsdfhgwxcv@bazeryt&é\"'§(-çè)!à$ou~ip~ljùkm~;=n,:~~<", "QSDFHGWXCV#BAZERYT123465_97°80*OU~IP~LJ%KM£.+N?/~~>"];   // also ABC-AZERTY and Belgian
    const FRENCH_PC: Keyboard = ["qsdfhgwxcv²bazeryt&é\"'-(=çè)_à$ou~ip~ljùkm*;!n,:~~<", "QSDFHGWXCV>BAZERYT123465+97°80£OU~IP~LJ%KMμ.§N?/~~>"];
    const GERMAN: Keyboard = ["asdfhgyxcv~bqwerzt123465~97ß80+ouüip~ljäkö#,-nm.~~<", "ASDFHGYXCV°BQWERZT!\"§$&%~)/?(=*OUÜIP~LJÄKÖ';_NM:~~>"];
    const SERBIAN: Keyboard = ["асдфхгѕџцв§бљњерзт123465+97’80ђоушип~лјћкчж,-нм.~~<", "АСДФХГЅЏЦВ±БЉЊЕРЗТ!”#$&%*)/?(=ЂОУШИП~ЛЈЋКЧЖ;_НМ:~~>"];
    const SERBIAN_LATIN: Keyboard = ["asdfhgzxcv“bqweryt123465+97/80đoušip~ljćkčž,-nm.~~<", "ASDFHGZXCV”BQWERYT!\"#$&%*)'?(=ĐOUŠIP~LJĆKČŽ;_NM:~~>"];
    const RUSSIAN: Keyboard = ["фыварпячсм>ийцукне123465=97-80ъщгхшз~доэлжёб/тью~~]", "ФЫВАРПЯЧСМ<ИЙЦУКНЕ!\"№%,:+(._;)ЪЩГХШЗ~ДОЭЛЖЁБ?ТЬЮ~~["];

    fn types(k: Keyboard) -> impl Fn(u16, bool, bool) -> String {
        move |code, shift, _| k[usize::from(shift)].chars().nth(code.into()).filter(|c| *c != '~').map(String::from).unwrap_or_default()
    }

    #[test]
    fn the_keys_are_the_ones_the_user_presses_for_them_on_this_keyboard() {
        // what is registered, by the place on a US keyboard, and what is shown
        let on = |k: Keyboard, keys: &str| place(keys, types(k)).map(|p| (p.keys, p.shown));
        let same = |keys: &str| Some((keys.to_string(), keys.to_string()));
        let is = |keys: &str, shown: &str| Some((keys.to_string(), shown.to_string()));
        for k in [ENGLISH, GERMAN, SERBIAN, SERBIAN_LATIN] {
            assert_eq!(on(k, DEFAULT), same(DEFAULT));
        }
        // "." is Shift and the key where a US keyboard has ","; the key of a US "." types ":" there
        for k in [FRENCH, FRENCH_PC] {
            assert_eq!(on(k, DEFAULT), is("ctrl+alt+shift+,", "ctrl+alt+shift+."));
            assert_eq!(on(k, "ctrl+alt+1"), is("ctrl+alt+shift+1", "ctrl+alt+shift+1"), "digits too");
            assert_eq!(on(k, "meta+shift+a"), is("meta+shift+q", "meta+shift+a"));
            assert_eq!(on(k, "ctrl+alt+["), None, "no key types it: not another one in its place");
        }
        assert_eq!(on(GERMAN, "ctrl+alt+z"), is("ctrl+alt+y", "ctrl+alt+z"));
        assert_eq!(on(GERMAN, "ctrl+alt+`"), None, "an accent that waits for a letter");
        assert_eq!(on(SERBIAN_LATIN, "ctrl+alt+/"), is("ctrl+alt+-", "ctrl+alt+/"));
        // no Latin letters: they count by their place on a US keyboard, as macOS itself does it; a sign that is there by its own
        assert_eq!(on(SERBIAN, "ctrl+alt+k"), same("ctrl+alt+k"));
        assert_eq!(on(RUSSIAN, "ctrl+alt+k"), same("ctrl+alt+k"));
        assert_eq!(on(RUSSIAN, DEFAULT), is("ctrl+alt+shift+7", "ctrl+alt+shift+."));
        // other keys while Command is held: "Dvorak - QWERTY ⌘", and Cyrillic, where nothing is guessed
        const DVORAK: Keyboard = ["aoeudi;qjk§x',.pfy123465]97[80=rg/cl~nh-ts\\wzbmv~~`", "AOEUDI:QJK±X\"<>PFY!@#$^%}(&{*)+RG?CL~NH_TS|WZBMV~~~"];
        let two = |k: Keyboard, with: Keyboard, keys: &str| place(keys, |n, s, cmd| types(if cmd { with } else { k })(n, s, cmd)).map(|p| (p.keys, p.shown));
        assert_eq!(two(DVORAK, ENGLISH, "meta+shift+u"), same("meta+shift+u"));
        assert_eq!(two(DVORAK, ENGLISH, "ctrl+alt+u"), is("ctrl+alt+f", "ctrl+alt+u"));
        assert_eq!((two(RUSSIAN, ENGLISH, "meta+ctrl+k"), two(RUSSIAN, RUSSIAN, "meta+ctrl+k")), (same("meta+ctrl+k"), None));
        // the key of "ı" types "I" with Shift, and the key of "i" types "İ"
        const TURKISH: Keyboard = ["asdfhgzxcv<bqweryt123465.97*80üoğuıp~ljikş,ö.nmç~~\"", "ASDFHGZXCV>BQWERYT!'^+&%:)/?(=ÜOĞUIP~LJİKŞ;Ö:NMÇ~~é"];
        assert_eq!(on(TURKISH, "ctrl+alt+shift+i"), same("ctrl+alt+shift+i"));
        assert_eq!(on(TURKISH, "ctrl+alt+i"), is("ctrl+alt+'", "ctrl+alt+i"));
        // a key with a name is at one place everywhere; a key that a US keyboard does not have cannot be registered
        assert_eq!(on(FRENCH, "ctrl+ArrowUp"), same("ctrl+ArrowUp"));
        assert_eq!(on(FRENCH, "ctrl+alt+@"), None);
        assert_eq!(place(DEFAULT, |_, _, _| String::new()), None, "a keyboard that says nothing");
    }

    #[test]
    fn another_keyboard_layout_moves_the_keys() {
        let (mut f, mut has) = (Fake::default(), None);
        let c = Choice { on: true, keys: DEFAULT.into() };
        let mut to = |k: Keyboard, c: &Choice, used| (look(&mut f, &mut has, c, place(&c.keys, types(k)).as_ref(), used, false), std::mem::take(&mut f.log));
        let no: Vec<String> = vec![];
        assert_eq!(to(ENGLISH, &c, true), (Now::Works, vec!["+ctrl+alt+.".into()]));
        assert_eq!(to(GERMAN, &c, true), (Now::Works, no.clone()), "the same place");
        assert_eq!(to(FRENCH, &c, true), (Now::Works, vec!["-ctrl+alt+.".into(), "+ctrl+alt+shift+,".into()]));
        let sign = Choice { keys: "ctrl+alt+[".into(), ..c.clone() };
        assert_eq!(to(FRENCH, &sign, true), (Now::Failed, vec!["-ctrl+alt+shift+,".into()]), "and none is left behind");
        assert_eq!(to(FRENCH, &sign, false), (Now::Failed, no.clone()), "known before an agent works");
        assert_eq!(to(FRENCH, &Choice { on: false, ..sign.clone() }, true), (Now::Idle, no.clone()), "turned off");
        assert_eq!(to(ENGLISH, &sign, true), (Now::Works, vec!["+ctrl+alt+[".into()]));
        // just after a change it is not sure yet what the keyboard types
        assert_eq!((promised(Now::Works, true), promised(Now::Works, false), promised(Now::Taken, true)), (Now::Idle, Now::Works, Now::Taken));
    }

    #[test]
    fn a_call_that_was_overtaken_changes_nothing() {
        let (last, mut got) = (Mutex::new(0), vec![]);
        for n in [5_000, 5_002, 5_001, 5_002, 5_003] {
            in_order(&last, n, || got.push(n));
        }
        assert_eq!(got, [5_000, 5_002, 5_003]);
        in_order(&last, 10_000_000, || got.push(1));
        in_order(&last, 9_000_000, || got.push(2));
        assert_eq!(got[3..], [1, 2], "the clock was put back: no call comes that late");
    }

    #[test]
    fn a_choice_that_could_not_be_saved_is_saved_the_next_time() {
        let f = tmp("again");
        let dir = f.parent().unwrap().to_path_buf();
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::write(&dir, "in the way").unwrap();
        assert!(choose(&f, false, Some("ctrl+F6".into())).is_err());
        std::fs::remove_file(&dir).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        choose(&f, false, Some("ctrl+F6".into())).unwrap();
        assert_eq!(load(&f), Choice { on: false, keys: "ctrl+F6".into() });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_page_can_register_keys() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        for f in std::fs::read_dir(dir).unwrap() {
            assert!(!std::fs::read_to_string(f.unwrap().path()).unwrap().contains("global-shortcut"));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn every_key_that_fits_has_a_number_and_a_name_for_the_system() {
        use tauri_plugin_global_shortcut::Shortcut;
        let codes = [0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16, 6];
        for (c, n) in ('a'..='z').zip(codes) {
            assert_eq!(code(&c.to_string()), Some(n), "{c}");
        }
        let signs = US.chars().filter(|c| *c != '\0').map(String::from);
        let names = ["Enter", "Escape", "Space", "Tab", "Backspace", "Delete", "Home", "End", "PageUp", "PageDown", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"];
        for key in signs.chain(names.map(String::from)).chain((1..=20).map(|n| format!("F{n}"))) {
            let keys = format!("ctrl+alt+{key}");
            assert!(fit(&keys) && code(&key).is_some(), "{keys}");
            accelerator(&keys).unwrap().parse::<Shortcut>().unwrap_or_else(|e| panic!("{keys}: {e}"));
        }
        assert_eq!((code("F21"), code("ü")), (None, None));
        assert_eq!((code("1"), code("."), code("`"), code("Delete"), code("F20")), (Some(18), Some(47), Some(50), Some(117), Some(90)));
        assert_eq!(system::bits(DEFAULT), 4096 + 2048);
    }

    /// Every layout of this Mac, read without choosing it: what is registered types the chosen character, pressed as it is shown.
    #[cfg(target_os = "macos")]
    #[test]
    fn on_every_layout_the_keys_are_the_chosen_ones_or_none() {
        use crate::desk::mac::ax;
        let Some(all) = ax::installed("desk::hotkey::tests::on_every_layout_the_keys_are_the_chosen_ones_or_none") else { return };
        let (mut right, mut by_place, mut none) = (0, 0, 0);
        for (id, l, source) in &all {
            let latin = (0..51).any(|n| matches!(l.types(n, false, false).as_bytes(), [c] if c.is_ascii_alphabetic()));
            for (mods, c) in ["ctrl+alt", "meta+ctrl", "meta+alt", "meta+shift", "ctrl+alt+shift"].iter().flat_map(|m| US.chars().filter(|c| *c != '\0').map(move |c| (m, c))) {
                let Some(p) = place(&format!("{mods}+{c}"), |n, shift, cmd| l.types(n, shift, cmd).into()) else { none += 1; continue };
                let key = p.keys.rsplit_once('+').unwrap().1;
                let held = |m: &str, flag: u64| if p.shown.split('+').any(|x| x == m) { flag } else { 0 };
                // the character of a key is the one without ⌃ and ⌥. With a chosen ⇧: the plain one ("⇧ and the key of 1"), or
                // the one that only ⇧ types; a letter is the key that types its capital with ⇧, when there is one
                let out = |flags| ax::comes_out(source, code(key).unwrap() as u16, held("meta", ax::CMD) | flags);
                let comes = |flags| out(flags) == c.to_string();
                let capital = mods.contains("shift") && c.is_ascii_alphabetic() && out(ax::SHIFT) == c.to_ascii_uppercase().to_string();
                if capital || comes(held("shift", ax::SHIFT)) || (mods.contains("shift") && comes(0)) {
                    right += 1;
                } else {
                    assert!(!latin && !mods.contains("meta") && key == c.to_string(), "{id} {mods}+{c}: {p:?}");
                    by_place += 1;
                }
            }
        }
        println!("{} layouts: {right} right, {by_place} by the place on a US keyboard, {none} do not work", all.len());
        assert!(all.len() > 100 && right > 10 * none);
    }

    /// With F20 and all four modifiers, which no keyboard here can press; nothing else is registered.
    #[cfg(target_os = "macos")]
    #[test]
    fn live_keys_somebody_has_alone_are_not_free() {
        if !std::env::var("PRACTORUM_LIVE_MAC").is_ok_and(|v| v == "1") {
            return;
        }
        let (key, all) = (code("F20").unwrap(), system::bits("ctrl+alt+shift+meta+F20"));
        assert!(system::free(key, all) && system::free(key, all), "asking leaves nothing behind");
        let held = system::hold(key, all).unwrap();
        assert!(!system::free(key, all));
        system::let_go(held);
        assert!(system::free(key, all));
    }
}
