// The X11 side of the driver without any call: which window of the screen is the one that was read over the accessibility bus, what
// of it is still the picture of something else, which keys make a character, and which input was our own. Built in the tests of
// every system. How a window is watched until the app has drawn all of it follows windows.rs of Freefall 0.3.0, MIT, Copyright (c)
// 2026 Freefall contributors; the licence text is in THIRD-PARTY-NOTICES.

use std::time::{Duration, Instant};

use super::read::{Clock, Miss};
use super::rules::Kit;
use crate::desk::driver::{picture_width, Combo, Fail};

/// x, y, width, height in pixels.
pub type Area = [i32; 4];

/// A window the window manager knows.
#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub id: u32,
    /// The window of the window manager around it, or itself.
    pub frame: u32,
    /// The process it belongs to: what the X server knows, and what the app says.
    pub pid: Option<i32>,
    pub says: Option<i32>,
    pub title: String,
    /// Where it is on the screen, without the frame.
    pub area: Area,
    /// Left, right, top, bottom: what the window manager draws around it, and the shadow the app draws inside of it.
    pub around: [i32; 4],
    pub shadow: [i32; 4],
    /// It is on another desktop of the window manager, so it is not on the screen.
    pub away: bool,
}

/// How the places in a tree lie in a window: pixels for one point, and the pixel of the window where 0,0 is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub scale: f64,
    pub corner: [f64; 2],
}

/// What the picture of a window is: the window without its shadow.
pub fn shown(w: &Win) -> Area {
    let [l, r, t, b] = w.shadow;
    [l, t, w.area[2] - l - r, w.area[3] - t - b]
}

/// `size`: of the window in the tree. An app counts in points and the screen in pixels, so one is some quarters of the other.
fn fit(kit: Kit, size: [f64; 2], w: &Win) -> Option<Fit> {
    let [_, _, width, height] = w.area;
    let ([l, r, t, b], [x, y, wide, high]) = (w.around, shown(w));
    (4..=16).map(|q| f64::from(q) / 4.0).find_map(|scale| {
        // rounded to a point, at both ends
        let is = |w: i32, h: i32| (size[0] * scale - f64::from(w)).abs() <= scale + 1.0 && (size[1] * scale - f64::from(h)).abs() <= scale + 1.0;
        if is(wide, high) {
            Some(Fit { scale, corner: [f64::from(x), f64::from(y)] })
        } else if is(width, height) || (kit == Kit::Gtk3 && is(width + l + r, height + t + b)) {
            Some(Fit { scale, corner: [0.0, 0.0] })
        } else {
            None
        }
    })
}

/// The window of the screen that was read as a tree. `pid`: the process that was judged; only a window the X server itself says is
/// its own counts, as an app can write any number and any title on its window.
pub fn matched<'a>(all: &'a [Win], pid: i32, kit: Kit, title: &str, size: Option<[f64; 2]>, active: Option<u32>) -> Result<(&'a Win, Fit), &'static str> {
    let mine: Vec<&Win> = all.iter().filter(|w| w.pid == Some(pid) && w.says.is_none_or(|p| p == pid)).collect();
    if mine.is_empty() {
        return Err("it is not sure which window is its own, as with an app from Flatpak");
    }
    let mine: Vec<&Win> = mine.into_iter().filter(|w| !w.away).collect();
    if mine.is_empty() {
        return Err("its window is on another desktop: the user must switch to that one, or bring the window to this one");
    }
    let size = size.ok_or("its window does not say how large it is")?;
    let fits: Vec<(&Win, Fit)> = mine.iter().filter_map(|w| Some((*w, fit(kit, size, w)?))).collect();
    let named = |is: &dyn Fn(&str) -> bool| fits.iter().filter(|w| is(&w.0.title)).copied().collect::<Vec<_>>();
    // Qt writes the name of the app behind the title
    let longer = |t: &str| !title.is_empty() && t.strip_prefix(title).is_some_and(|r| r.starts_with(" - ") || r.starts_with(" — "));
    let mut found = named(&|t| t == title);
    if found.is_empty() {
        found = named(&longer);
    }
    if found.is_empty() && mine.len() == 1 {
        found = fits.clone();
    }
    if found.len() > 1 {
        found.retain(|w| Some(w.0.id) == active);
    }
    match found[..] {
        [one] => Ok(one),
        _ if fits.is_empty() => Err("the size of its window is not the one its controls were counted in"),
        _ => Err("it has several windows that look the same"),
    }
}

/// Takes `hole` out of the areas in `left`. Not when these are too many parts already: then it counts as still left.
pub fn cut_out(left: &mut Vec<Area>, hole: Area) {
    if left.len() > MAX_PARTS {
        return;
    }
    let edges = |a: Area| [i64::from(a[0]), i64::from(a[1]), i64::from(a[0]) + i64::from(a[2]), i64::from(a[1]) + i64::from(a[3])];
    let h = edges(hole);
    *left = left.iter().flat_map(|a| {
        let a = edges(*a);
        let c = [a[0].max(h[0]), a[1].max(h[1]), a[2].min(h[2]), a[3].min(h[3])];
        let rest = if c[0] >= c[2] || c[1] >= c[3] { vec![a] } else {
            vec![[a[0], a[1], a[2], c[1]], [a[0], c[3], a[2], a[3]], [a[0], c[1], c[0], c[3]], [c[2], c[1], a[2], c[3]]]
        };
        rest.into_iter().filter(|r| r[0] < r[2] && r[1] < r[3]).map(|r| [r[0] as i32, r[1] as i32, (r[2] - r[0]) as i32, (r[3] - r[1]) as i32])
    }).collect();
}

const MAX_PARTS: usize = 4096;

/// Whether no part of a window is left uncovered by those above it. `all`: the lowest one first.
pub fn covered(w: &Win, all: &[Win]) -> bool {
    let part = shown(w);
    let mut left = vec![[w.area[0] + part[0], w.area[1] + part[1], part[2], part[3]]];
    for over in all.iter().skip_while(|o| o.id != w.id).skip(1).filter(|o| !o.away) {
        let s = shown(over);
        cut_out(&mut left, [over.area[0] + s[0], over.area[1] + s[1], s[2], s[3]]);
    }
    left.is_empty()
}

/// A picture of a window of this size (in points) that can be sent: as JPEG, and how many of its pixels one point is. `make`: one
/// of so many pixels.
pub fn smaller([w, h]: [f64; 2], max: usize, mut make: impl FnMut(i32, i32) -> Option<Vec<u8>>) -> Option<(Vec<u8>, f64)> {
    let mut wide = picture_width(w, h);
    for _ in 0..12 {
        let scale = f64::from(wide) / w;
        let jpeg = make(wide as i32, ((h * scale).round() as i32).max(1))?;
        if jpeg.len().div_ceil(3) * 4 <= max {
            return Some((jpeg, scale));
        }
        wide = (wide * 4 / 5).max(1);
    }
    None
}

// ---------- input ----------

/// Our own input: from when to when, and when the user's last one was before it.
#[derive(Clone, Copy, Debug)]
pub struct Ours {
    pub from: Instant,
    pub to: Instant,
    pub user: Instant,
}

/// When the user's last input was. `last`: the last one at all, as early and as late as it may have been; the X server counts ours
/// with it.
pub fn users(last: (Instant, Instant), ours: Option<Ours>) -> Instant {
    // the server tells whole milliseconds
    const NEAR: Duration = Duration::from_millis(3);
    match ours {
        Some(o) if last.1 + NEAR >= o.from && last.0 <= o.to + NEAR => o.user,
        _ => last.1,
    }
}

/// One thing that is put into the system as if a hand did it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Put {
    Move(i32, i32),
    /// The button, and whether it goes down; up comes a moment later.
    Button(u8, bool),
    Key(u8, bool),
}

/// A window at a point: its frame, its process (0: not known), and whether the window manager knows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Over {
    pub frame: u32,
    pub pid: i32,
    pub managed: bool,
}

/// How things stand at one moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spot {
    /// The active window, and the frame of the one the keys go to.
    pub active: Option<u32>,
    pub keys: Option<u32>,
    /// Where the active window is on the screen, without its frame.
    pub area: Option<Area>,
    /// What can take a click at the point, the top one first.
    pub over: Vec<Over>,
    /// A button or a key that changes others is down; Caps Lock is on.
    pub held: bool,
    pub caps: bool,
    /// A program has the keyboard for itself, as with an open menu or a locked screen.
    pub grabbed: bool,
    /// The windows anywhere on the screen that may be an open menu: the process, 0 when not known, and whether its app gives it the keys
    /// also when it has not the keyboard for itself. A list that helps to type leaves the letters to the field.
    pub menus: Vec<(i32, bool)>,
}

/// The X server: all this driver asks of it. The tests have a scripted one. Every call ends in 2 s.
pub trait Screen: Send + Sync {
    /// Whether the mouse can be used here. Must be quick.
    fn there(&self) -> bool;
    /// The lowest one first.
    fn windows(&self, clock: &Clock) -> Result<Vec<Win>, Miss>;
    /// The active window and its process. None: no window is active.
    fn active(&self, clock: &Clock) -> Result<Option<(u32, Option<i32>)>, Miss>;
    /// The processes whose windows are inside of this one; 0: not known.
    fn inside(&self, w: &Win, clock: &Clock) -> Result<Vec<i32>, Miss>;
    /// The picture of a window as JPEG, and how many of its pixels one point has. An error says why there is none.
    fn picture(&self, w: &Win, scale: f64, clock: &Clock) -> Result<(Vec<u8>, f64), String>;
    /// No picture of this process is needed any more.
    fn forget(&self, pid: i32);
    fn activate(&self, win: u32, clock: &Clock) -> Result<(), Miss>;
    fn spot(&self, at: (i32, i32), clock: &Clock) -> Result<Spot, Miss>;
    fn keyboard(&self, clock: &Clock) -> Result<Keyboard, Miss>;
    /// All of it or nothing. An error: not known which.
    fn send(&self, what: Vec<Put>, clock: &Clock) -> Result<(), Miss>;
    fn pointer(&self) -> Option<(f64, f64)>;
    /// Since the user's last input, and the last click. None: not known.
    fn idle(&self) -> Option<Duration>;
    fn clicked(&self) -> Option<Duration>;
}

// ---------- keys ----------

/// A key that makes a character has this and the number of the character; the others their X number.
pub const CHAR: u32 = 0x0100_0000;

const SHIFT: u32 = 0xffe1;
const CONTROL: u32 = 0xffe3;
const ALT: u32 = 0xffe9;
/// AltGr.
const THIRD: u32 = 0xfe03;

/// The X number of a key that makes no character, by the name a combo has for it.
pub fn number(key: &str) -> Option<u32> {
    Some(match key {
        "enter" => 0xff0d, "tab" => 0xff09, "space" => CHAR + 0x20, "delete" => 0xff08, "escape" => 0xff1b,
        "left" => 0xff51, "up" => 0xff52, "right" => 0xff53, "down" => 0xff54, "home" => 0xff50, "end" => 0xff57,
        "pageup" => 0xff55, "pagedown" => 0xff56, "forwarddelete" => 0xffff,
        f => 0xffbd + f.strip_prefix('f')?.parse::<u32>().ok().filter(|n| (1..=35).contains(n))?,
    })
}

/// The keyboard as it is set now.
#[derive(Clone, Debug, PartialEq)]
pub struct Keyboard {
    /// The number of the first key, and what each key makes: so many for one key, 0 for nothing.
    pub first: u8,
    pub per: usize,
    pub makes: Vec<u32>,
    /// Which of its layouts is on.
    pub layout: usize,
}

/// A key, and those held with it.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub key: u8,
    pub with: Vec<u8>,
}

impl Stroke {
    /// Down and up again, in one piece: nothing can come between that would leave a key down.
    pub fn puts(&self) -> Vec<Put> {
        let down = self.with.iter().map(|k| Put::Key(*k, true)).chain([Put::Key(self.key, true), Put::Key(self.key, false)]);
        down.chain(self.with.iter().rev().map(|k| Put::Key(*k, false))).collect()
    }
}

impl Keyboard {
    /// What a key makes alone, with Shift, with AltGr, and with both, on a layout. The server lists only the first two layouts.
    fn row(&self, row: &[u32], layout: usize) -> [u32; 4] {
        let at = |of: [usize; 4]| of.map(|i| row.get(i).copied().unwrap_or(0));
        let second = at([2, 3, 6, 7]);
        // a key that is the same on both is listed once
        if layout == 1 && second[..2] != [0, 0] { second } else { at([0, 1, 4, 5]) }
    }

    fn find(&self, layout: usize, is: impl Fn([u32; 4]) -> Option<usize>) -> Option<(u8, usize)> {
        self.makes.chunks(self.per.max(1)).enumerate().find_map(|(i, r)| Some((u8::try_from(usize::from(self.first) + i).ok()?, is(self.row(r, layout))?)))
    }

    /// The key with this number, pressed alone.
    pub fn key(&self, number: u32) -> Option<u8> {
        self.find(0, |r| (r[0] == number).then_some(0)).map(|k| k.0)
    }

    /// The key that makes a character on this layout, and how: 0 alone, 1 with Shift, 2 with AltGr, 3 with both.
    pub fn char(&self, c: char, layout: usize) -> Option<(u8, usize)> {
        (0..4).find_map(|n| self.find(layout, |r| (r[n] == CHAR + c as u32).then_some(n)))
    }

    fn held(&self, numbers: &[(bool, u32)]) -> Option<Vec<u8>> {
        numbers.iter().filter(|n| n.0).map(|n| self.key(n.1)).collect()
    }

    /// The keys that type one character. The keyboard is never changed for one it does not have.
    pub fn letter(&self, c: char) -> Result<Stroke, Fail> {
        let alone = match c {
            '\n' | '\r' => Some(0xff0d),
            '\t' => Some(0xff09),
            _ => None,
        };
        let found = if let Some(n) = alone { self.key(n).map(|k| (k, 0)) } else if self.layout < 2 { self.char(c, self.layout) } else { None };
        let stroke = found.and_then(|(key, n)| Some(Stroke { key, with: self.held(&[(n & 1 != 0, SHIFT), (n & 2 != 0, THIRD)])? }));
        stroke.ok_or_else(|| Fail::Other(format!("this keyboard has no key for {c:?}, so nothing was typed. Set the text of the field instead")))
    }

    pub fn combo(&self, c: &Combo) -> Result<Stroke, Fail> {
        let none = || Fail::Other(format!("this keyboard has no key for {:?}", c.key));
        // what its keys make is not listed
        if self.layout > 1 && number(&c.key).is_none_or(|n| n >= CHAR) {
            return Err(none());
        }
        let mut one = c.key.chars();
        let (key, shift) = match (number(&c.key), one.next(), one.next()) {
            (Some(n), ..) if n < CHAR => (self.key(n).ok_or_else(none)?, c.shift),
            // without another key it is a character like any
            (n, Some(ch), _) if !c.cmd && !c.alt && (n.is_none() || !c.shift) => {
                let ch = if n.is_some() { ' ' } else { ch };
                return self.letter(if c.shift { ch.to_uppercase().next().unwrap_or(ch) } else { ch });
            }
            (n, Some(ch), _) => {
                let ch = if n.is_some() { ' ' } else { ch };
                // on a layout without Latin letters an app takes the key by what it makes on the other one
                let (key, how) = [self.layout, 0, 1].iter().find_map(|l| self.char(ch, *l).filter(|k| k.1 < 2)).ok_or_else(none)?;
                (key, c.shift || how == 1)
            }
            _ => return Err(none()),
        };
        let with = self.held(&[(c.cmd, CONTROL), (c.alt, ALT), (shift, SHIFT)]).ok_or_else(none)?;
        Ok(Stroke { key, with })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::driver::parse_combo;
    use crate::desk::system::System;

    fn win(id: u32, pid: i32, title: &str, area: Area) -> Win {
        Win { id, frame: id + 100, pid: Some(pid), says: Some(pid), title: title.into(), area, around: [1, 1, 20, 4], shadow: [0; 4], away: false }
    }

    #[test]
    fn a_window_is_the_one_of_the_tree_or_it_is_refused() {
        let one = win(1, 42, "Notes", [60, 60, 640, 600]);
        let find = |all: &[Win], title: &str, size, active| matched(all, 42, Kit::Gtk4, title, Some(size), active).map(|w| w.0.id);
        let size = [640.0, 600.0];
        assert_eq!(find(std::slice::from_ref(&one), "Notes", size, None), Ok(1));
        assert_eq!(find(std::slice::from_ref(&one), "Its title just changed", size, None), Ok(1), "it has no other window");
        // another process, or one that only says that it is this one, or of which the server says nothing
        for other in [Win { pid: Some(7), says: Some(7), ..one.clone() }, Win { pid: Some(7), ..one.clone() }, Win { pid: None, ..one.clone() }, Win { says: Some(7), ..one.clone() }] {
            assert!(find(&[other], "Notes", size, Some(1)).is_err());
        }
        assert_eq!(find(&[Win { says: None, ..one.clone() }], "Notes", size, None), Ok(1));
        assert!(find(std::slice::from_ref(&one), "Notes", [500.0, 600.0], None).is_err(), "another size");
        assert!(matched(std::slice::from_ref(&one), 42, Kit::Gtk4, "Notes", None, None).is_err());
        // two of them
        let two = [one.clone(), win(2, 42, "Other", [0, 0, 640, 600])];
        assert_eq!((find(&two, "Notes", size, Some(2)), find(&two, "Other", size, None)), (Ok(1), Ok(2)));
        assert!(find(&two, "Neither", size, Some(1)).is_err());
        let same = [one.clone(), win(2, 42, "Notes", [0, 0, 640, 600])];
        assert_eq!((find(&same, "Notes", size, Some(2)), find(&same, "Notes", size, Some(1))), (Ok(2), Ok(1)), "the active one");
        assert!(find(&same, "Notes", size, None).is_err());
        // on another desktop: that is said, and one that is here is taken
        let gone = Win { id: 3, away: true, ..one.clone() };
        assert!(find(std::slice::from_ref(&gone), "Notes", size, None).unwrap_err().contains("another desktop"));
        assert_eq!(find(&[gone, one.clone()], "Notes", size, None), Ok(1));
        // Qt writes the app behind it
        let qt = [win(1, 42, "Notes — Writer", [0, 0, 640, 600]), win(2, 42, "Notes 2", [0, 0, 640, 600])];
        assert_eq!(find(&qt, "Notes", size, None), Ok(1));
    }

    // Sizes as on the test machines.
    #[test]
    fn the_points_of_an_app_lie_on_the_pixels_of_its_window() {
        let w = win(1, 42, "", [60, 60, 640, 600]);
        let f = |scale, corner| Some(Fit { scale, corner });
        assert_eq!(fit(Kit::Gtk3, [642.0, 624.0], &w), f(1.0, [0.0, 0.0]), "with the frame");
        assert_eq!(fit(Kit::Qt, [642.0, 624.0], &w), None);
        assert_eq!(fit(Kit::Gtk4, [640.0, 600.0], &w), f(1.0, [0.0, 0.0]));
        assert_eq!(fit(Kit::Qt, [320.0, 300.0], &w), f(2.0, [0.0, 0.0]));
        assert_eq!(fit(Kit::Qt, [427.0, 400.0], &w), f(1.5, [0.0, 0.0]), "rounded");
        // with its own shadow, counted from the window or from the corner that is seen
        let w = Win { shadow: [26, 26, 23, 29], area: [0, 0, 692, 652], ..w };
        assert_eq!(shown(&w), [26, 23, 640, 600]);
        assert_eq!(fit(Kit::Gtk4, [640.0, 600.0], &w), f(1.0, [26.0, 23.0]));
        assert_eq!(fit(Kit::Gtk3, [692.0, 652.0], &w), f(1.0, [0.0, 0.0]));
    }

    #[test]
    fn a_window_is_the_apps_own_picture_only_when_all_of_it_was_drawn() {
        let mut left = vec![[0, 20, 400, 300]];
        cut_out(&mut left, [0, 0, 400, 150]);
        assert_eq!(left, [[0, 150, 400, 170]]);
        cut_out(&mut left, [100, 200, 50, 50]);
        assert_eq!(left.iter().map(|a| a[2] * a[3]).sum::<i32>(), 400 * 170 - 2500);
        // what only lies around the rest does not count for it
        cut_out(&mut left, [0, 150, 99, 170]);
        cut_out(&mut left, [151, 150, 249, 170]);
        assert!(!left.is_empty());
        cut_out(&mut left, [i32::MIN, i32::MIN, i32::MAX, i32::MAX]);
        assert!(!left.is_empty(), "no number runs over");
        cut_out(&mut left, [-10, -10, 1000, 1000]);
        assert!(left.is_empty());
        // an app that draws single points everywhere: the list has an end, and the window does not become whole by it
        left = vec![[0, 0, 30_000, 30_000]];
        (0..20_000).for_each(|i| cut_out(&mut left, [(i % 100) * 7 + 1, (i / 100) * 7 + 1, 1, 1]));
        assert!(!left.is_empty() && left.len() <= MAX_PARTS + 4, "{}", left.len());
    }

    #[test]
    fn a_window_is_covered_when_nothing_of_it_is_left() {
        let me = win(1, 42, "", [100, 100, 200, 100]);
        let (left, right) = (win(2, 7, "", [0, 0, 200, 300]), win(3, 8, "", [200, 0, 200, 300]));
        assert!(!covered(&me, &[left.clone(), right.clone(), me.clone()]), "it is the top one");
        assert!(!covered(&me, &[me.clone(), left.clone()]));
        assert!(covered(&me, &[me.clone(), left.clone(), right.clone()]));
        // a shadow covers nothing
        assert!(!covered(&me, &[me.clone(), left, Win { shadow: [10, 0, 0, 0], ..right.clone() }]));
        assert!(!covered(&me, &[me.clone(), win(2, 7, "", [0, 0, 200, 300]), Win { away: true, ..right }]), "one that is not on the screen");
    }

    #[test]
    fn a_large_picture_is_made_smaller_until_it_can_be_sent() {
        let mut made = vec![];
        let (jpeg, scale) = smaller([1000.0, 500.0], 400, |w, h| { made.push((w, h)); Some(vec![0; (w * h / 1000) as usize]) }).unwrap();
        assert_eq!(made, [(1000, 500), (800, 400), (640, 320)]);
        assert!(jpeg.len() == 204 && (scale - 0.64).abs() < 1e-9);
        let (_, scale) = smaller([2560.0, 1440.0], 400, |w, h| { assert_eq!((w, h), (1456, 819)); Some(vec![0]) }).unwrap();
        assert_eq!(scale, 1456.0 / 2560.0);
        assert_eq!(smaller([100.0, 100.0], 4, |_, _| Some(vec![0; 9])), None);
        assert_eq!(smaller([100.0, 100.0], 4, |_, _| None), None);
    }

    #[test]
    fn our_own_input_is_not_the_users() {
        let t = Instant::now() + Duration::from_secs(100);
        let at = |ms: u64| t + Duration::from_millis(ms);
        let users = |last: Instant, ours| users((last, last), ours);
        assert_eq!(users(at(500), None), at(500));
        let ours = Some(Ours { from: at(1000), to: at(1040), user: at(200) });
        for last in [998, 1000, 1030, 1042] {
            assert_eq!(users(at(last), ours), at(200), "{last}");
        }
        assert_eq!(users(at(1045), ours), at(1045), "the user came right after it");
        assert_eq!(users(at(900), ours), at(900));
        // the answer of a slow server may mean any moment of a while
        assert_eq!(super::users((at(1020), at(1120)), ours), at(200));
        assert_eq!(super::users((at(980), at(1010)), ours), at(200));
        assert_eq!(super::users((at(1080), at(1120)), ours), at(1120));
    }

    /// A German keyboard with a Serbian one as the second layout, as the server lists them.
    fn keyboard(layout: usize) -> Keyboard {
        let c = |c: char| CHAR + c as u32;
        let rows: &[(u8, [u32; 8])] = &[
            (9, [0xff1b, 0, 0, 0, 0, 0, 0, 0]), (10, [c('1'), c('!'), c('1'), c('!'), 0, 0, 0, 0]), (16, [c('7'), c('/'), c('7'), c('/'), c('{'), 0, 0, 0]),
            (24, [c('q'), c('Q'), c('љ'), c('Љ'), c('@'), 0, 0, 0]), (36, [0xff0d, 0, 0, 0, 0, 0, 0, 0]), (37, [CONTROL, 0, 0, 0, 0, 0, 0, 0]),
            (38, [c('a'), c('A'), c('а'), c('А'), 0, 0, 0, 0]), (50, [SHIFT, 0, 0, 0, 0, 0, 0, 0]), (61, [c('-'), c('_'), 0, 0, 0, c('–'), 0, 0]), (64, [ALT, 0, 0, 0, 0, 0, 0, 0]),
            (65, [c(' '), 0, 0, 0, 0, 0, 0, 0]), (108, [THIRD, 0, 0, 0, 0, 0, 0, 0]), (113, [0xff51, 0, 0, 0, 0, 0, 0, 0]),
        ];
        let mut makes = vec![0; 8 * (120 - 8)];
        rows.iter().for_each(|(key, r)| makes[8 * usize::from(key - 8)..][..8].copy_from_slice(r));
        Keyboard { first: 8, per: 8, makes, layout }
    }

    #[test]
    fn a_character_is_typed_by_its_key_and_refused_when_there_is_none() {
        let of = |layout, c| keyboard(layout).letter(c).ok().map(|s| (s.key, s.with));
        for (c, want) in [('a', (38, vec![])), ('A', (38, vec![50])), ('/', (16, vec![50])), ('{', (16, vec![108])), ('–', (61, vec![50, 108])), (' ', (65, vec![])), ('\n', (36, vec![]))] {
            assert_eq!(of(0, c), Some(want), "{c:?}");
        }
        assert_eq!((of(1, 'Љ'), of(1, '-')), (Some((24, vec![50])), Some((61, vec![]))), "a key that is the same on both");
        for (layout, c) in [(0, 'љ'), (0, '€'), (0, '😀'), (0, '\u{1b}'), (0, '\u{0}'), (1, 'q'), (2, 'a')] {
            assert_eq!(of(layout, c), None, "{c:?}");
        }
        assert!(matches!(keyboard(0).letter('€'), Err(Fail::Other(why)) if why.contains("no key for '€'")));
        let no_third = Keyboard { makes: keyboard(0).makes.into_iter().map(|m| if m == THIRD { 0 } else { m }).collect(), ..keyboard(0) };
        assert!(no_third.letter('@').is_err() && no_third.letter('q').is_ok());
    }

    #[test]
    fn a_shortcut_is_the_key_with_those_held_and_all_are_let_go() {
        let of = |layout, k: &str| keyboard(layout).combo(&parse_combo(System::X11, k).unwrap()).ok().map(|s| (s.key, s.with));
        for (k, want) in [("ctrl+a", (38, vec![37])), ("ctrl+shift+a", (38, vec![37, 50])), ("shift+a", (38, vec![50])), ("a", (38, vec![])), ("enter", (36, vec![])), ("shift+left", (113, vec![50])),
                          ("alt+left", (113, vec![64])), ("space", (65, vec![])), ("ctrl+space", (65, vec![37])), ("shift+space", (65, vec![50])), ("ctrl+/", (16, vec![37, 50])), ("escape", (9, vec![]))] {
            assert_eq!(of(0, k), Some(want), "{k}");
        }
        assert_eq!(of(1, "ctrl+a"), Some((38, vec![37])), "a layout without Latin letters");
        assert_eq!((of(2, "ctrl+a"), of(3, "space"), of(2, "enter")), (None, None, Some((36, vec![]))), "nobody knows what a third layout makes");
        for k in ["ctrl+z", "f5", "ctrl+@", "tab"] {
            assert_eq!(of(0, k), None, "{k}");
        }
        assert_eq!(Stroke { key: 38, with: vec![37, 50] }.puts(),
                   [Put::Key(37, true), Put::Key(50, true), Put::Key(38, true), Put::Key(38, false), Put::Key(50, false), Put::Key(37, false)]);
        assert_eq!((number("f1"), number("f12"), number("f99"), number("x")), (Some(0xffbe), Some(0xffc9), None, None));
    }
}
