// One act in an app that is not in front. The target is found and judged again, its element is asked once more, and what the act
// changed is read back. Waiting for a change to show is ported from win/executor.rs of the Windows client of Freefall 0.3.0, MIT,
// Copyright (c) 2026 Freefall contributors; the licence text is in THIRD-PARTY-NOTICES.

use std::sync::mpsc::Receiver;

use super::input::{self, Hand};
use super::rules::{against, astray, chord, has_caret, is_edit, kind, letters, masked, middle, mnemonics, needs_mouse, pages, press, return_checkable, stroke, takes, types, verdict, Ask, Chord, Go, Node, Said,
    Stroke, NO_KEYS, NO_PRESS, NO_SET, RETURN};
use super::*;
use crate::desk::driver::{undisturbed, Control};
use crate::desk::evidence::{at_rest, bare, evidence, one_break, renamed, set_changed, shows, typed_changed, Lines};
use crate::desk::risk::{is_text, line_break};
use crate::desk::system::System;

/// For a change to show. A change of nothing but numbers must hold for `TICK`: a clock ticks again by then.
const SETTLE: Duration = Duration::from_millis(1200);
const TICK: Duration = Duration::from_millis(1100);
const CALM: Duration = Duration::from_millis(400);
/// For the answer of the app before its window is read. One that opens a dialog answers when that is closed.
const ANSWER: Duration = Duration::from_millis(300);
/// For what was typed to arrive.
const ARRIVE: Duration = Duration::from_millis(50);
/// Between two letters, so that the app can keep up.
const PACE: Duration = Duration::from_millis(5);
/// The same for real letters. Windows counts the time of input in steps of 16 ms and tells only of the newest, so a key that the user
/// presses shows only in a step without one of ours.
const TOGETHER: Duration = Duration::from_millis(35);

/// The act of a session.
pub struct Acting<'a> {
    pub user: &'a WinDriver,
    pub app: &'a AppId,
    pub ended: &'a Arc<AtomicBool>,
    pub go: &'a Arc<Go>,
    pub since: Instant,
    /// With the user's own mouse and keyboard, in front; else in the background.
    pub front: bool,
    /// Where the pointer was when the act began.
    pub left: Option<(f64, f64)>,
}

/// How an act is done, settled before the app is touched. The numbers are the place in the reading and the window of Windows.
enum Way {
    Ask(usize, Ask),
    Replace(usize, isize, String),
    /// A classic button or drop-down.
    Button(usize, isize),
    /// On the control, or at a point of the screen.
    Click(usize, isize, Option<(f64, f64)>),
    Type(isize, Vec<char>),
    Key(isize, Stroke),
    /// A key for the window in front.
    Chord(isize, Chord),
    /// The area that scrolls, when it is known, and the wheel at a point of the screen.
    Wheel(Option<usize>, (f64, f64), Hand),
}

impl Way {
    /// The window that has the keys after it, as a user would expect who did the same.
    fn keys(&self, r: &Read) -> isize {
        match self {
            Way::Ask(i, Ask::Select | Ask::Set(_)) => r.tree.window_of(*i),
            Way::Replace(_, h, _) | Way::Click(_, h, _) | Way::Type(h, _) | Way::Key(h, _) => *h,
            Way::Ask(..) | Way::Button(..) | Way::Chord(..) | Way::Wheel(..) => 0,
        }
    }
    fn at(&self, r: &Read) -> Option<usize> {
        match self {
            Way::Ask(i, _) | Way::Replace(i, ..) | Way::Button(i, _) | Way::Click(i, ..) => Some(*i),
            Way::Type(..) | Way::Key(..) | Way::Chord(..) => r.tree.focus,
            Way::Wheel(i, ..) => *i,
        }
    }
    /// Where the arrow shows it. None: keys have no place.
    fn point(&self, r: &Read) -> Option<(f64, f64)> {
        match self {
            Way::Click(.., Some(p)) => Some(*p),
            Way::Ask(i, _) | Way::Replace(i, ..) | Way::Button(i, _) | Way::Click(i, _, None) => middle(r.tree.nodes[*i].raw.frame, r.win.frame),
            _ => None,
        }
    }
}

impl Acting<'_> {
    fn me(&self) -> &Inner {
        &self.user.0
    }
    fn clock(&self) -> Clock<'_> {
        Clock { app: self.app, ended: self.ended, until: Instant::now() + READ }
    }
    fn files(&self) -> bool {
        System::Windows.files(&self.app.id)
    }

    /// Asked as late as possible before each thing that is done.
    fn may(&self, r: &Read) -> Result<(), Fail> {
        self.there(r)?;
        self.alone(self.left)
    }

    fn there(&self, r: &Read) -> Result<(), Fail> {
        if self.ended.load(Relaxed) {
            return Err(stopped());
        }
        if started(self.app.pid) != Some(self.app.started) || owner_of(r.win.hwnd, &windows::class(r.win.hwnd)) != (self.app.pid, r.win.root) {
            return Err(Fail::LookAgain);
        }
        Ok(())
    }

    /// The user is not there. `pointer`: where it must be, when it is ours.
    fn alone(&self, pointer: Option<(f64, f64)>) -> Result<(), Fail> {
        undisturbed(self.user, self.app, self.front, pointer, self.since)?;
        if !self.front {
            return Ok(());
        }
        if user::holds() {
            return Err(Fail::Other("the user holds a key or a mouse button".into()));
        }
        if self.touched() { Err(Fail::Other("the user used the mouse or the keyboard".into())) } else { Ok(()) }
    }

    /// Since the act began. What we send is known here, so a key of the user shows too. The clock of input has steps of 16 ms.
    fn touched(&self) -> bool {
        user::idle() + Duration::from_millis(20) < self.since.elapsed()
    }

    /// The same before real input, which Windows gives to whatever is there: first what asks the app or takes long, then `last`.
    fn may_touch(&self, r: &Read, at: Option<(f64, f64)>, pointer: Option<(f64, f64)>, keys: Option<isize>) -> Result<(), Fail> {
        self.there(r)?;
        // for an app with more rights Windows drops it and says nothing
        same_rights(rights(std::process::id() as i32), rights(self.app.pid), &self.app.name)?;
        if !windows::is_on(r.win.hwnd) || stranger(self.app, r.win.hwnd) {
            return Err(Fail::Other("its window takes no input now, or another app shows something in it".into()));
        }
        if !answers(r.win.root) {
            return Err(no_answer(self.app));
        }
        self.last(r, at, pointer, keys)
    }

    /// The last look before real input, right before it goes out and while a Stop waits for it: only what Windows knows at once,
    /// nothing that asks the app. `at`: the point of a click; `keys`: the window that must get them.
    fn last(&self, r: &Read, at: Option<(f64, f64)>, pointer: Option<(f64, f64)>, keys: Option<isize>) -> Result<(), Fail> {
        self.there(r)?;
        if let Some(why) = astray(r.win.hwnd, windows::front_window(), at.map(windows::hit)) {
            return Err(Fail::Other(why.into()));
        }
        if keys.is_some_and(|h| windows::user_focus() != h) {
            return Err(Fail::Other("the focus moved".into()));
        }
        self.alone(pointer)
    }

    /// The same before a letter or a key: they go to what has the focus.
    fn may_type(&self, r: &Read, h: isize) -> Result<(), Fail> {
        if self.front { self.may_touch(r, None, self.left, Some(h)) } else { self.may_post(r, h, |t| t.text) }
    }

    /// The same before something is posted to a window: whose it is says Windows and not the app.
    fn may_post(&self, r: &Read, h: isize, fits: fn(&rules::Takes) -> bool) -> Result<(), Fail> {
        self.may(r)?;
        if thread_and_pid(h).1 != self.app.pid || !windows::is_in(r.win.root, h) || !fits(&takes(&windows::class(h))) {
            return Err(Fail::LookAgain);
        }
        let on = windows::is_on(h) && windows::is_on(r.win.hwnd);
        if let Some(why) = against(on, windows::user_focus() == h, || stranger(self.app, r.win.hwnd)) {
            return Err(Fail::Other(why.into()));
        }
        if answers(h) { Ok(()) } else { Err(no_answer(self.app)) }
    }

    /// Refuses what cannot work here.
    fn way(&self, act: &Act, at: Option<usize>, key: Option<Stroke>, r: &Read) -> Result<Way, Fail> {
        let t = &r.tree;
        let takes = |h: isize| takes(&windows::class(h));
        match act {
            Act::Press(_) | Act::Click(..) => match at.filter(|i| t.nodes[*i].press()) {
                Some(i) => {
                    let h = t.window_of(i);
                    if matches!(t.nodes[i].raw.kind, kind::BUTTON | kind::COMBO_BOX) && t.nodes[i].raw.hwnd == h && takes(h).button {
                        return Ok(Way::Button(i, h));
                    }
                    Ok(match press(&t.nodes[i], &windows::class(h), self.files())? {
                        Some(a) => Way::Ask(i, a),
                        None if t.nodes[i].raw.offscreen => return Err(Fail::Other("it is out of sight: scroll to it first".into())),
                        None => Way::Click(i, h, None),
                    })
                }
                None => {
                    let Act::Click(x, y) = act else { return Err(needs_mouse(NO_PRESS)) };
                    let (i, p) = t.spot(*x, *y).ok_or_else(|| needs_mouse(NO_PRESS))?;
                    let h = t.window_of(i);
                    let fits = takes(h).click && !t.nodes[i].is_web() && t.nodes[i].raw.enabled;
                    if fits { Ok(Way::Click(i, h, Some(p))) } else { Err(needs_mouse(NO_PRESS)) }
                }
            },
            Act::SetText(_, text) => {
                let i = at.ok_or(Fail::LookAgain)?;
                let (n, h) = (&t.nodes[i], t.nodes[i].raw.hwnd);
                if !n.is_text() {
                    return Err(Fail::Other("this is not a text field".into()));
                }
                if !n.raw.can.write {
                    return Err(needs_mouse(NO_SET));
                }
                if is_edit(&windows::class(h)) { Ok(Way::Replace(i, h, text.clone())) } else { Ok(Way::Ask(i, Ask::Set(text.clone()))) }
            }
            Act::Type(_) | Act::Key(_) => {
                // in Explorer no field has them, and a click gives them to none
                if t.keys == 0 && !self.files() {
                    return Err(Fail::Other("nothing in this window has the keys: click into a field first, or use set_text".into()));
                }
                let (web, can) = (t.focus.is_some_and(|i| t.nodes[i].is_web()), takes(t.keys));
                match (act, key) {
                    (Act::Type(text), _) if can.text && !web => Ok(Way::Type(t.keys, letters(text))),
                    (Act::Key(_), Some(k)) if can.keys && !web => Ok(Way::Key(t.keys, k)),
                    _ => Err(needs_mouse(NO_KEYS)),
                }
            }
            Act::Scroll(id, dir, n) => {
                let pages = pages(*dir, *n);
                let Ask::Pages { across, .. } = pages else { return Err(Fail::LookAgain) };
                let at = at.or(t.focus.filter(|_| id.is_none()));
                let area = t.area(at, across).or_else(|| t.area(None, across).filter(|_| id.is_none()));
                match (area, at.filter(|i| t.nodes[*i].raw.can.show && t.nodes[*i].raw.offscreen)) {
                    (Some(i), _) => Ok(Way::Ask(i, pages)),
                    (None, Some(i)) => Ok(Way::Ask(i, Ask::Show)),
                    _ if id.is_none() => Err(Fail::Other("it is not clear what to scroll: give the id of a control in it".into())),
                    _ => Err(needs_mouse("nothing around this control scrolls that way in the background")),
                }
            }
            Act::Open => Err(Fail::LookAgain),
        }
    }

    /// With the mouse and the keyboard. What works without them stays so where they cannot reach.
    fn real(&self, act: &Act, at: Option<usize>, r: &Read) -> Result<Way, Fail> {
        let t = &r.tree;
        let middle = |i: usize| middle(t.nodes[i].raw.frame, r.win.frame).filter(|_| !t.nodes[i].raw.offscreen);
        match act {
            Act::Press(_) | Act::Click(..) => {
                // one click may open a file, as the user has set it
                let quiet = self.files() && at.is_some_and(|i| matches!(t.nodes[i].raw.kind, kind::LIST_ITEM | kind::TREE_ITEM | kind::DATA_ITEM));
                let spot = match act {
                    Act::Click(x, y) => Some(t.spot(*x, *y).ok_or(Fail::LookAgain)?),
                    _ => at.and_then(|i| Some((i, middle(i)?))),
                };
                match spot.filter(|_| !quiet) {
                    Some((i, p)) => Ok(Way::Click(i, t.window_of(i), Some(p))),
                    None => self.way(act, at, None, r),
                }
            }
            Act::SetText(..) => self.way(act, at, None, r).map_err(|f| match f {
                Fail::NeedsMouse(why) => Fail::Other(format!("{why}: click into it, press ctrl+a and type the text")),
                f => f,
            }),
            Act::Type(_) | Act::Key(_) if t.keys == 0 => Err(Fail::Other("nothing in this window has the keys: click into a field first".into())),
            Act::Type(text) => Ok(Way::Type(t.keys, letters(text))),
            Act::Key(k) => Ok(Way::Chord(t.keys, chord(k, |c| input::find(t.keys, c))?)),
            Act::Scroll(id, dir, n) => {
                let Ask::Pages { across, back, n } = pages(*dir, *n) else { return Err(Fail::LookAgain) };
                let at = at.or(t.focus.filter(|_| id.is_none()));
                let area = t.area(at, across).or_else(|| t.area(None, across).filter(|_| id.is_none()));
                let Some(p) = at.or(area).map_or_else(|| super::rules::middle(r.win.frame, r.win.frame), middle) else { return self.way(act, at, None, r) };
                // three lines each, as Windows comes
                Ok(Way::Wheel(area, p, Hand::Wheel { across, by: i32::from(n) * if back { 3 } else { -3 } }))
            }
            Act::Open => Err(Fail::LookAgain),
        }
    }

    pub fn act(&self, act: &Act, judged: &Target) -> Result<Outcome, Fail> {
        if !self.front {
            return self.once(act, judged);
        }
        // a refusal before that leaves everything where it is
        let mut r = self.me().read(self.app, self.ended, true)?;
        if !judged.holds(&self.me().find(self.app, self.ended, act, &mut r)?.1) {
            return Err(Fail::LookAgain);
        }
        let (win, old) = (r.win.hwnd, windows::front_window());
        if old == win {
            return self.once(act, judged);
        }
        self.may(&r)?;
        if !windows::bring(win) {
            return Err(not_in_front(self.app));
        }
        sleep(Duration::from_millis(50));
        let done = self.once(act, judged);
        // an app that was not in front may not have said where its keys go, so this one stays there for the next look
        let keys = matches!((act, &done), (Act::Type(_) | Act::Key(_), Err(Fail::LookAgain)));
        // not when something was done, and not under the hands of a user who took over or went on to a third app
        let back = done.is_err() && !keys && !matches!(done, Err(Fail::Partly(..))) && old != 0 && !self.touched() && windows::front_window() == win && windows::bring(old);
        done.map_err(|f| if back || windows::front_window() != win { f } else { told(f, &format!("; “{}” was left in front", self.app.name)) })
    }

    fn once(&self, act: &Act, judged: &Target) -> Result<Outcome, Fail> {
        let key = match act {
            Act::Key(k) if !self.front => Some(stroke(k)?),
            _ => None,
        };
        let mut r = self.me().read(self.app, self.ended, true)?;
        let (at, target) = self.me().find(self.app, self.ended, act, &mut r)?;
        if !judged.holds(&target) {
            return Err(Fail::LookAgain);
        }
        let way = if self.front { self.real(act, at, &r)? } else { self.way(act, at, key, &r)? };
        let keys = way.keys(&r);
        let done = self.finish(act, &way, &target, &r);
        if !self.front && keys != 0 && done.is_ok() && takes(&windows::class(keys)).keys {
            // it ends with the session, and when the app gives the keys to something else itself
            let _ = self.me().note(self.app, self.ended, |n| n.keys = Some((keys, windows::focus(r.win.root))));
        }
        done
    }

    /// The control once more: it is still what was read. Gives where it is now.
    fn still(&self, i: usize, r: &Read) -> Result<[f64; 4], Fail> {
        let n = &r.tree.nodes[i];
        let now = Node::new(uia::again(&r.els[i], &self.clock())?, r.tree.nodes.get(n.up).filter(|_| i != 0).map(|p| (n.up, p)));
        if n.still(&now) { Ok(now.raw.frame) } else { Err(Fail::LookAgain) }
    }

    /// All that was judged, read once more: it still holds, in a window that did not move.
    fn same(&self, act: &Act, judged: &Target, r: &Read) -> Result<Read, Fail> {
        let mut now = self.me().read(self.app, self.ended, true)?;
        let target = self.me().find(self.app, self.ended, act, &mut now)?.1;
        if judged.holds(&target) && now.bounds() == r.bounds() { Ok(now) } else { Err(Fail::LookAgain) }
    }

    /// The same for a click: a point hits whatever came there meanwhile.
    fn same_spot(&self, act: &Act, judged: &Target, r: &Read, i: usize, at: (f64, f64)) -> Result<(), Fail> {
        let now = self.same(act, judged, r)?;
        let there = now.tree.same_spot(&r.tree, i, at) && self.still(i, r)? == r.tree.nodes[i].raw.frame && bounds(r.win.hwnd) == r.win.frame;
        if there { Ok(()) } else { Err(Fail::LookAgain) }
    }

    /// The same for keys, which go wherever the focus is.
    fn same_keys(&self, act: &Act, judged: &Target, r: &Read, h: isize) -> Result<(), Fail> {
        if self.same(act, judged, r)?.tree.keys == h { Ok(()) } else { Err(Fail::LookAgain) }
    }

    /// Touches the app. An error says that nothing was done, if it does not say otherwise. Gives where its answer comes, when there
    /// may be one later.
    fn perform(&self, act: &Act, way: &Way, judged: &Target, r: &Read) -> Result<(Said, Option<Receiver<Said>>), Fail> {
        let refused = || Fail::Other("Windows did not let the app have it".into());
        // the gate looked at the user before the reading, which took time
        self.may(r)?;
        let more = !judged.under.is_empty() || !judged.dialog.is_empty() || judged.default.is_some();   // than the control itself was judged
        match way {
            Way::Click(..) => (),   // asks with its point
            Way::Key(h, _) | Way::Chord(h, _) => self.same_keys(act, judged, r, *h)?,
            Way::Type(h, _) if more => self.same_keys(act, judged, r, *h)?,
            _ if more => self.same(act, judged, r).map(|_| ())?,
            _ => (),
        }
        if let Some(i) = way.at(r) {
            self.still(i, r)?;
        }
        if let Some(p) = way.point(r).filter(|_| !self.front) {
            arrow::show(r.win.hwnd, p, self.ended.clone());
        }
        let later: Box<dyn FnOnce() -> Said + Send> = match way {
            Way::Ask(i, what) => {
                let (el, what, go) = (uia::Moved::new(&r.els[*i]), what.clone(), self.go.clone());
                Box::new(move || el.ask(&what, || !go.is_over()))
            }
            Way::Replace(_, h, text) => {
                self.may_post(r, *h, |t| t.text)?;
                let (h, text, go) = (*h, text.clone(), self.go.clone());
                Box::new(move || input::replace(h, &text, || !go.is_over()))
            }
            Way::Click(i, h, p) => {
                let [x, y, w, hh] = r.tree.nodes[*i].raw.frame;
                let p = p.unwrap_or((x + w / 2.0, y + hh / 2.0));
                self.same_spot(act, judged, r, *i, p)?;
                if self.front {
                    return self.hand(r, p, Hand::Click);
                }
                self.may_post(r, *h, |t| t.click)?;
                return if self.go.send(None, || self.may(r).map(|()| input::click(*h, p)))?? { Ok((Said::Yes, None)) } else { Err(refused()) };
            }
            Way::Button(_, h) => {
                let open = input::is_open(*h);
                self.may_post(r, *h, |t| t.button)?;
                return if self.go.send(None, || self.may(r).map(|()| input::button(*h, open)))?? { Ok((Said::Yes, None)) } else { Err(refused()) };
            }
            Way::Key(h, k) => {
                if matches!(k, Stroke::Char(_)) && !input::takes_letters(*h) {
                    return Err(needs_mouse(NO_KEYS));
                }
                self.may_post(r, *h, |t| t.keys)?;
                return match self.go.send(None, || self.may(r).map(|()| input::key(*h, *k)))?? {
                    Said::Yes => Ok((Said::Yes, None)),
                    Said::No => Err(refused()),
                    _ => Err(refused().began(None)),
                };
            }
            Way::Chord(h, keys) => {
                let letter = types(keys);
                if letter && mnemonics(&windows::class(*h)) && !input::takes_letters(*h) {
                    return Err(Fail::Other(NO_LETTERS.into()));
                }
                self.may_type(r, *h)?;
                return match self.go.send(None, || self.last_key(r, *h, letter).map(|()| input::chord(keys)))?? {
                    Said::Yes => Ok((Said::Yes, None)),
                    Said::No => Err(refused()),
                    _ => Err(refused().began(None)),
                };
            }
            Way::Wheel(_, p, hand) => return self.hand(r, *p, *hand),
            Way::Type(h, text) => return self.type_text(act, *h, text, judged, r).map(|()| (Said::Yes, None)),
        };
        self.may(r)?;
        self.go.send(None, || ())?;
        // there is none when the thread did not begin
        let answers = windows::start(later).ok_or_else(|| Fail::Other("Windows gives no more threads".into()))?;
        match answers.recv_timeout(ANSWER) {
            Ok(said) => Ok((said, None)),
            Err(_) => Ok((Said::Unsure, Some(answers))),
        }
    }

    /// The real mouse at a point of the window in front.
    fn hand(&self, r: &Read, p: (f64, f64), what: Hand) -> Result<(Said, Option<Receiver<Said>>), Fail> {
        self.may_touch(r, Some(p), self.left, None)?;
        // the last look again when the pointer has come there
        let done = input::at(p, what, |inputs| self.go.send(None, || self.last(r, Some(p), Some(p), None).map(|()| user::send(inputs)))?)?;
        let refused = || Fail::Other("Windows did not let the app have it".into());
        match done {
            Said::Yes => Ok((Said::Yes, None)),
            Said::No => Err(refused()),
            _ => Err(refused().began(None)),
        }
    }

    /// The last look before a key of the real keyboard. A letter would choose in a menu that is open there.
    fn last_key(&self, r: &Read, h: isize, letter: bool) -> Result<(), Fail> {
        self.last(r, None, self.left, Some(h))?;
        if letter && windows::in_menu(r.win.root) { Err(Fail::Other("a menu is open there, and a letter would choose in it".into())) } else { Ok(()) }
    }

    fn type_text(&self, act: &Act, h: isize, text: &[char], judged: &Target, r: &Read) -> Result<(), Fail> {
        let (n, focus) = (text.len(), windows::focus(r.win.root));
        let (stays, in_field) = (input::keeps_return(h), judged.control.as_ref().is_some_and(is_text));
        let other = |why: &str| Fail::Other(why.into());
        let held = || r.tree.focus.and_then(|i| self.field(i, r));
        let first = held();
        // never half a text: what cannot be checked before its Return sends is refused before anything is typed
        if !return_checkable(text, stays, first.as_ref().map(|f| (f.0.is_empty(), f.1.is_some()))) {
            return Err(other("a Return in this text cannot be checked before it sends, as the field cannot be read back with its caret: type the text without Return, look, and then press Return as a key"));
        }
        let letters_press = !self.front || mnemonics(&windows::class(h));
        // in a page all elements share one window, whose focus says nothing of theirs
        let shared = self.front && r.tree.focus.is_some_and(|i| r.tree.nodes[i].raw.hwnd == 0);
        // since the last Return that did not stay: which letter was the first, and what the field held before it
        let mut line: Option<(usize, _)> = None;
        let mut one = |i: usize, c: char| {
            self.may_type(r, h)?;
            if i > 0 && windows::focus(r.win.root) != focus {
                return Err(other("the focus moved"));
            }
            if shared && i > 0 && i % 16 == 0 {
                self.same_keys(act, judged, r, h)?;
            }
            if line.is_none() {
                line = Some((i, if i > 0 { self.took(held)? } else { first.clone() }));
            }
            // the keyboard itself asks that too, but a window that was not tried may not know the question
            if c != '\n' && letters_press && !input::takes_letters(h) {
                return Err(if i > 0 { other(NO_KEYS) } else { needs_mouse(NO_KEYS) });
            }
            // what was typed so far may have opened something, switched a button on, or been made into something else
            let sends = c == '\n' && !stays;
            if sends || (c == ' ' && !in_field) {
                if let Some((from, was)) = line.as_ref().filter(|l| sends && l.0 < i) {
                    let (now, typed) = (self.took(held)?, text[*from..i].iter().collect::<String>());
                    // an empty field has its caret at the start
                    let at = |(v, caret): &(String, Option<(usize, usize)>)| caret.or(v.is_empty().then_some((0, 0)));
                    if !was.as_ref().zip(now).is_some_and(|(was, now)| typed_changed(&was.0, at(was), &now.0, &typed) == Some(true)) {
                        return Err(other("the field does not show just what was typed, so Return was not pressed"));
                    }
                }
                self.same_keys(act, judged, r, h)?;
                self.may_type(r, h)?;
            }
            if sends {
                line = None;
            }
            let key = if c == '\n' { RETURN } else { Stroke::Char(c) };
            let real = || match key {
                Stroke::Key(k, far) => input::chord(&Chord::Keys(vec![(k, far)])),
                Stroke::Char(c) => input::chord(&Chord::Char(c)),
            };
            let send = || if self.front { self.last_key(r, h, c != '\n').map(|()| real()) } else { self.may(r).map(|()| input::key(h, key)) };
            match self.go.send(Some((i + 1, n)), send)?? {
                Said::Yes => Ok(()),
                Said::No => Err(other("Windows did not let the app have it")),
                _ => Err(other("Windows let the app have only half of a letter").began(Some((i, n)))),
            }
        };
        let mut all = || text.iter().enumerate().try_for_each(|(i, c)| {
            one(i, *c).map_err(|f| if i > 0 { f.began(Some((i, n))) } else { f })?;
            sleep(if self.front { TOGETHER } else { PACE });
            Ok(())
        });
        if self.front { user::hearing_keys(all) } else { all() }
    }

    /// What the field holds once that stands still: messages that are posted wait in a line, and a question passes them.
    fn took<T: PartialEq>(&self, held: impl Fn() -> T) -> Result<T, Fail> {
        let held = || { sleep(ARRIVE); held() };
        let (until, mut was) = (Instant::now() + SETTLE, held());
        while Instant::now() < until {
            let now = held();
            if now == was { return Ok(now) }
            was = now;
        }
        Err(Fail::Other("the app has not taken all of it yet".into()))
    }

    /// What a field holds now, and where its caret is. None: it is secret or did not say, and an empty text would look like a change.
    fn field(&self, i: usize, r: &Read) -> Option<(String, Option<(usize, usize)>)> {
        let n = &r.tree.nodes[i];
        let h = n.raw.hwnd;
        let classic = h != 0 && has_caret(&windows::class(h));
        (!n.raw.password).then(|| uia::value(&r.els[i])).flatten().map(|v| (v, if classic { input::caret(h) } else { None }))
    }

    /// Do the act on the target that was found, and read what it changed.
    fn finish(&self, act: &Act, way: &Way, target: &Target, r: &Read) -> Result<Outcome, Fail> {
        let secure = target.control.as_ref().is_some_and(|c: &Control| c.secure);
        let writes = matches!(act, Act::SetText(..) | Act::Type(_));
        let in_field = (writes || matches!(act, Act::Key(_))) && target.control.as_ref().is_some_and(is_text);
        let text = way.at(r).filter(|_| in_field).and_then(|i| Some((i, self.field(i, r)?)));
        // what the control itself says of the act
        let own = |i: usize, what: &Ask| match what {
            Ask::Select => uia::is_chosen(&r.els[i]).map(|c| [f64::from(u8::from(c)), 0.0]),
            Ask::Pages { .. } => uia::scrolled(&r.els[i]),
            _ => None,
        };
        let own = |way: &Way| match way {
            Way::Ask(i, what) => own(*i, what),
            Way::Click(i, _, None) => own(*i, &Ask::Select),
            Way::Wheel(Some(i), ..) => uia::scrolled(&r.els[*i]),
            _ => None,
        };
        let (was, focus) = (own(way), windows::focus(r.win.root));
        let (mut said, mut later) = self.perform(act, way, target, r).inspect_err(|_| arrow::hide())?;

        if secure && writes {
            return Ok(Outcome::NotKnown);   // what it changed is not readable
        }
        let Ok(then) = self.me().note(self.app, self.ended, |n| std::mem::take(&mut n.lines)) else { return Ok(Outcome::NotKnown) };
        let before = r.tree.lines();
        let then: Vec<_> = then.into_iter().map(|t| renamed(&before, t)).collect();
        let (then_bare, before_bare) = (then.iter().map(bare).collect::<Vec<_>>(), bare(&before));
        let focus_counts = matches!(way, Way::Click(..) | Way::Key(..) | Way::Chord(..));
        let opens = returns(act) && self.files();
        let t = Instant::now();
        // since when only numbers differ, and how they stood a moment later, when a scroll has come to its end
        let (mut ticked, mut stood): (Option<Instant>, Option<(Instant, Lines<Vec<i32>>)>) = (None, None);
        loop {
            // what changes while a reading is made may be missing in it, so one that began later has the last word
            let (settled, began) = (t.elapsed() >= SETTLE, Instant::now());
            if text.is_some() && self.hidden(r) {
                let _ = self.me().read(self.app, self.ended, true);   // else the field says what it held before
            }
            let field = text.as_ref().and_then(|(i, was)| self.field(*i, r).map(|now| (was, now)));
            if let Act::SetText(_, want) = act {
                let changed = field.as_ref().and_then(|(was, now)| set_changed(&was.0, &now.0, want));
                if changed == Some(true) {
                    return Ok(Outcome::Done);
                }
                if let Some(s) = later.as_ref().and_then(|l| l.try_recv().ok()) {
                    (said, later) = (s, None);
                }
                if self.ended.load(Relaxed) {
                    return Ok(Outcome::NotKnown);
                }
                if settled || matches!(said, Said::No | Said::Off) {
                    let (hidden, same) = (self.hidden(r), field.as_ref().is_some_and(|(was, _)| one_break(&was.0) == one_break(want)));
                    return match field {
                        // it hides what it holds, so that is told to nobody
                        Some((_, now)) if masked(&now.0) => Ok(Outcome::NotKnown),
                        // it says yes and does nothing, as the text of a code editor does
                        Some(_) if changed == Some(false) && said == Said::Yes && !hidden && !same => Err(needs_mouse(NO_SET)),
                        Some(_) if changed.is_none() && said == Said::Yes => Ok(Outcome::NotKnownBecause("the field holds something else now than was asked for")),
                        _ => verdict(changed, said, hidden, NO_SET),
                    };
                }
                sleep(Duration::from_millis(80));
                continue;
            }
            // the field holds what it held before: what was typed may have been sent
            let sent = matches!((act, &field), (Act::Type(t), Some((was, now))) if t.chars().any(line_break) && one_break(&was.0) == one_break(&now.0));
            let only_field = matches!(act, Act::Type(_)) && text.is_some() && !sent;
            let unread = in_field && field.is_none();
            let mut changed = match (act, field) {
                (Act::Type(t), Some((was, now))) => typed_changed(&was.0, was.1, &now.0, t),
                (_, Some((was, now))) => Some(now.0 != was.0 || (was.1.is_some() && now.1.is_some() && now.1 != was.1)),
                _ => None,
            };
            let now = own(way);
            if let (Some(a), Some(b)) = (was, now) {
                changed = Some(a != b);
            } else if changed != Some(true) && !only_field {
                changed = self.others(r, &before).and_then(|now| {
                    let Some(now) = now else { return Some(true) };
                    if let Act::Type(t) = act {
                        // it shows without the Return that sent it; in a field that is not known it must all be there
                        return shows(&then, &before, now, if sent { t.trim_matches(line_break) } else { t });
                    }
                    if focus_counts && windows::focus(r.win.root) != focus {
                        return Some(true);
                    }
                    let lines = renamed(&before, now);
                    let e = evidence(&then, &before, &lines);
                    if e != Some(true) || evidence(&then_bare, &before_bare, &bare(&lines)) == Some(true) {
                        return e;
                    }
                    if let Some((at, then_stood)) = &stood {
                        let still = at.elapsed() >= TICK && evidence(&then, &before, &at_rest(then_stood, lines)) == Some(true);
                        return still.then_some(true);
                    }
                    if ticked.get_or_insert_with(Instant::now).elapsed() >= CALM {
                        stood = Some((Instant::now(), lines));
                    }
                    None
                });
            }
            if unread {
                changed = changed.filter(|c| *c);
            }
            if let Some(s) = later.as_ref().and_then(|l| l.try_recv().ok()) {
                (said, later) = (s, None);
            }
            let over = ticked.map_or(settled, |at| began.saturating_duration_since(at) >= CALM + TICK + Duration::from_millis(400));
            if changed == Some(true) || over || matches!(said, Said::No | Said::Off) {
                if opens && changed != Some(true) && said == Said::Yes {
                    return Ok(Outcome::NotKnownBecause("what it opened may be in another app"));
                }
                return verdict(changed, said, changed == Some(false) && self.hidden(r), NO_PRESS);
            }
            if self.ended.load(Relaxed) {
                return Ok(Outcome::NotKnown);
            }
            sleep(Duration::from_millis(80));
        }
    }

    /// A web engine that nobody sees may report what was there before.
    fn hidden(&self, r: &Read) -> bool {
        r.web && covered(bounds(r.win.hwnd), &screens(), &above(&windows::list(), r.win.hwnd))
    }

    /// What every element says now. None: not known. Some(None): the window closed, or another one of the app opened over it.
    fn others(&self, r: &Read, before: &Lines<Vec<i32>>) -> Option<Option<Lines<Vec<i32>>>> {
        // an app that shows a dialog may answer slowly, so first without it
        if !windows::list().iter().any(|w| w.hwnd == r.win.hwnd && w.on_screen()) {
            return Some(None);
        }
        let other = self.me().window(self.app).ok()?.1.hwnd;
        if other != r.win.hwnd {
            return (!r.all.iter().any(|w| w.hwnd == other && w.on_screen())).then_some(None);
        }
        let now = self.me().read(self.app, self.ended, true).ok().filter(|n| n.win.hwnd == other)?;
        // what is missing from a reading would look like a change
        (!r.tree.partial && !now.tree.partial && !before.is_empty()).then(|| Some(now.tree.lines()))
    }
}

const NO_LETTERS: &str = "what has the focus there takes no letters, and a letter would press a button of its window";

/// The same failure, with more said.
fn told(f: Fail, more: &str) -> Fail {
    match f {
        Fail::Other(t) => Fail::Other(t + more),
        Fail::Partly(t, n) => Fail::Partly(t + more, n),
        Fail::NeedsMouse(t) => Fail::NeedsMouse(t + more),
        f => f,
    }
}
