// The driver on GNOME without a screen, on Wayland: the same CI machines, another job. The user's keyboard is played by the shell's own
// service for remote control, also in the desktop's picker, where a person would choose.

use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::*;
use crate::desk::linux::portal::{keys, Portal};
use crate::desk::linux::wayland::{Desktop, Windows};

const REMOTE: &str = "org.gnome.Mutter.RemoteDesktop";
const SHELL: (&str, &str) = ("org.gnome.Shell", "/org/gnome/Shell");
const PROPS: &str = "org.freedesktop.DBus.Properties";
const TAB: u32 = 0xff09;
const ESCAPE: u32 = 0xff1b;
const DOWN: u32 = 0xff54;
const ALT: u32 = 0xffe9;
const SPACE: u32 = 0x20;

/// The user's keyboard. It stays for the whole run: without any, no window has the focus.
struct Hand {
    bus: Connection,
    at: OwnedObjectPath,
}

impl Hand {
    fn new() -> Hand {
        let bus = Connection::session().unwrap();
        wait("the shell", || bus.call_method(Some(SHELL.0), SHELL.1, Some(PROPS), "Get", &(SHELL.0, "ShellVersion")).ok());
        let at: OwnedObjectPath = wait("its keyboard", || bus.call_method(Some(REMOTE), "/org/gnome/Mutter/RemoteDesktop", Some(REMOTE), "CreateSession", &()).ok()?.body().deserialize().ok());
        let h = Hand { bus, at };
        h.bus.call_method(Some(REMOTE), &h.at, Some("org.gnome.Mutter.RemoteDesktop.Session"), "Start", &()).unwrap();
        sleep(Duration::from_millis(500));
        // GNOME starts with the overview, where no window has the focus
        wait("the overview is closed", || {
            let _ = h.bus.call_method(Some(SHELL.0), SHELL.1, Some(PROPS), "Set", &(SHELL.0, "OverviewActive", Value::from(false)));
            sleep(Duration::from_millis(500));
            let on: OwnedValue = h.bus.call_method(Some(SHELL.0), SHELL.1, Some(PROPS), "Get", &(SHELL.0, "OverviewActive")).ok()?.body().deserialize().ok()?;
            (bool::try_from(on) == Ok(false)).then_some(())
        });
        h
    }
    fn key(&self, key: u32, on: bool) {
        self.bus.call_method(Some(REMOTE), &self.at, Some("org.gnome.Mutter.RemoteDesktop.Session"), "NotifyKeyboardKeysym", &(key, on)).unwrap();
        sleep(Duration::from_millis(30));
    }
    fn press(&self, key: u32) {
        self.key(key, true);
        self.key(key, false);
    }
    /// Alt+Tab, with one more step each time, until this process has the active window.
    fn bring(&self, d: &LinuxDriver, pid: i32) {
        for steps in 0..8 {
            if steps > 0 {
                self.key(ALT, true);
                (0..steps).for_each(|_| self.press(TAB));
                self.key(ALT, false);
            }
            let t = Instant::now();
            while t.elapsed() < Duration::from_millis(1500) {
                if d.says_active(pid) == Some(true) {
                    return;
                }
                sleep(Duration::from_millis(50));
            }
        }
        panic!("the window of {pid} does not come to the front");
    }
}

fn on_wayland() -> Option<(MutexGuard<'static, ()>, Hand, LinuxDriver, std::path::PathBuf)> {
    let one = live()?;
    if system() != System::Wayland {
        return None;
    }
    let tokens = std::env::temp_dir().join(format!("desk-live-shared-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&tokens);
    let mut d = driver();
    d.windows = Some(Windows::new(Arc::new(Portal::default()), tokens.clone()));
    Some((one, Hand::new(), d, tokens))
}

/// Reads GNOME's picker, when it is open.
fn picker(d: &LinuxDriver) -> Option<(i32, Snap)> {
    let clock = Clock::new(READ, &NEVER);
    let is = |pid: &i32| std::fs::read_to_string(format!("/proc/{pid}/cmdline")).is_ok_and(|c| c.contains("portal-gnome"));
    let pid = d.bus.apps(&clock).ok()?.into_iter().map(|a| a.1).find(is)?;
    let roots = d.roots(pid, &clock).ok()?;
    Some((pid, snap(&*d.bus, "the picker", &roots, System::Wayland, None, false, MAX_NODES, &clock).ok()?))
}

/// The user chooses the window with this title.
fn pick(d: &LinuxDriver, h: &Hand, title: &str) {
    let has = |s: &Snap, i: usize| s.nodes[i].name.contains(title) || s.inside(i).iter().any(|n| n.name.contains(title));
    let (pid, _) = wait("the picker", || picker(d).filter(|p| (0..p.1.nodes.len()).any(|i| has(&p.1, i))));
    h.bring(d, pid);
    let mut seen = vec![];
    for _ in 0..20 {
        let s = picker(d).unwrap().1;
        let focus = s.focus().map(|i| (s.nodes[i].role, has(&s, i)));
        seen.push(format!("{focus:?}"));
        match focus {
            Some(("AXRow", true)) => break,
            Some(("AXRow", false)) => h.press(DOWN),
            _ => h.press(TAB),
        }
        sleep(Duration::from_millis(200));
    }
    h.press(SPACE);
    sleep(Duration::from_millis(500));
    let s = picker(d).unwrap().1;
    let Some(share) = s.nodes.iter().find(|n| n.role == "AXButton" && n.name == "Share") else { panic!("no Share; the focus went {seen:?}; {:?}", s.nodes) };
    assert!(share.states & state::SENSITIVE != 0, "nothing is chosen; the focus went {seen:?}");
    d.bus.press(&share.obj, 0, &Clock::new(READ, &NEVER)).unwrap();
}

fn close_picker(d: &LinuxDriver, h: &Hand) {
    let (pid, _) = wait("the picker", || picker(d));
    h.bring(d, pid);
    h.press(ESCAPE);
}

fn start(kit: &str) -> App {
    let (file, v) = (file(if kit.starts_with("gtk") { "desk-app-gtk.py" } else { "desk-app-qt.py" }), &kit[kit.len() - 1..]);
    App::start(&["python3", &file, v])
}

/// The app the user is in, smaller than the others.
fn in_front(d: &LinuxDriver, h: &Hand) -> App {
    let front = App::start(&["env", "DESK_SIZE=420x380", "python3", &file("desk-app-gtk.py"), "4", "front"]);
    front.says("focus Typing");
    h.bring(d, front.pid());
    front
}

#[test]
fn it_works_in_the_background_and_shows_the_window_the_user_chose() {
    let Some((_one, h, d, tokens)) = on_wayland() else { return };
    let test = start("gtk4");
    wait("its window", || d.bus.apps(&Clock::new(ASK, &NEVER)).ok()?.iter().any(|a| a.1 == test.pid()).then_some(()));
    h.bring(&d, test.pid());
    let front = in_front(&d, &h);
    let app = of(&d, test.pid());
    let seen = wait("its controls", || d.see(&app).ok().filter(|s| s.controls.iter().any(|c| c.name == "Pad")));
    assert!(seen.no_picture.unwrap().contains("Choose its window"));
    let before = lock(&front.said).len();

    // the user closes the picker, then chooses
    std::thread::scope(|s| {
        s.spawn(|| close_picker(&d, &h));
        assert_eq!(d.choose_window("c1", &app.id, 1.0), Err("No window was chosen.".into()));
    });
    let t = Instant::now();
    let shown = std::thread::scope(|s| {
        s.spawn(|| pick(&d, &h, "Desk test gtk4"));
        d.choose_window("c1", &app.id, 1.0)
    });
    println!("the user chose: {:?} in {} ms", shown.as_ref().map(Vec::len), t.elapsed().as_millis());
    shown.unwrap();
    h.bring(&d, front.pid());
    assert_eq!(d.shares(&app.id), Some(true));

    let look = || { let t = Instant::now(); let s = d.see(&app).unwrap(); println!("  a look: {} ms", t.elapsed().as_millis()); s };
    let first = look();
    assert_eq!(first.no_picture, None);
    fits(&first, 2.0);
    // acts change what a window shows that is behind another one
    let typed = || lock(&front.said).iter().filter(|l| l.starts_with("key ")).count();
    assert_eq!(run(&d, &app, "Count", Act::Press), Ok(Outcome::Done));
    test.says("pressed name=Count 1");
    assert_eq!(run(&d, &app, "Report name", set("hello there")), Ok(Outcome::Done));
    test.says("text Report name=hello there");
    let second = look();
    assert!(second.jpeg != first.jpeg, "the picture is of now");
    fits(&second, 2.0);
    let keys_before = typed();
    h.press(u32::from(b'x'));
    wait("the user's letter", || (typed() > keys_before).then_some(()));
    let noticed: Vec<String> = front_noticed(&front, before).into_iter().filter(|l| !l.starts_with("active") && l != "focus Typing").collect();
    assert!(noticed.is_empty() && d.says_active(front.pid()) == Some(true), "{noticed:?}");
    let key = d.target(&app, &Act::Key("enter".into()));
    assert!(matches!(key, Err(Fail::NeedsMouse(_))), "{key:?}");

    // the time without input
    let idle = d.bus.idle().unwrap();
    sleep(Duration::from_millis(1200));
    println!("without input: {idle:?}, then {:?}", d.bus.idle());
    assert!(idle < Duration::from_secs(3) && d.bus.idle().unwrap() >= Duration::from_secs(1));
    assert_eq!(d.idle_in(&app), None);

    // Stop, and the same window again without the picker
    d.stop_sharing(Some("c1"));
    assert!(d.see(&app).unwrap().no_picture.is_some());
    let t = Instant::now();
    d.choose_window("c1", &app.id, 1.0).unwrap();
    println!("again by its token: {} ms", t.elapsed().as_millis());
    assert!(picker(&d).is_none_or(|p| p.1.nodes.iter().all(|n| !n.name.contains("Desk test"))), "no picker");
    fits(&look(), 2.0);

    // the window closes
    drop(test);
    wait("it is not shared any more", || (d.shares(&app.id) == Some(false)).then_some(()));
    d.release(&app);
}

#[test]
fn how_large_the_windows_of_each_kit_are_in_a_picture() {
    let Some((_one, h, d, _)) = on_wayland() else { return };
    for kit in ["gtk4", "gtk3", "qt6"] {
        let test = start(kit);
        wait("its window", || d.bus.apps(&Clock::new(ASK, &NEVER)).ok()?.iter().any(|a| a.1 == test.pid()).then_some(()));
        h.bring(&d, test.pid());
        let app = of(&d, test.pid());
        let s = wait("its controls", || { let o = d.enter(&app, true).unwrap(); d.read(&o, true).ok().filter(|s| s.nodes.iter().any(|n| n.name == "Pad")) });
        let places = |when: &str| {
            let s = d.read(&d.enter(&app, true).unwrap(), true).unwrap();
            let at = |n: &Node| format!("{n:?}").split("place: ").nth(1).unwrap_or("").split(", states").next().unwrap_or("").to_string();
            println!("{kit}, {when}: {:?}", s.nodes.iter().map(|n| format!("{} {:?} {}", n.role, n.name, at(n))).collect::<Vec<_>>());
        };
        places("active");
        let shared = std::thread::scope(|t| {
            t.spawn(|| pick(&d, &h, &format!("Desk test {kit}")));
            Portal::default().choose(None, &NEVER).ok().unwrap().0
        });
        let shot = shared.shot(&Clock::new(Duration::from_secs(15), &NEVER)).unwrap();
        places("after the picker");
        let all: (Vec<[u8; 3]>, usize) = (shot.rgba.chunks_exact(4).map(|p| if p[3] == 255 { [p[0], p[1], p[2]] } else { [0; 3] }).collect(), shot.size[0]);
        let any: Vec<usize> = (0..shot.size[0]).filter(|x| shot.rgba.chunks_exact(shot.size[0] * 4).any(|r| r[x * 4 + 3] > 0)).collect();
        let top: Vec<_> = d.bus.ask(std::slice::from_ref(&s.win), s.kit, &Clock::new(ASK, &NEVER)).unwrap().into_iter().flatten().map(|s| s.place).collect();
        println!("{kit}: the picture {:?}, not see-through {:?}, something from {:?} to {:?}; the app says {:?} {top:?}; Pad is at {:?} and says {:?}", shot.size, crate::desk::linux::wayland::solid(&shot),
            any.first(), any.last(), s.size(), place_of(&all, |c| c[0] > 240 && c[1] < 20 && c[2] > 240), s.nodes.iter().find(|n| n.name == "Pad"));
        d.release(&app);
    }
}

#[test]
fn a_desktop_that_gives_no_keys_says_so() {
    let Some((_one, _h, _d, _)) = on_wayland() else { return };
    // GNOME has them from version 48 on, and asks the user
    let bus = Connection::session().unwrap();
    let version = bus.call_method(Some("org.freedesktop.portal.Desktop"), "/org/freedesktop/portal/desktop", Some(PROPS), "Get", &("org.freedesktop.portal.GlobalShortcuts", "version"));
    println!("keys for every app: {:?}", version.as_ref().map(|_| "there").map_err(|e| e.to_string()));
    if version.is_err() {
        assert!(keys(None, "CTRL+ALT+period", || {}, &|| false).is_none());
    }
}
