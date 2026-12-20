// Pictures on Wayland. No app can look at another one there: the desktop lets the user choose a window in its own picker, and gives
// pictures of that window alone. It does not say whose window it is, so one counts only when it is as large as a window of the app
// the user chose it for, and the user is shown the picture it gives. The picker opens by a click of the user and never for an agent.
// What is asked of the desktop itself is in portal.rs. Built in the tests of every system.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::read::{Clock, Obj};
use super::screen::{Area, Fit};
use super::{lock, Key, View};
use crate::desk::files::Folder;

/// The desktop puts its picture together, and the program that fetches it starts for the first time.
const FIRST: Duration = Duration::from_secs(15);

/// A picture of the window as the desktop gives it, which is often larger than the window: red, green, blue, and how opaque.
pub struct Shot {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub enum No {
    /// The user closed the picker.
    Closed,
    Other(String),
}

impl From<&str> for No {
    fn from(why: &str) -> No {
        No::Other(why.into())
    }
}

/// What is asked of the desktop. The tests have a scripted one.
pub trait Desktop: Send + Sync {
    /// Lets the user choose a window. `token`: gives the one of before without asking again. Ends soon after `over`. Gives the token
    /// for the next time too.
    fn choose(&self, token: Option<&str>, over: &AtomicBool) -> Result<(Arc<dyn Shared>, Option<String>), No>;
    /// A picture that can be sent, and how many of its pixels one point is. `scale`: the same of the one that is given.
    fn jpeg(&self, rgb: Vec<u8>, size: [i32; 2], scale: f64) -> Option<(Vec<u8>, f64)>;
}

/// A window the user shares. Dropped, it is not shared any more.
pub trait Shared: Send + Sync {
    /// The user can end it from the desktop, and it ends with the window.
    fn there(&self) -> bool;
    fn shot(&self, clock: &Clock) -> Result<Shot, String>;
}

/// A window of an app: its element, and how large it says it is.
pub type Top = (Key, Obj, [f64; 2]);

struct Chosen {
    chat: String,
    app: Key,
    win: Obj,
    /// The most pixels one point can be: that of the sharpest monitor.
    most: f64,
    shared: Arc<dyn Shared>,
}

#[derive(Default)]
struct State {
    /// The chat a picker is open for, and whether it was stopped meanwhile.
    asking: Option<(String, Arc<AtomicBool>)>,
    chosen: Vec<Chosen>,
}

pub struct Windows {
    desktop: Arc<dyn Desktop>,
    /// The tokens: the id of an app → the one for its window.
    file: PathBuf,
    state: Mutex<State>,
}

/// The part that is not see-through: the window without its shadow.
pub fn solid(s: &Shot) -> Option<Area> {
    let [w, _] = s.size;
    let rows = || s.rgba.chunks_exact(w * 4);
    let is = |row: &[u8], x: usize| row[x * 4 + 3] == 255;
    let full = |row: &&[u8]| row.chunks_exact(4).any(|p| p[3] == 255);
    let top = rows().position(|r| full(&r))?;
    let bottom = rows().rposition(|r| full(&r))?;
    let left = (0..w).find(|x| rows().any(|r| is(r, *x)))?;
    let right = (0..w).rfind(|x| rows().any(|r| is(r, *x)))?;
    Some([left as i32, top as i32, (right - left + 1) as i32, (bottom - top + 1) as i32])
}

/// How the places of an app lie in the picture, when that shows a window of this size. `most`: see `Chosen`.
fn fit(size: [f64; 2], [x, y, w, h]: Area, most: f64) -> Option<Fit> {
    let (w, h) = (f64::from(w), f64::from(h));
    // both ends are rounded, to a point and to a pixel
    let is = |scale: f64| (size[0] * scale - w).abs() <= scale + 1.0 && (size[1] * scale - h).abs() <= scale + 1.0;
    let scale = [1.0, w / size[0]].into_iter().find(|s| (1.0..=most + 0.01).contains(s) && is(*s))?;
    Some(Fit { scale, corner: [f64::from(x), f64::from(y)] })
}

fn cut_out(s: &Shot, [x, y, w, h]: Area) -> Vec<u8> {
    let [x, y, w, h] = [x, y, w, h].map(|n| n as usize);
    let rows = s.rgba.chunks_exact(s.size[0] * 4).skip(y).take(h);
    rows.flat_map(|r| r[x * 4..(x + w) * 4].chunks_exact(4)).flat_map(|p| [p[0], p[1], p[2]]).collect()
}

impl Windows {
    pub fn new(desktop: Arc<dyn Desktop>, file: PathBuf) -> Windows {
        Windows { desktop, file, state: Mutex::default() }
    }

    /// Whether the user shares a window of the app with this id.
    pub fn has(&self, id: &str) -> bool {
        lock(&self.state).chosen.iter().any(|c| c.app.0 == id.to_lowercase() && c.shared.there())
    }

    /// The window the user chose for this process.
    pub fn of(&self, app: &Key) -> Option<Obj> {
        lock(&self.state).chosen.iter().find(|c| c.app == *app).map(|c| c.win.clone())
    }

    /// Ends what is shared for a chat or all (None), and a picker that is open for it.
    pub fn end(&self, chat: Option<&str>) {
        let is = |c: &str| chat.is_none_or(|x| x == c);
        let gone: Vec<Chosen> = {
            let mut s = lock(&self.state);
            if let Some((_, over)) = s.asking.as_ref().filter(|a| is(&a.0)) {
                over.store(true, Relaxed);
            }
            s.chosen.extract_if(.., |c| is(&c.chat)).collect()
        };
        if !gone.is_empty() {
            std::thread::spawn(move || drop(gone));   // it calls the desktop, and a Stop waits for nobody
        }
    }

    /// As `LinuxDriver::picture`, of the window `win` of this size.
    pub fn picture(&self, app: &Key, win: &Obj, size: Option<[f64; 2]>, clock: &Clock) -> Result<(Vec<u8>, f64, View), String> {
        const AGAIN: &str = "ask the user to press “Choose its window” beside the app in the computer use window of this chat";
        let (chosen, most, shared) = {
            let mut s = lock(&self.state);
            s.chosen.retain(|c| c.app != *app || c.shared.there());
            let c = s.chosen.iter().find(|c| c.app == *app).ok_or_else(|| format!("on this desktop the user chooses the window first, so {AGAIN}"))?;
            (c.win.clone(), c.most, c.shared.clone())
        };
        if chosen != *win {
            return Err(format!("the user shares another window of the app than this one; for this one, {AGAIN}"));
        }
        let shot = shared.shot(clock)?;
        let part = solid(&shot).ok_or("its window shows nothing")?;
        let fit = size.and_then(|s| fit(s, part, most)).ok_or_else(|| format!("the window the user shares is not as large as this one, so {AGAIN}"))?;
        self.made(&shot, part, fit)
    }

    fn made(&self, shot: &Shot, part: Area, fit: Fit) -> Result<(Vec<u8>, f64, View), String> {
        let [x, y, w, h] = part;
        let (jpeg, scale) = self.desktop.jpeg(cut_out(shot, part), [w, h], fit.scale).ok_or("it could not be made small enough")?;
        let corner = [(f64::from(x) - fit.corner[0]) / fit.scale, (f64::from(y) - fit.corner[1]) / fit.scale];
        Ok((jpeg, scale, View { corner, size: Some([f64::from(w) / fit.scale, f64::from(h) / fit.scale]) }))
    }

    fn tokens(&self) -> serde_json::Map<String, Value> {
        crate::desk::read_plain(&self.file, 1 << 20).and_then(|v| v.as_object().cloned()).unwrap_or_default()
    }

    /// Keeps the token of an app, or removes it. Whether the file says so now.
    fn keep(&self, id: &str, token: Option<String>) -> bool {
        let mut all = self.tokens();
        match token {
            Some(t) => _ = all.insert(id.into(), json!(t)),
            None => _ = all.remove(id),
        }
        let (Some(dir), Some(name)) = (self.file.parent().and_then(Folder::open), self.file.file_name().and_then(|n| n.to_str())) else { return false };
        dir.write(name, Value::Object(all).to_string().as_bytes()).is_ok()
    }

    /// Lets the user choose the window of an app for a chat, and gives its picture. `tops`: the windows that app has. Waits for the user.
    pub fn choose(&self, chat: &str, id: &str, most: f64, tops: impl Fn() -> Vec<Top>) -> Result<Vec<u8>, String> {
        let over = Arc::<AtomicBool>::default();
        {
            let mut s = lock(&self.state);
            if s.asking.is_some() {
                return Err("The picker of the desktop is open already.".into());
            }
            s.asking = Some((chat.into(), over.clone()));
        }
        struct Asked<'a>(&'a Windows);
        impl Drop for Asked<'_> {
            fn drop(&mut self) {
                lock(&self.0.state).asking = None;
            }
        }
        let _asked = Asked(self);
        let id = &id.to_lowercase();
        // a token counts once, so it goes before it is used; who chooses again wants another window than the one of before
        let token = self.tokens().get(id).and_then(|t| t.as_str().map(String::from));
        let token = token.filter(|_| self.keep(id, None) && !self.has(id));
        let mut r = self.ask(chat, id, token.as_deref(), most, &tops, &over);
        if token.is_some() && matches!(r, Err(No::Other(_))) && !over.load(Relaxed) {
            r = self.ask(chat, id, None, most, &tops, &over);
        }
        r.map_err(|no| match no {
            _ if over.load(Relaxed) => "Computer use was stopped or changed, so no window was chosen.".into(),
            No::Closed => "No window was chosen.".into(),
            No::Other(why) => why,
        })
    }

    fn ask(&self, chat: &str, id: &str, token: Option<&str>, most: f64, tops: &impl Fn() -> Vec<Top>, over: &Arc<AtomicBool>) -> Result<Vec<u8>, No> {
        let (shared, next) = self.desktop.choose(token, over)?;
        let shot = shared.shot(&Clock::new(FIRST, over)).map_err(No::Other)?;
        let part = solid(&shot).ok_or("The window you chose shows nothing. Choose its window again.")?;
        let fits: Vec<(Top, Fit)> = tops().into_iter().filter_map(|t| { let f = fit(t.2, part, most)?; Some((t, f)) }).collect();
        let [((app, win, _), fit)] = &fits[..] else {
            let same = "This app has several windows of this size, and it is not sure which one you chose. Make one of them larger and choose its window again.";
            return Err(if fits.is_empty() { "The window you chose is not as large as a window of this app. Choose the window of this app.".into() } else { same.into() });
        };
        let (jpeg, ..) = self.made(&shot, part, *fit).map_err(No::Other)?;
        let mut s = lock(&self.state);
        if over.load(Relaxed) {
            return Err(No::Closed);
        }
        let old: Vec<Chosen> = s.chosen.extract_if(.., |c| c.app.0 == app.0).collect();
        s.chosen.push(Chosen { chat: chat.into(), app: app.clone(), win: win.clone(), most, shared });
        // only now: the next time it opens this window without the picker
        if next.is_some() {
            self.keep(id, next);
        }
        drop(s);
        drop(old);   // calls the desktop
        Ok(jpeg)
    }
}
