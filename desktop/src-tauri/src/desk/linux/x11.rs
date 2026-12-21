// The X server itself: the windows on the screen and whose they are, the picture of one of them also while others cover it, and the
// mouse and the keyboard. Only on X11: under Wayland this is never used, also when there is an X server beside it. The calls follow
// x11.rs, monitor.rs and pixels.rs of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the licence text is in
// THIRD-PARTY-NOTICES. One thread has the connection and does one question after the other, so who asks never hangs with it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{sleep, spawn};
use std::time::{Duration, Instant};

use gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::errors::{ConnectionError, ReplyError, ReplyOrIdError};
use x11rb::protocol::composite::{self, ConnectionExt as _};
use x11rb::protocol::damage::{self, ConnectionExt as _};
use x11rb::protocol::res::{self, ConnectionExt as _};
use x11rb::protocol::screensaver::{self, ConnectionExt as _};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::protocol::xtest::{self, ConnectionExt as _};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::line::Line;
use super::read::{is_over, Clock, Miss, MAX_NAME};
use super::rules::cut;
use super::screen::{cut_out, shown, smaller, users, Area, Keyboard, Ours, Over, Put, Screen, Spot, Win, CHAR};
use super::{lock, NEVER};
use crate::desk::session::PICTURE_MAX;

/// Nobody waits longer for the X server.
const ONE: Duration = Duration::from_millis(1500);
/// For an app to draw its window afresh, and for what it then still adds.
const DRAW: Duration = Duration::from_millis(1000);
const REST: Duration = Duration::from_millis(100);
/// A button stays down for this long.
const CLICK: u32 = 30;
/// So large a window is never read; so many windows are looked at, and so many parts of one.
pub const MAX_PIXELS: i64 = 36_000_000;
const MAX_WINDOWS: usize = 256;
/// So much that happened is taken in at once.
const MAX_EVENTS: usize = 10_000;

/// Why a question has no answer.
#[derive(Debug)]
enum Bad {
    /// What it was about is not there any more.
    Gone,
    /// The connection is over.
    Dead,
}

type Got<T> = Result<T, Bad>;

impl From<ConnectionError> for Bad {
    fn from(_: ConnectionError) -> Bad {
        Bad::Dead
    }
}
impl From<ReplyError> for Bad {
    fn from(e: ReplyError) -> Bad {
        if matches!(e, ReplyError::X11Error(_)) { Bad::Gone } else { Bad::Dead }
    }
}
impl From<ReplyOrIdError> for Bad {
    fn from(e: ReplyOrIdError) -> Bad {
        if matches!(e, ReplyOrIdError::X11Error(_)) { Bad::Gone } else { Bad::Dead }
    }
}

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_CLIENT_LIST_STACKING,
        _NET_ACTIVE_WINDOW,
        _NET_WM_PID,
        _NET_WM_NAME,
        _NET_FRAME_EXTENTS,
        _GTK_FRAME_EXTENTS,
        _NET_CURRENT_DESKTOP,
        _NET_WM_DESKTOP,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_COMBO,
        _NET_WM_WINDOW_TYPE_DND,
        _NET_WM_WINDOW_TYPE_NOTIFICATION,
        _NET_WM_WINDOW_TYPE_TOOLTIP,
        _NET_WM_WINDOW_TYPE_UTILITY,
        UTF8_STRING,
    }
}

/// A window whose picture is kept by the server, so that it is whole also under others. What was on the screen at its place is in it
/// until the app has drawn there.
struct Kept {
    pid: i32,
    damage: u32,
    size: [u16; 2],
    /// The window without the frame, in the frame; what of it was not drawn yet; since when there is nothing left of that.
    area: Area,
    left: Vec<Area>,
    whole: Option<Instant>,
    /// The app was asked to draw it all.
    asked: bool,
}

impl Kept {
    fn afresh(&mut self) {
        (self.left, self.whole, self.asked) = (vec![self.area], None, false);
    }
}

enum Shot {
    Wait,
    Is(Vec<u8>, [i32; 2]),
    Not(&'static str),
}

struct X {
    conn: RustConnection,
    root: u32,
    atoms: Atoms,
    pictures: bool,
    shapes: bool,
    kept: HashMap<u32, Kept>,
    ours: Option<Ours>,
    clicks: Arc<Clicks>,
    /// A window that is never on the screen.
    nowhere: u32,
}

/// The last click of the user, and how many of our own are on their way.
#[derive(Default)]
struct Clicks {
    last: Mutex<Option<Instant>>,
    ours: AtomicU32,
    /// Somebody listens.
    on: AtomicBool,
}

/// Listens for clicks on a connection of its own. Nothing else is asked for: what the user types is never heard.
fn listen(clicks: Arc<Clicks>) -> Option<()> {
    let (conn, screen) = RustConnection::connect(None).ok()?;
    let root = conn.setup().roots[screen].root;
    conn.xinput_xi_query_version(2, 2).ok()?.reply().ok()?;
    let all = conn.xinput_xi_query_device(0u16).ok()?.reply().ok()?.infos;
    let made: Vec<u16> = all.iter().filter(|d| String::from_utf8_lossy(&d.name).to_lowercase().contains("xtest")).map(|d| d.deviceid).collect();
    const ALL_MASTERS: u16 = 1;
    let mask = vec![xinput::XIEventMask::RAW_BUTTON_PRESS];
    conn.xinput_xi_select_events(root, &[xinput::EventMask { deviceid: ALL_MASTERS, mask }]).ok()?.check().ok()?;
    clicks.on.store(true, Relaxed);
    while let Ok(e) = conn.wait_for_event() {
        if Arc::strong_count(&clicks) == 1 {
            break;   // the connection it listens for is over
        }
        // 4 to 7 are the wheel
        let Event::XinputRawButtonPress(e) = e else { continue };
        let ours = made.contains(&e.sourceid) && clicks.ours.load(Relaxed) > 0;   // only this thread takes from it
        if ours {
            clicks.ours.fetch_sub(1, Relaxed);
        }
        if !ours && !(4..=7).contains(&e.detail) {
            *lock(&clicks.last) = Some(Instant::now());
        }
    }
    clicks.on.store(false, Relaxed);
    None
}

impl X {
    fn connect() -> Option<(X, bool)> {
        let (conn, screen) = RustConnection::connect(None).ok()?;
        let root = conn.setup().roots[screen].root;
        let atoms = Atoms::new(&conn).ok()?.reply().ok()?;
        let has = |name| conn.extension_information(name).ok().flatten().is_some();
        // who a window belongs to is asked since 1.2
        let owners = has(res::X11_EXTENSION_NAME) && conn.res_query_version(1, 2).ok()?.reply().is_ok_and(|v| (v.server_major, v.server_minor) >= (1, 2));
        let pictures = owners && has(composite::X11_EXTENSION_NAME) && has(damage::X11_EXTENSION_NAME)
            && conn.composite_query_version(0, 4).ok()?.reply().is_ok_and(|v| (v.major_version, v.minor_version) >= (0, 2))
            && conn.damage_query_version(1, 1).ok()?.reply().is_ok();
        // without the time of the last input nobody knows whether the user is at it
        let mouse = owners && has(xtest::X11_EXTENSION_NAME) && has(screensaver::X11_EXTENSION_NAME)
            && conn.xtest_get_version(2, 2).ok()?.reply().is_ok() && conn.screensaver_query_info(root).ok()?.reply().is_ok();
        let clicks = Arc::<Clicks>::default();
        if has(xinput::X11_EXTENSION_NAME) {
            let heard = clicks.clone();
            spawn(move || listen(heard));
        }
        let shapes = has(shape::X11_EXTENSION_NAME);
        let nowhere = conn.generate_id().ok()?;
        conn.create_window(0, nowhere, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, x11rb::COPY_FROM_PARENT, &CreateWindowAux::new()).ok()?.check().ok()?;
        Some((X { conn, root, atoms, pictures, shapes, kept: HashMap::new(), ours: None, clicks, nowhere }, mouse))
    }

    // ---------- windows ----------

    fn numbers(&self, w: u32, what: u32, max: u32) -> Got<Vec<u32>> {
        Ok(self.conn.get_property(false, w, what, AtomEnum::ANY, 0, max)?.reply()?.value32().map(Iterator::collect).unwrap_or_default())
    }

    /// The process that has the connection a window was made on.
    fn owner(&self, w: u32) -> Got<Option<i32>> {
        let of = res::ClientIdSpec { client: w, mask: res::ClientIdMask::LOCAL_CLIENT_PID };
        let r = self.conn.res_query_client_ids(&[of])?.reply();
        match r.map_err(Bad::from) {
            Ok(r) => Ok(r.ids.iter().find_map(|i| i.value.first()).and_then(|p| i32::try_from(*p).ok()).filter(|p| *p > 0)),
            Err(Bad::Gone) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The window right on the screen that this one is in.
    fn frame(&self, mut w: u32) -> Got<u32> {
        for _ in 0..32 {
            let up = self.conn.query_tree(w)?.reply()?.parent;
            if up == self.root || up == x11rb::NONE {
                return Ok(w);
            }
            w = up;
        }
        Err(Bad::Gone)
    }

    fn list(&self) -> Got<Vec<u32>> {
        self.numbers(self.root, self.atoms._NET_CLIENT_LIST_STACKING, MAX_WINDOWS as u32)
    }

    fn window(&self, id: u32) -> Got<Option<Win>> {
        let (c, a) = (&self.conn, &self.atoms);
        let (attributes, size, at) = (c.get_window_attributes(id)?, c.get_geometry(id)?, c.translate_coordinates(id, self.root, 0, 0)?);
        let name = c.get_property(false, id, a._NET_WM_NAME, a.UTF8_STRING, 0, MAX_NAME as u32)?;
        let old_name = c.get_property(false, id, AtomEnum::WM_NAME, AtomEnum::ANY, 0, MAX_NAME as u32)?;
        let (attributes, size, at) = (attributes.reply()?, size.reply()?, at.reply()?);
        let (name, old_name) = (name.reply()?.value, old_name.reply()?.value);
        let away = attributes.map_state != MapState::VIEWABLE;
        if away {
            const ALL: u32 = !0;
            let of = |w, what| Ok::<_, Bad>(self.numbers(w, what, 1)?.first().copied());
            let (on, now) = (of(id, a._NET_WM_DESKTOP)?, of(self.root, a._NET_CURRENT_DESKTOP)?);
            if on == now || on == Some(ALL) || on.is_none() || now.is_none() {
                return Ok(None);   // it is minimized, or not there yet
            }
        }
        let four = |what| self.numbers(id, what, 4).map(|v| <[u32; 4]>::try_from(v).unwrap_or_default().map(|n| n.min(10_000) as i32));
        let title = String::from_utf8_lossy(if name.is_empty() { &old_name } else { &name }).into_owned();
        Ok(Some(Win {
            id, frame: self.frame(id)?, pid: self.owner(id)?, says: self.numbers(id, a._NET_WM_PID, 1)?.first().map(|p| *p as i32),
            title: cut(&title, MAX_NAME).into(), area: [at.dst_x.into(), at.dst_y.into(), size.width.into(), size.height.into()],
            around: four(a._NET_FRAME_EXTENTS)?, shadow: four(a._GTK_FRAME_EXTENTS)?, away,
        }))
    }

    fn windows(&self) -> Got<Vec<Win>> {
        let mut out = vec![];
        for id in self.list()? {
            match self.window(id) {
                Ok(w) => out.extend(w),
                Err(Bad::Gone) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    fn active(&self) -> Got<Option<u32>> {
        Ok(self.numbers(self.root, self.atoms._NET_ACTIVE_WINDOW, 1)?.first().copied().filter(|w| *w != 0))
    }

    /// Everything that lies in a window, however deep. Too much of it: an error, as then nobody knows whose it is.
    fn within(&self, w: u32) -> Got<Vec<u32>> {
        let mut all = vec![w];
        let mut at = 0;
        while let Some(w) = all.get(at) {
            all.extend(self.conn.query_tree(*w)?.reply()?.children);
            at += 1;
            if all.len() > MAX_WINDOWS {
                return Err(Bad::Gone);
            }
        }
        Ok(all)
    }

    // ---------- a picture ----------

    /// What happened to the windows that are kept, up to now. False: that is too much for one time.
    fn heard(&mut self) -> Got<bool> {
        self.conn.sync()?;
        let mut room = MAX_EVENTS;
        while let Some(e) = self.conn.poll_for_event()? {
            if room == 0 {
                return Ok(false);   // this one is drawn, or the next ones say what changed
            }
            room -= 1;
            match e {
                Event::DamageNotify(d) => if let Some(k) = self.kept.get_mut(&d.drawable) {
                    cut_out(&mut k.left, [d.area.x.into(), d.area.y.into(), d.area.width.into(), d.area.height.into()]);
                    if k.left.is_empty() && k.whole.is_none() {
                        k.whole = Some(Instant::now());
                    }
                },
                // its picture is made anew, from what is on the screen there
                Event::MapNotify(m) => _ = self.kept.get_mut(&m.window).map(Kept::afresh),
                Event::UnmapNotify(m) => _ = self.kept.get_mut(&m.window).map(Kept::afresh),
                Event::ConfigureNotify(c) => if let Some(k) = self.kept.get_mut(&c.window).filter(|k| k.size != [c.width, c.height]) {
                    k.size = [c.width, c.height];
                    k.afresh();
                },
                Event::DestroyNotify(d) => _ = self.kept.remove(&d.window),
                _ => {}
            }
        }
        Ok(true)
    }

    /// One try at the picture of a window.
    fn shot(&mut self, w: &Win) -> Got<Shot> {
        if !self.pictures {
            return Ok(Shot::Not("this X server cannot take one of a single window"));
        }
        let (frame, pid) = (w.frame, w.pid.ok_or(Bad::Gone)?);
        let (outer, inner) = (self.conn.get_geometry(frame)?.reply()?, self.conn.get_geometry(w.id)?.reply()?);
        let at = self.conn.translate_coordinates(w.id, frame, 0, 0)?.reply()?;
        let area: Area = [at.dst_x.into(), at.dst_y.into(), inner.width.into(), inner.height.into()];
        let part = shown(w);
        if area[2..] != w.area[2..] || part[0] < 0 || part[1] < 0 || part[2] <= 0 || part[3] <= 0 {
            return Ok(Shot::Not("its window just changed"));
        }
        if i64::from(part[2]) * i64::from(part[3]) > MAX_PIXELS {
            return Ok(Shot::Not("its window is too large"));
        }
        if !self.kept.contains_key(&frame) {
            let c = &self.conn;
            c.change_window_attributes(frame, &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY))?.check()?;
            // only the kind that a program that draws the whole screen leaves to others
            c.composite_redirect_window(frame, composite::Redirect::AUTOMATIC)?.check()?;
            // tells each part once, so an app that draws all the time does not fill the memory
            let damage = c.generate_id()?;
            c.damage_create(damage, frame, damage::ReportLevel::DELTA_RECTANGLES)?.check()?;
            self.kept.insert(frame, Kept { pid, damage, size: [outer.width, outer.height], area, left: vec![area], whole: None, asked: false });
        }
        if !self.heard()? {
            return Ok(Shot::Wait);
        }
        let Some(k) = self.kept.get_mut(&frame) else { return Err(Bad::Gone) };
        if k.area != area {
            k.area = area;
            k.afresh();
        }
        if !k.asked {
            // at first the server counts the whole window as drawn, also what it put there itself: from here on only what the app draws
            self.conn.damage_subtract(k.damage, x11rb::NONE, x11rb::NONE)?;
            if !self.heard()? {
                return Ok(Shot::Wait);
            }
            let Some(k) = self.kept.get_mut(&frame) else { return Err(Bad::Gone) };
            k.afresh();
            k.asked = true;
            // each part is told to draw itself; one that only takes input says no, which is heard as an error and means nothing
            for part in self.within(w.id)? {
                self.conn.clear_area(true, part, 0, 0, 0, 0)?;
            }
            self.conn.flush()?;
            return Ok(Shot::Wait);
        }
        if k.whole.is_none_or(|t| t.elapsed() < REST) {
            return Ok(Shot::Wait);
        }
        let visual = self.conn.get_window_attributes(frame)?.reply()?.visual;
        let pixmap = self.conn.generate_id()?;
        self.conn.composite_name_window_pixmap(frame, pixmap)?.check()?;
        let edge = i32::from(outer.border_width);
        let (x, y) = (edge + area[0] + part[0], edge + area[1] + part[1]);
        let image = self.conn.get_image(ImageFormat::Z_PIXMAP, pixmap, x as i16, y as i16, part[2] as u16, part[3] as u16, !0)?.reply();
        self.conn.free_pixmap(pixmap)?;
        let image = image?;
        // made anew while it was read: then it may be the picture of something else
        if !self.heard()? || self.kept.get(&frame).is_none_or(|k| k.whole.is_none() || k.area != area) {
            return Ok(Shot::Wait);
        }
        Ok(self.colours(&image, visual, [part[2], part[3]]).map_or(Shot::Not("this screen has colours that cannot be read"), |rgb| Shot::Is(rgb, [part[2], part[3]])))
    }

    /// Red, green and blue of each pixel.
    fn colours(&self, image: &GetImageReply, visual: u32, [width, height]: [i32; 2]) -> Option<Vec<u8>> {
        let setup = self.conn.setup();
        let format = setup.pixmap_formats.iter().find(|f| f.depth == image.depth)?;
        let visual = setup.roots.iter().flat_map(|r| &r.allowed_depths).flat_map(|d| &d.visuals).find(|v| v.visual_id == visual)?;
        let bytes = usize::from(format.bits_per_pixel) / 8;
        let masks = [visual.red_mask, visual.green_mask, visual.blue_mask];
        if !matches!(bytes, 3 | 4) || masks.iter().any(|m| m.count_ones() != 8) {
            return None;
        }
        let (width, height, pad) = (width as usize, height as usize, usize::from(format.scanline_pad.max(8)));
        let line = (width * bytes * 8).div_ceil(pad) * pad / 8;
        let low_first = setup.image_byte_order == ImageOrder::LSB_FIRST;
        // which byte of a pixel has each colour
        let at = masks.map(|m| { let n = m.trailing_zeros() as usize / 8; if low_first { n } else { (bytes - 1).wrapping_sub(n) } });
        if at.iter().any(|n| *n >= bytes) || image.data.len() < line * height {
            return None;
        }
        let mut out = Vec::with_capacity(width * height * 3);
        for row in image.data.chunks_exact(line).take(height) {
            out.extend(row[..width * bytes].chunks_exact(bytes).flat_map(|p| at.map(|n| p[n])));
        }
        Some(out)
    }

    fn forget(&mut self, pid: i32) -> Got<()> {
        for (frame, k) in self.kept.extract_if(|_, k| k.pid == pid) {
            self.conn.damage_destroy(k.damage)?;
            self.conn.composite_unredirect_window(frame, composite::Redirect::AUTOMATIC)?;
        }
        Ok(self.conn.sync()?)
    }

    // ---------- the mouse and the keys ----------

    /// When anything was put in last, by whom ever: not before and not after.
    fn last(&self) -> Got<(Instant, Instant)> {
        let before = Instant::now();
        let ago = Duration::from_millis(self.conn.screensaver_query_info(self.root)?.reply()?.ms_since_user_input.into());
        Ok([before, Instant::now()].map(|t| t.checked_sub(ago).unwrap_or(t)).into())
    }

    /// Whether a program has the keyboard for itself. Only asks: this window is never on the screen, so it never gets it.
    fn grabbed(&self) -> Got<bool> {
        let r = self.conn.grab_keyboard(false, self.nowhere, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)?.reply()?;
        Ok(r.status != GrabStatus::NOT_VIEWABLE)
    }

    /// Whether a window the window manager does not know may be an open menu, and whether one that gets the keys. One without a kind may
    /// be one.
    fn menu(&self, w: u32) -> Got<Option<bool>> {
        let (a, g) = (self.conn.get_window_attributes(w)?, self.conn.get_geometry(w)?);
        let (a, g) = (a.reply()?, g.reply()?);
        if a.map_state != MapState::VIEWABLE || a.class != WindowClass::INPUT_OUTPUT || g.width < 2 || g.height < 2 {
            return Ok(None);
        }
        let (kinds, t) = (self.numbers(w, self.atoms._NET_WM_WINDOW_TYPE, 8)?, &self.atoms);
        let others = [t._NET_WM_WINDOW_TYPE_TOOLTIP, t._NET_WM_WINDOW_TYPE_NOTIFICATION, t._NET_WM_WINDOW_TYPE_DND, t._NET_WM_WINDOW_TYPE_UTILITY];
        Ok((!kinds.iter().any(|k| others.contains(k))).then(|| !kinds.contains(&t._NET_WM_WINDOW_TYPE_COMBO)))
    }

    fn spot(&self, (x, y): (i32, i32)) -> Got<Spot> {
        let c = &self.conn;
        let active = self.active()?;
        let focus = c.get_input_focus()?.reply()?.focus;
        let keys = match focus {
            0 | 1 => None,   // nothing, or whatever is under the pointer
            f if f == self.root => None,
            f => Some(self.frame(f)?),
        };
        let area = active.map(|w| {
            let (size, at) = (c.get_geometry(w)?, c.translate_coordinates(w, self.root, 0, 0)?);
            let (size, at) = (size.reply()?, at.reply()?);
            Ok::<Area, Bad>([at.dst_x.into(), at.dst_y.into(), size.width.into(), size.height.into()])
        }).transpose()?;
        let mask = u16::from(c.query_pointer(self.root)?.reply()?.mask);
        const LOCK: u16 = 1 << 1;
        const NUM_LOCK: u16 = 1 << 4;
        const OTHERS: u16 = 0xff & !(LOCK | NUM_LOCK);
        const BUTTONS: u16 = 0x1f00;
        let mut managed = vec![];
        for id in self.list()? {
            match self.frame(id) {
                Ok(f) => managed.push((f, id)),
                Err(Bad::Gone) => {}
                Err(e) => return Err(e),
            }
        }
        let (mut over, mut menus) = (vec![], vec![]);
        for w in c.query_tree(self.root)?.reply()?.children.into_iter().rev() {
            if !managed.iter().any(|m| m.0 == w) {
                match self.menu(w) {
                    Ok(Some(keys)) => menus.push((self.owner(w)?.unwrap_or(0), keys)),
                    Ok(None) | Err(Bad::Gone) => {}
                    Err(e) => return Err(e),
                }
            }
            match self.takes(w, x, y) {
                Ok(true) => {
                    let client = managed.iter().find(|m| m.0 == w).map(|m| m.1);
                    over.push(Over { frame: w, pid: self.owner(client.unwrap_or(w))?.unwrap_or(0), managed: client.is_some() });
                }
                Ok(false) | Err(Bad::Gone) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(Spot { active, keys, area, over, held: mask & (OTHERS | BUTTONS) != 0, caps: mask & LOCK != 0, grabbed: self.grabbed()?, menus })
    }

    /// Whether a window on the screen would take a click at this point.
    fn takes(&self, w: u32, x: i32, y: i32) -> Got<bool> {
        let (a, g) = (self.conn.get_window_attributes(w)?, self.conn.get_geometry(w)?);
        let (a, g) = (a.reply()?, g.reply()?);
        let edge = i32::from(g.border_width);
        let (x, y) = (x - i32::from(g.x) - edge, y - i32::from(g.y) - edge);
        let around = x >= -edge && y >= -edge && x < i32::from(g.width) + edge && y < i32::from(g.height) + edge;
        if a.map_state != MapState::VIEWABLE || !around {
            return Ok(false);
        }
        if !self.shapes {
            return Ok(true);
        }
        let parts = self.conn.shape_get_rectangles(w, shape::SK::INPUT)?.reply()?.rectangles;
        Ok(parts.iter().any(|r| x >= r.x.into() && y >= r.y.into() && x < i32::from(r.x) + i32::from(r.width) && y < i32::from(r.y) + i32::from(r.height)))
    }

    fn send(&mut self, what: &[Put], over: &AtomicBool) -> Got<()> {
        let user = users(self.last()?, self.ours);
        if over.load(Relaxed) {
            return Err(Bad::Gone);   // nobody hears this
        }
        let from = Instant::now();
        self.clicks.ours.fetch_add(what.iter().filter(|p| matches!(p, Put::Button(_, true))).count() as u32, Relaxed);
        // all of it is written before the server reads the first one, so what goes down comes up whatever happens here
        for p in what {
            let (kind, detail, wait, x, y) = match *p {
                Put::Move(x, y) => (MOTION_NOTIFY_EVENT, 0, 0, x, y),
                Put::Button(b, true) => (BUTTON_PRESS_EVENT, b, 0, 0, 0),
                Put::Button(b, false) => (BUTTON_RELEASE_EVENT, b, if (4..=7).contains(&b) { 0 } else { CLICK }, 0, 0),
                Put::Key(k, down) => (if down { KEY_PRESS_EVENT } else { KEY_RELEASE_EVENT }, k, 0, 0, 0),
            };
            let on = if matches!(p, Put::Move(..)) { self.root } else { x11rb::NONE };
            self.conn.xtest_fake_input(kind, detail, wait, on, x as i16, y as i16, 0)?;
        }
        self.conn.sync()?;
        self.ours = Some(Ours { from, to: Instant::now(), user });
        Ok(())
    }

    fn keyboard(&self) -> Got<Keyboard> {
        let mask = u16::from(self.conn.query_pointer(self.root)?.reply()?.mask);
        keyboard(&self.conn, usize::from(mask >> 13 & 3))
    }
}

/// The keys as they are now. `layout`: the one that is on.
fn keyboard(conn: &RustConnection, layout: usize) -> Got<Keyboard> {
    let (first, last) = (conn.setup().min_keycode, conn.setup().max_keycode);
    let r = conn.get_keyboard_mapping(first, last - first + 1)?.reply()?;
    Ok(Keyboard { first, per: r.keysyms_per_keycode.into(), makes: r.keysyms.into_iter().map(made).collect(), layout })
}

/// An X number as `Keyboard` has it. The number pad makes digits only while Num Lock is on.
fn made(k: u32) -> u32 {
    xkeysym::Keysym::new(k).key_char().filter(|c| !(0xff00..=0xffff).contains(&k) && !c.is_control()).map_or(k, |c| CHAR + c as u32)
}

pub fn jpeg(rgb: Vec<u8>, [w, h]: [i32; 2], scale: f64) -> Option<(Vec<u8>, f64)> {
    let all = Pixbuf::from_mut_slice(rgb, Colorspace::Rgb, false, 8, w, h, w * 3);
    smaller([f64::from(w) / scale, f64::from(h) / scale], PICTURE_MAX, |wide, high| {
        let one = if (wide, high) == (w, h) { all.clone() } else { all.scale_simple(wide, high, InterpType::Bilinear)? };
        one.save_to_bufferv("jpeg", &[("quality", "80")]).ok()
    })
}

// ---------- the thread that has the connection ----------

/// Does one question; whether the connection is over.
type Job = Box<dyn FnOnce(&mut X) -> bool + Send>;

struct Desk {
    jobs: Sender<Job>,
    dead: Arc<AtomicBool>,
    mouse: bool,
}

impl Desk {
    fn make() -> Option<Desk> {
        let (mut x, mouse) = X::connect()?;
        let (jobs, all) = channel::<Job>();
        let dead = Arc::<AtomicBool>::default();
        let over = dead.clone();
        spawn(move || {
            while let Ok(job) = all.recv() {
                if job(&mut x) {
                    break;
                }
            }
            over.store(true, Relaxed);
        });
        Some(Desk { jobs, dead, mouse })
    }
    fn alive(&self) -> bool {
        !self.dead.load(Relaxed)
    }
}

#[derive(Default)]
pub struct X11(Line<Desk>);

impl X11 {
    /// Asks on the thread of the connection. Who gave up, or was stopped, has asked nothing that is still done later: `f` looks at
    /// its flag before it changes anything.
    fn ask<T: Send + 'static>(&self, clock: &Clock, f: impl FnOnce(&mut X, &AtomicBool) -> Got<T> + Send + 'static) -> Result<T, Miss> {
        let clock = Clock { until: clock.until.min(Instant::now() + ONE), ended: clock.ended };
        if let Some(m) = is_over(&clock) {
            return Err(m);
        }
        let desk = self.0.get(&clock, Desk::alive, Desk::make)?;
        let (to, from) = channel();
        let over = Arc::<AtomicBool>::default();
        let given_up = over.clone();
        desk.jobs.send(Box::new(move |x| {
            if given_up.load(Relaxed) {
                return false;
            }
            let r = f(x, &given_up);
            let dead = matches!(r, Err(Bad::Dead));
            let _ = to.send(r);
            dead
        })).map_err(|_| Miss::NoAnswer)?;
        loop {
            match from.recv_timeout(clock.left().min(Duration::from_millis(20))) {
                Ok(Ok(t)) => return Ok(t),
                Ok(Err(Bad::Gone)) => return Err(Miss::Gone),
                Ok(Err(Bad::Dead)) | Err(RecvTimeoutError::Disconnected) => return Err(Miss::NoAnswer),
                Err(RecvTimeoutError::Timeout) => if let Some(m) = is_over(&clock) {
                    over.store(true, Relaxed);
                    return Err(m);
                },
            }
        }
    }
}

fn short() -> Clock<'static> {
    Clock::new(ONE, &NEVER)
}

impl Screen for X11 {
    fn there(&self) -> bool {
        self.0.there(&short(), Desk::alive, Desk::make) && self.0.get(&short(), Desk::alive, Desk::make).is_ok_and(|d| d.mouse)
    }

    fn windows(&self, clock: &Clock) -> Result<Vec<Win>, Miss> {
        self.ask(clock, |x, _| x.windows())
    }

    fn active(&self, clock: &Clock) -> Result<Option<(u32, Option<i32>)>, Miss> {
        self.ask(clock, |x, _| x.active()?.map(|w| Ok((w, x.owner(w)?))).transpose())
    }

    fn inside(&self, w: &Win, clock: &Clock) -> Result<Vec<i32>, Miss> {
        let id = w.id;
        self.ask(clock, move |x, _| {
            let mut all = vec![];
            for w in x.within(id)? {
                let pid = x.owner(w)?.unwrap_or(0);
                if !all.contains(&pid) {
                    all.push(pid);
                }
            }
            Ok(all)
        })
    }

    fn picture(&self, w: &Win, scale: f64, clock: &Clock) -> Result<(Vec<u8>, f64), String> {
        let t = Instant::now();
        loop {
            let win = w.clone();
            match self.ask(clock, move |x, _| x.shot(&win)) {
                Ok(Shot::Is(rgb, size)) => return jpeg(rgb, size, scale).ok_or_else(|| "it could not be made small enough".into()),
                Ok(Shot::Not(why)) => return Err(why.into()),
                Ok(Shot::Wait) if t.elapsed() < DRAW => sleep(Duration::from_millis(25)),
                Ok(Shot::Wait) => return Err("the app did not draw its window afresh, so parts of others could be in it".into()),
                Err(Miss::Stopped) => return Err("stopped".into()),
                Err(Miss::Gone) => return Err("its window just changed".into()),
                Err(Miss::NoAnswer) => return Err("the X server did not answer".into()),
            }
        }
    }

    fn forget(&self, pid: i32) {
        let _ = self.ask(&short(), move |x, _| x.forget(pid));
    }

    fn activate(&self, win: u32, clock: &Clock) -> Result<(), Miss> {
        self.ask(clock, move |x, over| {
            // as a pager says it: the user wants this one
            const USER: u32 = 2;
            let m = ClientMessageEvent::new(32, win, x.atoms._NET_ACTIVE_WINDOW, [USER, x11rb::CURRENT_TIME, 0, 0, 0]);
            if over.load(Relaxed) {
                return Err(Bad::Gone);
            }
            x.conn.send_event(false, x.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, m)?;
            Ok(x.conn.sync()?)
        })
    }

    fn spot(&self, at: (i32, i32), clock: &Clock) -> Result<Spot, Miss> {
        self.ask(clock, move |x, _| x.spot(at))
    }

    fn keyboard(&self, clock: &Clock) -> Result<Keyboard, Miss> {
        self.ask(clock, |x, _| x.keyboard())
    }

    fn send(&self, what: Vec<Put>, clock: &Clock) -> Result<(), Miss> {
        self.ask(clock, move |x, over| x.send(&what, over))
    }

    fn pointer(&self) -> Option<(f64, f64)> {
        self.ask(&short(), |x, _| Ok(x.conn.query_pointer(x.root)?.reply()?)).ok().map(|p| (p.root_x.into(), p.root_y.into()))
    }

    fn idle(&self) -> Option<Duration> {
        self.ask(&short(), |x, _| Ok(users(x.last()?, x.ours))).ok().map(|t| t.elapsed())
    }

    fn clicked(&self) -> Option<Duration> {
        self.ask(&short(), |x, _| Ok(lock(&x.clicks.last).filter(|_| x.clicks.on.load(Relaxed)))).ok().flatten().map(|t| t.elapsed())
    }
}

// ---------- the keys that stop the agents ----------

/// Keys taken from every app, on a connection of their own.
pub struct StopKeys {
    conn: Arc<RustConnection>,
    root: u32,
}

#[derive(Debug, PartialEq)]
pub enum Took {
    Yes,
    /// Another program has them.
    Theirs,
    No,
}

/// With Caps Lock and Num Lock on or off the keys are others to the server.
const LOCKS: [u16; 4] = [0, 1 << 1, 1 << 4, 1 << 1 | 1 << 4];

impl StopKeys {
    /// `pressed`: they were. `changed`: the keyboard is another one now.
    pub fn new(pressed: impl Fn() + Send + 'static, changed: impl Fn() + Send + 'static) -> Option<StopKeys> {
        let (conn, screen) = RustConnection::connect(None).ok()?;
        let root = conn.setup().roots[screen].root;
        let conn = Arc::new(conn);
        let events = conn.clone();
        spawn(move || {
            // a key that is held down comes again and again
            const AGAIN: Duration = Duration::from_millis(700);
            let mut last: Option<Instant> = None;
            while let Ok(e) = events.wait_for_event() {
                match e {
                    Event::KeyPress(_) if last.replace(Instant::now()).is_none_or(|t| t.elapsed() > AGAIN) => pressed(),
                    Event::MappingNotify(_) => changed(),
                    _ => {}
                }
            }
        });
        Some(StopKeys { conn, root })
    }

    /// What each key makes alone and with Shift, on each of the layouts of the user. The list of old has only two of them.
    fn layouts(&self) -> Option<Vec<(u8, [u32; 2])>> {
        use x11rb::protocol::xkb::{ConnectionExt as _, MapPart, VMod, ID};
        self.conn.xkb_use_extension(1, 0).ok()?.reply().ok().filter(|r| r.supported)?;
        let no = MapPart::from(0u16);
        let map = self.conn.xkb_get_map(ID::USE_CORE_KBD.into(), MapPart::KEY_SYMS, no, 0, 0, 0, 0, 0, 0, 0, 0, VMod::from(0u16), 0, 0, 0, 0, 0, 0).ok()?.reply().ok()?;
        let first = usize::from(map.first_key_sym);
        let keys = map.map.syms_rtrn?.into_iter().enumerate().filter_map(|(i, k)| Some((u8::try_from(first + i).ok()?, k)));
        Some(keys.flat_map(|(key, k)| k.syms.chunks(usize::from(k.width.max(1))).map(|g| (key, [0, 1].map(|n| g.get(n).copied().unwrap_or(0)))).collect::<Vec<_>>()).collect())
    }

    /// The numbers of the keys and of those held with each, for keys as the window names them ("ctrl+alt+."). A sign may be on another key
    /// on each layout, and the user can change the layout at any time: all of them. None: no key makes it.
    pub fn place(&self, keys: &str) -> Vec<(u8, u16)> {
        self.places(keys).unwrap_or_default()
    }

    fn places(&self, keys: &str) -> Option<Vec<(u8, u16)>> {
        let (mods, key) = keys.rsplit_once('+')?;
        let bits = mods.split('+').map(|m| match m { "shift" => 1, "ctrl" => 1 << 2, "alt" => 1 << 3, "meta" => 1 << 6, _ => 0 }).fold(0, |a, b| a | b);
        let mut one = key.chars();
        if let (Some(c), None) = (one.next(), one.next()) {
            let sign = |n: u32| made(n) == CHAR + c.to_ascii_lowercase() as u32;
            let mut out = vec![];
            for (key, makes) in self.layouts()? {
                if let Some(shift) = makes.iter().position(|n| sign(*n)).map(|how| bits | how as u16).filter(|m| !out.contains(&(key, *m))) {
                    out.push((key, shift));
                }
            }
            return Some(out);
        }
        let name = match key {
            "Backspace" => "delete".into(),
            "Delete" => "forwarddelete".into(),
            k => k.trim_start_matches("Arrow").to_lowercase(),
        };
        Some(vec![(keyboard(&self.conn, 0).ok()?.key(super::screen::number(&name)?)?, bits)])
    }

    /// All of them or none.
    pub fn take(&self, keys: &[(u8, u16)]) -> Took {
        for (key, l) in keys.iter().flat_map(|k| LOCKS.map(|l| (k, l))) {
            let (key, mods) = *key;
            let r = self.conn.grab_key(false, self.root, ModMask::from(mods | l), key, GrabMode::ASYNC, GrabMode::ASYNC).map(|c| c.check());
            let theirs = match r {
                Ok(Ok(())) => continue,
                Ok(Err(ReplyError::X11Error(e))) => e.error_kind == x11rb::protocol::ErrorKind::Access,
                _ => false,
            };
            self.let_go(keys);
            return if theirs { Took::Theirs } else { Took::No };
        }
        Took::Yes
    }

    pub fn let_go(&self, keys: &[(u8, u16)]) {
        for ((key, mods), l) in keys.iter().flat_map(|k| LOCKS.map(|l| (*k, l))) {
            let _ = self.conn.ungrab_key(key, self.root, ModMask::from(mods | l));
        }
        let _ = self.conn.sync();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: i32 = 1;
    const RED: u32 = 0xff0000;

    /// An app and what lies over it, over a connection of their own. They are known to no window manager.
    struct Painter {
        conn: RustConnection,
        root: u32,
        pen: u32,
    }

    impl Painter {
        fn new() -> Painter {
            let (conn, screen) = RustConnection::connect(None).unwrap();
            let (root, pen) = (conn.setup().roots[screen].root, conn.generate_id().unwrap());
            conn.create_gc(pen, root, &CreateGCAux::new().foreground(RED)).unwrap();
            Painter { conn, root, pen }
        }
        // without a ground of its own a new window shows what was on the screen there
        fn window(&self, ground: Option<u32>) -> u32 {
            let (w, aux) = (self.conn.generate_id().unwrap(), CreateWindowAux::new().override_redirect(1).event_mask(EventMask::EXPOSURE));
            let aux = ground.map_or(aux, |g| aux.background_pixel(g));
            self.conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, w, self.root, 10, 10, 200, 100, 0, WindowClass::INPUT_OUTPUT, x11rb::COPY_FROM_PARENT, &aux).unwrap();
            self.conn.map_window(w).unwrap();
            self.conn.sync().unwrap();
            w
        }
        fn draw(&self, w: u32) {
            self.conn.poly_fill_rectangle(w, self.pen, &[Rectangle { x: 0, y: 0, width: 600, height: 600 }]).unwrap();
            self.conn.sync().unwrap();
        }
    }

    fn win(id: u32, width: i32) -> Win {
        Win { id, frame: id, pid: Some(ME), says: None, title: String::new(), area: [10, 10, width, 100], around: [0; 4], shadow: [0; 4], away: false }
    }

    /// The colour of its first pixel, after at most this many tries. `meanwhile`: what the app does after each.
    fn shot(x: &mut X, w: &Win, meanwhile: impl Fn()) -> Option<[u8; 3]> {
        (0..30).find_map(|_| {
            let Shot::Is(rgb, _) = x.shot(w).unwrap() else { sleep(Duration::from_millis(20)); meanwhile(); return None };
            assert!(rgb.chunks(3).all(|p| p == &rgb[..3]));
            Some([rgb[0], rgb[1], rgb[2]])
        })
    }

    fn live() -> bool {
        std::env::var("PRACTORUM_LIVE_DESK").is_ok_and(|v| v == "1") && crate::desk::system::System::here() == crate::desk::system::System::X11
    }

    #[test]
    fn a_window_its_app_did_not_draw_gives_no_picture() {
        if !live() {
            return;
        }
        let (p, (mut x, _)) = (Painter::new(), X::connect().unwrap());
        p.window(Some(0x00ff00));   // on the screen at this place
        let app = win(p.window(None), 200);
        assert_eq!(shot(&mut x, &app, || {}), None, "what is in it is of another app");
        assert_eq!(shot(&mut x, &app, || p.draw(app.id)), Some([255, 0, 0]));
    }

    #[test]
    fn an_app_that_draws_all_the_time_is_not_listened_to() {
        if !live() {
            return;
        }
        let (p, (mut x, _)) = (Painter::new(), X::connect().unwrap());
        let app = win(p.window(None), 200);
        assert!(shot(&mut x, &app, || p.draw(app.id)).is_some());
        (0..500).for_each(|_| p.draw(app.id));
        x.conn.sync().unwrap();
        let told = std::iter::from_fn(|| x.conn.poll_for_event().unwrap()).filter(|e| matches!(e, Event::DamageNotify(_))).count();
        assert_eq!(told, 0);
        // with another size it must be drawn again
        p.conn.configure_window(app.id, &ConfigureWindowAux::new().width(300)).unwrap();
        p.conn.sync().unwrap();
        let wide = win(app.id, 300);
        assert_eq!(shot(&mut x, &wide, || {}), None);
        assert!(shot(&mut x, &wide, || p.draw(app.id)).is_some());
    }
}
