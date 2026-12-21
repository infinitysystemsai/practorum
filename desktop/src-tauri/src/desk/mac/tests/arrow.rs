// The arrow on the test app. Its window needs the main thread, which the test runner keeps for itself: so the runner starts
// itself once more, and that process is the driver and the arrow (`host`), told what to do line by line. This one looks at
// both from outside, where nothing leaves the arrow's window out. The tests of the real mouse use that process too: only one
// with NSApplication is told what is at a point.

use std::io::{BufRead as _, BufReader, Write as _};
use std::process::{Child, ChildStdin, ChildStdout};
use std::sync::mpsc::channel;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSBitmapImageRep, NSWindow};
use objc2_foundation::{NSData, NSOperationQueue, NSPoint};

use super::super::ax::CgWin;
use super::*;
use crate::desk::arrow;

const HOST: &str = "PRACTORUM_TEST_ARROW_HOST";

/// Runs before the test runner's `main`, on the main thread; does nothing but in the process started below.
#[used]
#[unsafe(link_section = "__DATA,__mod_init_func")]
static BEFORE_MAIN: extern "C" fn() = {
    extern "C" fn before() {
        if let Some(name) = std::env::var_os(HOST) {
            host(name.into_string().unwrap());
        }
    }
    before
};

fn host(name: String) {
    let m = MainThreadMarker::new().unwrap();
    let app = NSApplication::sharedApplication(m);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    std::panic::set_hook(Box::new(|p| {
        eprintln!("the host: {p}");
        std::process::exit(3);
    }));
    std::thread::spawn(move || {
        let d = MacDriver::new();
        // a browser by its process: the user's may run too
        let app = name.parse().map_or_else(|_| d.resolve(&name), |pid| app_id(&*ax::running(pid)?, pid)).unwrap();
        for line in std::io::stdin().lines() {
            let line = line.unwrap();
            let (what, arg) = line.split_once(' ').unwrap_or((&line, ""));
            let at = || two(arg);
            println!("{}", match what {
                "press" => {
                    let s = d.see(&app).unwrap();
                    format!("{:?}", go(&d, &app, &press_of(&s, arg)))
                }
                "front" => {
                    let act = act_of(&d.see(&app).unwrap(), arg);
                    format!("{:?}", d.target(&app, &act).and_then(|t| d.act(&app, &act, &t, true)))
                }
                "key" => {
                    let s = stroke_now(&parse_combo(System::Mac, arg).unwrap());
                    s.map(|s| post(To::Pid(app.pid), &s)).map_or_else(|e| format!("{e:?}"), |()| format!("{}", ax::layout(PROGRAM).is_some()))
                }
                "ask" => { d.asks(); "asked".into() }
                "release" => { d.release(&app); "released".into() }
                "under" => format!("{:?}", pids_at(at().0, at().1)),
                "listed" => format!("{:?}", listed_at(at())),
                "hit" => hit_by_a_click(at()).to_string(),
                "gone" => {
                    // a window that is not there any more
                    arrow::show(arrow::At { pid: app.pid, wid: u32::MAX, window: [0.0, 0.0, 500.0, 500.0], sheet: None, point: (9.0, 99.0), ended: Arc::default() });
                    "asked".into()
                }
                _ => panic!("{line}"),
            });
        }
        std::process::exit(0);   // the test is over, or was killed
    });
    app.run();
}

fn two(s: &str) -> (f64, f64) {
    let (x, y) = s.split_once(' ').unwrap();
    (x.parse().unwrap(), y.parse().unwrap())
}

fn act_of(s: &Seen, line: &str) -> Act {
    let (what, arg) = line.split_once(' ').unwrap();
    match what {
        "click" => { let (x, y) = two(arg); Act::Click(x, y) }
        "press" => press_of(s, arg),
        "page" => Act::Scroll(None, Dir::Down, arg.parse().unwrap()),
        "wheel" => Act::Scroll(Some(pick(s, arg).id.clone()), Dir::Down, 3),
        "set" => Act::SetText(pick(s, "Notes").id.clone(), arg.into()),
        "key" => Act::Key(arg.into()),
        "type" => Act::Type(arg.into()),
        _ => panic!("{line}"),
    }
}

/// The processes with a window at this point in the driver's list, the top one first, also one that lets clicks through.
fn listed_at((x, y): (f64, f64)) -> Vec<i32> {
    ax::windows().into_iter().filter(|w| {
        let f = w.frame;
        w.alpha > 0.0 && x >= f[0] && y >= f[1] && x < f[0] + f[2] && y < f[1] + f[3]
    }).map(|w| w.pid).collect()
}

/// The number of the window a click at this point of the screen would go to.
fn hit_by_a_click((x, y): (f64, f64)) -> isize {
    let height = ax::displays().iter().find(|d| (d[0], d[1]) == (0.0, 0.0)).unwrap()[3];
    let (send, got) = channel();
    let block = block2::RcBlock::new(move || {
        let m = MainThreadMarker::new().unwrap();
        send.send(NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(NSPoint::new(x, height - y), 0, m)).unwrap();
    });
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&block) };
    got.recv_timeout(PROGRAM).unwrap()
}

pub(super) struct Host(Child, ChildStdin, BufReader<ChildStdout>);

impl Host {
    pub(super) fn start(name: &str) -> Host {
        let mut c = Command::new(std::env::current_exe().unwrap()).env(HOST, name).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (i, o) = (c.stdin.take().unwrap(), BufReader::new(c.stdout.take().unwrap()));
        Host(c, i, o)
    }
    pub(super) fn say(&mut self, line: &str) -> String {
        writeln!(self.1, "{line}").unwrap();
        let mut answer = String::new();
        self.2.read_line(&mut answer).unwrap();
        println!("{line} -> {}", answer.trim());
        answer.trim().into()
    }
    pub(super) fn pids(&mut self, line: &str) -> Vec<i32> {
        serde_json::from_str(&self.say(line)).unwrap()
    }
    fn pid(&self) -> i32 {
        self.0.id() as i32
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn live_the_arrow_shows_where_the_agent_acts_and_touches_nothing() {
    if !live("1") {
        return;
    }
    let d = MacDriver::new();
    assert!(!d.locked(), "unlock the screen first");
    let t = TestApp::build();
    let front = d.front().expect("an app in front");
    let app = t.launch(&[]);
    let mut host = Host::start(&t.name());
    let me = host.pid();
    let arrow = || ax::all_windows().into_iter().find(|w| w.pid == me);
    let moment = Duration::from_secs(2);
    let s = d.see(&app).unwrap();
    let clock = d.notes().values().next().unwrap().win.clone().unwrap();
    let (target, origin) = (clock.wid, clock.frame);
    let count = pick(&s, "Count").frame;
    let tip = (origin[0] + count[0] + count[2] / 2.0, origin[1] + count[1] + count[3] / 2.0);

    // a press in the background: the arrow is directly on the window, its tip on the button, and it is small
    assert!(arrow().is_none());
    assert_eq!(host.say("press Count"), "Ok(Done)");
    assert!(wait(moment, || arrow().is_some()), "it shows");
    let (a, under) = on(me).unwrap();
    println!("the arrow: {:?} layer {} on {} (the target is {target})", a.frame, a.layer, under.wid);
    assert_eq!((under.wid, a.layer), (target, 0));
    assert_eq!((a.frame[2], a.frame[3]), (24.0, 24.0));
    assert!((a.frame[0] + 4.0 - tip.0).abs() <= 1.0 && (a.frame[1] + 4.0 - tip.1).abs() <= 1.0, "{:?} {tip:?}", a.frame);
    // a click there goes to the app under it, the driver's own readings do not see it, and the same app is in front
    let spot = format!("{} {}", tip.0 + 5.0, tip.1 + 5.0);
    assert_eq!(host.say(&format!("hit {spot}")), target.to_string());
    let (mut here, its) = (listed_at((tip.0 + 5.0, tip.1 + 5.0)), host.pids(&format!("listed {spot}")));
    assert!(here.contains(&me), "this process sees it");
    here.retain(|p| *p != me);
    assert_eq!(its, here);
    assert!(arrow().is_some(), "it was there for all of this");
    assert_eq!(d.front().as_ref(), Some(&front));
    // in no picture: its green is nowhere on the button
    let win = ax_win(&d);
    let (seen, _) = picture(&win, 1, &NEVER).unwrap();
    assert!(arrow().is_some(), "it was there while the picture was made");
    if let Ok(dir) = std::env::var("PRACTORUM_SHOTS") {
        std::fs::write(PathBuf::from(dir).join("arrow-not-in-the-picture.jpg"), &seen).unwrap();
    }
    assert!(!green(&seen, count), "the picture of the window is without it");
    assert!(picture(&Win { wid: a.wid, ..win }, 2, &NEVER).is_err(), "nobody gets a picture of it");
    assert!(wait(moment, || arrow().is_none()), "it goes by itself");
    assert_eq!(d.front().as_ref(), Some(&front));

    // a key with Command goes by the layout of now, which only a process with an app loop can read; this one is sent to the
    // test app alone, which has no menu, and says what came
    for (k, came) in [("cmd+a", "Key a ⌘"), ("cmd+l", "Key l ⌘"), ("cmd+shift+z", "Key z ⌘⇧")] {
        assert_eq!(host.say(&format!("key {k}")), "true");
        assert!(wait(moment, || label(&app) == came), "{k}: {}", label(&app));
    }
    assert_eq!(d.front().as_ref(), Some(&front));

    // gone at once on Stop and at a question
    for how in ["ask", "release"] {
        assert_eq!(host.say("press Ready"), "Ok(Done)");   // the second "Pressed 2" takes longer to be believed than the arrow stays
        assert!(wait(moment, || arrow().is_some()));
        let t0 = Instant::now();
        host.say(how);
        assert!(wait(moment, || arrow().is_none()));
        println!("{how}: gone after {:?}", t0.elapsed());
        assert!(t0.elapsed() < Duration::from_millis(400));
    }

    // a window that is gone, and one that covers the target: no arrow, and the press works
    host.say("gone");
    assert!(on(me).is_none());
    let [x, y, w, h] = origin;
    let cover = t.launch(&["cover", &x.to_string(), &y.to_string(), &w.to_string(), &h.to_string()]);
    assert!(wait(PROGRAM, || ax::all_windows().iter().any(|w| w.pid == cover.pid)));
    assert!(arrow().is_none());
    let seen = watch(me, moment);
    assert_eq!(host.say("press Count"), "Ok(Done)");
    assert!(seen.join().unwrap().is_none(), "no arrow over a window that covers the target");
    assert_eq!(d.front().as_ref(), Some(&front));

    // in a sheet it stands on the sheet
    drop(host);
    t.quit();
    let app = t.launch(&["sheet"]);
    sleep(Duration::from_secs(1));   // the sheet slides in
    let mut host = Host::start(&t.name());
    let all = ax::all_windows();
    let sheet = all.iter().find(|w| w.pid == app.pid).unwrap();
    assert_eq!(all.iter().filter(|w| w.pid == app.pid).count(), 2, "the window and its sheet");
    let seen = watch(host.pid(), moment);
    assert_eq!(host.say("press Close"), "Ok(Done)");
    assert_eq!(seen.join().unwrap().expect("it shows also when the press closes the sheet").1.wid, sheet.wid);
    assert_eq!(d.front().as_ref(), Some(&front));
}

/// The arrow, and the next window under it that holds it.
fn on(me: i32) -> Option<(CgWin, CgWin)> {
    let all = ax::all_windows();
    let i = all.iter().position(|w| w.pid == me)?;
    let (a, m) = (all[i].clone(), [all[i].frame[0] + 4.0, all[i].frame[1] + 4.0]);
    let holds = |w: &&CgWin| (0..20).contains(&w.layer) && (0..2).all(|i| w.frame[i] <= m[i] && w.frame[i] + w.frame[i + 2] > m[i]);
    let under = all[i + 1..].iter().find(holds)?.clone();
    Some((a, under))
}

/// The first time the arrow is seen within this time.
fn watch(me: i32, limit: Duration) -> std::thread::JoinHandle<Option<(CgWin, CgWin)>> {
    std::thread::spawn(move || {
        let t = Instant::now();
        std::iter::from_fn(|| (t.elapsed() < limit).then(|| { sleep(Duration::from_millis(10)); on(me) })).flatten().next()
    })
}

pub(super) fn ax_win(d: &MacDriver) -> Win {
    d.notes().values().next().unwrap().win.clone().unwrap()
}

/// Whether a pixel in this part of the picture has the arrow's green.
fn green(jpeg: &[u8], [x, y, w, h]: Frame) -> bool {
    let rep = NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(jpeg)).unwrap();
    (x as isize..(x + w) as isize).any(|x| (y as isize..(y + h) as isize).any(|y| {
        let c = rep.colorAtX_y(x, y).unwrap();
        c.greenComponent() > c.redComponent() + 0.2 && c.greenComponent() > c.blueComponent() + 0.1
    }))
}
