// What is asked of the desktop on Wayland, over xdg-desktop-portal: a window the user shares (wayland.rs), and the keys of Stop
// (hotkey.rs). The order of the calls follows portal_dbus.rs of Freefall 0.3.0, MIT, Copyright (c) 2026 Freefall contributors; the
// licence text is in THIRD-PARTY-NOTICES. A picture is fetched by GStreamer, which WebKitGTK needs anyway: the library of PipeWire
// itself would have to be newer than that of Ubuntu 22.04.

use std::collections::HashMap;
use std::io::Read as _;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::thread::spawn;
use std::time::{Duration, Instant};

use gdk_pixbuf::prelude::PixbufLoaderExt as _;
use gdk_pixbuf::PixbufLoader;
use zbus::blocking::connection::Builder;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value};

use super::read::{is_over, Clock};
use super::wayland::{Desktop, No, Shared, Shot};
use super::x11::{jpeg, MAX_PIXELS};
use crate::grants::NoGrants as _;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const AT: &str = "/org/freedesktop/portal/desktop";
const SCREEN_CAST: &str = "org.freedesktop.portal.ScreenCast";
const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
/// A window, of what can be shared.
const WINDOW: u32 = 2;
/// A call itself; what the user must answer takes longer.
const CALL: Duration = Duration::from_secs(5);
const USER: Duration = Duration::from_secs(120);
/// The name of the file the packages install for the menu of the desktop, which tells it who asks.
const APP: &str = "Practorum";

type Options<'a> = HashMap<&'a str, Value<'a>>;
type Answer = HashMap<String, OwnedValue>;

/// A connection of its own for each session: when it closes, the portal ends all that belongs to it.
struct Link(Connection);

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.0.clone().close();
    }
}

fn failed(e: impl std::fmt::Display) -> No {
    No::Other(format!("The desktop does not let an app see a single window here ({e})."))
}

fn token() -> String {
    static N: AtomicU64 = AtomicU64::new(1);
    format!("practorum{}", N.fetch_add(1, Relaxed))
}

impl Link {
    /// `at`: the address of the bus; None: that of the user.
    fn new(at: Option<&str>) -> zbus::Result<Link> {
        let to = match at {
            Some(a) => Builder::address(a)?,
            None => Builder::session()?,
        };
        let link = Link(to.method_timeout(CALL).build()?);
        // a desktop that knows this call wants to know who asks before anything else; the others go by the process
        let _ = link.0.call_method(Some(PORTAL), AT, Some("org.freedesktop.host.portal.Registry"), "Register", &(APP, Options::new()));
        Ok(link)
    }

    /// A call that is answered by a signal, as the user may be asked first.
    fn ask<B: serde::Serialize + zbus::zvariant::DynamicType>(&self, kind: &str, name: &str, token: &str, body: &B, over: &dyn Fn() -> bool) -> Result<Answer, No> {
        let me = self.0.unique_name().ok_or("The desktop does not answer.")?.trim_start_matches(':').replace('.', "_");
        let request = Proxy::new_owned(self.0.clone(), PORTAL, format!("{AT}/request/{me}/{token}"), "org.freedesktop.portal.Request").map_err(failed)?;
        // before the call, or the answer could be missed
        let mut said = request.receive_signal("Response").map_err(failed)?;
        let (tell, told) = channel();
        spawn(move || tell.send(said.next()));
        self.0.call_method(Some(PORTAL), AT, Some(kind), name, body).map_err(failed)?;
        let t = Instant::now();
        let m = loop {
            match told.recv_timeout(Duration::from_millis(100)) {
                Ok(Some(m)) => break m,
                Ok(None) | Err(RecvTimeoutError::Disconnected) => return Err("The desktop does not answer.".into()),
                Err(RecvTimeoutError::Timeout) if over() || t.elapsed() > USER => {
                    let _ = request.call_noreply("Close", &());
                    return Err("The picker of the desktop was not answered.".into());
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        let (code, answer): (u32, Answer) = m.body().deserialize().map_err(failed)?;
        match code {
            0 => Ok(answer),
            1 => Err(No::Closed),
            _ => Err("The desktop did not do it.".into()),
        }
    }

    fn session(&self, kind: &str, over: &dyn Fn() -> bool) -> Result<OwnedObjectPath, No> {
        let (t, name) = (token(), token());
        let a = self.ask(kind, "CreateSession", &t, &(Options::from([("handle_token", t.as_str().into()), ("session_handle_token", name.as_str().into())]),), over)?;
        // a text where the rest of D-Bus has a path
        let at = match a.get("session_handle").map(|v| &**v) {
            Some(Value::Str(s)) => s.to_string(),
            Some(Value::ObjectPath(p)) => p.to_string(),
            _ => return Err("The desktop does not answer.".into()),
        };
        OwnedObjectPath::try_from(at).map_err(failed)
    }

    /// Set when the session is over, also when this connection is.
    fn ended(&self, session: &OwnedObjectPath) -> Result<Arc<AtomicBool>, No> {
        let ended = Arc::<AtomicBool>::default();
        let mut said = Proxy::new_owned(self.0.clone(), PORTAL, session.clone(), "org.freedesktop.portal.Session").and_then(|p| p.receive_signal("Closed")).map_err(failed)?;
        let e = ended.clone();
        spawn(move || {
            said.next();
            e.store(true, Relaxed);
        });
        Ok(ended)
    }
}

// ---------- a window the user shares ----------

#[derive(Default)]
pub struct Portal {
    /// The address of a bus of the tests.
    pub at: Option<String>,
}

struct Window {
    link: Link,
    session: OwnedObjectPath,
    node: u32,
    ended: Arc<AtomicBool>,
}

impl Desktop for Portal {
    fn choose(&self, before: Option<&str>, over: &AtomicBool) -> Result<(Arc<dyn Shared>, Option<String>), No> {
        let over = || over.load(Relaxed);
        let link = Link::new(self.at.as_deref()).map_err(failed)?;
        // not with a proxy: that asks for all properties first and may wait for them without an end
        let m = link.0.call_method(Some(PORTAL), AT, Some("org.freedesktop.DBus.Properties"), "Get", &(SCREEN_CAST, "AvailableSourceTypes")).map_err(failed)?;
        let sources = m.body().deserialize::<Value>().ok().and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
        if sources & WINDOW == 0 {
            return Err("This desktop shares only whole screens, so there are no pictures of an app here.".into());
        }
        let session = link.session(SCREEN_CAST, &over)?;
        let ended = link.ended(&session)?;
        // without the pointer; the token lasts until the user takes it back
        let t = token();
        let mut o = Options::from([("handle_token", t.as_str().into()), ("types", WINDOW.into()), ("multiple", false.into()), ("cursor_mode", 1u32.into()), ("persist_mode", 2u32.into())]);
        if let Some(b) = before {
            o.insert("restore_token", b.into());
        }
        link.ask(SCREEN_CAST, "SelectSources", &t, &(&session, o), &over)?;
        let t = token();
        let mut a = link.ask(SCREEN_CAST, "Start", &t, &(&session, "", Options::from([("handle_token", t.as_str().into())])), &over)?;
        let next = a.remove("restore_token").and_then(|t| String::try_from(t).ok());
        let streams: Vec<(u32, Answer)> = a.remove("streams").and_then(|s| s.try_into().ok()).unwrap_or_default();
        let (node, about) = streams.into_iter().next().ok_or("The desktop shared nothing.")?;
        let kind = about.get("source_type").and_then(|k| u32::try_from(k).ok());
        if kind.is_some_and(|k| k != WINDOW) {
            return Err("A whole screen was chosen. Choose only the window of the app.".into());
        }
        Ok((Arc::new(Window { link, session, node, ended }), next))
    }

    fn jpeg(&self, rgb: Vec<u8>, size: [i32; 2], scale: f64) -> Option<(Vec<u8>, f64)> {
        jpeg(rgb, size, scale)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.link.0.call_method(Some(PORTAL), &self.session, Some("org.freedesktop.portal.Session"), "Close", &());
    }
}

impl Shared for Window {
    fn there(&self) -> bool {
        !self.ended.load(Relaxed)
    }

    fn shot(&self, clock: &Clock) -> Result<Shot, String> {
        let no = |_| "the user does not share its window any more".to_string();
        // a new one each time: it ends with the program that got it, and between two looks nothing is sent
        let m = self.link.0.call_method(Some(PORTAL), AT, Some(SCREEN_CAST), "OpenPipeWireRemote", &(&self.session, Options::new())).map_err(no)?;
        let fd: OwnedFd = m.body().deserialize().map_err(no)?;
        shot(fd.into(), self.node, clock)
    }
}

const GST: &str = "/usr/bin/gst-launch-1.0";
const MISSING: &str = "a part of GStreamer is missing: ask the user to install the packages of Ubuntu gstreamer1.0-tools, gstreamer1.0-pipewire and gstreamer1.0-plugins-good, of Fedora gstreamer1, pipewire-gstreamer and gstreamer1-plugins-good";

/// The newest picture of a stream. `remote`: shows PipeWire only what the user shared.
fn shot(remote: std::os::fd::OwnedFd, node: u32, clock: &Clock) -> Result<Shot, String> {
    let path = format!("path={node}");
    let line = ["-q", "pipewiresrc", "fd=0", &path, "num-buffers=1", "!", "videoconvert", "!", "video/x-raw,format=RGBA", "!", "pngenc", "compression-level=1", "!", "fdsink", "fd=1"];
    let mut child = Command::new(GST).args(line).env("LC_ALL", "C").stdin(remote).stdout(Stdio::piped()).stderr(Stdio::piped()).no_grants().spawn().map_err(|_| MISSING)?;
    let max = MAX_PIXELS as u64 * 4;
    let read = |from: Box<dyn std::io::Read + Send>, max: u64| {
        let (tell, told) = channel();
        spawn(move || {
            let mut all = vec![];
            let _ = from.take(max).read_to_end(&mut all);
            tell.send(all)
        });
        told
    };
    let (png, errors) = (read(Box::new(child.stdout.take().ok_or(MISSING)?), max), read(Box::new(child.stderr.take().ok_or(MISSING)?), 8192));
    let png = loop {
        match png.recv_timeout(Duration::from_millis(20)) {
            Ok(all) => break Some(all),
            Err(_) if is_over(clock).is_some() => break None,
            Err(_) => {}
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let png = png.ok_or("its window sent no picture in time")?;
    if png.is_empty() {
        let why = errors.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
        let missing = String::from_utf8_lossy(&why).contains("no element");
        return Err(if missing { MISSING } else { "the desktop gave no picture of its window" }.into());
    }
    decode(&png).ok_or_else(|| "the picture of its window could not be read".into())
}

fn decode(png: &[u8]) -> Option<Shot> {
    // the size is in its first lines: checked before room is made for it
    let n = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?));
    let (w, h) = (n(16)?, n(20)?);
    if w == 0 || h == 0 || i64::from(w) * i64::from(h) > MAX_PIXELS {
        return None;
    }
    let l = PixbufLoader::with_type("png").ok()?;
    l.write(png).ok()?;
    l.close().ok()?;
    let p = l.pixbuf().filter(|p| p.n_channels() == 4 && p.bits_per_sample() == 8)?;
    let (w, h, row) = (p.width() as usize, p.height() as usize, p.rowstride() as usize);
    let all = p.read_pixel_bytes();
    let rgba = (0..h).map(|y| all.get(y * row..y * row + w * 4)).collect::<Option<Vec<_>>>()?.concat();
    Some(Shot { size: [w, h], rgba })
}

// ---------- the keys of Stop ----------

/// Keys the desktop gives to this app wherever the user is, while this is there.
pub struct Keys {
    _link: Link,
    ended: Arc<AtomicBool>,
    /// What the user presses, in the words of the desktop: they may have chosen others there.
    pub shown: String,
}

const STOP: &str = "stop-agents";

/// `keys`: as the standard for shortcuts writes them, "CTRL+ALT+period". The desktop may ask the user, who may say no. None: this
/// desktop does not give any.
pub fn keys(at: Option<&str>, keys: &str, pressed: impl Fn() + Send + 'static, over: &dyn Fn() -> bool) -> Option<Keys> {
    let link = Link::new(at).ok()?;
    let session = link.session(SHORTCUTS, over).ok()?;
    let ended = link.ended(&session).ok()?;
    let mut said = Proxy::new_owned(link.0.clone(), PORTAL, AT, SHORTCUTS).and_then(|p| p.receive_signal("Activated")).ok()?;
    let t = token();
    let one = (STOP, Options::from([("description", "Stop every agent that works in other apps".into()), ("preferred_trigger", keys.into())]));
    let mut a = link.ask(SHORTCUTS, "BindShortcuts", &t, &(&session, vec![one], "", Options::from([("handle_token", t.as_str().into())])), over).ok()?;
    let all: Vec<(String, Answer)> = a.remove("shortcuts")?.try_into().ok()?;
    // without keys the user said no, or they belong to somebody else
    let mut ours = all.into_iter().find(|s| s.0 == STOP)?.1;
    let shown = ours.remove("trigger_description").and_then(|t| String::try_from(t).ok()).filter(|t| !t.trim().is_empty())?;
    spawn(move || while let Some(m) = said.next() {
        let body = m.body();
        if body.deserialize::<(OwnedObjectPath, String, u64, Answer)>().is_ok_and(|(s, id, ..)| s == session && id == STOP) {
            pressed();
        }
    });
    Some(Keys { _link: link, ended, shown })
}

impl Keys {
    pub fn there(&self) -> bool {
        !self.ended.load(Relaxed)
    }
}

/// "ctrl+alt+." as the standard writes it.
pub fn trigger(keys: &str) -> Option<String> {
    let (mods, key) = keys.rsplit_once('+')?;
    let mods = mods.split('+').map(|m| if m == "meta" { "LOGO".into() } else { m.to_uppercase() });
    let mut one = key.chars();
    let name = match (key, one.next(), one.next()) {
        (_, Some(c), None) => xkeysym::Keysym::from_char(c).name()?.trim_start_matches("XK_").to_string(),
        ("Backspace", ..) => "BackSpace".into(),
        ("Enter", ..) => "Return".into(),
        ("Space", ..) => "space".into(),
        _ => key.trim_start_matches("Arrow").into(),
    };
    Some(mods.chain([name]).collect::<Vec<_>>().join("+"))
}
