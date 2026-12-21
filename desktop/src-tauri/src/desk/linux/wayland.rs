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
use super::rules::Kit;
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
pub type Top = (Key, Obj, (Kit, [f64; 2]));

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
    /// Where the tokens are kept, see `tokens`.
    file: PathBuf,
    state: Mutex<State>,
}

/// The part that is not see-through: the window without its shadow.
fn solid(s: &Shot) -> Option<Area> {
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

/// How the places of an app lie in the picture, when that shows a window of this size. `most`: see `Chosen`. Two kits draw the frame
/// themselves and count it in their own way (GNOME 46 and 50): GTK 3 says a size with the shadow, Qt one without the frame.
fn fit(kit: Kit, size: [f64; 2], part: Area, most: f64) -> Option<Fit> {
    const SHADOW: f64 = 64.0;
    const SIDES: f64 = 16.0;
    const TITLE: f64 = 64.0;
    let [x, y, w, h] = part.map(f64::from);
    // what the picture has more than that size, in points
    let more = |scale: f64| [w / scale - size[0], h / scale - size[1]];
    let is = |scale: f64| {
        let ([wide, high], near) = (more(scale), 1.0 + 1.0 / scale);   // both ends are rounded, to a point and to a pixel
        match kit {
            Kit::Gtk3 => (wide - high).abs() <= near && wide <= near && wide >= -SHADOW,
            Kit::Qt => (-near..=SIDES).contains(&wide) && (-near..=TITLE).contains(&(high - wide)),
            _ => wide.abs() <= near && high.abs() <= near,
        }
    };
    let other = if matches!(kit, Kit::Gtk3 | Kit::Qt) { most } else { w / size[0] };
    let scale = [1.0, other].into_iter().find(|s| (1.0..=most + 0.01).contains(s) && is(*s))?;
    let [side, above] = match (kit, more(scale)) {
        // the same at the left, at the right and below
        (Kit::Qt, [wide, high]) => [wide / 2.0, high - wide / 2.0].map(|v| v.max(0.0)),
        _ => [0.0; 2],
    };
    Some(Fit { scale, corner: [x + side * scale, y + above * scale] })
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

    /// Whether the user shares a window of the app with this id for this chat.
    pub fn has(&self, chat: &str, id: &str) -> bool {
        lock(&self.state).chosen.iter().any(|c| c.chat == chat && c.app.0 == id.to_lowercase() && c.shared.there())
    }

    /// The window the user chose for this process in this chat.
    pub fn of(&self, chat: &str, app: &Key) -> Option<Obj> {
        lock(&self.state).chosen.iter().find(|c| c.chat == chat && c.app == *app).map(|c| c.win.clone())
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

    /// As `LinuxDriver::picture`, of the window `win` of this size, when the user chose a window of the app for this chat.
    pub fn picture(&self, chat: &str, app: &Key, win: &Obj, kit: Kit, size: Option<[f64; 2]>, clock: &Clock) -> Result<(Vec<u8>, f64, View), String> {
        const AGAIN: &str = "ask the user to press “Choose its window” beside the app in the computer use window of this chat";
        if chat.is_empty() {
            return Err("on this desktop there are pictures only of a window the user chose in a chat, and nobody chooses one for a run or an automation".into());
        }
        let (chosen, most, shared) = {
            let mut s = lock(&self.state);
            s.chosen.retain(|c| c.app != *app || c.shared.there());
            let c = s.chosen.iter().find(|c| c.chat == chat && c.app == *app).ok_or_else(|| format!("on this desktop the user chooses the window first, so {AGAIN}"))?;
            (c.win.clone(), c.most, c.shared.clone())
        };
        if chosen != *win {
            return Err(format!("the user shares another window of the app than this one; for this one, {AGAIN}"));
        }
        let shot = shared.shot(clock)?;
        let part = solid(&shot).ok_or("its window shows nothing")?;
        let fit = size.and_then(|s| fit(kit, s, part, most)).ok_or_else(|| format!("the window the user shares is not as large as this one, so {AGAIN}"))?;
        self.made(&shot, part, fit)
    }

    fn made(&self, shot: &Shot, part: Area, fit: Fit) -> Result<(Vec<u8>, f64, View), String> {
        let [x, y, w, h] = part;
        let (jpeg, scale) = self.desktop.jpeg(cut_out(shot, part), [w, h], fit.scale).ok_or("it could not be made small enough")?;
        let corner = [(f64::from(x) - fit.corner[0]) / fit.scale, (f64::from(y) - fit.corner[1]) / fit.scale];
        Ok((jpeg, scale, View { corner, size: Some([f64::from(w) / fit.scale, f64::from(h) / fit.scale]) }))
    }

    /// The tokens: the id of a chat → the id of an app → the one for its window. One chat's token never opens a window for another.
    fn tokens(&self) -> serde_json::Map<String, Value> {
        crate::desk::read_plain(&self.file, 1 << 20).and_then(|v| v.as_object().cloned()).unwrap_or_default()
    }

    /// Keeps the token of an app in a chat, or removes it. Whether the file says so now.
    fn keep(&self, chat: &str, id: &str, token: Option<String>) -> bool {
        let mut all = self.tokens();
        let mut mine = all.get(chat).and_then(|m| m.as_object().cloned()).unwrap_or_default();
        match token {
            Some(t) => _ = mine.insert(id.into(), json!(t)),
            None => _ = mine.remove(id),
        }
        if mine.is_empty() { all.remove(chat) } else { all.insert(chat.into(), Value::Object(mine)) };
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
        let token = self.tokens().get(chat).and_then(|m| m.get(id)).and_then(|t| t.as_str().map(String::from));
        let token = token.filter(|_| self.keep(chat, id, None) && !self.has(chat, id));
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
        let fits: Vec<(Top, Fit)> = tops().into_iter().filter_map(|t| { let f = fit(t.2.0, t.2.1, part, most)?; Some((t, f)) }).collect();
        let [((app, win, _), fit)] = &fits[..] else {
            let same = "This app has several windows of this size, and it is not sure which one you chose. Make one of them larger and choose its window again.";
            return Err(if fits.is_empty() { "The window you chose is not as large as a window of this app. Choose the window of this app.".into() } else { same.into() });
        };
        let (jpeg, ..) = self.made(&shot, part, *fit).map_err(No::Other)?;
        let mut s = lock(&self.state);
        if over.load(Relaxed) {
            return Err(No::Closed);
        }
        let old: Vec<Chosen> = s.chosen.extract_if(.., |c| c.chat == chat && c.app.0 == app.0).collect();
        s.chosen.push(Chosen { chat: chat.into(), app: app.clone(), win: win.clone(), most, shared });
        // only now: the next time it opens this window without the picker
        if next.is_some() {
            self.keep(chat, id, next);
        }
        drop(s);
        drop(old);   // calls the desktop
        Ok(jpeg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_a_kit_draws_is_taken_into_account() {
        let corner = |kit, size, part, most| fit(kit, size, part, most).map(|f| (f.scale, f.corner));
        // as GNOME 46 and 50 showed the windows of the test apps
        assert_eq!(corner(Kit::Gtk4, [560.0, 565.0], [14, 12, 560, 565], 1.0), Some((1.0, [14.0, 12.0])));
        assert_eq!(corner(Kit::Gtk3, [612.0, 649.0], [26, 23, 560, 597], 1.0), Some((1.0, [26.0, 23.0])));
        assert_eq!(corner(Kit::Qt, [560.0, 560.0], [0, 0, 566, 593], 1.0), Some((1.0, [3.0, 30.0])));
        assert_eq!(corner(Kit::Qt, [560.0, 560.0], [11, 10, 560, 599], 1.0), Some((1.0, [11.0, 49.0])));
        // without a frame, and on a monitor with two pixels for a point
        assert_eq!(corner(Kit::Qt, [560.0, 560.0], [0, 0, 560, 560], 1.0), Some((1.0, [0.0, 0.0])));
        assert_eq!(corner(Kit::Qt, [560.0, 560.0], [0, 0, 1132, 1186], 2.0), Some((2.0, [6.0, 60.0])));
        assert_eq!(corner(Kit::Gtk3, [612.0, 649.0], [52, 46, 1120, 1194], 2.0), Some((2.0, [52.0, 46.0])));
        // another window
        for (kit, size, part) in [(Kit::Gtk4, [560.0, 565.0], [14, 12, 566, 593]), (Kit::Gtk3, [612.0, 649.0], [26, 23, 560, 560]), (Kit::Gtk3, [612.0, 649.0], [0, 0, 640, 677]), (Kit::Gtk3, [612.0, 649.0], [0, 0, 512, 549]),
                                  (Kit::Qt, [560.0, 560.0], [0, 0, 600, 633]), (Kit::Qt, [560.0, 560.0], [0, 0, 560, 660]), (Kit::Qt, [560.0, 560.0], [0, 0, 540, 560])] {
            assert_eq!(corner(kit, size, part, 1.0), None, "{kit:?} {part:?}");
        }
    }
}
