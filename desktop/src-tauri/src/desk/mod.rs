// Background mode: an agent works in the user's other apps. A chat's tool files `desk/requests/d-<12 hex>.json` in the chat
// folder; one thread here takes the files, a second one runs the requests one at a time (session.rs), and the answer goes to
// `desk/responses/<same id>.json`. The agent can write everything in the chat folder, so nothing read from there gives it a
// right: which turns run, which apps the user confirmed and every yes are known from this app alone. The agent of a run, a QA
// pass or an app task does the same in the folder of its job (jobs.rs).
#![cfg_attr(not(target_os = "macos"), allow(dead_code))] // only a driver makes some of the values

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{Read as _, Write as _};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};
use tauri::{AppHandle, Emitter as _};

use driver::{About, Driver};
use files::Folder;
use jobs::{Here, Owner};
use session::{label, no, parse, Desk, Job, Known, Reply, Step, World, DEADLINE, POLL};
use system::System;

#[cfg(target_os = "macos")]
mod arrow;
pub(crate) mod asked;
#[cfg_attr(target_os = "macos", allow(dead_code))]   // its part for Windows
pub mod built;
pub mod driver;
mod evidence;
pub(crate) mod files;
pub mod gate;
pub mod hotkey;
mod jobs;
mod look;
#[cfg(target_os = "macos")]
pub mod mac;
pub mod own;
mod programs;
pub mod risk;
pub mod rules;
pub mod session;
pub mod system;
// the drivers of the other systems; their pure rules are tested on every system
// (of the Linux driver everything but the calls to the system)
#[cfg(any(test, target_os = "linux"))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]   // elsewhere only its tests use it
mod linux;
#[cfg(windows)]
mod win;
#[cfg(all(test, not(windows)))]
#[allow(dead_code)]
mod win {
    mod rules;
}

const REQUEST_MAX: u64 = 64 * 1024;
const META_MAX: u64 = 4 << 20;
/// A request older than this is not run: its agent gave up.
pub(crate) const OLD: f64 = 60.0;
const OPEN_MAX: usize = 8;

/// A turn of a chat this app started, as it was started.
#[derive(Clone, Debug)]
struct Turn {
    /// No other turn and no job has it.
    n: u64,
    /// Seconds since 1970.
    since: f64,
    read_only: bool,
    untrusted: bool,
    cwd: String,
    /// The project of that folder when the turn started; null: none.
    project: Value,
}

/// What the app knows, and the files.
struct App {
    sys: System,
    root: PathBuf,
    state: PathBuf,
    start: Instant,
    turns: Mutex<BTreeMap<String, Turn>>,
    /// `desk-confirmed.json`: chat → the switch and the apps the user confirmed, which stay when it goes off. Read once, before
    /// the first turn: what something writes into the file later counts for nothing.
    confirmed: Mutex<Option<Map<String, Value>>>,
    /// How often the user switched something off. Changes under the lock of `confirmed`.
    offs: AtomicU64,
    /// The requests taken and not answered yet: whose, and its id.
    open: Mutex<HashSet<(Owner, String)>>,
    /// The jobs this app saw since its start, by id.
    jobs: Mutex<BTreeMap<String, jobs::Open>>,
    rules: rules::Store,
    /// The QA passes this app started, by token.
    passes: Mutex<BTreeMap<String, jobs::Pass>>,
    stops: Mutex<Option<jobs::Stops>>,
    programs: Arc<programs::Programs>,
    /// How often the user stopped everything, since the app started.
    halts: AtomicU64,
    window: OnceLock<AppHandle>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn seconds() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// A file an agent may have put there: never through a link, never waiting on a pipe, never more than `max`.
pub(crate) fn read_plain(p: &Path, max: u64) -> Option<Value> {
    let mut o = fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    #[cfg(not(unix))]
    crate::no_follow(&mut o);
    let f = o.open(p).ok().filter(|f| f.metadata().is_ok_and(|m| m.is_file() && m.len() <= max))?;
    let mut b = vec![];
    f.take(max).read_to_end(&mut b).ok()?;
    serde_json::from_slice(&b).ok()
}

/// A chat's file, read with that care.
pub(crate) fn read_meta(dir: &Path) -> Option<Value> {
    read_plain(&dir.join("meta.json"), META_MAX)
}

fn valid_rid(rid: &str) -> bool {
    rid.len() == 14 && rid.starts_with("d-") && rid[2..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The switch in the app's own copy; a copy of before it was written there was one that is on.
fn is_on(copy: &Value) -> bool {
    copy.get("on").is_none_or(|on| *on == true)
}

/// What counts of the switch and the list: the chat's file can only take away from what the user confirmed.
fn compare(confirmed: Option<&Value>, meta: &Value) -> Known {
    let says: Vec<&str> = meta["computer"]["apps"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let field = |a: &Value, key: &str| a[key].as_str().unwrap_or("").to_string();
    let yes: Vec<(String, String)> = confirmed.and_then(|c| c["apps"].as_array()).into_iter().flatten().map(|a| (field(a, "name"), field(a, "id"))).collect();
    let is = |a: &(String, String), s: &str| a.0.to_lowercase() == s.to_lowercase() || (!a.1.is_empty() && a.1.eq_ignore_ascii_case(s));
    let (on, counts) = (meta["computer"]["on"] == true, confirmed.is_some_and(is_on));
    Known {
        on: on && counts,
        claims_on: on && !counts,
        claims: says.iter().filter(|s| !yes.iter().any(|a| is(a, s))).map(|s| s.to_string()).collect(),
        apps: yes.iter().filter(|a| says.iter().any(|s| is(a, s))).cloned().collect(),
        ..Default::default()
    }
}

fn is_track(meta: &Value) -> bool {
    meta["track"].as_str().is_some_and(|t| !t.is_empty())
}

impl App {
    fn new(sys: System, root: PathBuf, state: PathBuf) -> App {
        App { rules: rules::Store::new(sys, &state), programs: Arc::new(programs::Programs::new(sys, &state)), sys, root, state, start: Instant::now(), turns: Mutex::default(), confirmed: Mutex::default(), offs: AtomicU64::new(0), open: Mutex::default(), jobs: Mutex::default(), passes: Mutex::default(), stops: Mutex::default(), halts: AtomicU64::new(0), window: OnceLock::new() }
    }

    fn turn_starts(&self, chat: &str, read_only: bool, meta: &Value) -> u64 {
        let turn = Turn {
            n: number(),
            since: seconds(),
            read_only: read_only || is_track(meta),
            untrusted: meta["untrusted"] == true || !meta.is_object(),
            cwd: meta["cwd"].as_str().unwrap_or("").into(),
            project: rules::project_at(meta["cwd"].as_str().unwrap_or("")),
        };
        let n = turn.n;
        lock(&self.turns).insert(chat.into(), turn);
        self.clear_taken(&Owner::Chat(chat.into()));
        n
    }

    /// Requests taken before a crash or a quit: they may hold a password.
    fn clear_taken(&self, owner: &Owner) {
        let Some(dir) = self.folder(owner).and_then(|d| d.sub("requests")) else { return };
        for name in dir.names().iter().filter(|n| n.strip_suffix(".taken").is_some_and(valid_rid)) {
            dir.remove(name);
        }
    }

    /// The same for every chat, when the app starts.
    fn left_taken(&self) {
        let chats = fs::read_dir(&self.root).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
        chats.for_each(|c| self.clear_taken(&Owner::Chat(c)));
    }

    fn turn_ends(&self, n: u64) {
        lock(&self.turns).retain(|_, t| t.n != n);
    }

    fn with_confirmed<T>(&self, f: impl FnOnce(&Path, &mut Map<String, Value>) -> T) -> T {
        let file = self.state.join("desk-confirmed.json");
        let mut all = lock(&self.confirmed);
        f(&file, all.get_or_insert_with(|| read_plain(&file, META_MAX).and_then(|v| v.as_object().cloned()).unwrap_or_default()))
    }

    fn confirmed(&self) -> Map<String, Value> {
        self.with_confirmed(|_, all| all.clone())
    }

    /// The user saved the switch and these apps for a chat: the name as typed, and the id. `offs`: the count when the
    /// user did that; a Stop since then wins over on. `shown`: the shared list the window showed, as `list` gave it.
    fn allow(&self, chat: &str, on: bool, apps: &[(String, String)], offs: u64, shown: Option<&Value>) -> Result<(), String> {
        let here = self.project_now(chat, &self.meta_of(chat));
        // the rules stay as they are until the yes is in: their lock first, then the one of `confirmed`, as in `Store::set`
        self.rules.with(|l| {
            // an agent can write the folder in the chat's file: a yes counts only for what the user saw
            if on && l.rules.shared(&here).as_ref() != shown {
                return Err("this chat uses another list now than the one you saw, so nothing was confirmed: look at it and try again".into());
            }
            let mut copy = l.rules.beside(&here);
            self.with_confirmed(|file, all| {
                if on && self.offs.load(Ordering::Relaxed) != offs {
                    return Err("computer use was switched off in the meantime".into());
                }
                let apps: Vec<Value> = apps.iter().map(|(name, id)| json!({ "name": name, "id": id })).collect();
                (copy["on"], copy["apps"]) = (json!(on), json!(apps));
                all.insert(chat.into(), copy);
                let saved = crate::permissions::write_json(file, &Value::Object(all.clone()));
                saved.inspect_err(|_| _ = all.remove(chat))
            })
        })
    }

    fn meta_of(&self, chat: &str) -> Value {
        crate::chat_dir(&self.root, chat).ok().and_then(|d| read_meta(&d)).unwrap_or_default()
    }

    /// The project a chat works in: the one its turn started in, or when none runs, the one of the folder in its file.
    fn project_now(&self, chat: &str, meta: &Value) -> Value {
        let turn = lock(&self.turns).get(chat).map(|t| t.project.clone());
        turn.unwrap_or_else(|| rules::project_at(meta["cwd"].as_str().unwrap_or("")))
    }

    /// Off for one chat or all (None); the names stay, unless `forget`. It counts also when the file cannot be written.
    fn forbid(&self, chat: Option<&str>, forget: bool) -> Result<(), String> {
        self.with_confirmed(|file, all| {
            self.offs.fetch_add(1, Ordering::Relaxed);
            let mut same = true;
            all.retain(|c, copy| {
                if chat.is_some_and(|x| x != c) || (!forget && !is_on(copy)) {
                    return true;
                }
                same = false;
                *copy = json!({ "on": false, "apps": copy["apps"] });
                !forget
            });
            if same { Ok(()) } else { crate::permissions::write_json(file, &Value::Object(all.clone())) }
        })
    }

    // ---------- files ----------

    /// The folder `desk` of a chat or a job.
    fn folder(&self, owner: &Owner) -> Option<Folder> {
        let dir = match owner {
            Owner::Chat(id) => crate::chat_dir(&self.root, id).ok()?,
            Owner::Job(id) => self.jobs_dir().join(id),
        };
        Folder::open(&dir)?.sub("desk")
    }

    /// What runs of this owner now: its number, and since when (seconds since 1970). Else why nothing does.
    fn runs(&self, owner: &Owner) -> Result<(u64, f64), String> {
        match owner {
            Owner::Chat(id) => lock(&self.turns).get(id).map(|t| (t.n, t.since)).ok_or("Practorum runs no turn of this chat, so its agent may not use other apps.".into()),
            Owner::Job(id) => self.job_runs(id),
        }
    }

    /// The new requests of every chat and job that may have one, oldest first. Each file is taken once: renamed, then read. What has
    /// not the name of a request is not touched.
    fn take(&self) -> Vec<Request> {
        let mut owners: HashSet<Owner> = self.confirmed().into_iter().filter(|c| is_on(&c.1)).map(|c| Owner::Chat(c.0)).collect();
        owners.extend(lock(&self.turns).keys().cloned().map(Owner::Chat));
        owners.extend(lock(&self.jobs).keys().cloned().map(Owner::Job));   // also one that is over: its agent may still ask
        let mut found = vec![];
        for owner in owners {
            let Some(dir) = self.folder(&owner).and_then(|d| d.sub("requests")) else { continue };
            for name in dir.names() {
                let Some(id) = name.strip_suffix(".json").filter(|id| valid_rid(id)).map(String::from) else { continue };
                let key = (owner.clone(), id.clone());
                if lock(&self.open).contains(&key) {
                    dir.remove(&name);
                    continue;
                }
                let taken = format!("{id}.taken");
                if dir.rename(&name, &taken).is_err() {
                    continue;
                }
                let filed = dir.modified(&taken);
                let r = dir.read(&taken, REQUEST_MAX);
                dir.remove(&taken);   // a link goes, never what it points to; a password in it must not wait for the answer
                let Some(r) = r else { continue };
                let r: Value = serde_json::from_slice(&r).unwrap_or_default();
                // on Windows the agent runs in WSL, whose clock can be behind after sleep: the time Windows gave the file counts
                let at = match self.sys {
                    System::Windows => filed.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs_f64()),
                    _ => r["at"].as_f64(),
                };
                let open = lock(&self.open).iter().filter(|o| o.0 == owner).count();
                match check(self.sys, &r, at, self.runs(&owner), open, self.now()) {
                    Ok(job) => {
                        lock(&self.open).insert(key);
                        found.push((at.unwrap_or(0.0), Request { id, job: job(&owner) }));
                    }
                    Err(why) => self.respond(&owner, &id, &refused(why)),
                }
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.into_iter().map(|f| f.1).collect()
    }

    /// For the window: the apps that count, and those only the chat's file names (an older version or an agent wrote them).
    /// `more`: how many of these are left out. `shared`: whose list it is, when it is not the chat's own; from the same look.
    fn list(&self, chat: &str) -> Value {
        const MOST: usize = 20;   // as many as a list may have
        let (k, shared) = self.chat_now(chat);
        let open: Vec<String> = k.claims.iter().take(MOST).map(|c| label(c)).collect();
        let apps: Vec<String> = k.apps.iter().map(|a| label(&a.0)).collect();
        json!({ "on": k.on, "apps": apps, "open": open, "more": k.claims.len() - open.len(), "shared": shared })
    }

    /// What a chat may use now, and the shared list it has that from.
    fn chat_now(&self, chat: &str) -> (Known, Option<Value>) {
        let turn = lock(&self.turns).get(chat).cloned();
        let meta = self.meta_of(chat);
        let confirmed = self.with_confirmed(|_, all| all.get(chat).cloned());
        let rules = self.rules.rules();
        let here = if rules.lists == rules::Lists::Project { self.project_now(chat, &meta) } else { Value::Null };
        let own = compare(confirmed.as_ref(), &meta);
        let trusted = |t: &Turn| !t.untrusted && crate::permissions::chat_untrusted_in(&self.state, &t.cwd, false) == Ok(false);
        let k = Known {
            title: meta["title"].as_str().unwrap_or("").into(),
            read_only: turn.as_ref().is_none_or(|t| t.read_only) || is_track(&meta),
            trusted: turn.as_ref().is_some_and(trusted) && meta["untrusted"] != true,
            ..rules.chat(confirmed.as_ref().unwrap_or(&Value::Null), &here, own)
        };
        (k, rules.shared(&here))
    }

    fn forget(&self, owner: &Owner, id: &str) {
        lock(&self.open).remove(&(owner.clone(), id.to_string()));
    }

    /// Writes the answer, and forgets the request.
    fn respond(&self, owner: &Owner, id: &str, r: &Reply) {
        if let (Owner::Job(job), false) = (owner, r.ok) {
            // a skip is in the log already, with its number
            if !r.text.starts_with(session::SKIPPED) {
                if self.job_is_task(job) { self.job_log(job, "refused", &r.text) } else { self.job_writes(job, json!({ "at": seconds(), "kind": "refused" })) }
            }
        }
        let mut v = json!({ "ok": r.ok, "text": r.text });
        if let Some(i) = &r.image {
            v["image"] = json!(crate::run_settings::base64(i));
        }
        if r.stop {
            v["stop"] = json!(true);
        }
        if let Some(desk) = self.folder(owner) {
            let _ = desk.put("responses", &format!("{id}.json"), v.to_string().as_bytes());
        }
        self.forget(owner, id);
    }
}

fn refused(why: String) -> Reply {
    Reply { stop: why == jobs::STOPPED, ..no(why) }
}

/// A number for a turn of a chat or a job.
fn number() -> u64 {
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::Relaxed)
}

/// Whether a request is one to run: filed in the turn that runs now, not long ago, with a call that exists. `at`: when it was
/// filed. `runs`: the turn or the job. `clock`: now, as the app counts it.
fn check(sys: System, r: &Value, at: Option<f64>, runs: Result<(u64, f64), String>, open: usize, clock: Duration) -> Result<impl FnOnce(&Owner) -> Job, String> {
    let (n, since) = runs?;
    let now = seconds();
    let Some(at) = at.filter(|at| *at >= since && (now - at).abs() <= OLD) else {
        return Err("This request is too old. Ask again.".into());
    };
    // the tool counts from its call. On Windows the time here is the one when it filed: up to 45 s behind another call later
    let waited = if sys == System::Windows { Duration::from_secs(60) } else { Duration::ZERO };
    let until = clock + DEADLINE - waited - Duration::from_secs_f64((now - at).max(0.0));
    if open >= OPEN_MAX {
        return Err("Too many requests wait already. Wait for their answers.".into());
    }
    let call = parse(sys, r["tool"].as_str().unwrap_or(""), &r["args"]).map_err(|why| format!("Practorum refused the request: {why}."))?;
    Ok(move |owner: &Owner| Job::new(owner.clone(), n, call, until))
}

impl World for App {
    fn now(&self) -> Duration {
        self.start.elapsed()
    }
    fn wall(&self) -> Duration {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
    }
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
    fn turns(&self) -> Vec<(Owner, u64)> {
        let mut all: Vec<_> = lock(&self.turns).iter().map(|(c, t)| (Owner::Chat(c.clone()), t.n)).collect();
        all.extend(self.jobs_open());
        all
    }
    fn known(&self, owner: &Owner) -> Known {
        match owner {
            Owner::Chat(id) => self.chat_now(id).0,
            Owner::Job(id) => self.job_known(id),
        }
    }
    fn note(&self, owner: &Owner, text: &str) {
        let chat = match owner {
            Owner::Chat(id) => id,
            // the one of a run gets `did` alone
            Owner::Job(id) => return if self.job_is_task(id) { self.job_log(id, "act", text) },
        };
        let Ok(dir) = crate::chat_dir(&self.root, chat) else { return };
        let log = dir.join("messages.jsonl");
        let _guard = crate::state_lock();   // a stopped turn is closed under it
        if !fs::symlink_metadata(&log).is_ok_and(|m| m.is_file()) {
            return;
        }
        // a line after its end would open a turn that is over
        if crate::with_messages(&dir, |_, all| all.last().is_none_or(|m| crate::event(m) == Some("turn_done"))) {
            return;
        }
        let mut o = fs::OpenOptions::new();
        o.append(true);
        crate::no_follow(&mut o);
        let line = format!("{}\n", json!({ "event": "notice", "kind": "computer", "text": text }));
        let _ = o.open(&log).and_then(|mut f| f.write_all(line.as_bytes()));
    }
    fn changed(&self) {
        if let Some(w) = self.window.get() {
            let _ = w.emit("desk-changed", ());
        }
    }
    /// Answers nobody fetched may hold pictures. The next turn may run already: its own stay. The agent of a job may still run
    /// and wait for one: those go when its engine is gone (`jobs_round`).
    fn over(&self, owner: &Owner) {
        if let Owner::Chat(_) = owner {
            self.clear_answers(owner);
        }
    }
    fn skips_before(&self, owner: &Owner) -> session::Before {
        match owner {
            Owner::Job(id) => self.job_skipped(id),
            Owner::Chat(_) => Default::default(),
        }
    }
    fn skipped(&self, owner: &Owner, what: &session::Skipped) {
        if let Owner::Job(id) = owner {
            self.job_skips(id, what);
        }
    }
    fn waiting(&self, owner: &Owner, about: Option<&session::Asked>) {
        if let Owner::Job(id) = owner {
            self.job_waiting(id, about);
        }
    }
    fn asker(&self, owner: &Owner) -> Option<(i32, u64)> {
        match owner {
            Owner::Job(id) => self.job_asker(id),
            Owner::Chat(_) => None,
        }
    }
    fn own(&self, owner: &Owner, app: &driver::AppId) -> Result<own::Own, String> {
        self.own_app(owner, app)
    }
    fn has_built(&self, owner: &Owner) -> bool {
        matches!(owner, Owner::Job(id) if self.programs.runs.any(id))
    }
    fn mine(&self, owner: &Owner, pid: i32) -> bool {
        matches!(owner, Owner::Job(id) if pid > 0 && self.programs.runs.mine(id, pid))
    }
    fn start_built(&self, owner: &Owner, ask: &built::Ask) -> Result<session::Starting, String> {
        self.starts_built(owner, ask)
    }
    fn keep_picture(&self, owner: &Owner, app: &str, scenario: u8, note: &str, jpeg: &[u8]) -> Result<u8, String> {
        match owner {
            Owner::Job(id) => self.job_keeps(id, app, scenario, note, jpeg),
            Owner::Chat(_) => Err("A picture is kept only for a run and a QA pass.".into()),
        }
    }
    fn did(&self, owner: &Owner, app: &str, own: bool, private: bool, act: &'static str, result: &'static str) {
        let Owner::Job(id) = owner else { return };
        if self.job_is_task(id) {
            return;
        }
        let app = label(app);
        self.job_writes(id, if act == "see" {
            json!({ "at": seconds(), "kind": "look", "app": app, "own": own, "private": private })
        } else {
            json!({ "at": seconds(), "kind": "act", "app": app, "own": own, "private": private, "act": act, "result": result })
        });
    }
}

impl App {
    fn clear_answers(&self, owner: &Owner) {
        let Some(dir) = self.folder(owner).and_then(|d| d.sub("responses")) else { return };
        let names = dir.names();   // before the turn is looked up, so a turn that starts now loses nothing
        let next = self.runs(owner).ok().map(|(_, since)| UNIX_EPOCH + Duration::from_secs_f64(since));
        for n in names.iter().filter(|n| n.split_once('.').is_some_and(|(id, _)| valid_rid(id))) {
            if next.is_none_or(|next| dir.modified(n).is_some_and(|m| m < next)) {
                dir.remove(n);
            }
        }
    }
}

// ---------- threads ----------

struct Request {
    id: String,
    job: Job,
}

/// One round: the oldest request of each chat and job goes as far as it can.
fn work(desk: &Arc<Desk>, app: &App, open: &mut Vec<Request>) {
    let mut seen = HashSet::new();
    open.retain_mut(|r| {
        // one request of an owner at a time, but nothing waits in line behind a question to the user that may take hours
        if !seen.insert(r.job.owner.clone()) && !desk.waits_for_user(&r.job.owner) {
            return true;
        }
        let step = catch_unwind(AssertUnwindSafe(|| desk.step(&mut r.job))).unwrap_or_else(|_| {
            desk.reset(Some(&r.job.owner));   // what it left half done is not known
            Step::Answer(no("Something went wrong in Practorum. It is not known if anything was done. Look with see before you go on."))
        });
        if let Step::Answer(a) = &step {
            // `Desk` knows only that a job is over, not why
            let why = app.runs(&r.job.owner).err().filter(|_| a.text == jobs::OVER).map(refused);
            let a = why.as_ref().unwrap_or(a);
            // nobody waits for the answer of a chat's turn that is over. The agent of a job runs on when the run is only paused
            if matches!(r.job.owner, Owner::Job(_)) || app.turns().contains(&(r.job.owner.clone(), r.job.turn)) {
                app.respond(&r.job.owner, &r.id, a);
            } else {
                app.forget(&r.job.owner, &r.id);
            }
        }
        !matches!(step, Step::Answer(_))
    });
}

static APP: LazyLock<Arc<App>> = LazyLock::new(|| Arc::new(App::new(System::here(), crate::chats_root(), crate::state_dir())));

/// None: this system has no driver, and nothing is watched.
static DESK: LazyLock<Option<Arc<Desk>>> = LazyLock::new(|| driver().map(|d| Arc::new(Desk::new(APP.sys, d, APP.clone()))));

fn driver() -> Option<Arc<dyn Driver>> {
    #[cfg(target_os = "macos")]
    return Some(Arc::new(mac::MacDriver::new()));
    #[cfg(windows)]
    return win::driver();
    #[cfg(target_os = "linux")]
    return linux::driver();
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    None
}

/// The app quits: no agent waits on for an answer.
pub fn quit() {
    APP.jobs_quit();
    APP.programs.quit();
    if let Some(d) = DESK.as_ref() {
        d.quit();
    }
}

/// What an agent can do in other apps on this computer. None: nothing.
/// Tasks in the user's apps that work now: they need this app open, so quitting ends them.
pub(crate) fn tasks_open() -> usize {
    APP.tasks_open()
}

pub(crate) fn about() -> Option<About> {
    DESK.as_ref().map(|d| d.about())
}

/// Called once, before the app starts any turn.
pub fn start(window: AppHandle) {
    let _ = APP.window.set(window);
    APP.confirmed();
    #[cfg(target_os = "macos")]
    mac::ax::watch_layout();
    threads(&APP, DESK.as_ref(), Here(&APP, DESK.as_ref()));
}

/// `w`: what the jobs are judged by.
fn threads(app: &'static App, desk: Option<&'static Arc<Desk>>, w: impl jobs::Facts + Send + 'static) {
    // the jobs, also where nothing can use other apps: their engine then learns why. In a thread of their own, for which no chat
    // waits: it looks into projects and asks for processes
    std::thread::spawn(move || {
        let _ = catch_unwind(AssertUnwindSafe(|| app.programs.sweep()));
        let _ = catch_unwind(AssertUnwindSafe(|| app.jobs_left(&w)));
        loop {
            let ended = catch_unwind(AssertUnwindSafe(|| app.jobs_round(&w))).unwrap_or_default();
            desk.into_iter().for_each(|d| ended.iter().for_each(|n| d.turn_ended(*n)));
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    let Some(desk) = desk else { return };
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let _ = catch_unwind(AssertUnwindSafe(|| app.left_taken()));   // before the first take: the files of this run are never in between
        loop {
            for r in catch_unwind(AssertUnwindSafe(|| app.take())).unwrap_or_default() {
                let _ = send.send(r);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    // its own thread: files are taken also while the driver runs, so a tool is never told that Practorum is closed
    std::thread::spawn(move || {
        let mut open = vec![];
        loop {
            open.extend(receive.recv_timeout(POLL).ok().into_iter().chain(receive.try_iter()));
            work(desk, app, &mut open);
            if open.is_empty() {
                let _ = catch_unwind(AssertUnwindSafe(|| desk.tidy()));
            }
        }
    });
}

/// A turn of this chat is about to start. `meta`: the chat's file as it is now. Gives the number for `turn_ends`.
pub(crate) fn turn_starts(chat: &str, read_only: bool, meta: &Value) -> u64 {
    APP.turn_starts(chat, read_only, meta)
}

/// Whether a chat uses a list that is not its own.
pub(crate) fn shares_list(chat: &str) -> bool {
    APP.chat_now(chat).1.is_some()
}

/// The turn that was started last in this chat folder.
pub(crate) fn turn_of(dir: &Path) -> Option<u64> {
    let chat = dir.file_name()?.to_str()?;
    lock(&APP.turns).get(chat).map(|t| t.n)
}

pub(crate) fn turn_ends(n: u64) {
    APP.turn_ends(n);
    if let Some(desk) = DESK.as_ref() {
        desk.turn_ended(n);
    }
}

/// For `saved`: asked when the user's click arrives.
pub(crate) fn offs() -> u64 {
    APP.offs.load(Ordering::Relaxed)
}

/// Each name with the id of its app; "" when it is not on this computer. `had`: the list until now.
fn with_ids(desk: &Desk, had: &[(String, String)], names: &[String]) -> Vec<(String, String)> {
    names.iter().map(|n| (n.clone(), rules::app_by(n, had, |n| desk.app_of(n)).map_or(String::new(), |a| a.1))).collect()
}

/// The user saved the switch and these apps for a chat, in the app. Every yes of the old list ends.
pub(crate) fn saved(chat: &str, on: bool, names: &[String], offs: u64, shown: Option<&Value>) -> Result<(), String> {
    let Some(desk) = DESK.as_ref() else { return Ok(()) };
    let had = APP.confirmed().get(chat).map(rules::own_of).unwrap_or_default();
    let apps = with_ids(desk, &had, names);
    let saved = APP.allow(chat, on, &apps, offs, shown);
    desk.reset(Some(&Owner::Chat(chat.into())));
    saved
}

/// `forget`: the chat is deleted.
pub(crate) fn switched_off(chat: &str, forget: bool) -> Result<(), String> {
    let Some(desk) = DESK.as_ref() else { return Ok(()) };
    let saved = APP.forbid(Some(chat), forget);
    desk.reset(Some(&Owner::Chat(chat.into())));   // after it, so no question of this chat opens again
    saved
}

/// The user's Stop for one chat, or for all chats and jobs (None). Waits for no driver and looks at no chat's folder. Gives how
/// many were on.
pub(crate) fn stop(chat: Option<&str>) -> Result<usize, String> {
    DESK.as_ref().map_or(Ok(0), |desk| stop_with(desk, &APP, chat))
}

fn stop_with(desk: &Arc<Desk>, app: &App, chat: Option<&str>) -> Result<usize, String> {
    let on = app.confirmed().iter().filter(|(c, copy)| is_on(copy) && chat.is_none_or(|x| x == c.as_str())).count();
    let saved = app.forbid(chat, false);
    desk.stop(chat.map(|c| Owner::Chat(c.into())).as_ref());   // after it, so no question opens again
    if chat.is_some() {
        return saved.map(|()| on);
    }
    // only now: agents act until `desk.stop`, the one of an open job too
    let held = app.jobs_hold();
    let jobs = app.jobs_stop();
    saved.and(held).map(|()| on + jobs)
}

/// The user's Stop for one job, from the menu bar or the page of its automation. Whether it was working.
pub(crate) fn stop_job(job: &str) -> bool {
    DESK.as_ref().is_some_and(|desk| stop_job_with(desk, &APP, job))
}

fn stop_job_with(desk: &Arc<Desk>, app: &App, job: &str) -> bool {
    desk.stop(Some(&Owner::Job(job.into())));   // while it is open: its turn is known only then
    app.job_stop(job)
}

/// This app starts a QA pass on a pull request of `repo`, in its `worktree`: the token that its engine shows for its one job, as
/// long as the guard lives. `outside`: from a fork.
pub(crate) fn qa_starts(repo: &Path, worktree: &Path, outside: bool) -> Result<jobs::PassGuard, String> {
    let token = crate::account::random_token()?;
    let real = |p: &Path| p.canonicalize().map_err(|e| e.to_string());
    APP.pass_starts(&token, &real(repo)?, &real(worktree)?, outside);
    Ok(jobs::PassGuard(token))
}

/// The user's click on "Choose its window" beside an app in the list of a chat, `app` as it is shown there: opens the picker of the
/// desktop and gives a picture of what they chose. `most`: as in `Driver::choose_window`.
pub(crate) fn choose_window(chat: &str, app: &str, most: f64) -> Result<Vec<u8>, String> {
    choose_with(DESK.as_ref().ok_or("Computer use does not work here.")?, &APP, chat, app, most)
}

fn choose_with(desk: &Arc<Desk>, app: &App, chat: &str, name: &str, most: f64) -> Result<Vec<u8>, String> {
    const OFF: &str = "Turn computer use on for this chat, with this app in its list, then choose its window.";
    let owner = Owner::Chat(chat.into());
    let may = || {
        let k = app.known(&owner);
        k.apps.into_iter().find(|a| k.on && label(&a.0) == name)
    };
    let (typed, id) = may().ok_or(OFF)?;
    let id = if id.is_empty() { desk.app_of(&typed).map(|a| a.1).unwrap_or_default() } else { id };
    if id.is_empty() {
        return Err(format!("{name} is not on this computer."));
    }
    let picture = desk.choose_window(chat, &id, most)?;
    // a Stop from before the picker was open
    if may().is_none() {
        desk.reset(Some(&owner));
        return Err(OFF.into());
    }
    desk.changed();
    Ok(picture)
}

/// A chat's title for a place outside the windows: cleaned and cut like the names in a question.
pub(crate) fn chat_title(chat: &str) -> String {
    let title = label(&APP.known(&Owner::Chat(chat.into())).title);
    if title.is_empty() { "Chat".into() } else { title }
}

/// Whether Stop has something to stop: a chat with computer use on, a job, or an agent that has an app.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
fn in_use() -> bool {
    DESK.is_some() && (APP.confirmed().values().any(is_on) || !APP.jobs_open().is_empty() || !desk_status().is_empty())
}

// ---------- commands ----------

/// The user's answer to a question of `desk_status`.
#[tauri::command(async)]
pub fn desk_answer(id: String, answer: String) -> Result<(), String> {
    DESK.as_ref().ok_or("this question is not open any more")?.answer(&id, &answer)
}

/// The user stops one job's agent in the apps; its run or automation goes on. Whether it was working.
#[tauri::command(async)]
pub fn desk_stop_job(job: String) -> Result<bool, String> {
    if !valid_job(&job) { return Err("no such job".into()) }
    Ok(stop_job(&job))
}

/// The form of a job's id.
pub(crate) fn valid_job(id: &str) -> bool {
    jobs::valid_id(id)
}

/// The user lets the testers of a run use apps again, after a Stop for everything.
#[tauri::command(async)]
pub fn desk_allow_run(space: String) -> Result<(), String> {
    APP.run_allowed(&space)
}

/// Whether a Stop for everything holds this run back from using apps.
#[tauri::command(async)]
pub fn desk_run_stopped(space: String) -> bool {
    APP.run_stopped(&space)
}

/// Which chat (`chat`) or job (`job`) works in which app, how, and what it waits for: `question` is what the user must answer, if anything.
#[tauri::command(async)]
pub fn desk_status() -> Vec<Value> {
    let mut rows = DESK.as_ref().map(|d| d.status()).unwrap_or_default();
    // whose a job is: the Inbox card of its question names the run or automation that asks
    for r in &mut rows {
        if let Some(of) = r["job"].as_str().and_then(|id| APP.job_of(id)) {
            r["of"] = of;
        }
    }
    rows
}

/// What of a chat's switch and app list the user confirmed in the app: `{on, apps, open, more, shared, shares}`; `open` waits for a
/// confirmation; `shared`: null, or whose list it is: `{project, ids}` (project null: the one for everything). `shares`: for each
/// of `apps`, whether the user shares a window of it for pictures; not there where they need not.
#[tauri::command(async)]
pub fn desk_confirmed(chat: String) -> Value {
    let mut v = APP.list(&chat);
    let shares = |desk: &Arc<Desk>| APP.known(&Owner::Chat(chat.clone())).apps.iter().map(|a| desk.shares(&chat, &a.1)).collect::<Option<Vec<bool>>>();
    if let Some(s) = DESK.as_ref().and_then(shares) {
        v["shares"] = json!(s);
    }
    v
}

/// The picture of an act of a job that was skipped, as base64.
#[tauri::command(async)]
pub fn desk_skipped_picture(job: String, n: u8) -> Option<String> {
    asked::picture(&APP.state, &job, n).map(|b| crate::run_settings::base64(&b))
}

/// The newest picture a chat's agent took, with the point it acts on. Kept in memory only.
#[tauri::command(async)]
pub fn desk_picture(chat: String) -> Option<Value> {
    let p = DESK.as_ref()?.picture(&Owner::Chat(chat))?;
    Some(json!({ "jpeg_base64": crate::run_settings::base64(&p.jpeg), "arrow": p.arrow, "app": p.app }))
}

/// The picture of the app a job's "wait for me" question is about, for the Inbox card. Kept in memory only.
#[tauri::command(async)]
pub fn desk_wait_picture(job: String) -> Option<Value> {
    let p = DESK.as_ref()?.wait_picture(&Owner::Job(job))?;
    Some(json!({ "jpeg_base64": crate::run_settings::base64(&p.jpeg), "arrow": p.arrow, "app": p.app }))
}

#[cfg(test)]
mod tests;
