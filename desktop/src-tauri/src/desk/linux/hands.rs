// Working with the user's mouse and keyboard, after a yes: the app comes to the front, and what a hand does goes to its window and
// to no other. Asked again before each single thing: the window is in front, it is what would get it, the user holds nothing down
// and did not move the mouse.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::read::{Node, Obj, Snap};
use super::rules::state;
use super::screen::{matched, Fit, Put, Screen, Spot, Stroke, Win};
use super::{stopped, Clock, Found, LinuxDriver, Open, Way, ASK, NEVER};
use crate::desk::driver::{stayed, undisturbed, Act, AppId, Dir, Fail, Outcome, Target};
use crate::desk::risk::line_break;

/// For the window manager to bring an app to the front.
const FRONT: Duration = Duration::from_millis(1000);

const MENU: &str = "a menu is open, which takes the keys: press its line, or close it";
const GRABBED: &str = "another program has the keyboard for itself, as an open menu does: ask the user to close it";

/// The window that was read, on the screen.
pub(super) struct Hands<'a> {
    screen: &'a dyn Screen,
    win: Win,
    fit: Fit,
}

fn other(why: &str) -> Fail {
    Fail::Other(why.into())
}

impl Hands<'_> {
    fn pixel(&self, (x, y): (f64, f64)) -> (i32, i32) {
        let at = |n: usize, v: f64| self.win.area[n] + (self.fit.corner[n] + v * self.fit.scale).round() as i32;
        (at(0, x), at(1, y))
    }
    fn middle(&self) -> (i32, i32) {
        let [x, y, w, h] = self.win.area;
        (x + w / 2, y + h / 2)
    }

    /// `pointer`: where the pointer must still be.
    fn ours(&self, o: &Open, at: (i32, i32), pointer: Option<(f64, f64)>) -> Result<Spot, Fail> {
        o.alive()?;
        undisturbed(o.driver, o.app, true, pointer, o.since)?;
        // what the user typed is not told from the pointer
        if self.screen.idle().unwrap_or_default() < o.since.elapsed() {
            return Err(other("the user used the keyboard or the mouse"));
        }
        let spot = self.screen.spot(at, &o.clock(ASK)).map_err(|m| o.miss(m))?;
        if spot.active != Some(self.win.id) {
            return Err(Fail::Other(format!("{} is no longer in front", o.app.name)));
        }
        if spot.area != Some(self.win.area) {
            return Err(Fail::LookAgain);
        }
        if spot.held {
            return Err(other("a key or a button of the mouse is held down"));
        }
        Ok(spot)
    }

    /// This window is what the user would hit there.
    fn may_point(&self, o: &Open, at: (i32, i32), pointer: Option<(f64, f64)>) -> Result<(), Fail> {
        let spot = self.ours(o, at, pointer)?;
        let hit = spot.over.first().is_some_and(|w| w.frame == self.win.frame && w.pid == o.app.pid);
        if hit { Ok(()) } else { Err(other("something else is over that point")) }
    }

    /// `close`: what is sent is the key that closes a menu of the app itself.
    fn may_type(&self, o: &Open, close: bool) -> Result<(), Fail> {
        let spot = self.ours(o, self.middle(), o.pointer())?;
        if spot.keys != Some(self.win.frame) {
            return Err(other("another window has the keyboard"));
        }
        // a menu takes the keys wherever it is, and nobody judged its lines
        let own: Vec<bool> = spot.menus.iter().filter(|m| o.driver.part_of(o.app, m.0)).map(|m| m.1).collect();
        if (spot.grabbed || own.contains(&true)) && (own.is_empty() || !close) {
            return Err(other(if own.is_empty() { GRABBED } else { MENU }));
        }
        // a screen that is locked: the window manager does not know it, and it takes the keys from the window below
        if spot.over.first().is_some_and(|w| !w.managed && w.pid != o.app.pid) {
            return Err(other("something else is over the window"));
        }
        if spot.caps { Err(other("Caps Lock is on")) } else { Ok(()) }
    }

    fn send(&self, o: &Open, what: Vec<Put>) -> Result<(), Fail> {
        // whether it was done is not known then
        self.screen.send(what, &o.clock(ASK)).map_err(|m| match o.miss(m) {
            Fail::LookAgain => Fail::Partly("the X server did not take it".into(), None),
            f => f.began(None),
        })
    }

    /// Do `what` with the real pointer at a point, then put the pointer back, if the user did not take it. `same`: what was judged is
    /// still there.
    fn point(&self, o: &Open, at: (i32, i32), what: Vec<Put>, same: impl FnOnce() -> Result<(), Fail>) -> Result<(), Fail> {
        let was = o.pointer().ok_or(Fail::LookAgain)?;
        self.may_point(o, at, Some(was))?;
        self.send(o, vec![Put::Move(at.0, at.1)])?;
        let goal = (f64::from(at.0), f64::from(at.1));
        let r = if self.screen.pointer() == Some(goal) {
            sleep(Duration::from_millis(30));
            same().and_then(|()| self.may_point(o, at, Some(goal))).and_then(|()| self.send(o, what)).map(|()| {
                // the app must have taken it before the pointer leaves
                sleep(Duration::from_millis(80));
            })
        } else {
            Err(other("the pointer cannot go to that point"))
        };
        // moved from there by the user: it stays where they have it, and the caller sees that
        if stayed(Some(goal), self.screen.pointer()) {
            let back = vec![Put::Move(was.0 as i32, was.1 as i32)];
            let _ = self.screen.send(back, &Clock::new(ASK, &NEVER));   // also after a Stop
        }
        r
    }
}

impl LinuxDriver {
    fn hands(&self, o: &Open, s: &Snap) -> Result<Hands<'_>, Fail> {
        let screen = self.screen.as_deref().filter(|s| s.there()).ok_or_else(|| other("the mouse cannot be used here"))?;
        let clock = o.clock(ASK);
        let all = screen.windows(&clock).map_err(|m| o.miss(m))?;
        let active = screen.active(&clock).map_err(|m| o.miss(m))?.map(|a| a.0);
        let (win, fit) = matched(&all, o.app.pid, s.kit, s.title(), s.size(), active).map_err(other)?;
        Ok(Hands { screen, win: win.clone(), fit })
    }

    /// Bring the app to the front, find again what was judged, and do it.
    pub(super) fn in_front(&self, o: &Open, act: &Act, target: &Target, way: &Way, found: &Found, before: &Snap) -> Result<Outcome, Fail> {
        let hands = match self.hands(o, before) {
            Ok(h) => h,
            // without the mouse it does not matter where its window is
            Err(f) => return if way.by_hand() { Err(f) } else { self.finish(o, act, way, found, before) },
        };
        let old = hands.screen.active(&o.clock(ASK)).map_err(|m| o.miss(m))?;
        if old.is_some_and(|w| w.0 == hands.win.id) {
            return self.finish(o, act, way, found, before);
        }
        let r = (|| {
            o.may_act()?;
            self.bring(o.app, hands.win.id, hands.screen, &o.ended)?;
            sleep(Duration::from_millis(50));
            let before = self.read(o, true)?;
            let found = self.find(o, act, &before)?;
            if !target.holds(&found.target) {
                return Err(Fail::LookAgain);
            }
            let way = super::way(self.sys, act, &found, &before, true)?;
            self.finish(o, act, &way, &found, &before)
        })();
        // some apps say what has the focus only in front, so it stays there for the next look
        let keys = matches!(act, Act::Type(_) | Act::Key(_)) && r == Err(Fail::LookAgain);
        if let Some(old) = old.filter(|_| r.is_err() && !keys) {
            let clock = Clock::new(ASK, &NEVER);
            // not when the user went on to a third app
            if hands.screen.active(&clock).ok().flatten().is_some_and(|w| w.0 == hands.win.id) {
                let _ = hands.screen.activate(old.0, &clock);
            }
        }
        r
    }

    /// Asks the window manager, then looks.
    pub(super) fn bring(&self, app: &AppId, win: u32, screen: &dyn Screen, ended: &AtomicBool) -> Result<(), Fail> {
        let clock = Clock::new(FRONT + ASK, ended);
        let miss = |m| super::missed(m, "the X server");
        screen.activate(win, &clock).map_err(miss)?;
        let t = Instant::now();
        while screen.active(&clock).map_err(miss)?.map(|a| a.0) != Some(win) {
            if ended.load(Relaxed) {
                return Err(stopped());
            }
            if t.elapsed() >= FRONT {
                return Err(Fail::Other(format!("{} did not come to the front", app.name)));
            }
            sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    /// What a hand does. An error says that nothing was done, if it does not say otherwise.
    pub(super) fn by_hand(&self, o: &Open, act: &Act, way: &Way, f: &Found, s: &Snap) -> Result<(), Fail> {
        let hands = self.hands(o, s)?;
        // all it may press once more: it took time to find the window
        let clock = o.clock(ASK);
        for i in &f.touched {
            self.still(&s.nodes[*i], *i, s, &clock).map_err(|m| o.miss(m))?;
        }
        let same = || self.same_spot(o, act, way, f, s);
        match way {
            Way::Click(x, y) => {
                const LEFT: u8 = 1;
                hands.point(o, hands.pixel((*x, *y)), vec![Put::Button(LEFT, true), Put::Button(LEFT, false)], same)
            }
            Way::Wheel => {
                let Act::Scroll(_, dir, pages) = act else { return Err(Fail::LookAgain) };
                // one step is about three lines, a page about ten
                let (button, steps) = (match dir { Dir::Up => 4, Dir::Down => 5, Dir::Left => 6, Dir::Right => 7 }, usize::from((*pages).clamp(1, 20)) * 3);
                let on = f.at.and_then(|i| s.middle(i)).map_or_else(|| hands.middle(), |p| hands.pixel(p));
                hands.point(o, on, [Put::Button(button, true), Put::Button(button, false)].repeat(steps), same)
            }
            Way::Key(combo) => {
                let stroke = self.keyboard(o, &hands)?.combo(combo)?;
                self.focus_stays(o, f, s)?;
                hands.may_type(o, combo.key == "escape" && stroke.with.is_empty())?;
                hands.send(o, stroke.puts())
            }
            Way::Type => {
                let Act::Type(text) = act else { return Err(Fail::LookAgain) };
                self.type_text(o, &hands, text, f, s)
            }
            _ => Err(Fail::LookAgain),
        }
    }

    /// Right before a button goes down: what the act may hit is what was judged, and it is where it was.
    fn same_spot(&self, o: &Open, act: &Act, way: &Way, f: &Found, s: &Snap) -> Result<(), Fail> {
        let now = self.read(o, true)?;
        let found = self.find(o, act, &now)?;
        let hit = |f: &Found, s: &Snap| f.touched.iter().map(|i| (s.nodes[*i].obj.clone(), s.nodes[*i].control(String::new()).frame)).collect::<Vec<_>>();
        let goes = match (way, super::way(self.sys, act, &found, &now, true)?) {
            (Way::Click(x, y), Way::Click(a, b)) => (*x, *y) == (a, b),
            (Way::Wheel, Way::Wheel) => true,
            _ => false,
        };
        if goes && now.win == s.win && f.target.holds(&found.target) && hit(f, s) == hit(&found, &now) { Ok(()) } else { Err(Fail::LookAgain) }
    }

    fn keyboard(&self, o: &Open, hands: &Hands) -> Result<super::screen::Keyboard, Fail> {
        hands.screen.keyboard(&o.clock(ASK)).map_err(|m| o.miss(m))
    }

    /// What had the focus when the act was judged still has it.
    fn focus_stays(&self, o: &Open, f: &Found, s: &Snap) -> Result<(), Fail> {
        let Some(node) = f.focus.map(|i| &s.nodes[i]) else { return Ok(()) };
        let now = self.bus.ask(std::slice::from_ref(&node.obj), s.kit, &o.clock(ASK)).map_err(|m| o.miss(m))?.pop().flatten();
        if now.is_some_and(|n| n.states & state::FOCUSED != 0) { Ok(()) } else { Err(other("the focus moved")) }
    }

    fn type_text(&self, o: &Open, hands: &Hands, text: &str, f: &Found, s: &Snap) -> Result<(), Fail> {
        let keyboard = self.keyboard(o, hands)?;
        // all of it can be typed, or nothing is
        let text = text.replace("\r\n", "\n");
        let strokes: Vec<(char, Stroke)> = text.chars().map(|c| Ok((c, keyboard.letter(c)?))).collect::<Result<_, Fail>>()?;
        let one = |i: usize, c: char, stroke: &Stroke| {
            self.focus_stays(o, f, s)?;
            // what was typed so far may have opened something or switched a button on
            if i > 0 && line_break(c) && !self.same_return(o, f)? {
                return Err(other("another button would take Return"));
            }
            hands.may_type(o, false)?;
            hands.send(o, stroke.puts())
        };
        strokes.iter().enumerate().try_for_each(|(i, (c, stroke))| one(i, *c, stroke).map_err(|f| match f {
            Fail::Partly(why, _) => Fail::Partly(why, Some((i, strokes.len()))),
            f => f.began(Some((i, strokes.len()))),
        }))
    }

    /// Return presses what it pressed when the text was judged.
    fn same_return(&self, o: &Open, f: &Found) -> Result<bool, Fail> {
        let now = self.read(o, false)?;
        let button = |s: &Snap| s.default().map(|d| d.map(|i| (s.nodes[i].obj.clone(), s.nodes[i].name.clone())));
        let then: Option<(Obj, String)> = f.default.clone();
        Ok(button(&now)? == then && now.dialog() == f.target.dialog)
    }
}

/// Whether the middle of a control can be clicked: its place is known, and the point hits it and nothing that is in front of it.
pub(super) fn clickable(i: usize, n: &Node, s: &Snap) -> Option<(f64, f64)> {
    // the lines of an open menu are in a window of their own
    s.middle(i).filter(|_| n.role != "AXMenuItem").filter(|(x, y)| s.hit(*x, *y).0 == Some(i))
}
