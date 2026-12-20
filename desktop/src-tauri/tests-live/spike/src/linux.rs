//! The questions for Linux. The AT-SPI and X11 calls and the portal steps follow Freefall 0.3.0 (clients/linux/src/atspi_dbus.rs,
//! x11.rs, portal_dbus.rs): MIT License, Copyright (c) 2026 Freefall contributors.
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::xproto::{AtomEnum, ConfigureWindowAux, ConnectionExt as _, ImageFormat, StackMode};
use x11rb::rust_connection::RustConnection;
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value};

use crate::report::{ask, ask_for, heading, line, out, yes_no};

const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";
const PROPS: &str = "org.freedesktop.DBus.Properties";

fn e<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}
fn nap(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms))
}
fn wait_for(seconds: u64, mut f: impl FnMut() -> bool) -> Option<Duration> {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(seconds) {
        if f() {
            return Some(t.elapsed());
        }
        nap(50);
    }
    None
}

pub fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("x11") => x11(),
        Some("packages") => packages(),
        Some("gnome") => gnome(),
        x => panic!("what is {x:?}?"),
    }
}

// ---- the accessibility bus

fn session() -> Result<Connection, String> {
    zbus::blocking::connection::Builder::session().map_err(e)?.method_timeout(Duration::from_secs(5)).build().map_err(e)
}

fn switch(on: bool) -> Result<(), String> {
    status("IsEnabled", on)
}

fn status(what: &str, on: bool) -> Result<(), String> {
    session()?.call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some(PROPS), "Set", &("org.a11y.Status", what, Value::from(on))).map(|_| ()).map_err(e)
}

#[derive(Clone)]
struct Bus(Connection);

#[derive(Clone, Debug)]
struct Node {
    bus: String,
    path: String,
    role: String,
    name: String,
    states: u64,
    kinds: Vec<String>,
    depth: usize,
}

const ACTIVE: u64 = 1 << 1;
const SHOWING: u64 = 1 << 25;

impl Bus {
    fn new() -> Result<Bus, String> {
        let address: String = session()?.call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some("org.a11y.Bus"), "GetAddress", &()).map_err(e)?.body().deserialize().map_err(e)?;
        Ok(Bus(zbus::blocking::connection::Builder::address(address.as_str()).map_err(e)?.method_timeout(Duration::from_millis(1500)).build().map_err(e)?))
    }
    fn call<B, R>(&self, to: &str, path: &str, kind: &str, method: &str, body: &B) -> Result<R, String>
    where
        B: serde::Serialize + zbus::zvariant::DynamicType,
        R: serde::de::DeserializeOwned + zbus::zvariant::Type,
    {
        self.0.call_method(Some(to), path, Some(kind), method, body).map_err(e)?.body().deserialize::<R>().map_err(e)
    }
    fn name(&self, bus: &str, path: &str) -> String {
        let v: Result<OwnedValue, String> = self.call(bus, path, PROPS, "Get", &(ACCESSIBLE, "Name"));
        v.ok().and_then(|v| String::try_from(v).ok()).unwrap_or_default()
    }
    fn children(&self, bus: &str, path: &str) -> Result<Vec<(String, OwnedObjectPath)>, String> {
        self.call(bus, path, ACCESSIBLE, "GetChildren", &())
    }
    fn pid(&self, bus: &str) -> u32 {
        self.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "GetConnectionUnixProcessID", &(bus,)).unwrap_or(0)
    }
    /// Every app on the bus: its address, its root, its process and its name.
    fn apps(&self) -> Vec<(String, String, u32, String)> {
        self.children("org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root").unwrap_or_default().into_iter()
            .map(|(b, p)| (b.clone(), p.to_string(), self.pid(&b), self.name(&b, p.as_str()))).collect()
    }
    fn tree(&self, bus: &str, root: &str, most: usize) -> Vec<Node> {
        let (mut out, mut todo, t) = (Vec::new(), vec![(bus.to_string(), root.to_string(), 0)], Instant::now());
        while let Some((bus, path, depth)) = todo.pop() {
            if out.len() >= most || t.elapsed() > Duration::from_secs(8) {
                break;
            }
            let (b, p) = (bus.as_str(), path.as_str());
            let states: Vec<u32> = self.call(b, p, ACCESSIBLE, "GetState", &()).unwrap_or_default();
            out.push(Node {
                role: self.call(b, p, ACCESSIBLE, "GetRoleName", &()).unwrap_or_default(),
                name: self.name(b, p),
                states: states.first().copied().unwrap_or(0) as u64 | (states.get(1).copied().unwrap_or(0) as u64) << 32,
                kinds: self.call::<_, Vec<String>>(b, p, ACCESSIBLE, "GetInterfaces", &()).unwrap_or_default().iter().map(|k| k.rsplit('.').next().unwrap_or("").to_string()).collect(),
                bus: bus.clone(),
                path: path.clone(),
                depth,
            });
            let kids = self.children(b, p).unwrap_or_default();
            todo.extend(kids.into_iter().rev().filter(|(_, p)| p.as_str() != "/org/a11y/atspi/null").map(|(b, p)| (b, p.to_string(), depth + 1)));
        }
        out
    }
    /// 0: on the screen, 1: in the window.
    fn extents(&self, n: &Node, kind: u32) -> Result<(i32, i32, i32, i32), String> {
        self.call(&n.bus, &n.path, COMPONENT, "GetExtents", &(kind,))
    }
    fn press(&self, n: &Node) -> Result<String, String> {
        let k = "org.a11y.atspi.Action";
        // not GetActions: on Ubuntu 22.04 that call ends Chrome and Electron
        let number = || -> Result<i32, String> { self.call::<_, OwnedValue>(&n.bus, &n.path, PROPS, "Get", &(k, "NActions")).and_then(|v| v.try_into().map_err(|x: zbus::zvariant::Error| e(x))) };
        let first = number()?;
        if first == 0 {
            nap(300);   // Firefox finds them after the first question
        }
        let mut many = number()?;
        let blind: String = if many == 0 { self.call(&n.bus, &n.path, k, "GetName", &(0i32,)).unwrap_or_default() } else { String::new() };
        if !blind.is_empty() {
            many = 1;
        }
        let names: Vec<String> = (0..many).map(|i| self.call(&n.bus, &n.path, k, "GetName", &(i,)).unwrap_or_default()).collect();
        let known = ["click", "press", "activate", "toggle", "jump", "doDefault", "dodefault"];
        let i = names.iter().position(|n| known.contains(&n.to_lowercase().as_str()) || known.contains(&n.as_str())).ok_or(format!("no press action, only {names:?}"))?;
        let ok: bool = self.call(&n.bus, &n.path, k, "DoAction", &(i as i32,))?;
        Ok(format!("action {:?} of {names:?} (number: {first}, later {}) said {ok}", names[i], number()?))
    }
    fn set_text(&self, n: &Node, text: &str) -> Result<String, String> {
        let ok: bool = self.call(&n.bus, &n.path, "org.a11y.atspi.EditableText", "SetTextContents", &(text,))?;
        nap(200);
        let back: String = self.call(&n.bus, &n.path, "org.a11y.atspi.Text", "GetText", &(0i32, -1i32))?;
        Ok(format!("SetTextContents said {ok}, the field then reads {back:?}"))
    }
}

/// The app with this process, or a child of it.
fn app_of(bus: &Bus, pid: u32, hint: &str) -> Option<(String, String)> {
    bus.apps().into_iter().find(|(_, _, p, n)| *p == pid || (!hint.is_empty() && n.to_lowercase().contains(hint))).map(|a| (a.0, a.1))
}

fn save_tree(name: &str, all: &[Node]) {
    let t: String = all.iter().map(|n| format!("{}{} {:?} states={:x} {:?}\n", "  ".repeat(n.depth), n.role, n.name, n.states, n.kinds)).collect();
    let _ = std::fs::write(out().join(format!("tree-{name}.txt")), t);
}

// ---- apps

struct Kit {
    name: &'static str,
    /// in the name of the app on the bus, when the process there is not the one that was started
    hint: &'static str,
    title: &'static str,
    cmd: Vec<String>,
}

fn log_of(name: &str) -> PathBuf {
    out().join(format!("app-{name}.log"))
}
fn log(name: &str) -> String {
    std::fs::read_to_string(log_of(name)).unwrap_or_default()
}

fn start(name: &str, cmd: &[String]) -> Result<Child, String> {
    let f = std::fs::File::create(log_of(name)).map_err(e)?;
    Command::new(&cmd[0]).args(&cmd[1..]).stdin(Stdio::null()).stdout(f.try_clone().map_err(e)?).stderr(std::fs::File::create(out().join(format!("app-{name}.err"))).map_err(e)?).spawn().map_err(|x| format!("{}: {x}", cmd[0]))
}

fn stop(c: &mut Child) {
    // the whole group of a browser goes with its first process
    let _ = Command::new("pkill").args(["-TERM", "-P", &c.id().to_string()]).status();
    let _ = c.kill();
    let _ = c.wait();
    nap(1000);
}

fn kits() -> Vec<Kit> {
    let here = std::env::var("DESK_APPS").expect("DESK_APPS is the folder of the test apps");
    let page = format!("file://{here}/page.html");
    let own = |f: &str, v: &str| vec!["/usr/bin/python3".to_string(), format!("{here}/{f}"), v.to_string()];
    let s = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let temp = std::env::temp_dir().display().to_string();
    let code = format!("{temp}/desk-code");
    let _ = std::fs::create_dir_all(format!("{code}/User"));
    let _ = std::fs::write(format!("{code}/User/settings.json"), r#"{"workbench.startupEditor":"none","telemetry.telemetryLevel":"off","update.mode":"none","window.restoreWindows":"none","window.titleBarStyle":"native"}"#);
    let _ = std::fs::write(format!("{temp}/code.txt"), "first line\n");
    let _ = std::fs::create_dir_all(format!("{temp}/desk-fox"));
    vec![
        Kit { name: "gtk3", hint: "", title: "Desk test gtk3", cmd: own("desk-app-gtk.py", "3") },
        Kit { name: "gtk4", hint: "", title: "Desk test gtk4", cmd: own("desk-app-gtk.py", "4") },
        Kit { name: "qt5", hint: "", title: "Desk test qt5", cmd: own("desk-app-qt.py", "5") },
        Kit { name: "qt6", hint: "", title: "Desk test qt6", cmd: own("desk-app-qt.py", "6") },
        Kit { name: "firefox", hint: "firefox", title: "Mozilla Firefox", cmd: s(&["firefox", "--no-remote", "--profile", &format!("{temp}/desk-fox"), &page]) },
        Kit { name: "chrome", hint: "chrome", title: "Google Chrome", cmd: s(&["google-chrome", "--no-first-run", "--no-default-browser-check", "--password-store=basic", &format!("--user-data-dir={temp}/desk-chrome"), &page]) },
        Kit { name: "vscode", hint: "code", title: "Visual Studio Code", cmd: s(&[&std::env::var("DESK_CODE").unwrap_or_default(), "--no-sandbox", "--disable-workspace-trust", "--skip-welcome", "--password-store=basic", &format!("--user-data-dir={code}"), &format!("{temp}/code.txt")]) },
    ]
}

fn count(pid: u32, hint: &str) -> Result<usize, String> {
    let bus = Bus::new()?;
    Ok(app_of(&bus, pid, hint).map(|(b, r)| bus.tree(&b, &r, 1500).len()).unwrap_or(0))
}

// ---- X11

struct X {
    c: RustConnection,
    root: u32,
}

impl X {
    fn new() -> Result<X, String> {
        let (c, n) = x11rb::connect(None).map_err(e)?;
        let root = c.setup().roots[n].root;
        Ok(X { c, root })
    }
    fn prop(&self, w: u32, name: &str) -> Vec<u32> {
        (|| {
            let a = self.c.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom;
            let r = self.c.get_property(false, w, a, AtomEnum::ANY, 0, 1024).ok()?.reply().ok()?;
            r.value32().map(|v| v.collect())
        })().unwrap_or_default()
    }
    fn title(&self, w: u32) -> String {
        (|| {
            let a = self.c.intern_atom(false, b"_NET_WM_NAME").ok()?.reply().ok()?.atom;
            Some(String::from_utf8_lossy(&self.c.get_property(false, w, a, AtomEnum::ANY, 0, 1024).ok()?.reply().ok()?.value).to_string())
        })().unwrap_or_default()
    }
    fn windows(&self) -> Vec<u32> {
        self.prop(self.root, "_NET_CLIENT_LIST_STACKING")
    }
    fn find(&self, title: &str) -> Option<u32> {
        self.windows().into_iter().find(|w| self.title(*w).contains(title))
    }
    fn front(&self) -> (u32, u32, (i16, i16)) {
        let p = self.c.query_pointer(self.root).ok().and_then(|c| c.reply().ok()).map(|r| (r.root_x, r.root_y)).unwrap_or_default();
        let f = self.c.get_input_focus().ok().and_then(|c| c.reply().ok()).map(|r| r.focus).unwrap_or(0);
        (self.prop(self.root, "_NET_ACTIVE_WINDOW").first().copied().unwrap_or(0), f, p)
    }
    /// The window with the frame that the window manager gave it.
    fn frame(&self, w: u32) -> u32 {
        let mut at = w;
        while let Some(t) = self.c.query_tree(at).ok().and_then(|c| c.reply().ok()) {
            if t.parent == self.root || t.parent == 0 {
                break;
            }
            at = t.parent;
        }
        at
    }
    fn place(&self, w: u32, x: i32, y: i32, width: u32, height: u32) {
        let _ = self.c.configure_window(w, &ConfigureWindowAux::new().x(x).y(y).width(width).height(height));
        let _ = self.c.flush();
        nap(300);
    }
    fn raise(&self, w: u32) {
        let _ = Command::new("wmctrl").args(["-i", "-a", &format!("{w:#x}")]).status();
        let _ = self.c.configure_window(w, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        let _ = self.c.flush();
        nap(500);
    }
    /// What a window shows by itself, also under another one.
    fn picture(&self, w: u32) -> Result<(usize, usize, Vec<[u8; 4]>), String> {
        self.c.composite_query_version(0, 4).map_err(e)?.reply().map_err(e)?;
        let g = self.c.get_geometry(w).map_err(e)?.reply().map_err(e)?;
        let pix = self.c.generate_id().map_err(e)?;
        self.c.composite_name_window_pixmap(w, pix).map_err(e)?.check().map_err(e)?;
        let i = self.c.get_image(ImageFormat::Z_PIXMAP, pix, 0, 0, g.width, g.height, !0).map_err(e)?.reply().map_err(e)?;
        let _ = self.c.free_pixmap(pix);
        Ok((g.width as usize, g.height as usize, i.data.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect()))
    }
}

fn save(name: &str, p: &(usize, usize, Vec<[u8; 4]>)) {
    let mut f = format!("P6 {} {} 255\n", p.0, p.1).into_bytes();
    f.extend(p.2.iter().flat_map(|p| [p[2], p[1], p[0]]));
    let _ = std::fs::write(out().join(format!("{name}.ppm")), f);
}

fn is_pad(p: &[u8; 4]) -> bool {
    p[0] > 250 && p[1] < 5 && p[2] > 250
}
/// The place of the test app's own colour: left, top, width, height.
fn pad(p: &(usize, usize, Vec<[u8; 4]>)) -> Option<(usize, usize, usize, usize)> {
    let at: Vec<(usize, usize)> = p.2.iter().enumerate().filter(|(_, c)| is_pad(c)).map(|(i, _)| (i % p.0, i / p.0)).collect();
    let (x, y) = (at.iter().map(|a| a.0).min()?, at.iter().map(|a| a.1).min()?);
    Some((x, y, at.iter().map(|a| a.0).max()? + 1 - x, at.iter().map(|a| a.1).max()? + 1 - y))
}

/// The user, who types in the window in front.
struct Typist(Arc<AtomicBool>, std::thread::JoinHandle<u32>);
impl Typist {
    fn start() -> Self {
        let go = Arc::new(AtomicBool::new(true));
        let on = go.clone();
        Typist(go, std::thread::spawn(move || {
            let (mut n, t) = (0u32, Instant::now());
            while on.load(SeqCst) && t.elapsed() < Duration::from_secs(12) {
                let k = ((b'a' + (n % 26) as u8) as char).to_string();
                let _ = Command::new("xdotool").args(["key", &k]).status();
                n += 1;
                nap(15);
            }
            n
        }))
    }
    fn stop(self) -> u32 {
        self.0.store(false, SeqCst);
        self.1.join().unwrap_or(0)
    }
}

fn typing() -> String {
    log("front").lines().rev().find_map(|l| l.strip_prefix("text Typing=").map(str::to_string)).unwrap_or_default()
}

// ---- the questions

#[derive(Clone)]
struct App {
    name: &'static str,
    title: &'static str,
    pid: u32,
    hint: &'static str,
    x11: bool,
}

#[derive(Clone, Copy)]
enum Do {
    Press,
    Set(&'static str),
    ScrollTo,
    Focus,
    Select,
}

impl App {
    fn read(&self, bus: &Bus) -> Result<Vec<Node>, String> {
        let (b, r) = app_of(bus, self.pid, self.hint).ok_or("the app is not on the accessibility bus")?;
        Ok(bus.tree(&b, &r, 3000))
    }
}

type Pick = fn(&Node) -> bool;

fn act(app: &App, label: &str, pick: Pick, what: Do, proof: &'static str) {
    let a = app.clone();
    let kind = match what { Do::Press => "press", Do::Set(_) => "set text", Do::ScrollTo => "ScrollTo", Do::Focus => "GrabFocus", Do::Select => "select" };
    ask_for(25, &format!("{}: {kind}: {label}", app.name), move || {
        let bus = Bus::new()?;
        let all = a.read(&bus)?;
        let n = all.iter().find(|n| pick(n)).ok_or(format!("the control is not in the tree of {} nodes", all.len()))?.clone();
        let (from, flog) = (log(a.name).len(), log("front").len());
        let x = if a.x11 { Some(X::new()?) } else { None };
        let before = x.as_ref().map(|x| x.front());
        let had = typing().len();
        let typist = a.x11.then(Typist::start);
        nap(150);
        let t = Instant::now();
        let r = match what {
            Do::Press => bus.press(&n),
            Do::Set(t) => bus.set_text(&n, t),
            // "anywhere" first, then "at the top"
            Do::ScrollTo => bus.call::<_, bool>(&n.bus, &n.path, COMPONENT, "ScrollTo", &(6u32,)).map(|b| {
                nap(800);
                let first = if a.hint.is_empty() { log(a.name).get(from..).unwrap_or("").contains(proof) } else { x.as_ref().is_some_and(|x| x.windows().iter().any(|w| x.title(*w).contains(proof))) };
                let more = if first { String::new() } else { format!(", nothing moved; to the top edge: {:?}", bus.call::<_, bool>(&n.bus, &n.path, COMPONENT, "ScrollTo", &(2u32,))) };
                format!("the call said {b}{more}")
            }),
            Do::Focus => bus.call::<_, bool>(&n.bus, &n.path, COMPONENT, "GrabFocus", &()).map(|b| format!("the call said {b}")),
            Do::Select => {
                // the list selects its child, or the row can be pressed
                let at: i32 = bus.call::<_, i32>(&n.bus, &n.path, ACCESSIBLE, "GetIndexInParent", &())?;
                let (b, p): (String, OwnedObjectPath) = bus.call::<_, OwnedValue>(&n.bus, &n.path, PROPS, "Get", &(ACCESSIBLE, "Parent")).and_then(|v| v.try_into().map_err(|x: zbus::zvariant::Error| e(x)))?;
                bus.call::<_, bool>(&b, p.as_str(), "org.a11y.atspi.Selection", "SelectChild", &(at,)).map(|b| format!("SelectChild said {b}")).or_else(|x| bus.press(&n).map(|y| format!("{x}; then {y}")).map_err(|y| format!("{x}; {y}")))
            }
        };
        let ms = t.elapsed().as_millis();
        let names = || a.read(&bus).unwrap_or_default().iter().any(|n| n.name.contains(proof));
        let title = || x.as_ref().map(|x| x.windows().iter().map(|w| x.title(*w)).collect::<Vec<_>>().join(" ")).unwrap_or_default()
            + &a.read(&bus).unwrap_or_default().iter().filter(|n| n.depth == 1).map(|n| n.name.clone()).collect::<Vec<_>>().join(" ");
        let ok = wait_for(2, || log(a.name).get(from..).unwrap_or("").contains(proof) || (log(a.name).is_empty() || a.hint != "") && (title().contains(proof) || a.name == "vscode" && names())).is_some() || r.as_ref().is_ok_and(|r| r.contains(&format!("reads {proof:?}")));
        let mut said = vec![match &r { Ok(s) => format!("{s} in {ms} ms"), Err(x) => format!("failed in {ms} ms: {x}") }];
        if let Some(t) = typist {
            let sent = t.stop();
            nap(200);
            let got = typing().len() - had;
            said.push(if got == sent as usize { format!("all {sent} letters typed meanwhile reached the front app") } else { format!("**LETTERS LOST**: {sent} typed, {got} reached the front app") });
        }
        if let (Some(x), Some(b)) = (&x, before) {
            let f = x.front();
            said.push(if f == b { "front, focus and pointer the same".into() } else { format!("**CHANGED**: front, focus, pointer from {b:?} to {f:?} ({})", x.title(f.0)) });
        }
        if !a.x11 {
            let more = log("front").get(flog..).unwrap_or("").replace('\n', ", ");
            said.push(if more.is_empty() { "the front app noticed nothing".into() } else { format!("**the front app said**: {more}") });
        }
        let own: Vec<String> = log(a.name).get(from..).unwrap_or("").lines().take(6).map(str::to_string).collect();
        if !own.is_empty() && a.hint.is_empty() {
            said.push(format!("the app said: {}", own.join(", ")));
        }
        if let (Do::Set(_), false) = (what, ok) {
            said.push(format!("2 s later the field reads {:?}", bus.call::<_, String>(&n.bus, &n.path, "org.a11y.atspi.Text", "GetText", &(0i32, -1i32))));
        }
        Ok(format!("{}: {}", yes_no(ok), said.join("; ")))
    });
}

/// The last question to an app: what the call that lists all actions does to it.
fn get_actions(app: &App) {
    let a = app.clone();
    ask(&format!("{}: GetActions on a button, and it still runs after that", app.name), move || {
        let bus = Bus::new()?;
        let all = a.read(&bus)?;
        let b = all.iter().find(|n| n.role.contains("button")).ok_or("no button")?;
        let got: Result<Vec<(String, String, String)>, String> = bus.call(&b.bus, &b.path, "org.a11y.atspi.Action", "GetActions", &());
        nap(1000);
        let runs = std::fs::read_to_string(format!("/proc/{}/stat", a.pid)).is_ok_and(|t| !t.contains(") Z "));
        let n = a.read(&Bus::new()?).map(|t| t.len());
        Ok(format!("{}: the call said {got:?}; process there {runs}, nodes {n:?}", yes_no(runs && n.is_ok())))
    });
}

fn acts(app: &App) {
    let own = app.hint.is_empty();
    let button: Pick = |n| n.name == "Count" && n.role.contains("button");
    if own || app.name == "firefox" || app.name == "chrome" {
        act(app, "a button", button, Do::Press, if own { "pressed name=Count" } else { "pressed 1" });

        act(app, "a field", |n| n.name == "Report name" && n.kinds.iter().any(|k| k == "EditableText"), Do::Set("one"), if own { "text Report name=one" } else { "field: one" });
        act(app, "a text area", |n| n.name == "Notes" && n.kinds.iter().any(|k| k == "EditableText"), Do::Set("notes one"), if own { "text Notes=notes one" } else { "notes: notes one" });
        act(app, "to the end of the page", if own { |n| n.name == "Line 150" } else { |n| n.name == "The end" || n.role == "paragraph" && n.states & SHOWING == 0 }, Do::ScrollTo, "scrolled");
    }
    if own {
        act(app, "a check box", |n| n.name == "Ready", Do::Press, "checked");
        act(app, "a list item", |n| n.role == "list item" || n.name == "Green" && n.role != "label", Do::Select, "selected");
        act(app, "a field", |n| n.name == "Report name", Do::Focus, "focus Report name");
    }
    if app.name == "chrome" || app.name == "vscode" {
        let a = app.clone();
        ask_for(20, &format!("{}: does any text field offer to be written (EditableText)", app.name), move || {
            let all = a.read(&Bus::new()?)?;
            let fields: Vec<String> = all.iter().filter(|n| n.role == "entry" || n.role == "text").map(|n| format!("{:?} offers {:?}", n.name, n.kinds)).collect();
            Ok(format!("{}: {}", yes_no(all.iter().any(|n| n.kinds.iter().any(|k| k == "EditableText"))), fields.join("; ")))
        });
    }
    if app.name == "vscode" {
        act(app, "the Search tab at the side", |n| n.name.starts_with("Search (") && n.role == "page tab", Do::Press, "Search: Type");
        let a = app.clone();
        ask_for(20, "vscode: what changed in the tree", move || {
            let all = a.read(&Bus::new()?)?;
            save_tree("vscode-later", &all);
            Ok(format!("yes: {} nodes; the tabs at the side: {:?}", all.len(), all.iter().filter(|n| n.role == "page tab").map(|n| format!("{} {:x}", n.name, n.states)).collect::<Vec<_>>()))
        });
        act(app, "a button above the editor", |n| n.name.starts_with("Split Editor Right"), Do::Press, "Group 2");
        act(app, "the search field", |n| n.name.starts_with("Search: Type") && n.kinds.iter().any(|k| k == "EditableText"), Do::Set("one"), "one");
        act(app, "the text in the editor", |n| n.name.contains("code.txt") && n.kinds.iter().any(|k| k == "EditableText"), Do::Set("editor one"), "editor one");
    }
}

fn tree(app: &App) {
    let a = app.clone();
    ask_for(20, &format!("{}: reading the tree", app.name), move || {
        let bus = Bus::new()?;
        let t = Instant::now();
        let all = a.read(&bus)?;
        save_tree(a.name, &all);
        let secret = all.iter().find(|n| n.role == "password text");
        let plain: Vec<String> = all.iter().filter(|n| n.kinds.iter().any(|k| k == "Text"))
            .filter(|n| bus.call::<_, String>(&n.bus, &n.path, "org.a11y.atspi.Text", "GetText", &(0i32, -1i32)).is_ok_and(|t| t.contains("open-sesame"))).map(|n| format!("{} {:?}", n.role, n.name)).collect();
        Ok(format!("{}: {} nodes in {} ms, one call after the other; password field {}", yes_no(all.len() > 5), all.len(), t.elapsed().as_millis(),
            secret.map(|n| format!("has the role password text, its text reads {:?}", bus.call::<_, String>(&n.bus, &n.path, "org.a11y.atspi.Text", "GetText", &(0i32, -1i32)))).unwrap_or("not found by its role".into()))
            + &if plain.is_empty() { "; the password is in no text".to_string() } else { format!("; **THE PASSWORD CAN BE READ** in {plain:?}") })
    });
}

fn extents(app: &App) {
    let a = app.clone();
    ask(&format!("{}: where a control is, by the tree and in the window's picture", app.name), move || {
        let bus = Bus::new()?;
        let all = a.read(&bus)?;
        let frame = all.iter().find(|n| n.depth == 1).ok_or("no window in the tree")?;
        let n = all.iter().find(|n| n.name == "Pad").or(all.iter().find(|n| n.name == "Count")).ok_or("no control")?;
        let mut said = format!("{:?}: in the window {:?}, on the screen {:?}; the frame: {:?} and {:?}", n.name, bus.extents(n, 1), bus.extents(n, 0), bus.extents(frame, 1), bus.extents(frame, 0));
        if a.x11 {
            let x = X::new()?;
            let w = x.find(a.title).ok_or("no window")?;
            let g = x.c.get_geometry(w).map_err(e)?.reply().map_err(e)?;
            let at = x.c.translate_coordinates(w, x.root, 0, 0).map_err(e)?.reply().map_err(e)?;
            said += &format!("; the X11 window is at {},{} with {}x{}, _GTK_FRAME_EXTENTS {:?}", at.dst_x, at.dst_y, g.width, g.height, x.prop(w, "_GTK_FRAME_EXTENTS"));
            let f = x.frame(w);
            let _ = x.c.composite_redirect_window(f, Redirect::AUTOMATIC).map(|c| c.check());
            nap(500);
            if let Ok(p) = x.picture(f) {
                let o = x.c.translate_coordinates(w, f, 0, 0).map_err(e)?.reply().map_err(e)?;
                said += &format!("; its colour in the picture of the frame: {:?}, the window starts there at {},{}", pad(&p), o.dst_x, o.dst_y);
            }
        }
        Ok(format!("yes: {said}"))
    });
}

fn composite(app: &App) {
    let a = app.clone();
    ask_for(20, &format!("{}: picture by Composite, free and covered", app.name), move || {
        let x = X::new()?;
        let w = x.find(a.title).ok_or("no window")?;
        let front = x.find("Desk front").ok_or("no front app")?;
        let f = x.frame(w);
        x.c.composite_redirect_window(f, Redirect::AUTOMATIC).map_err(e)?.check().map_err(e)?;
        x.place(front, 820, 40, 400, 700);
        nap(1000);
        let t = Instant::now();
        let free = x.picture(f)?;
        let ms = t.elapsed().as_millis();
        x.place(front, 20, 20, 760, 740);
        nap(1500);
        let covered = x.picture(f)?;
        save(&format!("{}-free", a.name), &free);
        save(&format!("{}-covered", a.name), &covered);
        let black = |p: &(usize, usize, Vec<[u8; 4]>)| p.2.iter().filter(|p| p[0] < 4 && p[1] < 4 && p[2] < 4).count() * 100 / p.2.len().max(1);
        let differ = if free.2.len() == covered.2.len() { free.2.iter().zip(&covered.2).filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 24)).count() } else { free.2.len() };
        Ok(format!("{}: {}x{} in {ms} ms; {} % black free, {} % covered; {differ} of {} pixels differ", yes_no(black(&covered) < 90 && differ * 10 < free.2.len()), free.0, free.1, black(&free), black(&covered), free.2.len()))
    });
}

/// Does the tree say which of the two apps has the window in front.
fn active(app: &App, front: u32, wanted: bool) {
    let a = app.clone();
    ask_for(20, &format!("{}: its active state tells that {} is in front", a.name, if wanted { "it" } else { "another window" }), move || {
        let bus = Bus::new()?;
        let state = |pid| app_of(&bus, pid, if pid == a.pid { a.hint } else { "" }).map(|(b, r)| bus.children(&b, &r).unwrap_or_default().into_iter().map(|(b, p)| {
            let s: Vec<u32> = bus.call(&b, p.as_str(), ACCESSIBLE, "GetState", &()).unwrap_or_default();
            let s = s.first().copied().unwrap_or(0) as u64;
            (bus.name(&b, p.as_str()), s & ACTIVE != 0, s & SHOWING != 0)
        }).collect::<Vec<_>>()).unwrap_or_default();
        let (mine, other) = (state(a.pid), if front == 0 { Vec::new() } else { state(front) });
        let said = |n: &str| log(n).lines().filter(|l| l.starts_with("active")).map(str::to_string).collect::<Vec<_>>();
        Ok(format!("{}: the app (name, active, showing) {mine:?}, the front app {other:?}; the app said {:?}, the front app {:?}",
            yes_no(!mine.is_empty() && mine.iter().any(|w| w.1) == wanted && (front == 0 || other.iter().any(|w| w.1))), said(a.name), if front == 0 { Vec::new() } else { said("front") }))
    });
}

fn environment() {
    ask("Is accessibility on before anybody asks (org.a11y.Status IsEnabled)", || {
        let v: OwnedValue = session()?.call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some(PROPS), "Get", &("org.a11y.Status", "IsEnabled")).map_err(e)?.body().deserialize().map_err(e)?;
        Ok(yes_no(bool::try_from(v).map_err(e)?).into())
    });
}

fn x11() {
    heading("X11: the test machine");
    environment();
    ask("It can be switched on and off again", || {
        switch(true)?;
        switch(false)?;
        Ok("yes".into())
    });
    let here = std::env::var("DESK_APPS").expect("DESK_APPS");
    let mut front = start("front", &["/usr/bin/python3".into(), format!("{here}/desk-app-gtk.py"), "3".into(), "front".into()]).expect("the front app");
    ask_for(20, "The front app is in front and takes keys", || {
        let x = X::new()?;
        wait_for(10, || x.find("Desk front").is_some()).ok_or("no window")?;
        let w = x.find("Desk front").ok_or("no window")?;
        x.place(w, 20, 20, 760, 740);
        x.raise(w);
        let t = Typist::start();
        nap(800);
        let sent = t.stop();
        nap(300);
        Ok(format!("{}: {sent} typed, {} arrived", yes_no(x.front().0 == w), typing().len()))
    });
    for mut k in kits() {
        heading(&format!("X11: {}", k.name));
        let app = |pid| App { name: k.name, title: k.title, pid, hint: k.hint, x11: true };
        // before: off at its start, then on
        ask(&format!("{}: accessibility off for its start", k.name), || switch(false).map(|_| "yes".into()));
        if k.name.starts_with("qt") && !Command::new("/usr/bin/python3").args(["-c", &format!("import PyQt{}", &k.name[2..])]).status().is_ok_and(|s| s.success()) {
            line(&format!("| {}: not answered | this system has no package of it |", k.name));
            continue;
        }
        match start(k.name, &k.cmd) {
            Err(x) => {
                line(&format!("| {}: started | error: {x} |", k.name));
                continue;
            }
            Ok(mut c) => {
                let (pid, title, name, hint) = (c.id(), k.title, k.name, k.hint);
                ask_for(60, &format!("{name}: nodes when accessibility was off at its start, then switched on"), move || {
                    let x = X::new()?;
                    let there = wait_for(30, || x.find(title).is_some()).ok_or("no window")?;
                    nap(4000);
                    let off = count(pid, hint)?;
                    switch(true)?;
                    let mut on = 0;
                    let after = wait_for(20, || {
                        on = count(pid, hint).unwrap_or(0);
                        on > 12
                    });
                    Ok(format!("{}: {off} nodes while off, {on} after it was switched on ({}); window after {} ms", yes_no(on > 12), after.map(|d| format!("{} ms", d.as_millis())).unwrap_or("20 s".into()), there.as_millis()))
                });
                stop(&mut c);
            }
        }
        // what else makes these two show their tree
        if k.name == "chrome" || k.name == "vscode" {
            for (what, reader, flag) in [("IsEnabled only", false, ""), ("ScreenReaderEnabled too", true, ""), ("the flag --force-renderer-accessibility", false, "--force-renderer-accessibility")] {
                let _ = status("ScreenReaderEnabled", reader);
                let mut cmd = k.cmd.clone();
                if !flag.is_empty() {
                    cmd.insert(1, flag.into());
                }
                let Ok(mut c) = start(k.name, &cmd) else { continue };
                let (pid, title, hint) = (c.id(), k.title, k.hint);
                ask_for(60, &format!("{}: nodes when started with {what}", k.name), move || {
                    let x = X::new()?;
                    wait_for(30, || x.find(title).is_some()).ok_or("no window")?;
                    let mut n = 0;
                    let t = wait_for(12, || {
                        n = count(pid, hint).unwrap_or(0);
                        n > 12
                    });
                    Ok(format!("{}: {n} nodes, {:?} ms after its window", yes_no(n > 12), t.map(|t| t.as_millis())))
                });
                let _ = status("ScreenReaderEnabled", false);
                stop(&mut c);
                if count(pid, hint).unwrap_or(0) == 0 && !flag.is_empty() {
                    k.cmd = cmd;
                }
            }
        }
        let Ok(mut c) = start(k.name, &k.cmd) else { continue };
        let a = app(c.id());
        let b = a.clone();
        ask_for(60, &format!("{}: nodes when accessibility is on at its start", k.name), move || {
            let x = X::new()?;
            wait_for(30, || x.find(b.title).is_some()).ok_or("no window")?;
            let mut n = 0;
            let t = wait_for(15, || {
                n = count(b.pid, b.hint).unwrap_or(0);
                n > 12
            });
            nap(1500);
            let w = x.find(b.title).ok_or("no window")?;
            x.place(w, 60, 60, 640, 600);
            if let Some(f) = x.find("Desk front") {
                x.raise(f);
            }
            let bus = Bus::new()?;
            Ok(format!("{}: {n} nodes, {} ms after its window; on the bus: {:?}; in front now: {}", yes_no(n > 12), t.map(|d| d.as_millis()).unwrap_or(15_000), bus.apps().iter().map(|a| format!("{} ({})", a.3, a.2)).collect::<Vec<_>>(), x.title(x.front().0)))
        });
        let (name, b, f) = (k.title, a.clone(), front.id());
        active(&b, f, false);
        ask(&format!("{}: brought in front", k.name), move || {
            let x = X::new()?;
            x.raise(x.find(name).ok_or("no window")?);
            Ok(format!("yes: {}", x.title(x.front().0)))
        });
        active(&b, 0, true);
        ask("The front app is in front again", move || {
            let x = X::new()?;
            x.raise(x.find("Desk front").ok_or("no window")?);
            Ok(format!("yes: {}", x.title(x.front().0)))
        });
        tree(&a);
        extents(&a);
        composite(&a);
        acts(&a);
        get_actions(&a);
        stop(&mut c);
    }
    let _ = front.kill();
}

/// The process of an app on the bus, and what tells its package.
fn identity(title: &'static str, hint: &'static str) {
    ask_for(40, &format!("{title}: its process and id over the accessibility bus"), move || {
        let mut found = None;
        wait_for(30, || {
            found = Bus::new().ok().and_then(|bus| bus.apps().into_iter().find(|a| a.3.to_lowercase().contains(hint)));
            found.is_some()
        });
        let bus = Bus::new()?;
        let (b, root, pid, name) = found.ok_or(format!("not on the bus; there are {:?}", bus.apps().iter().map(|a| a.3.clone()).collect::<Vec<_>>()))?;
        let of = |what: &str| std::fs::read_link(format!("/proc/{pid}/{what}")).map(|p| p.display().to_string()).unwrap_or_else(|x| x.to_string());
        let text = |what: &str| std::fs::read_to_string(format!("/proc/{pid}/{what}")).map(|t| t.replace('\0', " ").trim().to_string()).unwrap_or_else(|x| x.to_string());
        let info = std::fs::read_to_string(format!("/proc/{pid}/root/.flatpak-info")).map(|t| t.lines().filter(|l| l.starts_with("name=") || l.starts_with("[App")).collect::<Vec<_>>().join(" ")).unwrap_or_else(|x| x.to_string());
        let x = X::new()?;
        let wins: Vec<String> = x.windows().iter().map(|w| format!("{:?} _NET_WM_PID {:?}", x.title(*w), x.prop(*w, "_NET_WM_PID"))).collect();
        Ok(format!("yes: name {name:?}, {} nodes, process {pid}, exe {}, command {:?}, cgroup {:?}, .flatpak-info: {info}, AppArmor {:?}; windows: {wins:?}",
            bus.tree(&b, &root, 1500).len(), of("exe"), text("cmdline").chars().take(120).collect::<String>(), text("cgroup"), text("attr/current")))
    });
}

fn packages() {
    heading("X11: apps in packages");
    ask("Accessibility on", || switch(true).map(|_| "yes".into()));
    let s = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    for (name, hint, cmd) in [("Flatpak", "text", s(&["flatpak", "run", "org.gnome.TextEditor"])), ("Snap", "calc", s(&["snap", "run", "gnome-calculator"]))] {
        match start(name, &cmd) {
            Ok(mut c) => {
                identity(name, hint);
                stop(&mut c);
            }
            Err(x) => line(&format!("| {name}: started | error: {x} |")),
        }
    }
}

// ---- GNOME on Wayland, without a screen

fn get(bus: &Connection, to: &str, path: &str, kind: &str, name: &str) -> Result<OwnedValue, String> {
    bus.call_method(Some(to), path, Some(PROPS), "Get", &(kind, name)).map_err(e)?.body().deserialize().map_err(e)
}

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const DESKTOP: &str = "/org/freedesktop/portal/desktop";

fn leave_overview() {
    ask_for(30, "The overview that GNOME starts with can be left, and a program can press keys as the user", || {
        let s = session()?;
        let on = || get(&s, "org.gnome.Shell", "/org/gnome/Shell", "org.gnome.Shell", "OverviewActive").ok().and_then(|v| bool::try_from(v).ok()).unwrap_or(true);
        let set = || s.call_method(Some("org.gnome.Shell"), "/org/gnome/Shell", Some(PROPS), "Set", &("org.gnome.Shell", "OverviewActive", Value::from(false)));
        let by_call = wait_for(8, || {
            let _ = set();
            nap(700);
            !on()
        });
        let keys = if by_call.is_none() { gnome_keys(&[ESCAPE]) } else { Ok(()) };
        nap(1000);
        Ok(format!("{}: by its property {}, then by Escape {keys:?}; active now: {}", yes_no(!on()), by_call.is_some(), on()))
    });
}

fn gnome() {
    heading("GNOME on Wayland without a screen");
    ask_for(40, "gnome-shell --headless starts", || {
        let s = session()?;
        let t = wait_for(35, || get(&s, "org.gnome.Shell", "/org/gnome/Shell", "org.gnome.Shell", "ShellVersion").is_ok()).ok_or("org.gnome.Shell did not come on the bus")?;
        let v = get(&s, "org.gnome.Shell", "/org/gnome/Shell", "org.gnome.Shell", "ShellVersion")?;
        Ok(format!("yes: version {v:?} after {} ms, WAYLAND_DISPLAY {:?}", t.as_millis(), std::env::var("WAYLAND_DISPLAY")))
    });
    environment();
    leave_overview();
    for (what, kind, prop) in [("ScreenCast", "org.freedesktop.portal.ScreenCast", "AvailableSourceTypes"), ("ScreenCast version", "org.freedesktop.portal.ScreenCast", "version"), ("GlobalShortcuts", "org.freedesktop.portal.GlobalShortcuts", "version"), ("RemoteDesktop", "org.freedesktop.portal.RemoteDesktop", "version")] {
        ask_for(30, &format!("The portal answers: {what}"), move || Ok(format!("yes: {prop} {:?}", get(&zbus::blocking::connection::Builder::session().map_err(e)?.method_timeout(Duration::from_secs(25)).build().map_err(e)?, PORTAL, DESKTOP, kind, prop)?)));
    }
    ask("IdleMonitor gives the time without input", || {
        let s = session()?;
        let ms = || -> Result<u64, String> { s.call_method(Some("org.gnome.Mutter.IdleMonitor"), "/org/gnome/Mutter/IdleMonitor/Core", Some("org.gnome.Mutter.IdleMonitor"), "GetIdletime", &()).map_err(e)?.body().deserialize().map_err(e) };
        let a = ms()?;
        nap(1000);
        Ok(format!("yes: {a} ms, a second later {} ms", ms()?))
    });
    ask("Is the lock state readable (org.gnome.ScreenSaver GetActive)", || {
        let b: bool = session()?.call_method(Some("org.gnome.ScreenSaver"), "/org/gnome/ScreenSaver", Some("org.gnome.ScreenSaver"), "GetActive", &()).map_err(e)?.body().deserialize().map_err(e)?;
        Ok(format!("yes: locked {b}"))
    });
    ask("The same from the login service (LockedHint of the session)", || {
        let s = zbus::blocking::Connection::system().map_err(e)?;
        Ok(format!("yes: {:?}", get(&s, "org.freedesktop.login1", "/org/freedesktop/login1/session/auto", "org.freedesktop.login1.Session", "LockedHint")?))
    });
    let _ = switch(true);
    let here = std::env::var("DESK_APPS").expect("DESK_APPS");
    let mut all = Vec::new();
    for k in kits().into_iter().filter(|k| ["gtk3", "gtk4", "qt6"].contains(&k.name)) {
        heading(&format!("GNOME on Wayland: {}", k.name));
        match start(k.name, &k.cmd) {
            Err(x) => line(&format!("| {}: started | error: {x} |", k.name)),
            Ok(c) => {
                let a = App { name: k.name, title: k.title, pid: c.id(), hint: "", x11: false };
                all.push(c);
                nap(3000);
                leave_overview();
                let pid = a.pid;
                ask_for(25, "Alt+Tab brings it in front", move || Ok(yes_no(alt_tab_to(|| is_active(pid, ""))).into()));
                active(&a, 0, true);
                // another window over it, which then has the focus
                let mut front = start("front", &["/usr/bin/python3".into(), format!("{here}/desk-app-gtk.py"), "4".into(), "front".into()]).expect("the front app");
                nap(3000);
                let pid = front.id();
                ask_for(25, "Alt+Tab brings the front app in front", move || Ok(yes_no(alt_tab_to(|| is_active(pid, ""))).into()));
                active(&a, front.id(), false);
                tree(&a);
                extents(&a);
                acts(&a);
                stop(&mut front);
            }
        }
    }
    heading("GNOME on Wayland: the window picker");
    portal();
    for mut c in all {
        let _ = c.kill();
    }
}

/// The user's keyboard under GNOME, by the shell's own service for remote control. For the test only.
fn gnome_keys(keys: &[u32]) -> Result<(), String> {
    let (to, kind) = ("org.gnome.Mutter.RemoteDesktop", "org.gnome.Mutter.RemoteDesktop.Session");
    let s = session()?;
    let at: OwnedObjectPath = s.call_method(Some(to), "/org/gnome/Mutter/RemoteDesktop", Some(to), "CreateSession", &()).map_err(e)?.body().deserialize().map_err(e)?;
    s.call_method(Some(to), &at, Some(kind), "Start", &()).map_err(e)?;
    nap(200);
    for k in keys {
        for on in [true, false] {
            s.call_method(Some(to), &at, Some(kind), "NotifyKeyboardKeysym", &(*k, on)).map_err(e)?;
            nap(30);
        }
        nap(150);
    }
    s.call_method(Some(to), &at, Some(kind), "Stop", &()).map_err(e)?;
    Ok(())
}
/// Alt+Tab, as often as it takes to bring the app with this process in front; `ask` says whether it is.
fn alt_tab_to(there: impl Fn() -> bool) -> bool {
    let go = |times: usize| -> Result<(), String> {
        let (to, kind) = ("org.gnome.Mutter.RemoteDesktop", "org.gnome.Mutter.RemoteDesktop.Session");
        let s = session()?;
        let at: OwnedObjectPath = s.call_method(Some(to), "/org/gnome/Mutter/RemoteDesktop", Some(to), "CreateSession", &()).map_err(e)?.body().deserialize().map_err(e)?;
        let key = |k: u32, on: bool| s.call_method(Some(to), &at, Some(kind), "NotifyKeyboardKeysym", &(k, on)).map(|_| nap(60)).map_err(e);
        s.call_method(Some(to), &at, Some(kind), "Start", &()).map_err(e)?;
        nap(200);
        key(0xffe9, true)?;
        for _ in 0..times {
            key(TAB, true)?;
            key(TAB, false)?;
        }
        nap(300);
        key(0xffe9, false)?;
        s.call_method(Some(to), &at, Some(kind), "Stop", &()).map_err(e)?;
        Ok(())
    };
    there() || (1..=6).any(|n| {
        let _ = go(n);
        nap(900);
        there()
    })
}
fn is_active(pid: u32, hint: &str) -> bool {
    Bus::new().ok().and_then(|bus| app_of(&bus, pid, hint).map(|(b, r)| bus.children(&b, &r).unwrap_or_default().into_iter().any(|(b, p)| {
        bus.call::<_, Vec<u32>>(&b, p.as_str(), ACCESSIBLE, "GetState", &()).is_ok_and(|s| s.first().is_some_and(|s| *s as u64 & ACTIVE != 0))
    }))).unwrap_or(false)
}
const ESCAPE: u32 = 0xff1b;
const TAB: u32 = 0xff09;
const DOWN: u32 = 0xff54;
const SPACE: u32 = 0x20;
const FOCUSED: u64 = 1 << 12;

type Options<'a> = HashMap<&'a str, Value<'a>>;

/// A portal call that answers through a Request. `meanwhile` runs while the answer is open.
fn request<B: serde::Serialize + zbus::zvariant::DynamicType>(c: &Connection, method: &str, token: &str, body: &B, seconds: u64, meanwhile: impl FnOnce()) -> Result<(u32, HashMap<String, OwnedValue>), String> {
    let path = format!("/org/freedesktop/portal/desktop/request/{}/{token}", c.unique_name().ok_or("no name")?.trim_start_matches(':').replace('.', "_"));
    let p = zbus::blocking::Proxy::new(c, PORTAL, path, "org.freedesktop.portal.Request").map_err(e)?;
    let mut answers = p.receive_signal("Response").map_err(e)?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(answers.next()));
    c.call_method(Some(PORTAL), DESKTOP, Some("org.freedesktop.portal.ScreenCast"), method, body).map_err(|x| format!("{method}: {x}"))?;
    meanwhile();
    let m = rx.recv_timeout(Duration::from_secs(seconds)).map_err(|_| format!("{method}: no answer within {seconds} s"))?.ok_or("the portal went away")?;
    m.body().deserialize().map_err(e)
}

static SAID: Mutex<String> = Mutex::new(String::new());
static SAW: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn portal() {
    ask_for(120, "A test can answer the picker, and a frame of the window can be read", || pick(None));
    let token = std::fs::read_to_string(out().join("token")).unwrap_or_default();
    ask_for(60, "The token gives the same window again without the picker", move || if token.is_empty() { Err("not answered: there is no token from the question before".into()) } else { pick(Some(token)) });
    line(&format!("\nWhat the picker showed: {:?}", SAW.lock().unwrap()));
    let _ = std::fs::remove_file(out().join("token"));
}

fn pick(token: Option<String>) -> Result<String, String> {
    let c = zbus::blocking::connection::Builder::session().map_err(e)?.method_timeout(Duration::from_secs(25)).build().map_err(e)?;
    let again = token.is_some();
    let (_, r) = request(&c, "CreateSession", "t1", &(Options::from([("handle_token", Value::from("t1")), ("session_handle_token", Value::from(if again { "s2" } else { "s1" }))]),), 20, || {})?;
    let handle = String::try_from(r.get("session_handle").ok_or("no session")?.try_clone().map_err(e)?).map_err(e)?;
    let s = OwnedObjectPath::try_from(handle).map_err(e)?;
    let mut o = Options::from([("handle_token", Value::from("t2")), ("types", Value::from(2u32)), ("persist_mode", Value::from(2u32)), ("cursor_mode", Value::from(1u32))]);
    if let Some(t) = &token {
        o.insert("restore_token", Value::from(t.as_str()));
    }
    request(&c, "SelectSources", "t2", &(&s, o), 20, || {})?;
    let t = Instant::now();
    let mut answered = String::new();
    let (code, r) = request(&c, "Start", "t3", &(&s, "", Options::from([("handle_token", Value::from("t3"))])), 20, || {
        if !again {
            answered = answer_picker().unwrap_or_else(|x| format!("not answered: {x}"));
            SAID.lock().unwrap().clone_from(&answered);
        }
    }).map_err(|x| format!("{x}; picker: {}", SAID.lock().unwrap()))?;
    if code != 0 {
        return Err(format!("the portal said {code}; picker: {answered}"));
    }
    let ms = t.elapsed().as_millis();
    if let Some(t) = r.get("restore_token").and_then(|v| v.try_clone().ok()).and_then(|v| String::try_from(v).ok()) {
        let _ = std::fs::write(out().join("token"), t);
    }
    let streams: Vec<(u32, HashMap<String, OwnedValue>)> = r.get("streams").ok_or("no streams")?.try_clone().map_err(e)?.try_into().map_err(|x: zbus::zvariant::Error| e(x))?;
    let (node, about) = streams.first().ok_or("no stream")?;
    let fd: OwnedFd = c.call_method(Some(PORTAL), DESKTOP, Some("org.freedesktop.portal.ScreenCast"), "OpenPipeWireRemote", &(&s, Options::new())).map_err(e)?.body().deserialize().map_err(e)?;
    let file = out().join(if again { "wayland-again.png" } else { "wayland.png" });
    let g = Command::new("timeout").args(["15", "gst-launch-1.0", "-q", "pipewiresrc", "fd=0", &format!("path={node}"), "num-buffers=1", "!", "videoconvert", "!", "pngenc", "!", "filesink"]).arg(format!("location={}", file.display()))
        .stdin(Stdio::from(std::os::fd::OwnedFd::from(fd))).output().map_err(e)?;
    let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
    Ok(format!("{}: answered in {ms} ms ({answered}); the stream says {:?}; a frame of {size} bytes; token given: {}; gst: {}", yes_no(size > 0), about.iter().map(|(k, v)| format!("{k}={v:?}")).collect::<Vec<_>>(), r.contains_key("restore_token"), String::from_utf8_lossy(&g.stderr).chars().take(300).collect::<String>()))
}

/// Chooses the GTK4 test window in GNOME's picker over the accessibility bus.
fn answer_picker() -> Result<String, String> {
    let bus = Bus::new()?;
    let mut all = Vec::new();
    wait_for(15, || {
        all = bus.apps().into_iter().filter(|a| a.3.contains("portal")).flat_map(|a| bus.tree(&a.0, &a.1, 800)).collect();
        all.iter().any(|n| n.name.contains("Desk test gtk4"))
    });
    save_tree("picker", &all);
    *SAW.lock().unwrap() = all.iter().filter(|n| !n.name.is_empty()).map(|n| format!("{} {:?}", n.role, n.name)).take(40).collect();
    let i = all.iter().position(|n| n.name.contains("Desk test gtk4")).ok_or(format!("the picker does not show the window; {} nodes", all.len()))?;
    let mut said = Vec::new();
    let list = all[..i].iter().rev().find(|n| n.role == "list").ok_or("no list")?;
    let at = all[..i].iter().filter(|n| n.role == "list item").count() as i32;
    said.push(format!("by the accessibility bus: SelectChild {at}: {:?}", bus.call::<_, bool>(&list.bus, &list.path, "org.a11y.atspi.Selection", "SelectChild", &(at,))));
    let focus = || -> String {
        let now: Vec<Node> = bus.apps().into_iter().filter(|a| a.3.contains("portal")).flat_map(|a| bus.tree(&a.0, &a.1, 800)).collect();
        now.iter().filter(|n| n.states & FOCUSED != 0).last().map(|n| format!("{} {:?}", n.role, n.name)).unwrap_or_default()
    };
    // as the user would with the keyboard
    said.push(format!("Alt+Tab brought the picker in front: {}", alt_tab_to(|| is_active(0, "portal-gnome"))));
    let mut seen = vec![focus()];
    for k in [TAB, TAB, TAB, TAB, TAB, TAB, DOWN, DOWN, DOWN] {
        if seen.last().is_some_and(|f| f.contains("Desk test gtk4")) {
            break;
        }
        // once in the list, the arrows go through it
        let key = if seen.last().is_some_and(|f| f.contains("list item")) { DOWN } else { k };
        gnome_keys(&[key])?;
        seen.push(focus());
    }
    said.push(format!("by keys the focus went {seen:?}"));
    gnome_keys(&[SPACE])?;
    nap(500);
    let share = all.iter().find(|n| n.name == "Share" && n.role.contains("button")).ok_or("no Share button")?;
    let on: Vec<u32> = bus.call(&share.bus, &share.path, ACCESSIBLE, "GetState", &())?;
    said.push(format!("Share can be pressed: {}", on.first().is_some_and(|s| s & 1 << 24 != 0)));
    said.push(format!("Share by the accessibility bus: {:?}", bus.press(share)));
    Ok(said.join(", "))
}
