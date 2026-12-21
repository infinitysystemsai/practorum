// The portal of the desktop, played by this test on a bus of its own: nothing of the user's desktop is touched.

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};

use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

use super::*;
use crate::desk::linux::portal::{keys, trigger, Portal};
use crate::desk::linux::wayland::{Desktop, No};

type Dict<'a> = HashMap<&'a str, Value<'a>>;

/// What the portal answers.
#[derive(Clone)]
struct Says {
    sources: u32,
    /// The code of the answer to the user's question. None: no answer.
    code: Option<u32>,
    /// What was chosen: 1 a screen, 2 a window.
    kind: u32,
    token: Option<&'static str>,
    /// The keys the user gave; "" for none.
    trigger: &'static str,
    unknown: bool,
}

const SAYS: Says = Says { sources: 3, code: Some(0), kind: 2, token: Some("next"), trigger: "Ctrl+Alt+.", unknown: false };

struct Fake {
    bus: Child,
    at: String,
    conn: Connection,
    /// Each call: its name, and what was asked for.
    said: Arc<Mutex<Vec<String>>>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.bus.kill();
        let _ = self.bus.wait();
    }
}

const AT: &str = "/org/freedesktop/portal/desktop";
const SESSION: &str = "/org/freedesktop/portal/desktop/session/x/y";

fn fake(says: Says) -> Fake {
    // without the services of this computer, or it starts the real portal when nobody has the name
    const RULES: &str = r#"<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen>
        <policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#;
    static RULES_FILE: std::sync::LazyLock<std::path::PathBuf> = std::sync::LazyLock::new(|| {
        let file = std::env::temp_dir().join(format!("practorum-bus-{}.conf", std::process::id()));
        std::fs::write(&file, RULES).unwrap();
        file
    });
    let mut bus = Command::new("dbus-daemon").arg(format!("--config-file={}", RULES_FILE.display())).args(["--nofork", "--print-address"]).stdout(Stdio::piped()).spawn().unwrap();
    let mut at = String::new();
    BufReader::new(bus.stdout.take().unwrap()).read_line(&mut at).unwrap();
    let at = at.trim().to_string();
    let conn = zbus::blocking::connection::Builder::address(at.as_str()).unwrap().build().unwrap();
    let all = MessageIterator::from(&conn);
    conn.request_name("org.freedesktop.portal.Desktop").unwrap();
    let said = Arc::<Mutex<Vec<String>>>::default();
    let (c, log) = (conn.clone(), said.clone());
    std::thread::spawn(move || all.filter_map(Result::ok).filter(|m| m.message_type() == Type::MethodCall).for_each(|m| answer(&c, &m, &says, &log)));
    Fake { bus, at, conn, said }
}

fn answer(c: &Connection, m: &zbus::Message, says: &Says, log: &Mutex<Vec<String>>) {
    let h = m.header();
    let (name, body) = (h.member().unwrap().to_string(), m.body());
    let options = |o: &HashMap<String, OwnedValue>| {
        let mut all: Vec<String> = o.iter().filter(|(k, _)| !k.ends_with("handle_token")).map(|(k, v)| format!("{k}={}", **v)).collect();
        all.sort();
        all.join(" ")
    };
    let mut token = String::new();
    let mut tokens = |o: &HashMap<String, OwnedValue>| if let Some(Value::Str(t)) = o.get("handle_token").map(|v| &**v) { token = t.to_string() };
    let mut reply: Dict = HashMap::new();
    let what = match name.as_str() {
        "Get" => {
            let _ = c.reply(&h, &Value::from(says.sources));
            return;
        }
        "Register" | "Close" => {
            lock(log).push(format!("{name} {}", if name == "Close" { h.interface().unwrap().rsplit('.').next().unwrap() } else { "" }));
            let _ = c.reply(&h, &());
            return;
        }
        _ if says.unknown => {
            let _ = c.reply_error(&h, "org.freedesktop.DBus.Error.UnknownInterface", &"no such thing");
            return;
        }
        "CreateSession" => {
            let (o,): (HashMap<String, OwnedValue>,) = body.deserialize().unwrap();
            tokens(&o);
            reply.insert("session_handle", SESSION.into());
            options(&o)
        }
        "SelectSources" => {
            let (s, o): (ObjectPath, HashMap<String, OwnedValue>) = body.deserialize().unwrap();
            assert_eq!(s.as_str(), SESSION);
            tokens(&o);
            options(&o)
        }
        "Start" => {
            let (_, _, o): (ObjectPath, &str, HashMap<String, OwnedValue>) = body.deserialize().unwrap();
            tokens(&o);
            reply.insert("streams", vec![(7u32, Dict::from([("source_type", says.kind.into())]))].into());
            says.token.map(|t| reply.insert("restore_token", t.into()));
            options(&o)
        }
        "BindShortcuts" => {
            type Keys<'a> = Vec<(&'a str, HashMap<String, OwnedValue>)>;
            let (_, all, _, o): (ObjectPath, Keys, &str, HashMap<String, OwnedValue>) = body.deserialize().unwrap();
            tokens(&o);
            let given = if says.trigger.is_empty() { Dict::new() } else { Dict::from([("trigger_description", says.trigger.into())]) };
            reply.insert("shortcuts", vec![(all[0].0, given)].into());
            format!("{} {}", all[0].0, all[0].1["preferred_trigger"].to_string())
        }
        _ => return,
    };
    lock(log).push(format!("{name} {what}"));
    let sender = h.sender().unwrap();
    let request = format!("{AT}/request/{}/{token}", sender.trim_start_matches(':').replace('.', "_"));
    let _ = c.reply(&h, &ObjectPath::try_from(request.as_str()).unwrap());
    let code = if matches!(name.as_str(), "Start" | "BindShortcuts") { says.code } else { Some(0) };
    if let Some(code) = code {
        c.emit_signal(Some(sender.as_str()), request.as_str(), "org.freedesktop.portal.Request", "Response", &(code, reply)).unwrap();
    }
}

impl Fake {
    fn has(&self, what: &str) -> bool {
        let t = Instant::now();
        while !lock(&self.said).iter().any(|s| s == what) {
            if t.elapsed() > Duration::from_secs(5) {
                return false;
            }
            sleep(Duration::from_millis(10));
        }
        true
    }
    fn choose(&self, token: Option<&str>) -> Result<(Arc<dyn crate::desk::linux::wayland::Shared>, Option<String>), No> {
        Portal { at: Some(self.at.clone()) }.choose(token, &AtomicBool::new(false))
    }
}

fn why<T>(r: Result<T, No>) -> String {
    match r.err().unwrap() {
        No::Closed => "closed".into(),
        No::Other(why) => why,
    }
}

#[test]
fn the_desktop_is_asked_for_one_window_and_gives_a_token() {
    let p = fake(SAYS);
    let (shared, token) = p.choose(None).ok().unwrap();
    assert_eq!((shared.there(), token.as_deref()), (true, Some("next")));
    assert_eq!(*lock(&p.said), ["Register ", "CreateSession ", "SelectSources cursor_mode=uint32 1 multiple=false persist_mode=uint32 2 types=uint32 2", "Start "]);
    drop(shared);
    assert!(p.has("Close Session"), "what nobody looks at any more is not shared");
    // the one of before
    lock(&p.said).clear();
    let (shared, _) = p.choose(Some("before")).ok().unwrap();
    assert!(lock(&p.said).iter().any(|s| s.contains("restore_token=\"before\"") || s.contains("restore_token=before")), "{:?}", lock(&p.said));
    // the user ends it in the desktop
    p.conn.emit_signal(None::<&str>, SESSION, "org.freedesktop.portal.Session", "Closed", &Dict::new()).unwrap();
    let t = Instant::now();
    while shared.there() {
        assert!(t.elapsed() < Duration::from_secs(5));
        sleep(Duration::from_millis(5));
    }
}

#[test]
fn what_the_desktop_or_the_user_does_not_give_is_said() {
    for (says, what) in [(Says { code: Some(1), ..SAYS }, "closed"), (Says { code: Some(2), ..SAYS }, "did not do it"), (Says { sources: 1, ..SAYS }, "only whole screens"),
                         (Says { kind: 1, ..SAYS }, "whole screen was chosen"), (Says { unknown: true, ..SAYS }, "does not let an app")] {
        let p = fake(says);
        let why = why(p.choose(None));
        assert!(why.contains(what), "{what}: {why}");
        assert!(!lock(&p.said).iter().any(|s| s.starts_with("Start")) || what != "only whole screens");
    }
    // no portal at all
    let p = fake(SAYS);
    p.conn.release_name("org.freedesktop.portal.Desktop").unwrap();
    assert!(why(p.choose(None)).contains("does not let an app"));
}

#[test]
fn a_picker_nobody_answers_closes_after_a_stop() {
    let p = fake(Says { code: None, ..SAYS });
    let over = AtomicBool::new(false);
    let t = Instant::now();
    std::thread::scope(|s| {
        s.spawn(|| {
            let asked = p.has("Start ");
            over.store(true, Relaxed);
            assert!(asked, "{:?}", lock(&p.said));
        });
        assert!(why(Portal { at: Some(p.at.clone()) }.choose(None, &over)).contains("not answered"));
    });
    assert!(t.elapsed() < Duration::from_secs(2));
    assert!(p.has("Close Request"));
}

#[test]
fn the_keys_of_stop_come_from_the_desktop() {
    let p = fake(SAYS);
    let hits = Arc::<AtomicU64>::default();
    let heard = hits.clone();
    let ask = |p: &Fake| { let heard = heard.clone(); keys(Some(&p.at), "CTRL+ALT+period", move || _ = heard.fetch_add(1, Relaxed), &|| false) };
    let k = ask(&p).unwrap();
    assert_eq!(k.shown, "Ctrl+Alt+.");
    assert!(p.has("BindShortcuts stop-agents \"CTRL+ALT+period\"") || p.has("BindShortcuts stop-agents CTRL+ALT+period"), "{:?}", lock(&p.said));
    let press = |session: &str, id: &str| p.conn.emit_signal(None::<&str>, AT, "org.freedesktop.portal.GlobalShortcuts", "Activated", &(ObjectPath::try_from(session).unwrap(), id, 1u64, Dict::new())).unwrap();
    press("/org/freedesktop/portal/desktop/session/x/other", "stop-agents");
    press(SESSION, "something else");
    press(SESSION, "stop-agents");
    let t = Instant::now();
    while hits.load(Relaxed) == 0 && t.elapsed() < Duration::from_secs(5) {
        sleep(Duration::from_millis(5));
    }
    sleep(Duration::from_millis(100));
    assert_eq!((hits.load(Relaxed), k.there()), (1, true));
    // the user gave none, closed the question, or the desktop does not know it
    for says in [Says { trigger: "", ..SAYS }, Says { code: Some(1), ..SAYS }, Says { unknown: true, ..SAYS }] {
        assert!(ask(&fake(says)).is_none());
    }
}

#[test]
fn keys_are_written_as_the_standard_has_them() {
    for (ours, theirs) in [("ctrl+alt+.", "CTRL+ALT+period"), ("meta+shift+k", "LOGO+SHIFT+k"), ("ctrl+F6", "CTRL+F6"), ("ctrl+alt+ArrowUp", "CTRL+ALT+Up"), ("ctrl+alt+Backspace", "CTRL+ALT+BackSpace")] {
        assert_eq!(trigger(ours).as_deref(), Some(theirs));
    }
}
