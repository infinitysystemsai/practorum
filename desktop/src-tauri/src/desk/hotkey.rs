// The keys that stop every agent in the user's apps, from any app. They are registered with the system only while a chat has
// computer use on or an agent has an app. The choice comes from Settings → Shortcuts and is kept in the state folder, so it
// counts before a window has loaded. macOS only: elsewhere no key is registered.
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
}

static CHOICE: Mutex<Option<Choice>> = Mutex::new(None);
static PAUSED: Mutex<Option<Instant>> = Mutex::new(None);
static NOW: Mutex<Now> = Mutex::new(Now::Idle);
static WAKE: OnceLock<Sender<()>> = OnceLock::new();

/// Keys that can be registered for every app: with Control, Option or Command, and a key the system can name.
fn fit(keys: &str) -> bool {
    let Some((mods, key)) = keys.rsplit_once('+') else { return false };
    let has = |m: &str| mods.split('+').any(|x| x == m);
    // Option with a letter or sign types a character, another one on each keyboard
    let types = key.chars().count() == 1 && has("alt") && !has("ctrl");
    (has("ctrl") || has("alt") || has("meta")) && !types && accelerator(keys).is_some()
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

/// The system takes a key by its place. `typed`: the number of the key that types this character on the user's keyboard.
fn by_place(keys: &str, typed: impl Fn(&str) -> Option<u16>) -> String {
    let Some((mods, key)) = keys.rsplit_once('+').filter(|k| k.1.chars().count() == 1) else { return keys.into() };
    let place = typed(key).and_then(|n| US.chars().nth(n.into())).filter(|c| *c != '\0');
    format!("{mods}+{}", place.map_or(key.into(), String::from))
}

fn wanted(c: &Choice, used: bool, paused: bool) -> Option<String> {
    (c.on && used && !paused).then(|| c.keys.clone())
}

/// The keys in the system; a fake in the tests.
trait System {
    fn add(&mut self, keys: &str) -> Now;
    fn remove(&mut self, keys: &str);
}

/// Makes what is registered (`has`) what is wanted.
fn settle(system: &mut impl System, has: &mut Option<String>, want: Option<String>) -> Now {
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

fn wake() {
    if let Some(w) = WAKE.get() {
        let _ = w.send(());
    }
}

fn choose(file: &Path, on: bool, keys: Option<String>) -> Result<(), String> {
    let next = Choice { on, keys: keys.unwrap_or_else(|| DEFAULT.into()) };
    if !fit(&next.keys) {
        return Err("These keys cannot stop the agents from any app. Use Control, Option or Command with a key".into());
    }
    if lock(&CHOICE).replace(next.clone()).as_ref() == Some(&next) {
        return Ok(());
    }
    wake();
    crate::permissions::write_json(file, &json!({ "on": next.on, "keys": next.keys }))
}

// ---------- commands ----------

/// Settings → Shortcuts changed. `keys`: None for the default.
#[tauri::command(async)]
pub fn set_stop_keys(on: bool, keys: Option<String>) -> Result<(), String> {
    choice();   // what is in the file, so an unchanged choice is not written again
    choose(&file(), on, keys)
}

/// A shortcut is being recorded in Settings, or no longer.
#[tauri::command(async)]
pub fn pause_stop_keys(on: bool) {
    *lock(&PAUSED) = on.then(Instant::now);
    wake();
}

/// The keys, and whether they stop the agents from any app now: `{keys, now}`, with now "works", "taken", "failed" or "idle".
#[tauri::command(async)]
pub fn stop_keys() -> Value {
    let now = match *lock(&NOW) {
        Now::Idle => "idle",
        Now::Works => "works",
        Now::Taken => "taken",
        Now::Failed => "failed",
    };
    json!({ "keys": choice().keys, "now": now })
}

// ---------- the system ----------

#[cfg(target_os = "macos")]
pub use system::start;

#[cfg(target_os = "macos")]
mod system {
    use std::ffi::c_void;
    use std::sync::mpsc::channel;

    use tauri::{AppHandle, Emitter as _, Listener as _, Manager as _, Wry};
    use tauri_plugin_global_shortcut::{Builder, GlobalShortcut, ShortcutState};

    use super::*;
    use crate::desk::mac::ax::key_code;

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
    /// shortcut: an app that takes them for itself after us is not seen until the keys are registered again.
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

    impl System for Mac {
        fn add(&mut self, keys: &str) -> Now {
            let keys = by_place(keys, key_code);
            let Some((code, name)) = keys.rsplit_once('+').and_then(|k| code(k.1)).zip(accelerator(&keys)) else { return Now::Failed };
            let mods = bits(&keys);
            self.on_main(move |g| match free(code, mods) {
                false => Now::Taken,
                true if g.register(name.as_str()).is_ok() => Now::Works,
                true => Now::Failed,
            }).unwrap_or(Now::Failed)
        }
        fn remove(&mut self, _: &str) {
            // all: the keyboard may have changed since, and with it the place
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
                let now = settle(&mut mac, &mut has, wanted(&choice(), crate::desk::in_use(), paused()));
                if std::mem::replace(&mut *lock(&NOW), now) != now {
                    let _ = app.emit("stop-keys-changed", ());
                }
                // the end of a pause that nobody ended, and keys another app had
                let again = if paused() { 1 } else if now == Now::Taken { 5 } else { 3600 };
                let _ = woken.recv_timeout(Duration::from_secs(again));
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

    #[test]
    fn the_keys_need_control_option_or_command_and_a_key_with_a_name() {
        for ok in [DEFAULT, "meta+shift+k", "ctrl+Space", "alt+F5", "alt+shift+ArrowUp", "ctrl+alt+shift+meta+k", "meta+,"] {
            assert!(fit(ok), "{ok}");
        }
        // Shift alone, nothing, what types a character, and what is no key
        for bad in ["", ".", "k", "F5", "shift+k", "shift+F5", "alt+k", "meta+alt+k", "alt+.", "ctrl+", "ctrl+alt++", "ctrl+ü", "ctrl+Dead", "hyper+k", "ctrl+k+j", "ctrl+alt"] {
            assert!(!fit(bad), "{bad}");
        }
    }

    #[derive(Default)]
    struct Fake {
        says: Vec<Now>,
        log: Vec<String>,
    }

    impl System for Fake {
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
        let mut step = |c: &Choice, used, paused| (settle(&mut f, &mut has, wanted(c, used, paused)), std::mem::take(&mut f.log));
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

    #[test]
    fn the_key_is_the_one_that_types_the_character_on_this_keyboard() {
        // on a German or Serbian keyboard z and y change places
        assert_eq!(by_place("ctrl+z", |_| Some(16)), "ctrl+y");
        assert_eq!(by_place("ctrl+alt+.", |_| Some(47)), "ctrl+alt+.");
        assert_eq!(by_place("ctrl+alt+.", |_| None), "ctrl+alt+.", "no key types it there");
        assert_eq!(by_place("ctrl+`", |_| Some(10)), "ctrl+`", "a key a US keyboard does not have");
        assert_eq!(by_place("ctrl+ArrowUp", |_| Some(0)), "ctrl+ArrowUp");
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
        for c in 'a'..='z' {
            assert_eq!(code(&c.to_string()), crate::desk::mac::us_key(&c.to_string()).map(u32::from), "{c}");
        }
        let signs = US.chars().filter(|c| *c != '\0').map(String::from);
        let names = ["Enter", "Escape", "Space", "Tab", "Backspace", "Delete", "Home", "End", "PageUp", "PageDown", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"];
        for key in signs.chain(names.map(String::from)).chain((1..=20).map(|n| format!("F{n}"))) {
            let keys = format!("ctrl+{key}");
            assert!(fit(&keys) && code(&key).is_some(), "{keys}");
            accelerator(&keys).unwrap().parse::<Shortcut>().unwrap_or_else(|e| panic!("{keys}: {e}"));
        }
        assert_eq!((code("F21"), code("ü")), (None, None));
        assert_eq!((code("1"), code("."), code("`"), code("Delete"), code("F20")), (Some(18), Some(47), Some(50), Some(117), Some(90)));
        assert_eq!(system::bits(DEFAULT), 4096 + 2048);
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
