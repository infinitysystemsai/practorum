// Sync (the `sync` entitlement): one person's settings, own skills and run history on all their computers. Off until the user
// turns it on. All of it is locked here before it goes to the server, which has no key (lock.rs says how, pair.rs how another
// computer gets the key, items.rs what syncs and what never does).
//
// On the server there is a "head" and there are items. The head is the locked list of everything: the computers, the settings
// with their values, and for each skill and run its version. It has a number that goes up by one, and holds the hashes of the
// heads before it. A round reads the head, takes over what is newer, puts up what is newer here, and commits the next head; when
// another computer was faster the server says so and the round starts again. An item is found by its name and version, and opens
// only as those, so the head decides what an item must be.
//
// What a lying server can do is little. A changed or swapped item, or an older version in its place, does not open. A head with
// a lower number than this computer has seen, or one that does not follow from it, is refused. A new computer that is
// added by another one hears the number and hash of the newest head together with the key. One that comes with the recovery
// code only knows the head from when the code was made: the server can start it on any head since then, and a code from the
// very beginning protects against nothing old. So it shows the date of the data it got. What else remains: the server can keep news back (it looks as if nothing
// happened), delete everything, show two computers different news from a point on (this shows when it mixes them again), and a
// computer that was away for more than PAST heads cannot check that the new one follows from its own. It sees how many items
// there are, their rough sizes, and when.
//
// Which change wins: each entry has a time in milliseconds, but one that is always above the entry's last one, so after a
// computer with a wrong clock wrote something the next change anywhere still wins. Two changes at the same time: the later one,
// then the larger computer id.
//
// `<state>/sync/`: state.json (what this computer knows), head.json, settings.json, index.json (the rows of the runs from other
// computers) and runs/<computer>/<run>.json. Those are single files, never a run folder: nothing that starts, approves, merges
// or lists the app's own runs takes them (`valid_space`, `own_run_in`). kept/ has the skills that a sync replaced or removed.
// Each head has a random mark from the computer that wrote it, beside its id. A computer that finds a mark it did not write
// beside its own id is one of two with that id (a copied disk), and takes a new one.
// The key is in the keychain (service "practorum.sync", account: the account's id).

mod items;
mod lock;
mod pair;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter as _};

use crate::keychain::Keychain;
use lock::{Item, Vault};

const SERVICE: &str = "practorum.sync";
/// Bytes of one part of an item, so that it fits the server's 1 MB once it is filled up, locked and written as text.
const PART: usize = 700_000;
const PARTS: usize = 8;
/// How many earlier heads a head names.
const PAST: usize = 200;
/// A time no clock should be past (the year 2200, in ms); a stamp beyond it counts as damaged.
const T_MAX: u64 = 7_258_118_400_000;
/// The newest runs of one computer that sync, and their size together.
const RUNS: usize = 200;
const RUNS_BYTES: usize = 60 << 20;
/// Items of one round; the next round goes on with the rest.
const PER_ROUND: usize = 100;
const EVERY: u64 = 120;
const BACKOFF_MAX: u64 = 1800;
const LOG: usize = 50;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The time of a change to an entry whose last one was at `seen`.
fn next(seen: u64) -> u64 {
    now_ms().max(seen + 1).min(T_MAX)
}

// ---------- the server ----------

/// What stops a round. The word goes to the screen, which says it in a sentence.
#[derive(Debug, PartialEq)]
enum Fault {
    Offline,
    Said(String),            // a message for the user as it is
    Is(&'static str),        // busy, full, old, changed, replaced, gone, newer, signed_out, stopped, exists, missing
    Moved,                   // another computer was faster: read the head again
}

impl From<String> for Fault {
    fn from(s: String) -> Fault { Fault::Said(s) }
}

impl Fault {
    fn word(&self) -> String {
        match self { Fault::Offline => "offline".into(), Fault::Moved => "busy".into(), Fault::Is(w) => w.to_string(), Fault::Said(s) => s.clone() }
    }
}

trait Net: Send + Sync {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Fault>;
}

/// The server, with the longest time a call may take: an item of 1 MB on a slow line takes its time, a code that the person
/// waits for does not.
struct Server(Duration);

/// The one that works, over all processes, until it is dropped. Closing the file is not enough: a program that the app starts at
/// that moment has the open file too until it runs, and keeps the lock that long.
struct Alone(fs::File);

impl Alone {
    fn take(file: &Path) -> Result<Option<Alone>, String> {
        let one = fs::OpenOptions::new().create(true).truncate(false).write(true).open(file).map_err(|e| e.to_string())?;
        Ok(one.try_lock().is_ok().then_some(Alone(one)))
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

static SERVER: Server = Server(Duration::from_secs(120));
static PAIR_SERVER: Server = Server(Duration::from_secs(10));

impl Net for Server {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Fault> {
        crate::account::sync_call(method, path, body, self.0).map_err(|(status, code, message)| fault(status, &code, message))
    }
}

fn fault(status: u16, code: &str, message: String) -> Fault {
    match (status, code) {
        (0, _) => Fault::Offline,
        (401, _) => Fault::Is("signed_out"),
        (_, "moved_on" | "missing") => Fault::Moved,
        (_, "other_vault") => Fault::Is("replaced"),
        (_, "full") => Fault::Is("full"),
        (_, "exists") => Fault::Is("exists"),
        (_, "not_found") => Fault::Is("missing"),
        (_, "rate_limited") | (500.., _) => Fault::Is("busy"),
        _ => Fault::Said(message),
    }
}

// ---------- what is kept ----------

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
struct Computer {
    name: String,
    os: String,
    seen: u64,   // ms
    #[serde(default)]
    tag: String,   // from its last head
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
struct Setting {
    x: Value,
    t: u64,
    by: String,
}

/// A skill or a run: its version, how many parts it has and the hash of its content.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
struct Entry {
    t: u64,
    by: String,
    #[serde(default)]
    of: usize,
    #[serde(default)]
    sum: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    gone: bool,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
struct Head {
    v: u32,
    #[serde(default)]
    past: Vec<String>,
    #[serde(default)]
    computers: BTreeMap<String, Computer>,
    #[serde(default)]
    settings: BTreeMap<String, Setting>,
    #[serde(default)]
    skills: BTreeMap<String, Entry>,
    #[serde(default)]
    runs: BTreeMap<String, Entry>,   // <computer>/<run>
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `<computer>/<run>`: both hex, so the name is a safe path.
fn run_key(s: &str) -> Option<(&str, &str)> {
    s.split_once('/').filter(|(c, r)| hex(c, 32) && hex(r, 24))
}

fn clean_name(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(60).collect()
}

impl Head {
    fn read(plain: &[u8]) -> Result<Head, Fault> {
        let v: Value = serde_json::from_slice(plain).map_err(|_| Fault::Is("changed"))?;
        if v["v"].as_u64().is_some_and(|v| v > 1) {
            return Err(Fault::Is("newer"));
        }
        let mut h: Head = serde_json::from_value(v).map_err(|_| Fault::Is("changed"))?;
        // an entry that a damaged app wrote is left out: its name becomes a path, its version a number
        let ok = |e: &Entry| e.t < T_MAX && hex(&e.by, 32) && e.of <= PARTS && (e.gone || e.of > 0) && e.sum.len() <= 60;
        h.computers.retain(|id, c| { c.name = clean_name(&c.name); c.os = clean_name(&c.os); hex(id, 32) });
        h.settings.retain(|k, s| k.len() <= 40 && s.t < T_MAX && hex(&s.by, 32));
        h.skills.retain(|name, e| crate::skills::valid_name(name) && ok(e));
        h.runs.retain(|key, e| run_key(key).is_some() && ok(e));
        Ok(h)
    }
}

/// The skill as this computer has it: `mark` is the cheap look at its files.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
struct Mine {
    mark: String,
    sum: String,
    t: u64,
    by: String,
    gone: bool,
    exec: Vec<String>,   // the files that can be run, for a system without that bit
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
struct State {
    on: bool,
    account: String,
    vault: String,
    me: String,
    tag: String,        // of this computer's last head, and of the one it sends or sent without an answer
    tag_next: String,
    name: String,
    n: u64,      // the newest head seen, and its hash
    h: String,
    last: u64,   // ms
    problem: String,
    joined: bool,   // the settings of the head were taken once
    reseed: bool,   // a new vault: the other computers' runs go up again from here
    skills: BTreeMap<String, Mine>,
    runs: BTreeMap<String, String>,      // this computer's runs as they were sent: id → mark
    writing: Option<(String, PathBuf)>,  // the skill that is being replaced, and where the one before goes
    left: Vec<[String; 3]>,              // what does not sync: [kind, name, why]
    refused: BTreeMap<String, u64>,      // items that came in and were not taken: name → version
    log: Vec<Value>,
    #[serde(skip)]
    again: bool,   // the head did not move since the last try: what is missing now stays missing
}

impl State {
    fn say(&mut self, what: &str, name: &str, from: &str) {
        self.log.push(json!({ "at": now_ms(), "what": what, "name": name, "from": from }));
        let n = self.log.len().saturating_sub(LOG);
        self.log.drain(..n);
    }
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Settings {
    ui: serde_json::Map<String, Value>,   // as the window last showed them
    set: BTreeMap<String, Setting>,
}

/// One computer's side: its folders, its keychain and the way to the server. The tests make two.
struct Here<'a> {
    state: PathBuf,
    claude: PathBuf,   // the folder that has `skills`
    keys: &'a dyn Keychain,
    net: &'a dyn Net,
    account: String,
    bits: bool,   // the disk knows which files can be run
}

fn new_id() -> Result<String, String> {
    Ok(crate::account::random_bytes::<16>()?.iter().map(|b| format!("{b:02x}")).collect())
}

/// One round, or one change of the state, at a time.
static ROUND: Mutex<()> = Mutex::new(());
/// Held for the moment settings.json is read and written: the window never waits for a round.
static SETTINGS: Mutex<()> = Mutex::new(());
/// Turning off or deleting: a round that runs ends at its next call.
static STOP: AtomicBool = AtomicBool::new(false);

fn lock<T>(m: &'static Mutex<T>) -> MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The round lock for a command of the user: a round in progress stops first.
fn take_over() -> MutexGuard<'static, ()> {
    STOP.store(true, Ordering::Relaxed);
    let held = lock(&ROUND);
    STOP.store(false, Ordering::Relaxed);
    held
}

impl Here<'_> {
    fn dir(&self) -> PathBuf {
        self.state.join("sync")
    }

    fn load(&self) -> State {
        crate::read_json(&self.dir().join("state.json")).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
    }

    fn write(&self, file: &str, v: &impl Serialize) -> Result<(), String> {
        let _ = fs::create_dir_all(&self.state);
        let _ = crate::private_dir(&self.dir());
        crate::permissions::write_json(&self.dir().join(file), &serde_json::to_value(v).map_err(|e| e.to_string())?)
    }

    fn save(&self, st: &State) -> Result<(), String> {
        self.write("state.json", st)
    }

    /// The state, when sync is on for the account that is signed in.
    fn on(&self) -> Option<State> {
        Some(self.load()).filter(|s| s.on && s.account == self.account && !self.account.is_empty())
    }

    fn vault(&self, slot: &str) -> Result<Option<Vault>, String> {
        Ok(self.keys.get(&format!("{}{slot}", self.account))?.and_then(|s| Vault::from_text(&s)))
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Fault> {
        if STOP.load(Ordering::Relaxed) {
            return Err(Fault::Is("stopped"));
        }
        self.net.call(method, path, body)
    }

    // ---------- items ----------

    /// Puts up one version; it takes the next free time when that name is taken (a round that broke off after its upload).
    fn send(&self, v: &Vault, kind: &str, name: &str, mut t: u64, by: &str, plain: &[u8], add: &mut Vec<String>) -> Result<Entry, Fault> {
        let of = plain.len().div_ceil(PART).max(1);
        if of > PARTS {
            return Err("too large to sync".to_string().into());
        }
        let mut ids = Vec::new();
        while ids.len() < of {
            let part = ids.len();
            let item = Item { kind, name, t, by, part, of };
            let data = v.seal(&item, &plain[part * PART..plain.len().min((part + 1) * PART)])?;
            match self.call("PUT", &format!("/v1/sync/item/{}", v.id_of(&item)), Some(&json!({ "vault": v.id, "data": data }))) {
                Ok(_) => ids.push(v.id_of(&item)),
                Err(Fault::Is("exists")) => { ids.clear(); t = next(t); }
                Err(f) => return Err(f),
            }
        }
        add.extend(ids);
        Ok(Entry { t, by: by.into(), of, sum: lock::hash(plain), gone: false })
    }

    /// The content of an entry. A part that does not open, or another content than the head says: the server changed it.
    fn fetch(&self, v: &Vault, again: bool, kind: &str, name: &str, e: &Entry) -> Result<Vec<u8>, Fault> {
        let mut plain = Vec::new();
        for part in 0..e.of {
            let item = Item { kind, name, t: e.t, by: &e.by, part, of: e.of };
            let got = self.call("GET", &format!("/v1/sync/item/{}", v.id_of(&item)), None).map_err(|f| match f {
                Fault::Is("missing") if !again => Fault::Moved,   // another computer replaced it since the head was read
                Fault::Is("missing") => Fault::Is("changed"),
                f => f,
            })?;
            plain.extend(got["data"].as_str().and_then(|text| v.open(&item, text)).ok_or(Fault::Is("changed"))?);
        }
        if lock::hash(&plain) == e.sum { Ok(plain) } else { Err(Fault::Is("changed")) }
    }

    fn ids(v: &Vault, kind: &str, name: &str, e: &Entry) -> Vec<String> {
        (0..e.of).map(|part| v.id_of(&Item { kind, name, t: e.t, by: &e.by, part, of: e.of })).collect()
    }

    // ---------- the head ----------

    fn head_item(n: u64) -> Item<'static> {
        Item { kind: "head", name: "", t: n, by: "", part: 0, of: 1 }
    }

    /// The server's newest head, checked against what this computer knows, and kept.
    fn read_head(&self, v: &Vault, st: &mut State) -> Result<Head, Fault> {
        let kept = crate::read_json(&self.dir().join("head.json")).filter(|k| k["n"] == st.n && k["h"] == st.h.as_str());
        let known = kept.as_ref().map_or(0, |_| st.n);
        let got = self.call("GET", &format!("/v1/sync?known={known}"), None)?;
        match got["vault"].as_str() {
            None => return Err(Fault::Is("gone")),
            Some(id) if id != v.id => return Err(Fault::Is("replaced")),
            _ => {}
        }
        let n = got["n"].as_u64().ok_or(Fault::Is("changed"))?;
        if n < st.n {
            return Err(Fault::Is("old"));
        }
        if n == 0 {
            return Ok(Head { v: 1, ..Head::default() });
        }
        if let Some(k) = kept.filter(|_| n == st.n) {
            return serde_json::from_value(k["head"].clone()).map_err(|_| Fault::Is("changed"));
        }
        let text = got["head"].as_str().ok_or(Fault::Is("changed"))?;
        let head = Head::read(&v.open(&Self::head_item(n), text).ok_or(Fault::Is("changed"))?)?;
        let h = lock::hash(text.as_bytes());
        // it is the one we know, or it names that one among those before it
        let back = (n - st.n) as usize;
        if st.n > 0 && (if back == 0 { h != st.h } else { back <= head.past.len() && head.past[head.past.len() - back] != st.h }) {
            return Err(Fault::Is("old"));
        }
        self.keep_head(st, &head, n, h)?;
        Ok(head)
    }

    fn keep_head(&self, st: &mut State, head: &Head, n: u64, h: String) -> Result<(), Fault> {
        self.write("head.json", &json!({ "n": n, "h": h, "head": head }))?;
        (st.n, st.h) = (n, h);
        Ok(self.save(st)?)
    }

    fn commit(&self, v: &Vault, st: &mut State, mut head: Head, add: &[String], drop: &[String]) -> Result<(), Fault> {
        if st.n > 0 {
            head.past.push(st.h.clone());
            let n = head.past.len().saturating_sub(PAST);
            head.past.drain(..n);
        }
        if let Some(c) = head.computers.get_mut(&st.me) {
            if st.tag_next == st.tag {
                st.tag_next = new_id()?;
                self.save(st)?;   // first: the answer may not arrive
            }
            c.tag = st.tag_next.clone();
        }
        let n = st.n + 1;
        let text = v.seal(&Self::head_item(n), &serde_json::to_vec(&head).map_err(|e| e.to_string())?)?;
        self.call("POST", "/v1/sync/head", Some(&json!({ "vault": v.id, "n": n, "head": text, "add": add, "drop": drop })))?;
        st.tag = st.tag_next.clone();
        self.keep_head(st, &head, n, lock::hash(text.as_bytes()))
    }

    // ---------- a round ----------

    /// One round: true when there is more to do at once. One at a time across processes too: two apps on this state folder
    /// would each find the other's mark in the head and take it for a copied computer.
    fn round(&self) -> Result<bool, Fault> {
        if self.on().is_none() { return Ok(false) }
        let Some(_one) = Alone::take(&self.dir().join("round.lock"))? else { return Err(Fault::Is("busy")) };
        let Some(mut st) = self.on() else { return Ok(false) };
        let done = self.try_round(&mut st);
        let word = done.as_ref().err().map(Fault::word).unwrap_or_default();
        if word != "stopped" {
            if let Some(kept) = self.on() {   // not turned off meanwhile
                if done.is_ok() {
                    st.last = now_ms();
                }
                if !word.is_empty() && !["offline", "busy"].contains(&word.as_str()) && kept.problem != word {
                    st.say("problem", &problem(&word), "");
                }
                st.problem = word;
                let _ = self.save(&st);
            }
        }
        done
    }

    fn try_round(&self, st: &mut State) -> Result<bool, Fault> {
        let next = self.vault("/next")?;
        let mut v = match self.vault("")? {
            Some(v) if v.id == st.vault => v,
            Some(v) if next.as_ref().is_some_and(|n| n.id == v.id) => { self.moved_to(st, &v)?; v }   // it ended in the middle of `moved_to`
            _ => return Err("This computer has no key for the synced data. Turn sync off, and add this computer again.".to_string().into()),
        };
        let mut last = None;
        for _ in 0..4 {
            let head = match self.read_head(&v, st) {
                // the app ended between "the server has the new vault" and "this computer knows it"
                Err(Fault::Is("replaced")) => {
                    // any other vault is another computer's: this key stays, and the unused next one too
                    let got = self.call("GET", "/v1/sync", None)?;
                    let opens = |new: &Vault| got["n"] == 0 || got["n"].as_u64().zip(got["head"].as_str()).is_some_and(|(n, text)| new.open(&Self::head_item(n), text).is_some());
                    let Some(new) = next.clone().filter(|n| n.id != v.id && got["vault"] == n.id.as_str() && opens(n)) else { return Err(Fault::Is("replaced")) };
                    self.moved_to(st, &new)?;
                    v = new;
                    continue;
                }
                got => got?,
            };
            if head.computers.get(&st.me).is_some_and(|c| c.tag != st.tag && c.tag != st.tag_next) {
                (st.me, st.name) = (new_id()?, clean_name(&format!("{} (2)", st.name)));
                st.runs.clear();
                st.say("copy", &st.name.clone(), "");
                self.save(st)?;
            }
            st.again = last.replace(st.n) == Some(st.n);
            match self.merge(&v, st, head) {
                Err(Fault::Moved) => continue,
                got => return got,
            }
        }
        Err(Fault::Is("busy"))
    }

    fn merge(&self, v: &Vault, st: &mut State, before: Head) -> Result<bool, Fault> {
        let mut head = before.clone();
        let (mut add, mut left, mut bad) = (Vec::new(), Vec::new(), None);
        self.settings(st, &mut head)?;
        self.skills(v, st, &mut head, &mut add, &mut left, &mut bad)?;
        let (mut more, lacks) = self.other_runs(v, st, &mut head, &mut add, &mut bad)?;
        let marks = self.own_runs(v, st, &mut head, &mut add, &mut left, &mut more, &mut bad)?;
        st.left = left;
        let me = head.computers.entry(st.me.clone()).or_default();
        let fresh = Computer { name: st.name.clone(), os: std::env::consts::OS.into(), seen: now_ms(), tag: me.tag.clone() };
        // "last seen" alone is worth a new head once a day
        if me.name != fresh.name || me.os != fresh.os || fresh.seen.abs_diff(me.seen) > 86_400_000 {
            *me = fresh;
        }
        if head != before {
            head.computers.get_mut(&st.me).unwrap().seen = now_ms();
            let mut drop = Vec::new();
            for (kind, old, new) in [("skill", &before.skills, &head.skills), ("run", &before.runs, &head.runs)] {
                for (name, e) in old.iter().filter(|(name, e)| new.get(*name) != Some(e)) {
                    drop.extend(Self::ids(v, kind, name, e));
                }
            }
            self.commit(v, st, head, &add, &drop)?;
        }
        st.runs = marks;
        st.reseed = lacks;
        self.save(st)?;
        match bad { Some(f) => Err(f), None => Ok(more) }
    }

    // settings ---------------------------------------------------------------

    fn read_settings(&self) -> Settings {
        crate::read_json(&self.dir().join("settings.json")).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
    }

    fn settings(&self, st: &mut State, head: &mut Head) -> Result<(), Fault> {
        let _held = lock(&SETTINGS);
        let mut here = self.read_settings();
        let mut from = BTreeMap::new();
        for (key, _) in items::SETTINGS {
            let key = key.to_string();
            // a value that is not one of its kind is not taken (and never sent)
            let theirs = head.settings.get(&key).filter(|s| items::setting_ok(&key, &s.x));
            match (here.set.get(&key), theirs) {
                (Some(a), Some(b)) if (b.t, &b.by) <= (a.t, &a.by) => {
                    if a != b { head.settings.insert(key, a.clone()); }
                }
                (_, Some(b)) => {
                    if here.ui.get(&key).unwrap_or(&Value::Null) != &b.x { *from.entry(b.by.clone()).or_insert(0) += 1; }
                    here.set.insert(key, b.clone());
                }
                (Some(a), None) => { head.settings.insert(key, a.clone()); }
                (None, None) => if let Some(x) = here.ui.get(&key).filter(|x| !x.is_null()) {
                    let s = Setting { x: x.clone(), t: next(0), by: st.me.clone() };
                    here.set.insert(key.clone(), s.clone());
                    head.settings.insert(key, s);
                }
            }
        }
        for (by, n) in from {
            st.say("settings", &n.to_string(), &Self::called(head, &by));
        }
        st.joined = true;
        self.write("settings.json", &here)?;
        self.save(st)?;
        Ok(())
    }

    /// The window's settings now; the answer is what it must change. Only those of the list are looked at.
    fn shown(&self, all: &Value) -> Result<serde_json::Map<String, Value>, String> {
        let _held = lock(&SETTINGS);
        let mut out = serde_json::Map::new();
        let Some(st) = self.on() else { return Ok(out) };
        let mut here = self.read_settings();
        let (mut changed, mut mine) = (false, false);
        for (key, _) in items::SETTINGS {
            let now = all.get(*key).cloned().unwrap_or(Value::Null);
            if !items::setting_ok(key, &now) {
                continue;
            }
            // None: seen for the first time, which is no change by the user
            let was = here.ui.insert(key.to_string(), now.clone());
            changed |= was.as_ref() != Some(&now);
            if !st.joined {
                continue;
            }
            let known = here.set.get(*key);
            if known.map_or(&Value::Null, |s| &s.x) == &now {
                continue;
            }
            if was.is_some_and(|w| w != now) {   // the user changed it here
                let t = next(known.map_or(0, |s| s.t));
                here.set.insert(key.to_string(), Setting { x: now, t, by: st.me.clone() });
                mine = true;
            } else if let Some(s) = known {
                out.insert(key.to_string(), s.x.clone());
            }
        }
        if changed || mine {
            self.write("settings.json", &here)?;
        }
        if mine {
            wake(5);
        }
        Ok(out)
    }

    fn called(head: &Head, id: &str) -> String {
        head.computers.get(id).map(|c| c.name.clone()).unwrap_or_default()
    }

    // skills -----------------------------------------------------------------

    fn skills(&self, v: &Vault, st: &mut State, head: &mut Head, add: &mut Vec<String>, left: &mut Vec<[String; 3]>, bad: &mut Option<Fault>) -> Result<(), Fault> {
        if st.writing.is_some() {   // the app ended while it replaced this one
            self.recover(st);
            self.save(st)?;
        }
        let root = self.claude.join("skills");
        let there = root.exists();
        let (found, not) = match items::skills_in(&root) {
            Some(x) => x,
            None if !there => (vec![], vec![]),
            None => return Ok(()),   // not readable now: nothing was deleted
        };
        let mut skip: HashSet<String> = HashSet::new();
        let mut leave = |st: &mut State, name: &str, why: &str| { left.push(["skill".into(), name.into(), why.into()]); st.skills.entry(name.into()).or_default().mark.clear(); };
        for (name, why) in &not {
            skip.insert(name.clone());
            leave(st, name, why);
        }
        let here: HashSet<&String> = found.iter().map(|(n, _)| n).collect();
        let known = st.skills.iter().filter(|(_, m)| !m.gone && !m.sum.is_empty()).map(|(n, _)| n.clone()).collect::<Vec<_>>();
        let missing: Vec<&String> = known.iter().filter(|n| !here.contains(n) && !skip.contains(*n)).collect();
        // every skill gone at once is a new or moved folder, not that many deletions: they come back
        if !there || (missing.len() > 1 && missing.len() == known.len()) {
            for n in &missing {
                st.skills.remove(*n);
            }
        } else {
            for n in missing {
                let m = st.skills.get_mut(n).unwrap();
                *m = Mine { t: next(m.t), by: st.me.clone(), gone: true, ..Mine::default() };
            }
        }
        for (name, s) in &found {
            let m = st.skills.get(name).cloned().unwrap_or_default();
            // not changed here, and the head has this version or a later one (else a commit did not get through)
            if m.mark == s.mark && !m.gone && head.skills.get(name).is_some_and(|h| (h.t, &h.by) >= (m.t, &m.by)) {
                continue;
            }
            let mut exec = m.exec.clone();
            if let Some(h) = head.skills.get(name).filter(|h| !self.bits && m.sum.is_empty() && !h.gone) {
                match self.fetch(v, st.again, "skill", name, h) {
                    Ok(plain) => exec = items::runnable(&items::unpack_skill(name, &plain).unwrap_or_default()),
                    Err(Fault::Is("changed")) => { *bad = Some(Fault::Is("changed")); continue; }
                    Err(f) => return Err(f),
                }
            }
            let packed = match items::pack_skill(&root, name, (!self.bits).then_some(&exec[..])) {
                Ok(p) => p,
                Err(why) => { skip.insert(name.clone()); leave(st, name, why); continue; }
            };
            let sum = lock::hash(&packed);
            let mut now = Mine { mark: s.mark.clone(), sum: sum.clone(), exec, ..m.clone() };
            now.gone = false;
            match head.skills.get(name) {
                Some(h) if h.sum == sum && !h.gone => (now.t, now.by) = (h.t, h.by.clone()),
                h => {
                    if m.sum != sum || m.gone {   // changed here: when its files say, but after the version it was made from
                        (now.t, now.by) = (s.mtime.clamp(1, now_ms()).max(m.t + 1).min(T_MAX - 1), st.me.clone());
                    }
                    if h.is_none_or(|h| (now.t, &now.by) > (h.t, &h.by)) {
                        match self.send(v, "skill", name, now.t, &now.by, &packed, add) {
                            Ok(e) => { now.t = e.t; head.skills.insert(name.clone(), e); }
                            Err(Fault::Is("full")) => { *bad = Some(Fault::Is("full")); continue; }
                            Err(f) => return Err(f),
                        }
                    }
                }
            }
            st.skills.insert(name.clone(), now);
        }
        let kept = self.dir().join("kept");
        for (name, h) in head.skills.clone() {
            let m = st.skills.get(&name).cloned().unwrap_or_default();
            if skip.contains(&name) || (m.gone == h.gone && m.sum == h.sum && (m.t, &m.by) == (h.t, &h.by)) {
                continue;
            }
            if (m.t, &m.by) > (h.t, &h.by) {
                if m.gone {   // deleted here
                    head.skills.insert(name, Entry { t: m.t, by: m.by, gone: true, ..Entry::default() });
                }
                continue;
            }
            let from = Self::called(head, &h.by);
            if (!h.gone || here.contains(&name)) && items::place(&self.claude).is_err() {
                left.push(["skill".into(), name, "place".into()]);
                continue;
            }
            if h.gone {
                if here.contains(&name) {
                    if items::remove_skill(&self.claude, &name, &items::aside(&name, &kept)?).is_err() {
                        left.push(["skill".into(), name, "place".into()]);
                        continue;
                    }
                    st.say("skill_gone", &name, &from);
                }
                st.skills.insert(name, Mine { t: h.t, by: h.by, gone: true, ..Mine::default() });
                continue;
            }
            if st.refused.get(&name) == Some(&h.t) {
                left.push(["skill".into(), name, "refused".into()]);
                continue;
            }
            let plain = match self.fetch(v, st.again, "skill", &name, &h) {
                Err(Fault::Is("changed")) => { *bad = Some(Fault::Is("changed")); continue; }
                got => got?,
            };
            match items::unpack_skill(&name, &plain) {
                Ok(files) => {
                    if !self.replacing(st, &name, |to| items::write_skill(&self.claude, &name, &files, to))? {
                        left.push(["skill".into(), name, "place".into()]);
                        continue;
                    }
                    st.say(if here.contains(&name) { "skill_changed" } else { "skill_new" }, &name, &from);
                    let mark = items::skills_in(&root).and_then(|(f, _)| f.into_iter().find(|(n, _)| *n == name)).map(|(_, s)| s.mark).unwrap_or_default();
                    st.skills.insert(name, Mine { mark, sum: h.sum, t: h.t, by: h.by, gone: false, exec: items::runnable(&files) });
                }
                Err(_) => {
                    left.push(["skill".into(), name.clone(), "refused".into()]);
                    st.refused.insert(name, h.t);
                }
            }
            self.save(st)?;
        }
        Ok(())
    }

    /// Brings back the skill whose replacement broke off or failed. If that fails too, it is forgotten: missing is not deleted.
    fn recover(&self, st: &mut State) {
        if let Some((name, to)) = st.writing.take() {
            if items::recover_skill(&self.claude, &name, &to).is_err() {
                st.skills.remove(&name);
            }
        }
    }

    /// Lets `write` replace a skill; the state on the disk says so first, so that an end in the middle is seen the next time.
    fn replacing(&self, st: &mut State, name: &str, write: impl FnOnce(&Path) -> Result<(), String>) -> Result<bool, Fault> {
        let to = items::aside(name, &self.dir().join("kept"))?;
        st.writing = Some((name.into(), to.clone()));
        self.save(st)?;
        let done = write(&to).is_ok();
        if done { st.writing = None } else { self.recover(st) }
        Ok(done)
    }

    // runs -------------------------------------------------------------------

    fn run_file(&self, key: &str) -> PathBuf {
        self.dir().join("runs").join(format!("{key}.json"))
    }

    fn index(&self) -> BTreeMap<String, (u64, Value)> {
        crate::read_json(&self.dir().join("index.json")).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
    }

    /// The runs of the other computers: brought here, or taken away when they are gone there. Returns whether there are more to
    /// bring, and whether a new vault still lacks some that only this computer has.
    fn other_runs(&self, v: &Vault, st: &mut State, head: &mut Head, add: &mut Vec<String>, bad: &mut Option<Fault>) -> Result<(bool, bool), Fault> {
        let mut have = self.index();
        let was = have.clone();
        let (mut got, mut more) = (0, false);
        let (mut done, mut lacks, mut sent) = (Ok(()), false, 0);
        if st.reseed {   // the new vault is empty: what this computer has goes up again
            for (key, (t, _)) in &have {
                if head.runs.contains_key(key) { continue }
                if sent == PER_ROUND {
                    (more, lacks) = (true, true);
                    break;
                }
                let (Some((by, _)), Ok(plain)) = (run_key(key), fs::read(self.run_file(key))) else { continue };
                match self.send(v, "run", key, *t, by, &plain, add) {
                    Ok(e) => { head.runs.insert(key.clone(), e); sent += 1; }
                    Err(Fault::Is("full")) => { (*bad, lacks) = (Some(Fault::Is("full")), true); break; }
                    Err(f) => return Err(f),
                }
            }
        }
        for (key, e) in head.runs.iter().filter(|(k, _)| !k.starts_with(&st.me)) {
            if have.get(key).is_some_and(|(t, _)| *t == e.t) || st.refused.get(key) == Some(&e.t) {
                continue;
            }
            if got == PER_ROUND {
                more = true;
                break;
            }
            let run = match self.fetch(v, st.again, "run", key, e) {
                Ok(plain) => serde_json::from_slice(&plain).ok().and_then(|r| items::run_ok(&r)),
                Err(Fault::Is("changed")) => { *bad = Some(Fault::Is("changed")); continue; }
                Err(f) => { done = Err(f); break; }   // what came so far is kept
            };
            let Some(run) = run else { st.refused.insert(key.clone(), e.t); continue };
            let file = self.run_file(key);
            let _ = crate::private_dir(&self.dir().join("runs"));
            fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
            let tmp = file.with_extension("tmp");
            fs::write(&tmp, run.to_string()).and_then(|_| fs::rename(&tmp, &file)).map_err(|e| e.to_string())?;
            have.insert(key.clone(), (e.t, items::row(&run)));
            got += 1;
        }
        have.retain(|key, _| {
            let stays = lacks || head.runs.contains_key(key);
            if !stays && run_key(key).is_some() {
                let _ = fs::remove_file(self.run_file(key));
            }
            stays
        });
        if have != was {
            self.write("index.json", &have)?;
        }
        if got > 0 {
            st.say("runs", &got.to_string(), "");
        }
        done.map(|_| (more, lacks))
    }

    /// The runs of this computer that ended or wait; one that works goes up when it stops. Returns their marks, to be kept
    /// once the head is in.
    fn own_runs(&self, v: &Vault, st: &State, head: &mut Head, add: &mut Vec<String>, left: &mut Vec<[String; 3]>, more: &mut bool, bad: &mut Option<Fault>) -> Result<BTreeMap<String, String>, Fault> {
        let mut repos = HashSet::new();
        let projects = crate::projects::load_or_empty(&self.state);
        let mut runs: Vec<(String, crate::RunSummary)> = projects.iter().filter_map(|p| Some((p["name"].as_str()?, p["repo"].as_str()?)))
            .filter(|(_, r)| repos.insert(r.to_string()))
            .flat_map(|(_, r)| {
                let folder = Path::new(r).file_name().unwrap_or_default().to_string_lossy().into_owned();
                crate::list_runs_in(&self.state, r).into_iter().map(move |run| (folder.clone(), run))
            }).collect();
        runs.sort_by(|a, b| b.1.modified.cmp(&a.1.modified));
        let mut marks = st.runs.clone();
        let (mut sent, mut bytes, mut stay) = (0, 0, HashSet::new());
        for (project, run) in runs.iter().take(RUNS) {
            let id = items::run_id(&run.space);
            let key = format!("{}/{id}", st.me);
            let whole = crate::log_size(Path::new(&run.space));
            let size = (whole as usize).min(2_000_000);
            if bytes + size > RUNS_BYTES {
                break;
            }
            bytes += size;
            stay.insert(key.clone());
            let mark = format!("{}|{}|{}|{}|{}", run.status, whole, run.done, run.pr, run.title);
            let old = head.runs.get(&key);
            if matches!(run.status.as_str(), "running" | "paused" | "merge_waiting") || (old.is_some() && marks.get(&id) == Some(&mark)) {
                continue;
            }
            if sent == PER_ROUND {
                *more = true;
                continue;
            }
            match items::pack_run(run, project, &st.name) {
                Ok(plain) => {
                    let e = match self.send(v, "run", &key, next(old.map_or(0, |e| e.t)), &st.me, &plain, add) {
                        Err(Fault::Is("full")) => { *bad = Some(Fault::Is("full")); *more = false; break; }
                        e => e?,
                    };
                    head.runs.insert(key, e);
                    marks.insert(id, mark);
                    sent += 1;
                }
                Err(why) => left.push(["run".into(), if run.title.is_empty() { run.name.clone() } else { run.title.clone() }, why.into()]),
            }
        }
        // no project at all: more likely a list that could not be read than that many deletions
        if !projects.is_empty() && *bad != Some(Fault::Is("full")) {
            head.runs.retain(|k, _| !k.starts_with(&st.me) || stay.contains(k));
        }
        Ok(marks)
    }

    // ---------- on, off, another computer ----------

    /// This computer takes part in `v` from now on; `n` and `h`: the newest head it was told of.
    fn take_part(&self, v: &Vault, name: &str, n: u64, h: String) -> Result<(), String> {
        let old = self.load();
        let me = if hex(&old.me, 32) { old.me } else { new_id()? };
        self.keys.set(&self.account, &v.to_text())?;
        {
            let _held = lock(&SETTINGS);
            let ui = self.read_settings().ui;
            self.write("settings.json", &Settings { ui, ..Settings::default() })?;
        }
        self.forget_runs();
        self.save(&State { on: true, account: self.account.clone(), vault: v.id.clone(), me, tag: old.tag, tag_next: old.tag_next, name: clean_name(name), n, h, ..State::default() })
    }

    /// The same computer in a new vault: everything goes up again.
    fn moved_to(&self, st: &mut State, v: &Vault) -> Result<(), String> {
        self.keys.set(&self.account, &v.to_text())?;
        (st.vault, st.n, st.h, st.reseed) = (v.id.clone(), 0, String::new(), true);
        st.runs.clear();
        self.save(st)?;
        self.keys.delete(&format!("{}/next", self.account))
    }

    fn forget_runs(&self) {
        for f in ["head.json", "index.json"] {
            let _ = fs::remove_file(self.dir().join(f));
        }
        let _ = fs::remove_dir_all(self.dir().join("runs"));
    }

    /// Off on this computer: its key, its copies of the others' runs and what it knew go. The skills stay.
    fn forget(&self) -> Result<(), String> {
        let State { me, tag, tag_next, .. } = self.load();
        for slot in ["", "/next"] {
            self.keys.delete(&format!("{}{slot}", self.account))?;
        }
        self.forget_runs();
        let _ = fs::remove_file(self.dir().join("settings.json"));
        if self.dir().exists() { self.save(&State { me, tag, tag_next, ..State::default() })?; }
        Ok(())
    }

    /// The person has the code: only now something goes to the server.
    fn begin(&self, p: &Waiting) -> Result<(), Fault> {
        let recovery = |n, h: &str| p.vault.wrap(&p.code, n, h);
        match &p.what {
            What::Start { name, old } => {
                self.keys.set(&format!("{}/next", self.account), &p.vault.to_text())?;
                self.call("POST", "/v1/sync/vault", Some(&json!({ "vault": p.vault.id, "old": old, "recovery": recovery(0, "")? })))?;
                self.take_part(&p.vault, name, 0, String::new())?;
                self.keys.delete(&format!("{}/next", self.account))?;
            }
            What::Code => {
                let st = self.on().ok_or("Sync is off.".to_string())?;
                self.call("PUT", "/v1/sync/recovery", Some(&json!({ "vault": p.vault.id, "recovery": recovery(st.n, &st.h)? })))?;
            }
            What::Remove => {
                let mut st = self.on().ok_or("Sync is off.".to_string())?;
                if st.vault == p.vault.id {
                    return Ok(());   // the answer to the first try was lost, and a round has seen that it worked
                }
                self.keys.set(&format!("{}/next", self.account), &p.vault.to_text())?;
                self.call("POST", "/v1/sync/vault", Some(&json!({ "vault": p.vault.id, "old": st.vault, "recovery": recovery(0, "")? })))?;
                self.moved_to(&mut st, &p.vault)?;
                st.say("new_key", "", "");
                self.save(&st)?;
            }
        }
        Ok(())
    }

    /// Returns when the data that the server gave was last written (0: there is none yet), which the person has to judge.
    fn join_with_code(&self, name: &str, code: &str) -> Result<u64, Fault> {
        let code = lock::parse_code(code).ok_or("This is not a recovery code: it has 32 letters and digits.".to_string())?;
        let got = self.call("GET", "/v1/sync", None)?;
        let id = got["vault"].as_str().ok_or(Fault::Is("gone"))?;
        let (v, n, h) = Vault::unwrap(id, &code, got["recovery"].as_str().unwrap_or(""))
            .ok_or("This code does not open the synced data. A newer code or a new key may have taken its place.".to_string())?;
        self.take_part(&v, name, n, h)?;
        let mut st = self.load();
        let at = match self.read_head(&v, &mut st) {
            Ok(head) => head.computers.values().map(|c| c.seen).max().unwrap_or(0),
            Err(f) => { self.forget()?; return Err(f) }
        };
        if at > 0 {
            st.say("joined", &at.to_string(), "");
            self.save(&st)?;
        }
        Ok(at)
    }

    fn overview(&self) -> Value {
        let st = self.load();
        if !st.on || st.account != self.account {
            return json!({ "on": false });
        }
        let head: Head = crate::read_json(&self.dir().join("head.json")).and_then(|v| serde_json::from_value(v["head"].clone()).ok()).unwrap_or_default();
        let computers: Vec<Value> = head.computers.iter().map(|(id, c)| json!({ "id": id, "name": c.name, "os": c.os, "seen": c.seen, "me": *id == st.me })).collect();
        json!({ "on": true, "name": st.name, "last": st.last, "problem": problem(&st.problem), "left": st.left, "log": st.log, "computers": computers,
                "settings": head.settings.len(), "skills": head.skills.values().filter(|e| !e.gone).count(), "runs": head.runs.len() })
    }

    fn rows(&self) -> Vec<Value> {
        let st = self.load();
        let head: Head = crate::read_json(&self.dir().join("head.json")).and_then(|v| serde_json::from_value(v["head"].clone()).ok()).unwrap_or_default();
        if !st.on || st.account != self.account {
            return vec![];
        }
        self.index().into_iter().filter_map(|(key, (_, mut row))| {
            let by = Self::called(&head, run_key(&key)?.0);
            if !by.is_empty() { row["computer"] = json!(by); }   // its name now
            row["id"] = json!(key);
            Some(row)
        }).collect()
    }

    fn run(&self, key: &str) -> Result<Value, String> {
        run_key(key).ok_or("no such run")?;
        let row = self.rows().into_iter().find(|r| r["id"] == key).ok_or("no such run")?;
        let mut run = crate::read_json(&self.run_file(key)).as_ref().and_then(items::run_ok).ok_or("this run could not be read")?;
        (run["computer"], run["id"]) = (row["computer"].clone(), row["id"].clone());
        Ok(run)
    }
}

// ---------- the app ----------

static KEYS: LazyLock<Box<dyn Keychain>> = LazyLock::new(|| {
    #[cfg(not(test))]
    return Box::new(crate::keychain::SystemKeychain { service: SERVICE.into() });
    #[cfg(test)]
    { let _ = SERVICE; Box::new(crate::keychain::MemKeychain::default()) }
});

fn here() -> Here<'static> {
    Here { state: crate::state_dir(), claude: crate::skills::claude_home(), keys: &**KEYS, net: &SERVER, bits: cfg!(unix), account: crate::account::id().unwrap_or_default() }
}

/// What a new recovery code is for. Nothing of it happens before the user says that the code is kept.
enum What {
    Start { name: String, old: String },
    Code,
    Remove,
}

struct Waiting {
    what: What,
    vault: Vault,
    code: lock::Code,
}

static WAITING: Mutex<Option<Waiting>> = Mutex::new(None);
static EXCHANGE: Exchange = Exchange(Mutex::new(Held { no: 0, p: None, view: Value::Null, name: String::new() }));

/// The exchange on screen. Whoever works with it takes it out, so the lock is never held during a call and Cancel is at once.
struct Exchange(Mutex<Held>);

struct Held {
    no: u64,                    // goes up with each start and cancel: what was taken out before does not come back
    p: Option<pair::Pairing>,   // None with a view: taken out
    view: Value,                // the last one; null: there is no exchange
    name: String,
}

impl Exchange {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ends the one there is; the number for a new one.
    fn cancel(&self) -> u64 {
        let mut x = self.held();
        (x.no, x.p, x.view) = (x.no + 1, None, Value::Null);
        x.no
    }

    fn start(&self, no: u64, p: pair::Pairing, name: String) -> Result<Value, Fault> {
        let mut x = self.held();
        if x.no != no {
            return Err(pair::OVER.to_string().into());
        }
        (x.view, x.p, x.name) = (p.view(), Some(p), name);
        Ok(x.view.clone())
    }

    /// Does `f` with the exchange. While somebody else has it: the last view, or with `wait` its turn after that. A failure
    /// ends it, except when the server could not be reached.
    fn with(&self, wait: bool, f: impl FnOnce(&mut pair::Pairing, &str) -> Result<Value, Fault>) -> Result<Value, Fault> {
        let over = || Fault::from(pair::OVER.to_string());
        let since = std::time::Instant::now();
        let (no, mut p, name) = loop {
            let mut x = self.held();
            if x.view.is_null() || since.elapsed() > Duration::from_secs(60) { return Err(over()) }
            if let Some(p) = x.p.take() { break (x.no, p, x.name.clone()) }
            if !wait { return Ok(x.view.clone()) }
            drop(x);
            std::thread::sleep(Duration::from_millis(50));
        };
        let done = f(&mut p, &name);
        let mut x = self.held();
        if x.no != no { return Err(over()) }   // cancelled meanwhile
        let stays = match &done { Ok(v) => v["stage"] != "done", Err(f) => matches!(f, Fault::Offline | Fault::Is("busy")) };
        (x.view, x.p) = if stays { (p.view(), Some(p)) } else { (Value::Null, None) };
        done
    }
}

/// When the next round is due (unix seconds).
static DUE: AtomicU64 = AtomicU64::new(0);

/// A round in `secs` seconds, or sooner when one is due before that.
fn wake(secs: u64) {
    DUE.fetch_min(now_ms() / 1000 + secs, Ordering::Relaxed);
}

/// The background: a round every two minutes and soon after a change, later and later while something fails. Without the
/// entitlement, or with sync off, nothing is sent.
pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        let mut wait = EVERY;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let now = now_ms() / 1000;
            let due = DUE.load(Ordering::Relaxed);
            if now < due && due < now + 2 * BACKOFF_MAX {   // a due time far off: the clock was set back
                continue;
            }
            DUE.store(u64::MAX, Ordering::Relaxed);   // a `wake` during the round counts
            let h = here();
            if h.on().is_none() || !crate::account::entitled("sync") {
                wake(EVERY);
                continue;
            }
            let done = { let _held = lock(&ROUND); h.round() };
            wait = match &done {
                Ok(true) => 15,   // more to bring: the server takes 600 calls a minute
                Ok(false) => EVERY,
                Err(_) => (wait.max(EVERY / 2) * 2).min(BACKOFF_MAX),
            };
            wake(wait);
            let _ = app.emit("sync", ());
        }
    });
}

/// The sentence for a kept `Fault::word`.
fn problem(word: &str) -> String {
    match word {
        "" => String::new(),
        "offline" => said(Fault::Offline),
        w => match ["busy", "gone", "replaced", "signed_out", "old", "changed", "newer", "full"].into_iter().find(|k| *k == w) {
            Some(k) => said(Fault::Is(k)),
            None => w.into(),
        },
    }
}

fn said(f: Fault) -> String {
    match f {
        Fault::Said(s) => return s,
        Fault::Offline => "Practorum's server could not be reached. Try again when you are online.",
        Fault::Is("gone") => "There is no synced data for your account any more. Turn sync off, then on again.",
        Fault::Is("replaced") => "Sync has a new key, made on another computer. Turn sync off, and add this computer again.",
        Fault::Is("signed_out") => "Your sign-in ended. Sign in again.",
        Fault::Is("old") => "The server gave back older data than this computer has seen, so nothing was changed. If it stays, remove a lost computer below: that makes a new key and sends everything again.",
        Fault::Is("changed") => "The server gave back data that was changed or is missing. It was not used. If it stays, remove a lost computer below: that makes a new key and sends everything again.",
        Fault::Is("newer") => "Another computer has a newer Practorum. Update this one.",
        Fault::Is("full") => "Your synced data is full (200 MB). Delete old runs on one of your computers.",
        _ => "The server is busy. Try again in a minute.",
    }.into()
}

fn allowed() -> Result<Here<'static>, String> {
    let h = here();
    if h.account.is_empty() { return Err("Sign in first.".into()) }
    if crate::account::entitled("sync") { Ok(h) } else { Err("Sync needs Pro or Team.".into()) }
}

fn show_code(what: What, vault: Vault) -> Result<String, String> {
    let code: lock::Code = crate::account::random_bytes()?;
    let text = lock::code_text(&code);
    *lock(&WAITING) = Some(Waiting { what, vault, code });
    Ok(text)
}

fn need_name(name: &str) -> Result<String, String> {
    Some(clean_name(name)).filter(|n| !n.is_empty()).ok_or("Give this computer a name.".into())
}

#[tauri::command(async)]
pub fn sync_status() -> Value {
    here().overview()
}

/// Whether the account has synced data already: then this computer is added, else it is the first.
#[tauri::command(async)]
pub fn sync_look() -> Result<Value, String> {
    let got = allowed()?.net.call("GET", "/v1/sync", None).map_err(said)?;
    Ok(json!({ "exists": got["vault"].is_string(), "used": got["used"], "limit": got["limit"] }))
}

/// The first computer, or `again` in place of what is on the server: makes a key and gives the recovery code. Nothing is
/// sent before `sync_code_kept`.
#[tauri::command(async)]
pub fn sync_begin(name: String, again: bool) -> Result<String, String> {
    let h = allowed()?;
    let name = need_name(&name)?;
    let old = h.net.call("GET", "/v1/sync", None).map_err(said)?["vault"].as_str().unwrap_or("").to_string();
    if !old.is_empty() && !again {
        return Err("Your account has synced data already. Add this computer to it.".into());
    }
    show_code(What::Start { name, old }, Vault::new()?)
}

/// Another recovery code in place of the last one.
#[tauri::command(async)]
pub fn sync_new_code() -> Result<String, String> {
    let h = allowed()?;
    let st = h.on().ok_or("Sync is off.")?;
    show_code(What::Code, h.vault("")?.filter(|v| v.id == st.vault).ok_or("This computer has no key.")?)
}

/// A lost computer: a new key and a new recovery code. First this computer brings here what the others have, as it sends
/// everything again.
#[tauri::command(async)]
pub fn sync_remove() -> Result<String, String> {
    let h = allowed()?;
    h.on().ok_or("Sync is off.")?;
    let _held = lock(&ROUND);
    loop {
        match h.round() {
            Ok(true) => {}
            Err(f @ (Fault::Offline | Fault::Is("busy" | "stopped" | "replaced" | "gone" | "signed_out"))) => return Err(said(f)),
            _ => break,   // all is here, or the server keeps something back: the lost computer goes all the same
        }
    }
    show_code(What::Remove, Vault::new()?)
}

/// The user kept the code: what waited for it happens.
#[tauri::command(async)]
pub fn sync_code_kept() -> Result<(), String> {
    let h = allowed()?;
    let _held = take_over();
    let p = lock(&WAITING).take().ok_or("Make a new code.")?;
    let done = h.begin(&p).map_err(said);
    if done.is_err() {
        *lock(&WAITING) = Some(p);   // the same code again, once there is a network
    }
    wake(0);
    done
}

#[tauri::command(async)]
pub fn sync_code_cancel() {
    *lock(&WAITING) = None;
}

/// Adds this computer with the recovery code; the answer is the date of the data (ms).
#[tauri::command(async)]
pub fn sync_join(name: String, code: String) -> Result<u64, String> {
    let h = allowed()?;
    let _held = take_over();
    let at = h.join_with_code(&need_name(&name)?, &code).map_err(said)?;
    wake(0);
    Ok(at)
}

/// Starts an exchange: `new` on the computer to add, else on one that has the key.
#[tauri::command(async)]
pub fn sync_pair(new: bool, name: String) -> Result<Value, String> {
    let h = allowed()?;
    let no = EXCHANGE.cancel();
    let (p, name) = if new {
        let name = need_name(&name)?;
        let got = PAIR_SERVER.call("GET", "/v1/sync", None).map_err(said)?;
        (pair::Pairing::ask(&PAIR_SERVER, got["vault"].as_str().ok_or("There is no synced data for your account.")?).map_err(said)?, name)
    } else {
        (pair::Pairing::offer(&h.on().ok_or("Sync is off.")?.vault), name)
    };
    EXCHANGE.start(no, p, name).map_err(said)
}

/// The next look at the other computer; the screen asks every two seconds. An exchange that failed is over.
#[tauri::command(async)]
pub fn sync_pair_look() -> Result<Value, String> {
    EXCHANGE.with(false, |p, _| match p.step(&PAIR_SERVER) {
        Ok(()) | Err(Fault::Offline | Fault::Is("busy")) => Ok(p.view()),
        Err(f) => Err(f),
    }).map_err(said)
}

/// The code that the other computer shows.
#[tauri::command(async)]
pub fn sync_pair_code(code: String) -> Result<Value, String> {
    let h = allowed()?;
    EXCHANGE.with(true, |p, name| {
        if p.view()["new"] == true {
            if let Some((v, n, h_)) = p.take(&code)? {
                let _round = take_over();
                h.take_part(&v, name, n, h_)?;
                wake(0);
                return Ok(json!({ "stage": "done" }));
            }
        } else {
            let st = h.on().ok_or("Sync is off.".to_string())?;
            let v = h.vault("")?.filter(|v| v.id == st.vault).ok_or("This computer has no key.".to_string())?;
            p.give(&PAIR_SERVER, &code, &v, st.n, &st.h)?;
        }
        Ok(p.view())
    }).map_err(said)
}

#[tauri::command(async)]
pub fn sync_pair_cancel() {
    EXCHANGE.cancel();
}

#[tauri::command(async)]
pub fn sync_now() -> Result<Value, String> {
    let h = allowed()?;
    let _held = lock(&ROUND);
    if h.round().unwrap_or(false) {
        wake(5);
    }
    Ok(h.overview())
}

/// Off here. The others go on; without the plan and without a network too.
#[tauri::command(async)]
pub fn sync_off() -> Result<(), String> {
    let h = here();
    let _held = take_over();
    // its name leaves the list of computers when that can be said now
    if let (Some(mut st), Ok(Some(v)), true) = (h.on(), h.vault(""), crate::account::entitled("sync")) {
        if let Ok(mut head) = h.read_head(&v, &mut st) {
            if head.computers.remove(&st.me).is_some() {
                let _ = h.commit(&v, &mut st, head, &[], &[]);
            }
        }
    }
    h.forget()
}

/// Everything goes from the server, and sync is off here. Works after the plan ended too.
#[tauri::command(async)]
pub fn sync_delete() -> Result<(), String> {
    let h = here();
    let _held = take_over();
    h.net.call("DELETE", "/v1/sync", None).map_err(said)?;
    h.forget()
}

/// The window's settings, when it opens and after each change; the answer is what it must change.
#[tauri::command(async)]
pub fn sync_settings(settings: Value) -> Result<serde_json::Map<String, Value>, String> {
    if !crate::account::entitled("sync") { return Ok(Default::default()) }
    here().shown(&settings)
}

/// The runs of the user's other computers; `repo`: only those of a project with the same folder name.
#[tauri::command(async)]
pub fn sync_runs(repo: String) -> Vec<Value> {
    if !crate::account::entitled("sync") { return vec![] }
    let folder = Path::new(&repo).file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut rows: Vec<Value> = here().rows().into_iter().filter(|r| r["project"] == folder.as_str()).collect();
    rows.sort_by(|a, b| b["modified"].as_u64().cmp(&a["modified"].as_u64()));
    rows
}

#[tauri::command(async)]
pub fn sync_run(id: String) -> Result<Value, String> {
    here().run(&id)
}

/// The same runs as rows of the page with all runs and chats (stats.rs `list_sessions`).
pub(crate) fn sessions() -> Vec<Value> {
    if !crate::account::entitled("sync") { return vec![] }
    here().rows().into_iter().map(|r| json!({ "kind": "run", "id": r["id"], "title": if r["title"] == "" { r["name"].clone() } else { r["title"].clone() }, "status": r["status"], "project": r["project"],
        "engine": r["engine"], "updated": r["modified"].as_u64().unwrap_or(0) * 1000, "costUsd": r["costUsd"], "features": r["features"], "done": r["done"], "computer": r["computer"] })).collect()
}
