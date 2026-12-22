// The plain types an app driver and the gate share.

use std::time::{Duration, Instant};

use super::system::System;

#[derive(Clone, Debug, PartialEq)]
pub struct AppId {
    pub name: String,
    pub id: String,
    pub pid: i32,
    pub started: u64,
}

/// What a driver saw of one window: the picture, its controls, and whether another window covers it.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub jpeg: Vec<u8>,
    /// How many pixels of the picture one point of the window is; 1 when it was not made smaller (`picture_width`). The driver
    /// gives and takes all places in points of the window: only the session counts in the picture.
    pub scale: f64,
    pub controls: Vec<Control>,
    pub covered: bool,
    /// Not every control of the window is listed here: there are too many, or not all of it could be read.
    pub left_out: bool,
    /// The web page in it shows nothing of itself: it loaded while the window was covered.
    pub no_page: bool,
    /// Why there is no picture, in a few words; `jpeg` is empty then. The controls still work; a click at a
    /// point is refused until a look has a picture again.
    pub no_picture: Option<String>,
}

/// The longest side of a picture, and how many squares of 28 by 28 pixels it has at most. A larger one is made smaller on its
/// way to some models and nobody tells them, so the points they name would be other places. These are the smallest limits of
/// the agent programs and the services behind them, as of December 2026.
const LONG_SIDE: u32 = 1568;
const SQUARES: u32 = 1568;

/// How many pixels wide the picture of a window of this size is: as wide as the window, or as much smaller as it must be. The
/// height goes with it, rounded either way.
pub fn picture_width(w: f64, h: f64) -> u32 {
    let tall = |n: u32| (h * f64::from(n) / w).ceil() as u32;
    let fits = |n: u32| tall(n) <= LONG_SIDE && n.div_ceil(28) * tall(n).div_ceil(28) <= SQUARES;
    (1..=(w as u32).min(LONG_SIDE)).rev().find(|n| fits(*n)).unwrap_or(1)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Done,
    NoVisibleChange,
    NotKnown,
    /// The same, with what the driver knows about it: "the app may not have noticed".
    #[cfg_attr(target_os = "macos", allow(dead_code))]   // the driver for macOS has nothing to add
    NotKnownBecause(&'static str),
    /// Only for `Open`: it has a window already, and nothing was done.
    AlreadyOpen,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    LookAgain,
    NeedsMouse(String),
    Minimized,
    Permission(&'static str),
    /// Nothing was done.
    Other(String),
    /// It began and could not go on: all, a part or nothing of it was done. The numbers: how many characters of how many were typed.
    Partly(String, Option<(usize, usize)>),
}

impl Fail {
    /// What an act that has begun says. `typed`: see `Partly`.
    pub fn began(self, typed: Option<(usize, usize)>) -> Fail {
        match self {
            Fail::Other(why) => Fail::Partly(why, typed),
            Fail::LookAgain if typed.is_some_and(|t| t.0 > 0) => Fail::Partly("the app changed".into(), typed),
            f => f,
        }
    }
}

/// What an act would hit: judged for risk, shown to the user, and checked again by `act`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    /// None: not known.
    pub control: Option<Control>,
    /// A press or a click: everything between the point and `control`, from the inside out, and the named things inside
    /// `control`. Space and Return outside a text field: the same for what has the focus; Return: also what is inside
    /// `default`. Nothing from inside a password field.
    pub under: Vec<Control>,
    /// A key or typed text: the button Return presses in that window.
    pub default: Option<Control>,
    /// The text of the sheet or dialog the control is in, or that is open in the window; "" when there is none. An open
    /// dialog that shows no text says NO_DIALOG_TEXT.
    pub dialog: String,
    /// The window was not read whole, it has too much in it or a part did not answer: something may be open in it that is
    /// not known here.
    pub partial: bool,
    /// Something that is pressed, or that is in it, did not say its whole name.
    pub unsaid: bool,
}

pub const NO_DIALOG_TEXT: &str = "(an open dialog that shows no text)";

impl Target {
    /// Still the same target. A control may move; its id stands for one element of one process.
    pub fn holds(&self, now: &Target) -> bool {
        let same = |a: &Option<Control>, b: &Option<Control>| match (a, b) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        self.dialog == now.dialog
            // else less is known than when it was judged
            && (self.partial || !now.partial)
            && (self.unsaid || !now.unsaid)
            && same(&self.control, &now.control)
            && same(&self.default, &now.default)
            && self.under.len() == now.under.len()
            && self.under.iter().zip(&now.under).all(|(a, b)| a.same(b))
    }
}

/// Whether a click surely went to this app, which came to the front in the place of `before`. `there`: the processes whose
/// windows can take a click at that place now, the top one first. Is `before` one of them, the click was for it, and the app
/// came over it later.
pub fn went_to(sys: System, there: &[i32], app: &AppId, before: Option<&AppId>) -> bool {
    // the desktop belongs to the app for files and may be in no list of windows, so `there` does not name that app for it;
    // on Linux also a script without an id may draw it
    let desktop = |b: &AppId| sys.files(&b.id) || (sys != System::Mac && b.id.is_empty());
    let sure = before.is_some_and(|b| !there.contains(&b.pid) && !desktop(b));
    sure && there.first() == Some(&app.pid)
}

/// How far from its place, in points, the pointer counts as moved by the user.
pub const MOUSE_MOVED: f64 = 10.0;

/// Whether the pointer is where it was left. Not known: no.
pub fn stayed(left: Option<(f64, f64)>, now: Option<(f64, f64)>) -> bool {
    left.zip(now).is_some_and(|(a, b)| (a.0 - b.0).hypot(a.1 - b.1) <= MOUSE_MOVED)
}

/// Before each thing an act does that began at `since`: the screen is not locked and the user did not take over. `left`:
/// where the pointer must still be in front mode, where our own events count as input too.
pub fn undisturbed(d: &dyn Driver, app: &AppId, front_mode: bool, left: Option<(f64, f64)>, since: Instant) -> Result<(), Fail> {
    let why = if d.locked() {
        "the screen was locked"
    } else if front_mode && !stayed(left, d.pointer()) {
        "the user moved the mouse"
    } else if !front_mode && d.idle_in(app).is_some_and(|t| t < since.elapsed()) {
        "the user started to use the app"
    } else {
        return Ok(());
    };
    Err(Fail::Other(why.into()))
}

/// What a driver can do on this computer, as it is now.
#[derive(Clone, Debug, PartialEq)]
pub struct About {
    /// False: nobody is asked and nothing is tried, the agent is told what is `missing`. Without a picture but with controls
    /// it is true, see `Seen::no_picture`.
    pub look: bool,
    /// The same for every act.
    pub act: bool,
    /// Whether an agent can get the mouse at all.
    pub mouse: bool,
    /// What the user must do first, in plain words for the agent, each a whole sentence.
    pub missing: Vec<String>,
}

impl About {
    /// Why it does not work.
    pub fn why(&self) -> String {
        if self.missing.is_empty() { "This does not work on this computer now.".into() } else { self.missing.join(" ") }
    }
}

pub trait Driver: Send + Sync {
    /// What has an id is said in system.rs; when it is not sure, the id is "". Names cannot hold back all of it, so on Windows
    /// the driver must: a window of the class `ConsoleWindowClass` has no id, whatever program it belongs to, and of
    /// explorer.exe only a window that shows a real folder of files counts (the Control Panel has the same class).
    fn resolve(&self, name: &str) -> Option<AppId>;
    /// The copies of an app that run, by its bundle id, each with the title of its top window on the screen. None: it has no
    /// window there.
    fn copies(&self, id: &str) -> Vec<(AppId, Option<String>)>;
    /// The programs with a window on the screen, of those that are `mine`: also one that the system lists as no app.
    fn windows_of(&self, _mine: &dyn Fn(i32) -> bool) -> Vec<AppId> {
        vec![]
    }
    /// None: not known. On Wayland nobody tells which app is in front, but an app's own window says whether it is "active": the
    /// driver gives the agent's app while it says so, or the focus guard would not see that an act brought it forward.
    fn front(&self) -> Option<AppId>;
    /// The ids in it are valid until the next `see` of this app.
    fn see(&self, app: &AppId) -> Result<Seen, Fail>;
    /// `see` for a chat. Wayland: the picture is of the window the user chose for this chat, and of none other.
    fn see_in(&self, _chat: &str, app: &AppId) -> Result<Seen, Fail> {
        self.see(app)
    }
    /// What this act would hit now: the control with that id, the control at the point, or the focused control.
    fn target(&self, app: &AppId, act: &Act) -> Result<Target, Fail>;
    /// After `target`, outside front mode: NeedsMouse when the driver saw then that the act cannot be done in the background, so
    /// that nobody is asked about it for nothing.
    fn background(&self, _app: &AppId) -> Result<(), Fail> {
        Ok(())
    }
    /// Finds the target again first; when it no longer holds, LookAgain, and nothing is done. Every file in a file manager, also
    /// in icon view, is an `AXRow` or `AXCell`. A press on one only selects it, so it is judged as harmless; where the app would
    /// open it instead, the driver says `NeedsMouse`.
    fn act(&self, app: &AppId, act: &Act, target: &Target, front_mode: bool) -> Result<Outcome, Fail>;
    /// A question waits: nothing may still point at an app.
    fn asks(&self) {}
    /// The session ended: an act still typing stops, and what was switched on in the app to read it is put back.
    fn release(&self, app: &AppId);
    /// Wayland: an app has a picture only once the user shares its window, see `choose_window`. Whether they do for this chat. None: not so here.
    fn shares(&self, _chat: &str, _id: &str) -> Option<bool> {
        None
    }
    /// Opens the picker of the desktop for a chat and waits for the user; gives a picture of what they chose. Only by a click of the
    /// user. `most`: how many pixels one point is on the sharpest monitor.
    fn choose_window(&self, _chat: &str, _id: &str, _most: f64) -> Result<Vec<u8>, String> {
        Err("On this desktop no window has to be chosen.".into())
    }
    /// Ends what is shared for a chat or all (None). Waits for nobody.
    fn stop_sharing(&self, _chat: Option<&str>) {}
    /// The app quits: what was switched on outside it is put back.
    fn quit(&self) {}
    fn activate(&self, app: &AppId) -> Result<(), Fail>;
    /// None: the app is not in front; else the time since the user's last input. In front, input time unknown: Some(ZERO).
    fn idle_in(&self, app: &AppId) -> Option<Duration>;
    /// The time since the user's last input anywhere. Not known: ZERO.
    fn idle(&self) -> Duration;
    /// The time since the user's last click, when it went to a window of this app. `before`: the app that was in front then.
    /// None: it went somewhere else, or that is not known.
    fn clicked(&self, app: &AppId, before: Option<&AppId>) -> Option<Duration>;
    /// Where the user's pointer is on the screen. None: not known.
    fn pointer(&self) -> Option<(f64, f64)>;
    /// Not known: true.
    fn locked(&self) -> bool;
    /// Must be quick: each request asks it, some more than once.
    fn about(&self) -> About;
    /// The app shows web pages in a window that takes no keys in the background: a browser, or an app built like one. Not
    /// known: true. Only asked on Windows, and not for the browsers `System` knows.
    fn is_web(&self, app: &AppId) -> bool;
    /// Front mode: the keys of the user could not be heard while an agent typed, so a single one may have gone into its text.
    /// Since this was last asked.
    fn keys_unheard(&self) -> bool {
        false
    }
}

/// A driver for tests: records the acts, answers from what the test scripted. Touches no real app.
#[cfg(test)]
pub mod fake {
    use std::collections::{HashMap, VecDeque};
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct State {
        apps: Vec<AppId>,
        shown: Vec<AppId>,
        windows: HashMap<i32, String>,
        seen: HashMap<String, Seen>,
        front: Option<AppId>,
        /// The system refuses to bring an app to the front.
        front_locked: bool,
        idle: Option<Duration>,
        locked: bool,
        results: VecDeque<Result<Outcome, Fail>>,
        acts: Vec<(AppId, Act, bool)>,
        shared: Vec<(String, String)>,
        activated: Vec<AppId>,
        target: Target,
        released: Vec<AppId>,
        asked: usize,
        clicked: Option<(Duration, Vec<i32>)>,
        pointer: Option<Option<(f64, f64)>>,
        hooks: Vec<Hook>,
        about: Option<About>,
        web: bool,
        refused: Option<Fail>,
        unheard: bool,
    }

    type Hook = (&'static str, Box<dyn FnOnce(&FakeDriver) + Send>);

    #[derive(Default)]
    pub struct FakeDriver(Mutex<State>);

    impl FakeDriver {
        fn st(&self) -> std::sync::MutexGuard<'_, State> {
            self.0.lock().unwrap()
        }
        /// Do `f` when the next `call` ("front", "see", "target", "release") starts, or just before an "act" is done or a
        /// "character" typed: what happens in the world meanwhile.
        pub fn on(&self, call: &'static str, f: impl FnOnce(&FakeDriver) + Send + 'static) {
            self.st().hooks.push((call, Box::new(f)));
        }
        fn starts(&self, call: &str) {
            let mut st = self.st();
            let Some(i) = st.hooks.iter().position(|h| h.0 == call) else { return };
            let f = st.hooks.remove(i).1;
            drop(st);
            f(self);
        }
        /// The user clicked this long ago, where these apps have a window now, the top one first.
        pub fn set_clicked(&self, ago: Duration, there: &[AppId]) {
            self.st().clicked = Some((ago, there.iter().map(|a| a.pid).collect()));
        }
        /// Not set: at (0, 0). None: not known.
        pub fn set_pointer(&self, at: Option<(f64, f64)>) {
            self.st().pointer = Some(at);
        }
        /// The app ended and runs again as `now`, or does not run any more.
        pub fn set_app(&self, now: AppId) {
            let mut st = self.st();
            st.apps.retain(|a| a.id != now.id);
            st.apps.push(now);
        }
        /// One more copy, which `resolve` finds first.
        pub fn add_app(&self, app: AppId) {
            self.st().apps.insert(0, app);
        }
        /// The windows there are, also of what `resolve` does not find.
        pub fn set_shown(&self, apps: &[AppId]) {
            self.st().shown = apps.to_vec();
        }
        pub fn set_window(&self, app: &AppId, title: &str) {
            self.st().windows.insert(app.pid, title.into());
        }
        /// An app `resolve` finds by its name or bundle id.
        pub fn with_app(self, app: AppId) -> Self {
            self.st().apps.push(app);
            self
        }
        pub fn set_seen(&self, app: &AppId, seen: Seen) {
            self.st().seen.insert(app.id.to_lowercase(), seen);
        }
        pub fn set_front(&self, app: Option<AppId>) {
            self.st().front = app;
        }
        pub fn set_idle(&self, idle: Option<Duration>) {
            self.st().idle = idle;
        }
        pub fn lock_front(&self) {
            self.st().front_locked = true;
        }
        /// Not set: it can do all, and nothing is missing.
        pub fn set_about(&self, about: About) {
            self.st().about = Some(about);
        }
        pub fn set_unheard(&self) {
            self.st().unheard = true;
        }
        pub fn set_web(&self, web: bool) {
            self.st().web = web;
        }
        /// What `background` says of every act.
        pub fn set_refused(&self, f: Fail) {
            self.st().refused = Some(f);
        }
        pub fn set_locked(&self, locked: bool) {
            self.st().locked = locked;
        }
        /// What a click, typing or a key hits, and the open dialog for every act. An id is looked up in what was seen.
        pub fn set_target(&self, t: Target) {
            self.st().target = t;
        }
        /// The next `act` answers this; with none queued it answers Done.
        pub fn push_result(&self, r: Result<Outcome, Fail>) {
            self.st().results.push_back(r);
        }
        /// Every act so far: the app, the act, and whether it was in front mode.
        pub fn acts(&self) -> Vec<(AppId, Act, bool)> {
            self.st().acts.clone()
        }
        /// How often it heard of a question.
        pub fn asked(&self) -> usize {
            self.st().asked
        }
        pub fn released(&self) -> Vec<AppId> {
            self.st().released.clone()
        }
        pub fn activated(&self) -> Vec<AppId> {
            self.st().activated.clone()
        }
        /// The windows the user shares: the chat and the id of the app.
        pub fn shared(&self) -> Vec<(String, String)> {
            self.st().shared.clone()
        }
    }

    impl Driver for FakeDriver {
        fn resolve(&self, name: &str) -> Option<AppId> {
            let n = name.to_lowercase();
            self.st().apps.iter().find(|a| a.name.to_lowercase() == n || a.id.to_lowercase() == n).cloned()
        }
        fn copies(&self, id: &str) -> Vec<(AppId, Option<String>)> {
            let st = self.st();
            st.apps.iter().filter(|a| a.pid > 0 && a.id.eq_ignore_ascii_case(id)).map(|a| (a.clone(), st.windows.get(&a.pid).cloned())).collect()
        }
        fn windows_of(&self, mine: &dyn Fn(i32) -> bool) -> Vec<AppId> {
            let shown = self.st().shown.clone();
            shown.into_iter().filter(|a| mine(a.pid)).collect()
        }
        fn front(&self) -> Option<AppId> {
            self.starts("front");
            self.st().front.clone()
        }
        fn see(&self, app: &AppId) -> Result<Seen, Fail> {
            self.starts("see");
            self.st().seen.get(&app.id.to_lowercase()).cloned().ok_or_else(|| Fail::Other("nothing scripted to see".into()))
        }
        fn target(&self, app: &AppId, act: &Act) -> Result<Target, Fail> {
            self.starts("target");
            let st = self.st();
            let dialog = st.target.dialog.clone();
            match act {
                Act::Press(id) | Act::SetText(id, _) | Act::Scroll(Some(id), ..) => {
                    let seen = st.seen.get(&app.id.to_lowercase());
                    let c = seen.and_then(|s| s.controls.iter().find(|c| c.id == *id)).ok_or(Fail::LookAgain)?;
                    Ok(Target { control: Some(c.clone()), dialog, ..Default::default() })
                }
                Act::Click(..) | Act::Type(_) | Act::Key(_) => Ok(st.target.clone()),
                Act::Scroll(None, ..) | Act::Open => Ok(Target { dialog, ..Default::default() }),
            }
        }
        fn background(&self, _: &AppId) -> Result<(), Fail> {
            self.st().refused.clone().map_or(Ok(()), Err)
        }
        fn act(&self, app: &AppId, act: &Act, target: &Target, front_mode: bool) -> Result<Outcome, Fail> {
            let (left, since) = (self.pointer(), Instant::now());
            if !target.holds(&self.target(app, act)?) {
                return Err(Fail::LookAgain);
            }
            let may = || undisturbed(self, app, front_mode, left, since);
            may()?;
            self.starts("act");
            if let Act::Type(t) = act {
                let n = t.chars().count();
                for i in 0..n {
                    self.starts("character");
                    may().map_err(|f| f.began(Some((i, n))))?;
                }
            }
            let mut st = self.st();
            st.acts.push((app.clone(), act.clone(), front_mode));
            st.results.pop_front().unwrap_or(Ok(Outcome::Done))
        }
        fn asks(&self) {
            self.st().asked += 1;
        }
        fn release(&self, app: &AppId) {
            self.starts("release");
            self.st().released.push(app.clone());
        }
        fn shares(&self, _chat: &str, id: &str) -> Option<bool> {
            Some(self.st().shared.iter().any(|s| s.1 == id))
        }
        fn choose_window(&self, chat: &str, id: &str, _: f64) -> Result<Vec<u8>, String> {
            self.starts("choose");
            self.st().shared.push((chat.into(), id.into()));
            Ok(vec![7])
        }
        fn stop_sharing(&self, chat: Option<&str>) {
            self.st().shared.retain(|s| chat.is_some_and(|c| c != s.0));
        }
        fn activate(&self, app: &AppId) -> Result<(), Fail> {
            let mut st = self.st();
            if st.front_locked {
                return Err(Fail::Other("refused".into()));
            }
            st.activated.push(app.clone());
            st.front = Some(app.clone());
            Ok(())
        }
        fn idle_in(&self, app: &AppId) -> Option<Duration> {
            let st = self.st();
            (st.front.as_ref() == Some(app)).then(|| st.idle.unwrap_or_default())
        }
        fn idle(&self) -> Duration {
            self.st().idle.unwrap_or(Duration::MAX)
        }
        fn clicked(&self, app: &AppId, before: Option<&AppId>) -> Option<Duration> {
            self.st().clicked.as_ref().filter(|c| went_to(System::Mac, &c.1, app, before)).map(|c| c.0)
        }
        fn pointer(&self) -> Option<(f64, f64)> {
            self.st().pointer.unwrap_or(Some((0.0, 0.0)))
        }
        fn locked(&self) -> bool {
            self.st().locked
        }
        fn about(&self) -> About {
            self.st().about.clone().unwrap_or(About { look: true, act: true, mouse: true, missing: vec![] })
        }
        fn is_web(&self, _: &AppId) -> bool {
            self.st().web
        }
        fn keys_unheard(&self) -> bool {
            std::mem::take(&mut self.st().unheard)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub id: String,
    pub role: String,
    pub name: String,
    pub secure: bool,
    pub can_press: bool,
    /// x, y, width, height in points, from the corner of the window.
    pub frame: [f64; 4],
}

impl Control {
    pub fn same(&self, now: &Control) -> bool {
        (&self.id, &self.role, &self.name, self.secure) == (&now.id, &now.role, &now.name, now.secure)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Press(String),
    SetText(String, String),
    /// A point of the window; what the agent names is one of the newest picture, see `Seen::scale`.
    Click(f64, f64),
    Type(String),
    Key(String),
    /// The control to scroll (None: what has the focus), and how many pages.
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
    /// The main key: Command on a Mac, Control elsewhere, where `ctrl` is never set.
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

/// `cmd+Shift+T`, `enter+shift`: modifiers in any place, exactly one key that is a known name or one character. "delete" is
/// the key left of the cursor on a Mac, and the one right of it elsewhere, where the other one is "backspace".
pub fn parse_combo(sys: System, combo: &str) -> Option<Combo> {
    let mac = sys == System::Mac;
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
            "delete" if !mac => "forwarddelete",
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
    Some(Combo { ctrl: mac && mods[0], alt: mods[1], shift: mods[2], cmd: mods[3] || (!mac && mods[0]), key })
}

impl Combo {
    /// As `parse_combo` reads it on `sys`, with the names its keyboard has.
    pub fn written(&self, sys: System) -> String {
        let mac = sys == System::Mac;
        let key = match self.key.as_str() {
            "delete" if !mac => "backspace",
            "forwarddelete" if !mac => "delete",
            k => k,
        };
        let mods = [(self.cmd, if mac { "cmd" } else { "ctrl" }), (self.ctrl, "ctrl"), (self.alt, "alt"), (self.shift, "shift")];
        mods.iter().filter(|m| m.0).map(|m| m.1).chain([key]).collect::<Vec<_>>().join("+")
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeDriver;
    use super::*;

    #[test]
    fn a_picture_is_as_wide_as_its_window_until_it_would_be_made_smaller_on_the_way() {
        for (w, h) in [(1.0, 1.0), (800.0, 600.0), (1440.0, 840.0), (1456.0, 819.0), (1568.0, 784.0), (784.0, 1568.0), (1092.0, 1092.0)] {
            assert_eq!(picture_width(w, h), w as u32, "{w} {h}");
        }
        // what a service makes of these by itself, from its own description
        for (w, h, n) in [(1920.0, 1080.0, 1456), (2560.0, 1440.0, 1456), (3840.0, 2160.0, 1456), (2000.0, 1500.0, 1269), (1075.0, 1520.0, 924)] {
            assert_eq!(picture_width(w, h), n, "{w} {h}");
        }
        assert_eq!((picture_width(5120.0, 100.0), picture_width(0.0, 0.0)), (1568, 1));
    }

    #[test]
    fn a_point_of_a_smaller_picture_is_one_of_the_window() {
        for w in (101..4000).step_by(97) {
            for h in (53..3000).step_by(89) {
                let (w, h) = (f64::from(w) + 0.5, f64::from(h));
                let n = picture_width(w, h);
                let scale = f64::from(n) / w;
                let tall = (h * scale).ceil() as u32;
                assert!(n.max(tall) <= 1568 && n.div_ceil(28) * tall.div_ceil(28) <= 1568, "{w} {h}: {n} {tall}");
                // the last pixel, whichever way the height was rounded, and the middle of each pixel there and back
                let (x, y) = (f64::from(n - 1), (h * scale).round().max(1.0) - 1.0);
                assert!(x / scale < w && y / scale < h, "{w} {h}");
                assert!((x / scale * scale - x).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn the_fake_records_acts_and_answers_what_was_scripted() {
        let a = AppId { name: "Notes".into(), id: "com.apple.Notes".into(), pid: 1, started: 2 };
        let d = FakeDriver::default().with_app(a.clone());
        assert_eq!(d.resolve("notes"), Some(a.clone()));
        assert_eq!(d.resolve("mail"), None);
        assert_eq!(d.idle_in(&a), None);
        d.set_front(Some(a.clone()));
        assert_eq!(d.idle_in(&a), Some(Duration::ZERO), "in front, input time unknown");
        d.set_idle(Some(Duration::from_secs(3)));
        assert_eq!(d.idle_in(&a), Some(Duration::from_secs(3)));
        d.push_result(Err(Fail::LookAgain));
        let none = Target::default();
        assert_eq!(d.act(&a, &Act::Open, &none, false), Err(Fail::LookAgain));
        assert_eq!(d.act(&a, &Act::Type("x".into()), &none, true), Ok(Outcome::Done));
        assert_eq!(d.acts().len(), 2);
        assert!(d.see(&a).is_err());
        d.set_seen(&a, Seen { jpeg: vec![1], scale: 1.0, controls: vec![], covered: false, left_out: false, no_page: false, no_picture: None });
        assert_eq!(d.see(&a).unwrap().jpeg, vec![1]);
        d.set_locked(true);
        assert!(d.locked());
        d.release(&a);
        assert_eq!(d.released(), [a]);
    }

    fn send() -> Control {
        Control { id: "1-2".into(), role: "AXButton".into(), name: "Send".into(), secure: false, can_press: true, frame: [1.0; 4] }
    }

    #[test]
    fn a_target_holds_only_while_it_is_the_same_control_and_dialog() {
        let t = |c: Option<Control>, d: &str| Target { control: c, dialog: d.into(), ..Default::default() };
        let then = t(Some(send()), "Sure?");
        assert!(then.holds(&then.clone()));
        assert!(then.holds(&t(Some(Control { frame: [9.0; 4], ..send() }), "Sure?")), "a moved control is the same one");
        for (now, what) in [
            (t(Some(Control { id: "1-3".into(), ..send() }), "Sure?"), "another element"),
            (t(Some(Control { role: "AXLink".into(), ..send() }), "Sure?"), "another kind"),
            (t(Some(Control { name: "Delete".into(), ..send() }), "Sure?"), "another name"),
            (t(Some(Control { secure: true, ..send() }), "Sure?"), "secure now"),
            (t(None, "Sure?"), "gone"),
            (t(Some(send()), ""), "the dialog closed"),
            (t(Some(send()), "Delete it?"), "another dialog"),
        ] {
            assert!(!then.holds(&now), "{what}");
            assert!(!now.holds(&then), "{what}, the other way");
        }
        assert!(t(None, "").holds(&t(None, "")));
    }

    #[test]
    fn a_target_holds_only_with_the_same_default_button_and_the_same_things_under_the_point() {
        let t = |default: Option<Control>, under: Vec<Control>| Target { default, under, ..Default::default() };
        let other = Control { name: "Cancel".into(), id: "1-9".into(), ..send() };
        let then = t(Some(send()), vec![send(), other.clone()]);
        assert!(then.holds(&then.clone()));
        for now in [t(None, then.under.clone()), t(Some(other.clone()), then.under.clone()), t(Some(send()), vec![]),
                    t(Some(send()), vec![send()]), t(Some(send()), vec![other, send()])] {
            assert!(!then.holds(&now) && !now.holds(&then), "{now:?}");
        }
        // less is known now than when it was judged; more is fine
        let part = Target { partial: true, ..then.clone() };
        let unsaid = Target { unsaid: true, ..then.clone() };
        let both = Target { partial: true, ..unsaid.clone() };
        for one in [&part, &unsaid] {
            assert!(!then.holds(one) && one.holds(&then) && one.holds(one));
            assert!(!one.holds(&both) && both.holds(one));
        }
        assert!(!part.holds(&unsaid) && !unsaid.holds(&part), "a yes for the one is none for the other");
    }

    #[test]
    fn the_fake_acts_only_on_the_target_it_gave() {
        let a = AppId { name: "Notes".into(), id: "com.apple.Notes".into(), pid: 1, started: 2 };
        let d = FakeDriver::default().with_app(a.clone());
        let press = Act::Press("1-2".into());
        assert_eq!(d.target(&a, &press), Err(Fail::LookAgain), "nothing seen yet");
        d.set_seen(&a, Seen { jpeg: vec![], scale: 1.0, controls: vec![send()], covered: false, left_out: false, no_page: false, no_picture: None });
        let t = d.target(&a, &press).unwrap();
        assert_eq!(t.control, Some(send()));
        d.set_target(Target { dialog: "Delete it?".into(), ..Default::default() });
        assert_eq!(d.act(&a, &press, &t, false), Err(Fail::LookAgain), "a dialog opened in between");
        assert!(d.acts().is_empty());
        let t = d.target(&a, &press).unwrap();
        assert_eq!(d.act(&a, &press, &t, false), Ok(Outcome::Done));
    }

    fn combo(c: &str) -> Combo {
        parse_combo(System::Mac, c).unwrap_or_else(|| panic!("{c}"))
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
            assert_eq!(parse_combo(System::Mac, c), None, "{c:?}");
        }
        // only a plain space around "+" is dropped
        assert_eq!(combo(" cmd + a ").key, "a");
        assert_eq!(parse_combo(System::Mac, "cmd+\u{a0}"), None);
        assert_eq!(parse_combo(System::Mac, "cmd\t+a"), None);
    }

    #[test]
    fn combos_that_are_not_one_known_key_do_not_parse() {
        for c in ["", "+", "cmd", "cmd+shift", "a+b", "enter+tab", "banana", "cmd+banana", "ab", "f13"] {
            assert_eq!(parse_combo(System::Mac, c), None, "{c:?}");
        }
    }

    #[test]
    fn elsewhere_control_is_the_main_key_and_delete_is_the_one_right_of_the_cursor() {
        for sys in [System::Windows, System::X11, System::Wayland] {
            let combo = |c: &str| parse_combo(sys, c);
            let s = Combo { cmd: true, ctrl: false, alt: false, shift: false, key: "s".into() };
            for c in ["ctrl+s", "cmd+s", "Control+S", "ctrl+cmd+s"] {
                assert_eq!(combo(c), Some(s.clone()), "{c}");
            }
            let key = |c: &str| combo(c).map(|c| c.key);
            assert_eq!((key("delete"), key("forwarddelete")), (Some("forwarddelete".into()), Some("forwarddelete".into())));
            assert_eq!((key("backspace"), key("shift+delete")), (Some("delete".into()), Some("forwarddelete".into())));
            for c in ["win+r", "super+l", "meta+d"] {
                assert_eq!(combo(c), None, "{c}");
            }
            for (c, shown) in [("cmd+s", "ctrl+s"), ("delete", "delete"), ("backspace", "backspace"), ("shift+cmd+Z", "ctrl+shift+z"), ("Return", "enter")] {
                let w = combo(c).unwrap().written(sys);
                assert_eq!((w.as_str(), combo(&w)), (shown, combo(c)), "{c}");
            }
        }
        for c in ["ctrl+cmd+a", "delete", "forwarddelete", "alt+left"] {
            let one = parse_combo(System::Mac, c);
            assert_eq!(parse_combo(System::Mac, &one.clone().unwrap().written(System::Mac)), one, "{c}");
        }
    }

    #[test]
    fn a_click_that_may_have_gone_to_the_desktop_is_not_sure() {
        let a = |id: &str, pid: i32| AppId { name: "x".into(), id: id.into(), pid, started: 1 };
        for (sys, id, sure) in [
            (System::Mac, "com.apple.Finder", false), (System::Mac, "com.apple.mail", true), (System::Mac, "", true),
            (System::Windows, "explorer.exe", false), (System::Windows, "notepad.exe", true), (System::Windows, "com.apple.finder", true),
            (System::X11, "nautilus", false), (System::X11, "", false), (System::X11, "gedit", true),
        ] {
            assert_eq!(went_to(sys, &[1], &a("app", 1), Some(&a(id, 2))), sure, "{sys:?} {id}");
            assert!(!went_to(sys, &[1, 2], &a("app", 1), Some(&a(id, 2))), "{sys:?} {id}: it has a window there");
        }
        assert!(!went_to(System::Mac, &[1], &a("app", 1), None));
    }
}
