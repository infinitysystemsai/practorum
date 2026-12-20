//! A try, not part of the app: does the microphone of a page in a window keep out what the same page plays, and does it
//! go on while other windows cover it? It plays recorded speech, records at the same time and writes a table.
//!   voice-try <folder> [minutes=10] [fake]     fake: the engine's own made-up microphone (Windows only)
//! No answer ends the run: each question has a limit, and "no" is an answer.
use std::{
    borrow::Cow,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use tao::{
    dpi::{LogicalPosition, LogicalSize},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy},
    window::{Fullscreen, Window, WindowBuilder},
};
use wry::{PermissionKind, PermissionResponse, WebView, WebViewBuilder, http::Response};

const RATE: f64 = 24_000.0;
const SPEECH: &str = "This is the voice of the agent. I read a short text, so that the microphone can hear it. \
    The train to the harbor leaves at nine. Seven boats wait near the old bridge. A gray cat sleeps on the roof of the bakery. \
    Nobody has opened the yellow letter. Please count the windows of the school, and tell me the number. \
    The last bus goes over the mountain when the sun is down.";
const OWN: &str = "My own sentence has twelve green apples and a wooden spoon in it.";

enum Do { Js(String), MinimizeMain, MinimizeVoice(bool), Title(&'static str), MediaSettings, CloseVoice, Quit }

/// What arrived from the page since `begin`.
#[derive(Default)]
struct Ears { from: Option<Instant>, last: Option<Instant>, gap: Duration, pieces: u32, next: u32, mixed: u32, zeros: u32, dead: u32, sound: Vec<i16> }

impl Ears {
    fn begin(&mut self) { *self = Ears { from: Some(Instant::now()), next: self.next, ..Default::default() } }
    fn add(&mut self, n: u32, body: &[u8], keep: bool) {
        let now = Instant::now();
        if let Some(t) = self.last.or(self.from) { self.gap = self.gap.max(now - t) }
        self.last = Some(now);
        self.pieces += 1;
        if n != self.next && self.pieces > 1 { self.mixed += 1 }
        self.next = n + 1;
        let sound = body.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]));
        self.zeros = if sound.clone().all(|v| v == 0) { self.zeros + 1 } else { 0 };
        self.dead = self.dead.max(self.zeros);
        if keep { self.sound.extend(sound) }
    }
    /// The longest wait between two pieces, with the one that still lasts.
    fn worst(&self) -> Duration { self.gap.max(self.last.or(self.from).map_or(Duration::ZERO, |t| t.elapsed())) }
    /// Sound that never came, in ms.
    fn lost(&self) -> i64 { self.from.map_or(0, |t| t.elapsed().as_millis() as i64) - i64::from(self.pieces) * 40 }
}

struct Shared { ears: Mutex<Ears>, keep: Mutex<bool>, asked: Mutex<u32>, say: Mutex<mpsc::Sender<String>>, speech: PathBuf }

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "cover") { return cover(args.iter().any(|a| a == "full")) }
    let Some(out) = args.first().map(PathBuf::from) else { eprintln!("voice-try <folder> [minutes] [fake]"); std::process::exit(2) };
    let minutes: f64 = args.get(1).and_then(|m| m.parse().ok()).unwrap_or(10.0);
    let fake = args.iter().any(|a| a == "fake");
    fs::create_dir_all(&out).expect("the folder can not be made");

    let (tx, rx) = mpsc::channel();
    let shared = Arc::new(Shared { ears: Default::default(), keep: Mutex::new(false), asked: Mutex::new(0), say: Mutex::new(tx), speech: out.join("speech.wav") });
    let events: EventLoop<Do> = EventLoopBuilder::with_user_event().build();
    let main_window = WindowBuilder::new().with_title("Voice try: main window").with_inner_size(LogicalSize::new(700.0, 400.0)).with_position(LogicalPosition::new(60.0, 60.0)).build(&events).unwrap();
    let window = WindowBuilder::new().with_title("Voice try").with_inner_size(LogicalSize::new(560.0, 340.0)).with_position(LogicalPosition::new(200.0, 160.0)).build(&events).unwrap();
    let view = page(&window, shared.clone(), fake);
    let mut voice = Some((view, window));   // the view goes first

    let proxy = events.create_proxy();
    thread::spawn(move || {
        let mut t = Try { out, minutes, fake, page: rx, to: proxy, shared, rows: vec![], notes: vec![], id: 0 };
        t.all();
        while let Ok(m) = t.page.try_recv() { if let Some(n) = m.strip_prefix("note\t") { t.notes.push(n.into()) } }
        t.write();
        let _ = t.to.send_event(Do::Quit);
    });
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Do::Js(js)) => { if let Some((v, _)) = &voice { let _ = v.evaluate_script(&js); } }
            Event::UserEvent(Do::MinimizeMain) => main_window.set_minimized(true),
            Event::UserEvent(Do::MinimizeVoice(m)) => { if let Some((_, w)) = &voice { w.set_minimized(m) } }
            Event::UserEvent(Do::Title(t)) => { main_window.set_minimized(false); main_window.set_focus(); main_window.set_title(t) }
            Event::UserEvent(Do::MediaSettings) => { if let Some((v, _)) = &voice { media_settings(v) } }
            Event::UserEvent(Do::CloseVoice) => voice = None,
            Event::UserEvent(Do::Quit) | Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => *flow = ControlFlow::Exit,
            _ => {}
        }
    });
}

fn page(window: &Window, shared: Arc<Shared>, fake: bool) -> WebView {
    let asked = shared.clone();
    let b = WebViewBuilder::new()
        .with_custom_protocol("voice".into(), move |_, req| {
            if req.uri().path() != "/piece" { eprintln!("[page] {} {} ({} bytes)", req.method(), req.uri(), req.body().len()) }
            let (kind, body): (&str, Cow<'static, [u8]>) = match req.uri().path() {
                "/piece" => {
                    let keep = *shared.keep.lock().unwrap();
                    shared.ears.lock().unwrap().add(req.uri().query().and_then(|q| q.parse().ok()).unwrap_or(0), req.body(), keep);
                    ("text/plain", Cow::Borrowed(b""))
                }
                "/say" => { let _ = shared.say.lock().unwrap().send(String::from_utf8_lossy(req.body()).into_owned()); ("text/plain", Cow::Borrowed(b"")) }
                "/speech.wav" => ("audio/wav", Cow::Owned(fs::read(&shared.speech).unwrap_or_default())),
                // the file the app ships
                "/voice-worklet.js" => ("text/javascript", Cow::Borrowed(include_bytes!("../../../../ui/public/voice-worklet.js"))),
                _ => ("text/html", Cow::Borrowed(include_bytes!("page.html"))),
            };
            Response::builder().header("content-type", kind).body(body).unwrap()
        })
        .with_permission_handler(move |kind| {
            if !matches!(kind, PermissionKind::Microphone) { return PermissionResponse::Deny }
            *asked.asked.lock().unwrap() += 1;
            PermissionResponse::Allow
        })
        .with_on_page_load_handler(|e, url| eprintln!("[page] {} {url}", if matches!(e, wry::PageLoadEvent::Started) { "starts" } else { "done" }))
        .with_url("voice://localhost/");
    #[cfg(windows)]
    let b = {
        use wry::WebViewBuilderExtWindows;
        // the first three are what the library passes by itself when nothing is given
        let own = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required";
        b.with_additional_browser_args(if fake { format!("{own} --use-fake-device-for-media-stream") } else { own.into() })
    };
    let _ = fake;
    #[cfg(target_os = "linux")]
    { use tao::platform::unix::WindowExtUnix; use wry::WebViewBuilderExtUnix; b.build_gtk(window.default_vbox().unwrap()).unwrap() }
    #[cfg(not(target_os = "linux"))]
    b.build(window).unwrap()
}

/// Linux: the engine has the microphone behind a setting that the window library leaves alone.
fn media_settings(_view: &WebView) {
    #[cfg(target_os = "linux")]
    {
        use webkit2gtk::{SettingsExt, WebViewExt};
        use wry::WebViewExtUnix;
        let view = _view.webview();
        if let Some(s) = WebViewExt::settings(&view) { s.set_enable_media_stream(true); s.set_enable_webrtc(true) }
        view.reload();
    }
}

/// The window of another app that lies over ours: this program once more. It ends when it is killed or we are gone.
fn cover(full: bool) {
    thread::spawn(|| { let _ = std::io::stdin().read_to_end(&mut vec![]); std::process::exit(0) });
    let events = EventLoop::new();
    let w = WindowBuilder::new().with_title("Another app").with_maximized(true).with_always_on_top(!full).build(&events).unwrap();
    if full { w.set_fullscreen(Some(Fullscreen::Borderless(None))) }
    w.set_focus();
    events.run(move |event, _, flow| {
        let _ = &w;
        *flow = if matches!(event, Event::WindowEvent { event: WindowEvent::CloseRequested, .. }) { ControlFlow::Exit } else { ControlFlow::Wait };
    });
}

struct Try { out: PathBuf, minutes: f64, fake: bool, page: mpsc::Receiver<String>, to: EventLoopProxy<Do>, shared: Arc<Shared>, rows: Vec<(String, String)>, notes: Vec<String>, id: u32 }

impl Try {
    fn all(&mut self) {
        let speech = make_speech(SPEECH, &self.out.join("speech.wav"), false);
        self.row("The system's speech program wrote the speech", &speech);
        let own = self.out.join("own.wav");
        if cfg!(target_os = "linux") { let _ = make_speech(OWN, &own, true); }

        let Some(has) = self.wait("ready", 90) else { return self.row("The page starts", &Err("no answer in 90 s".into())) };
        self.row("There is a microphone in the page, as the window library leaves the engine", &Ok(has.clone()));
        if has == "no" && cfg!(target_os = "linux") {
            let _ = self.to.send_event(Do::MediaSettings);
            let now = self.wait("ready", 20).unwrap_or("no answer".into());
            self.row("… and with the engine's settings for media switched on", &Ok(now));
        }
        let sound = self.ask("start()", 20);
        self.row("Sound starts without a click; the engine", &sound);
        let off = self.ask("listen(false)", 120);   // a Mac asks the user first
        self.row("The microphone opens, echo removal off", &off);
        let asked = *self.shared.asked.lock().unwrap();
        self.row("The app was asked for the microphone", &Ok(format!("{asked} times")));
        if off.is_ok() {
            if !self.fake { self.echo() }
            self.long();
        }
        self.end();
        if cfg!(target_os = "linux") { self.recorders() }
    }

    fn echo(&mut self) {
        self.show("1 of 6. Be quiet.", "Nothing plays.", 4);
        let floor = self.record("floor", |_| { thread::sleep(Duration::from_secs(4)); Ok("".into()) });
        self.show("2 of 6. Be quiet.", "You hear a voice. Echo removal is off.", 24);
        let off = self.record("echo-off", |t| t.ask("play()", 70));
        let on = self.ask("listen(true)", 20);
        self.row("The microphone opens, echo removal on", &on);
        if on.is_err() { return }
        self.show("3 of 6. Be quiet.", "You hear the same voice. Echo removal is on.", 24);
        let on = self.record("echo-on", |t| t.ask("play()", 70));
        self.row("Level, nothing plays", &floor.as_ref().map(Level::text).map_err(Clone::clone));
        self.row("Level of the played speech, echo removal off", &off.as_ref().map(Level::text).map_err(Clone::clone));
        self.row("Level of the played speech, echo removal on", &on.as_ref().map(Level::text).map_err(Clone::clone));
        if let (Ok(off), Ok(on)) = (&off, &on) { self.row("**Echo removal makes it quieter by** (good: 25 dB)", &Ok(format!("{:.0} dB", off.all - on.all))) }

        self.show("4 of 6. Now speak!", &format!("Read this aloud, again and again, until the voice ends: “{OWN}”"), 24);
        let said = self.out.join("own.wav");
        let over = self.record("talk-over", |t| {
            // Linux in a machine without a room: another program says the sentence, only into the microphone
            let room = std::env::var("VOICE_TRY_ROOM").ok().map(|room| thread::spawn(move || for _ in 0..3 {
                thread::sleep(Duration::from_secs(2));
                let _ = Command::new("paplay").arg(format!("--device={room}")).arg(&said).status();
            }));
            let r = t.ask("play()", 70);
            if let Some(h) = room { let _ = h.join(); }
            r
        });
        self.row("Level while somebody talks over it (listen to talk-over.wav)", &over.map(|l| l.text()));

        self.show("5 of 6. Be quiet.", "Now another program speaks.", 24);
        let speech = self.out.join("speech.wav");
        let other = self.record("other-app", |_| play_outside(&speech));
        self.row("Level of the same speech from another program, echo removal on", &other.as_ref().map(Level::text).map_err(Clone::clone));
        // closed mode (ui/src/lib/voice-sound.ts): the real leak past the gate, so its tail can be set from a measured number
        if cfg!(target_os = "linux") { let leak = self.ask("tail()", 40); self.row("closed: the room carries the voice past its end by", &leak) }
    }

    fn long(&mut self) {
        let half = Duration::from_secs_f64(self.minutes * 30.0);
        self.show("6 of 6. Leave the computer alone.", "Other windows cover this one. It ends by itself.", (self.minutes * 66.0) as u64);
        let _ = self.to.send_event(Do::MinimizeMain);
        for (how, what) in [("", "covered by a window of another app"), ("full", "another app is full screen")] {
            let mut cover = std::env::current_exe().and_then(|me| Command::new(me).args(["cover", how]).stdin(Stdio::piped()).spawn());
            let r = self.gaps(half);
            self.row(&format!("{:.1} minutes {what}, the main window minimized (good: no gap over 200 ms)", half.as_secs_f64() / 60.0), &cover.as_ref().map(|_| r).map_err(|e| e.to_string()));
            if let Ok(c) = &mut cover { stop(c) }
        }
        let _ = self.to.send_event(Do::MinimizeVoice(true));
        let short = half / 5;
        let r = self.gaps(short);
        self.row(&format!("{:.1} minutes this window itself minimized", short.as_secs_f64() / 60.0), &Ok(r));
        let _ = self.to.send_event(Do::MinimizeVoice(false));
    }

    fn gaps(&mut self, time: Duration) -> String {
        thread::sleep(Duration::from_secs(1));
        self.shared.ears.lock().unwrap().begin();
        let end = Instant::now() + time;
        // Linux: the made-up room is dead silent, so somebody talks in it and silence means lost sound
        if let Ok(room) = std::env::var("VOICE_TRY_ROOM") {
            while end.saturating_duration_since(Instant::now()) > Duration::from_secs(25) && Command::new("paplay").arg(format!("--device={room}")).arg(self.out.join("speech.wav")).status().is_ok_and(|s| s.success()) {}
        }
        thread::sleep(end.saturating_duration_since(Instant::now()));
        let e = self.shared.ears.lock().unwrap();
        format!("longest gap {} ms; sound lost {} ms; pieces {}, in the wrong order {}; longest time of pure silence {} ms", e.worst().as_millis(), e.lost().max(0), e.pieces, e.mixed, e.dead * 40)
    }

    fn end(&mut self) {
        // off and on once more: the page lets the microphone go by itself, as "Mute" does
        if cfg!(target_os = "linux") {
            let _ = self.ask("hush()", 5);
            thread::sleep(Duration::from_secs(1));
            self.row("Muted: programs that still record, after 1 s", &recorders_now());
        }
        let again = self.ask("listen(true)", 20);
        self.row("The microphone opens again", &again);
        thread::sleep(Duration::from_secs(1));
        if cfg!(target_os = "linux") { self.row("Programs that record now", &recorders_now()) }
        let from = Instant::now();
        let before = self.shared.ears.lock().unwrap().pieces;
        let _ = self.to.send_event(Do::CloseVoice);
        let _ = self.to.send_event(Do::Title("The voice window is closed. Is the sign of the microphone gone?"));
        thread::sleep(Duration::from_secs(1));
        if cfg!(target_os = "linux") { self.row("Window closed: programs that still record, after 1 s", &recorders_now()) }
        thread::sleep(Duration::from_secs(if cfg!(target_os = "macos") { 15 } else { 2 }));
        let last = self.shared.ears.lock().unwrap().last;
        self.row("Window closed: the last sound came after (good: within 1000 ms)", &match last {
            Some(t) if before > 0 => Ok(format!("{} ms", t.saturating_duration_since(from).as_millis())),
            _ => Err("no sound came before either".into()),
        });
    }

    /// Linux: the system's own recorders, the way out if the page has no microphone.
    fn recorders(&mut self) {
        for tool in ["pw-record", "parecord"] {
            let (file, speech) = (self.out.join(format!("{tool}.wav")), self.out.join("speech.wav"));
            let mut args = vec!["--rate=24000", "--channels=1", "--format=s16"];
            if tool == "parecord" { args[2] = "--format=s16le"; args.push("--file-format=wav") }
            let r = Command::new(tool).args(&args).arg(&file).stdout(Stdio::null()).spawn().map_err(|e| e.to_string()).and_then(|mut c| {
                let mut p = Command::new("paplay").arg(&speech).spawn().map_err(|e| e.to_string())?;
                thread::sleep(Duration::from_secs(5));
                stop(&mut p);
                stop(&mut c);
                let b = fs::read(&file).map_err(|e| e.to_string())?;
                let sound: Vec<i16> = b.get(44..).unwrap_or_default().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                Ok(format!("{:.1} s; {}", sound.len() as f64 / RATE, Level::of(&sound).text()))
            });
            self.row(&format!("`{tool}` gives sound"), &r);
        }
    }

    fn show(&mut self, now: &str, what: &str, seconds: u64) {
        let _ = self.to.send_event(Do::Js(format!("show({now:?}, {what:?}, {seconds})")));
        thread::sleep(Duration::from_secs(if cfg!(target_os = "macos") { 3 } else { 1 }));   // time to read it
    }

    /// Records while `f` runs, writes `<name>.wav` and measures it.
    fn record(&mut self, name: &str, f: impl FnOnce(&mut Self) -> Result<String, String>) -> Result<Level, String> {
        *self.shared.keep.lock().unwrap() = true;
        self.shared.ears.lock().unwrap().begin();
        let r = f(self);
        let sound = std::mem::take(&mut self.shared.ears.lock().unwrap().sound);
        *self.shared.keep.lock().unwrap() = false;
        wav(&self.out.join(format!("{name}.wav")), &sound).map_err(|e| e.to_string())?;
        r?;
        if sound.is_empty() { return Err("no sound came from the page".into()) }
        Ok(Level::of(&sound))
    }

    fn ask(&mut self, js: &str, seconds: u64) -> Result<String, String> {
        self.id += 1;
        let id = format!("a{}", self.id);
        let _ = self.to.send_event(Do::Js(format!("run({id:?}, () => {js})")));
        self.answer(&id, seconds).unwrap_or_else(|| Err(format!("no answer in {seconds} s")))
    }
    fn wait(&mut self, id: &str, seconds: u64) -> Option<String> { self.answer(id, seconds)?.ok() }
    fn answer(&mut self, id: &str, seconds: u64) -> Option<Result<String, String>> {
        let end = Instant::now() + Duration::from_secs(seconds);
        while let Ok(m) = self.page.recv_timeout(end.saturating_duration_since(Instant::now())) {
            let mut w = m.splitn(3, '\t');
            let (who, how, rest) = (w.next().unwrap_or(""), w.next().unwrap_or(""), w.next().unwrap_or("").to_string());
            if who == "note" { self.notes.push(how.into()) }
            else if who == id { return Some(if how == "ok" { Ok(rest) } else { Err(rest) }) }
        }
        None
    }

    fn row(&mut self, question: &str, answer: &Result<String, String>) {
        let text = match answer { Ok(s) if s.is_empty() => "yes".into(), Ok(s) => s.clone(), Err(e) => format!("**no**: {e}") };
        println!("{question}: {text}");
        self.rows.push((question.into(), text.replace('|', "/").replace('\n', " ")));
        self.write();
    }
    fn write(&mut self) {
        let mut s = String::from("| Question | Answer |\n|---|---|\n");
        for (q, a) in &self.rows { s += &format!("| {q} | {a} |\n") }
        if !self.notes.is_empty() { s += &format!("\nThe page said: {}\n", self.notes.join("; ")) }
        let _ = fs::write(self.out.join("results.md"), s);
    }
}

/// Loudness in dB below the loudest possible: of all of it, and of its loudest second.
struct Level { all: f64, top: f64 }
impl Level {
    fn of(s: &[i16]) -> Level {
        let db = |s: &[i16]| 10.0 * (s.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / s.len().max(1) as f64 / 32768f64.powi(2)).max(1e-12).log10();
        Level { all: db(s), top: s.chunks(RATE as usize).filter(|c| c.len() > 2400).map(db).fold(-120.0, f64::max) }
    }
    fn text(&self) -> String { format!("{:.0} dB, loudest second {:.0} dB", self.all, self.top) }
}

fn wav(path: &Path, s: &[i16]) -> std::io::Result<()> {
    let (n, rate) = (s.len() as u32 * 2, RATE as u32);
    let mut b = Vec::with_capacity(44 + n as usize);
    for part in [&b"RIFF"[..], &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &rate.to_le_bytes(), &(rate * 2).to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &n.to_le_bytes()] { b.extend_from_slice(part) }
    b.extend(s.iter().flat_map(|v| v.to_le_bytes()));
    fs::write(path, b)
}

fn ran(c: &mut Command) -> Result<String, String> {
    let o = c.output().map_err(|e| format!("{:?}: {e}", c.get_program()))?;
    if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).trim().into()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().into()) }
}

/// The system's own speech program writes the file; nothing is heard.
fn make_speech(text: &str, to: &Path, other: bool) -> Result<String, String> {
    if cfg!(target_os = "macos") { ran(Command::new("say").args(["-v", "Samantha", "--data-format=LEI16@24000", "-o"]).arg(to).arg(text)) }
    else if cfg!(windows) {
        ran(Command::new("powershell").args(["-NoProfile", "-Command",
            "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.SetOutputToWaveFile($env:TO); $s.Speak($env:TEXT); $s.Dispose()"]).env("TO", to).env("TEXT", text))
    } else { ran(Command::new("espeak-ng").args(if other { ["-v", "en-us+f3", "-s", "150"] } else { ["-v", "en-gb", "-s", "160"] }).arg("-w").arg(to).arg(text)) }
}

fn play_outside(file: &Path) -> Result<String, String> {
    if cfg!(target_os = "macos") { ran(Command::new("afplay").arg(file)) }
    else if cfg!(windows) { ran(Command::new("powershell").args(["-NoProfile", "-Command", "(New-Object System.Media.SoundPlayer $env:FILE).PlaySync()"]).env("FILE", file)) }
    else { ran(Command::new("paplay").arg(file)) }
}

/// Linux: who records now, as the sound server knows it. Its own loop of the test machine is not counted.
fn recorders_now() -> Result<String, String> {
    let all = ran(Command::new("pactl").args(["list", "source-outputs"]))?;
    let names: Vec<_> = all.lines().filter_map(|l| l.trim().strip_prefix("application.name = ")).filter(|n| !n.to_lowercase().contains("pulse")).collect();
    Ok(if names.is_empty() { "none".into() } else { names.join(", ") })
}

fn stop(c: &mut Child) {
    // a recorder closes its file when it is asked to end, not when it is killed
    #[cfg(unix)]
    { let _ = Command::new("kill").arg(c.id().to_string()).status(); for _ in 0..20 { if matches!(c.try_wait(), Ok(Some(_))) { return } thread::sleep(Duration::from_millis(50)) } }
    let _ = c.kill();
    let _ = c.wait();
}
