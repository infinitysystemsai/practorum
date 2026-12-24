// Two computers and a server in memory that keeps the same rules as the real one (practorum-cloud src/sync.ts) and can lie.
use super::items::tests::{skill, tmp};
use super::*;
use crate::keychain::MemKeychain;
use std::collections::HashMap;

#[derive(Default, Clone)]
struct Data {
    vault: Option<String>,
    n: u64,
    head: String,
    recovery: String,
    items: HashMap<String, (String, bool)>,   // data, in a head
    pair: serde_json::Map<String, Value>,
    calls: usize,
    offline: bool,
    full: bool,
    no_head: bool,   // the network goes away before a new head
}

#[derive(Default)]
struct Mem(Mutex<Data>);

impl Mem {
    fn d(&self) -> MutexGuard<'_, Data> { self.0.lock().unwrap() }
    /// A copy, for expressions that look twice.
    fn seen(&self) -> Data { self.d().clone() }
}

impl Net for Mem {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Fault> {
        let d = &mut *self.d();
        d.calls += 1;
        let no = |status, code: &str| Err(fault(status, code, code.to_string()));
        if d.offline || (d.no_head && path == "/v1/sync/head") { return no(0, "") }
        let b = body.cloned().unwrap_or_default();
        let s = |k: &str| b[k].as_str().unwrap_or("").to_string();
        if ["/v1/sync/head", "/v1/sync/recovery"].contains(&path) || method == "PUT" {
            if d.vault != Some(s("vault")) { return no(409, "other_vault") }
        }
        let path = path.split('?').next().unwrap();
        Ok(match (method, path) {
            ("GET", "/v1/sync") => json!({ "vault": d.vault, "n": d.n, "head": d.head, "recovery": d.recovery }),
            ("POST", "/v1/sync/vault") => {
                if d.vault == Some(s("vault")) { return Ok(json!({})) }
                if d.vault.clone().unwrap_or_default() != s("old") { return no(409, "other_vault") }
                *d = Data { vault: Some(s("vault")), recovery: s("recovery"), calls: d.calls, ..Data::default() };
                json!({})
            }
            ("PUT", "/v1/sync/recovery") => { d.recovery = s("recovery"); json!({}) }
            ("POST", "/v1/sync/head") => {
                if b["n"] != d.n + 1 { return no(409, "moved_on") }
                let ids = |k: &str| b[k].as_array().unwrap().iter().map(|i| i.as_str().unwrap().to_string()).collect::<Vec<_>>();
                if ids("add").iter().any(|i| !d.items.contains_key(i)) { return no(409, "missing") }
                for i in ids("drop") { d.items.remove(&i); }
                for i in ids("add") { d.items.get_mut(&i).unwrap().1 = true; }
                (d.n, d.head) = (d.n + 1, s("head"));
                json!({ "n": d.n })
            }
            ("GET", "/v1/sync/pair") => Value::Object(d.pair.clone()),
            ("POST", "/v1/sync/pair") => {
                let slot = s("slot");
                if slot == "commit" { d.pair = Default::default(); d.pair.insert("id".into(), json!(s("id"))); }
                else if d.pair.get(&slot) == Some(&json!(s("value"))) { return Ok(json!({})) }
                else if d.pair["id"] != s("id") || d.pair.contains_key(&slot) { return no(409, "out_of_turn") }
                d.pair.insert(slot, json!(s("value")));
                json!({})
            }
            ("DELETE", "/v1/sync") => { *d = Data { calls: d.calls, ..Data::default() }; Value::Null }
            (m, p) => {
                let id = p.strip_prefix("/v1/sync/item/").unwrap().to_string();
                if m == "GET" { return d.items.get(&id).filter(|i| i.1).map_or_else(|| no(404, "not_found"), |i| Ok(json!({ "data": i.0 }))) }
                if d.full { return no(413, "full") }
                if d.items.get(&id).is_some_and(|i| i.1) { return no(409, "exists") }
                d.items.insert(id, (s("data"), false));
                json!({})
            }
        })
    }
}

/// A computer: its state folder, its `~/.claude` and a project with runs.
struct Pc {
    name: &'static str,
    state: PathBuf,
    claude: PathBuf,
    repo: PathBuf,
    keys: MemKeychain,
}

impl Pc {
    fn new(name: &'static str) -> Pc {
        let root = tmp(name);
        let pc = Pc { name, state: root.join("state"), claude: root.join("claude"), repo: root.join("shop"), keys: MemKeychain::default() };
        for d in [&pc.state, &pc.claude.join("skills"), &pc.repo] { fs::create_dir_all(d).unwrap(); }
        fs::write(pc.state.join("projects.json"), json!({ "projects": [{ "name": "Shop", "repo": pc.repo }] }).to_string()).unwrap();
        pc
    }

    fn at<'a>(&'a self, net: &'a Mem) -> Here<'a> {
        Here { state: self.state.clone(), claude: self.claude.clone(), keys: &self.keys, net, account: "acc".into(), bits: true }
    }

    fn run(&self, name: &str, title: &str) -> PathBuf {
        let space = self.repo.join(".practorum").join(name);
        fs::create_dir_all(space.join("sessions/orch")).unwrap();
        fs::create_dir_all(space.join("documents")).unwrap();
        fs::write(space.join("documents/features.json"), json!({ "brief": title, "features": [{ "id": "f1", "description": "x", "status": "validated" }] }).to_string()).unwrap();
        fs::write(space.join("sessions/orch/records.jsonl"), "{\"ts\":\"2026-12-24T10:00:00Z\",\"event\":\"spawn\"}\n{\"ts\":\"2026-12-24T10:01:00Z\",\"event\":\"usage\",\"cost_usd\":0.5}\n").unwrap();
        use std::io::Write as _;
        fs::OpenOptions::new().create(true).append(true).open(self.state.join("own-runs.txt")).unwrap()
            .write_all(format!("{}\n", space.canonicalize().unwrap().display()).as_bytes()).unwrap();
        space
    }

    fn skill_text(&self, name: &str) -> String {
        fs::read_to_string(self.claude.join("skills").join(name).join("SKILL.md")).unwrap_or_default()
    }
}

/// Starts the account's synced data on `pc`; the recovery code.
fn begin(pc: &Pc, net: &Mem) -> String {
    let p = Waiting { what: What::Start { name: pc.name.into(), old: net.seen().vault.unwrap_or_default() }, vault: Vault::new().unwrap(), code: crate::account::random_bytes().unwrap() };
    pc.at(net).begin(&p).unwrap();
    lock::code_text(&p.code)
}

fn sync(pc: &Pc, net: &Mem) {
    while pc.at(net).round().unwrap() {}
}

fn two() -> (Pc, Pc, Mem, String) {
    let (a, b, net) = (Pc::new("Ann's Mac"), Pc::new("Desk PC"), Mem::default());
    let code = begin(&a, &net);
    sync(&a, &net);
    b.at(&net).join_with_code(b.name, &code).unwrap();
    sync(&b, &net);
    (a, b, net, code)
}

/// Everything the server holds, opened with the key as the app would: (the head, all items).
fn opened(pc: &Pc, net: &Mem) -> (Head, Vec<String>) {
    let h = pc.at(net);
    let v = h.vault("").unwrap().unwrap();
    let head = Head::read(&v.open(&Here::head_item(net.seen().n), &net.seen().head).unwrap()).unwrap();
    let mut all = Vec::new();
    for (kind, list) in [("skill", &head.skills), ("run", &head.runs)] {
        for (name, e) in list.iter().filter(|(_, e)| !e.gone) {
            all.push(String::from_utf8(h.fetch(&v, true, kind, name, e).unwrap()).unwrap());
        }
    }
    let ids = head.skills.iter().flat_map(|(n, e)| Here::ids(&v, "skill", n, e)).chain(head.runs.iter().flat_map(|(n, e)| Here::ids(&v, "run", n, e))).count();
    assert_eq!(ids, net.seen().items.len(), "nothing lies on the server that the head does not name");
    (head, all)
}

#[test]
fn a_change_on_one_computer_arrives_on_the_other_and_nothing_can_be_read_on_the_way() {
    let (a, b, net) = (Pc::new("Ann's Mac"), Pc::new("Desk PC"), Mem::default());
    skill(&a.claude, "hunt", "find SECRETWORD bugs");
    a.run("run-20261224-100000", "Add SECRETWORD login");
    assert!(!a.at(&net).round().unwrap() && net.seen().calls == 0, "off until the user turns it on: no call at all");
    let code = begin(&a, &net);
    assert_eq!(a.at(&net).shown(&json!({ "theme": "dark", "accent": "SECRETWORD", "budgetUsd": 5 })).unwrap().len(), 0);
    sync(&a, &net);
    b.at(&net).join_with_code(b.name, &code).unwrap();
    // the window of the new computer shows its own look first: the synced one wins, as this is no change by the user
    assert!(b.at(&net).shown(&json!({ "theme": "light" })).unwrap().is_empty());
    sync(&b, &net);
    let patch = b.at(&net).shown(&json!({ "theme": "light" })).unwrap();
    assert_eq!(patch["theme"], "dark");
    assert!(!patch.contains_key("budgetUsd"));
    assert_eq!(b.skill_text("hunt"), a.skill_text("hunt"));
    let rows = b.at(&net).rows();
    assert_eq!((rows.len(), rows[0]["title"].as_str(), rows[0]["computer"].as_str(), rows[0]["costUsd"].as_f64()), (1, Some("Add SECRETWORD login"), Some("Ann's Mac"), Some(0.5)));
    let run = b.at(&net).run(rows[0]["id"].as_str().unwrap()).unwrap();
    assert!(run["log"].as_array().unwrap().len() == 2 && run["brief"].as_str().unwrap().contains("SECRETWORD"));
    let raw = { let d = net.d(); format!("{}{}{:?}{:?}", d.head, d.recovery, d.items, d.pair) };
    // no short bare word: random base64 has those now and then
    for word in ["SECRETWORD", "\"hunt", "Ann's", "Desk PC", "\"Shop", "run-2026", "\"theme"] {
        assert!(!raw.contains(word), "{word} can be read on the server");
    }
    assert!(b.at(&net).load().log.iter().any(|e| e["what"] == "skill_new" && e["name"] == "hunt" && e["from"] == "Ann's Mac"), "a new skill is said");
    // back again: b changes a setting and the skill, a gets them
    b.at(&net).shown(&json!({ "theme": "dark" })).unwrap();
    b.at(&net).shown(&json!({ "theme": "system" })).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    skill(&b.claude, "hunt", "two");
    sync(&b, &net);
    sync(&a, &net);
    assert_eq!(a.at(&net).shown(&json!({ "theme": "dark", "accent": "SECRETWORD" })).unwrap()["theme"], "system");
    assert!(a.skill_text("hunt").contains("two"));
    assert_eq!(fs::read_dir(a.state.join("sync/kept")).unwrap().count(), 1, "the one before is kept");
    // nothing new: no new head
    let n = net.d().n;
    sync(&a, &net);
    sync(&b, &net);
    assert_eq!(net.seen().n, n);
}

#[test]
fn when_both_change_the_newer_one_wins_for_each_setting_and_skill() {
    let (a, b, net, _) = two();
    for (pc, first) in [(&a, "dark"), (&b, "dark")] { pc.at(&net).shown(&json!({ "theme": first, "density": "comfortable" })).unwrap(); }
    skill(&a.claude, "hunt", "base");
    sync(&a, &net);
    sync(&b, &net);
    // both away from the network: a changes the theme, then b does; only a changes the density
    a.at(&net).shown(&json!({ "theme": "light", "density": "compact" })).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    b.at(&net).shown(&json!({ "theme": "system", "density": "comfortable" })).unwrap();
    skill(&a.claude, "hunt", "from a");
    std::thread::sleep(Duration::from_millis(20));
    skill(&b.claude, "hunt", "from b");
    sync(&b, &net);
    sync(&a, &net);
    sync(&b, &net);
    assert_eq!(a.at(&net).shown(&json!({ "theme": "light", "density": "compact" })).unwrap(), *json!({ "theme": "system" }).as_object().unwrap());
    assert_eq!(b.at(&net).shown(&json!({ "theme": "system", "density": "comfortable" })).unwrap(), *json!({ "density": "compact" }).as_object().unwrap());
    assert!(a.skill_text("hunt").contains("from b") && b.skill_text("hunt").contains("from b"));
    // a deletion goes over too, and the files are kept
    fs::remove_dir_all(b.claude.join("skills/hunt")).unwrap();
    sync(&b, &net);
    sync(&a, &net);
    assert!(!a.claude.join("skills/hunt").exists());
    assert!(a.at(&net).load().log.iter().any(|e| e["what"] == "skill_gone"));
}

#[test]
fn a_clock_that_is_wrong_does_not_freeze_an_entry() {
    let (a, b, net, _) = two();
    let h = a.at(&net);
    h.shown(&json!({ "theme": "dark" })).unwrap();
    let ahead = Setting { x: json!("light"), t: now_ms() + 86_400_000 * 400, by: h.load().me };
    h.write("settings.json", &Settings { ui: json!({ "theme": "light" }).as_object().unwrap().clone(), set: [("theme".to_string(), ahead)].into() }).unwrap();
    sync(&a, &net);
    sync(&b, &net);
    assert_eq!(b.at(&net).shown(&json!({ "theme": "dark" })).unwrap()["theme"], "light");
    b.at(&net).shown(&json!({ "theme": "light" })).unwrap();
    b.at(&net).shown(&json!({ "theme": "system" })).unwrap();
    sync(&b, &net);
    sync(&a, &net);
    assert_eq!(a.at(&net).shown(&json!({ "theme": "light" })).unwrap()["theme"], "system");
}

/// Every state file the app keeps, and the settings that decide what may run, with a word that must not leave the computer.
#[test]
fn nothing_that_decides_what_may_run_or_that_is_secret_is_ever_sent() {
    const NEVER: &[&str] = &["account.json", "permissions.json", "trusted.json", "trust.json", "sandbox.json", "computer.json", "desk.json", "connectors.json", "providers.json",
        "models.json", "run-secrets.json", "secrets.json", "services.json", "hooks.json", "automations.json", "loops.json", "stop-keys.json", "own-runs-extra.txt", "accessibility-on",
        "policy.json", "devices.json", "worktrees.json", "chat-compact.json", "track-defaults.json", "inbox.json", "organize.json", "telemetry.json", "window.json"];
    let (a, net) = (Pc::new("a"), Mem::default());
    for f in NEVER { fs::write(a.state.join(f), json!({ "x": format!("CANARY {f}") }).to_string()).unwrap(); }
    for d in ["mcp", "chats/c1", "merge", "automations", "tokens"] {
        fs::create_dir_all(a.state.join(d)).unwrap();
        fs::write(a.state.join(d).join("x.json"), "{\"x\":\"CANARY\"}").unwrap();
    }
    for f in ["settings.json", ".credentials.json", "CLAUDE.md", "commands.json"] { fs::write(a.claude.join(f), "CANARY").unwrap(); }
    for f in [".env", "practorum.json", ".mcp.json"] { fs::write(a.repo.join(f), "CANARY").unwrap(); }
    skill(&a.claude, "hunt", "ok");
    fs::write(a.claude.join("skills/hunt/.env"), "CANARY").unwrap();
    skill(&a.claude, "power", "ok");
    fs::write(a.claude.join("skills/power/SKILL.md"), "---\nname: power\nallowed-tools: Bash(CANARY)\n---\nx").unwrap();
    let space = a.run("run-20261224-100000", "Login");
    for f in ["space.json", "run.pid", "secrets.json", "permissions.json", "mcp.json", "env.json"] { fs::write(space.join(f), json!({ "engine": "claude", "token": "CANARY", "sandbox": "CANARY" }).to_string()).unwrap(); }
    a.keys.set("someone", "CANARY").unwrap();
    begin(&a, &net);
    // every setting there is, with a value that says where it came from
    let ts = include_str!("../../../ui/src/lib/settings.ts");
    let body = ts.split_once("export type Settings = {").unwrap().1.split_once("\n}").unwrap().0;
    let mut ui: serde_json::Map<String, Value> = body.split([';', '\n', '{', ' ']).filter_map(|w| w.split_once("?:")).map(|(k, _)| (k.to_string(), json!("CANARY"))).collect();
    ui.retain(|k, _| !items::SETTINGS.iter().any(|(s, _)| s == k));
    assert!(ui.len() > 20 && ui.contains_key("sandbox") && ui.contains_key("allowNotes"));
    ui.insert("theme".into(), json!("dark"));
    ui.insert("notifySound".into(), json!("/Users/ann/CANARY.wav"));   // a setting that syncs, with a value that must not
    a.at(&net).shown(&Value::Object(ui)).unwrap();
    sync(&a, &net);
    let (head, all) = opened(&a, &net);
    assert_eq!((head.settings.keys().collect::<Vec<_>>(), head.skills.keys().collect::<Vec<_>>(), head.runs.len()), (vec![&"theme".to_string()], vec![&"hunt".to_string()], 1));
    let everything = format!("{}{}", serde_json::to_string(&head).unwrap(), all.join("\n"));
    assert!(!everything.contains("CANARY"), "{}", &everything[everything.find("CANARY").unwrap().saturating_sub(200)..]);
    assert!(!everything.contains(a.repo.to_str().unwrap()), "no path of this computer");
    let key = a.at(&net).vault("").unwrap().unwrap();
    assert!(!everything.contains(&key.to_text()));
    let st = a.at(&net).load();
    assert!(st.left.iter().any(|l| l[1] == "power" && l[2] == "tools"), "{:?}", st.left);
}

/// What another computer writes into the head is not believed: only settings of the list are taken, with a value of their kind.
#[test]
fn a_setting_that_decides_what_may_run_is_not_taken_from_another_computer() {
    let (a, b, net, _) = two();
    let (h, mut st) = (b.at(&net), b.at(&net).load());
    let v = h.vault("").unwrap().unwrap();
    let mut head = h.read_head(&v, &mut st).unwrap();
    for (k, x) in [("sandbox", json!(false)), ("mergeApproval", json!("never")), ("allowNotes", json!(["Bash"])), ("model", json!("--dangerously"))] {
        head.settings.insert(k.into(), Setting { x, t: now_ms(), by: st.me.clone() });
    }
    head.skills.insert("../../x".into(), Entry { t: 5, by: st.me.clone(), of: 1, ..Entry::default() });
    head.runs.insert(format!("{}/../../../x", st.me), Entry { t: 5, by: st.me.clone(), of: 1, ..Entry::default() });
    h.commit(&v, &mut st, head, &[], &[]).unwrap();
    sync(&a, &net);
    assert!(a.at(&net).shown(&json!({ "theme": "dark" })).unwrap().is_empty());
    let kept = fs::read_to_string(a.state.join("sync/settings.json")).unwrap();
    assert!(!kept.contains("sandbox") && !kept.contains("dangerously"), "{kept}");
}

#[test]
fn a_run_from_another_computer_is_never_a_run_of_this_app() {
    let (a, b, net, _) = two();
    a.run("run-20261224-100000", "Login");
    sync(&a, &net);
    sync(&b, &net);
    let id = b.at(&net).rows()[0]["id"].as_str().unwrap().to_string();
    let file = b.at(&net).run_file(&id);
    let folder = file.with_extension("");
    assert!(file.is_file() && !folder.exists());
    let run = b.at(&net).run(&id).unwrap();
    assert!(run.get("space").is_none() && !run.to_string().contains(a.repo.to_str().unwrap()), "no folder that a button could use");
    // every way to a run of the app: the lists, and the checks before resume, approve, merge or a read
    assert!(crate::list_runs_in(&b.state, b.repo.to_str().unwrap()).is_empty());
    assert!(crate::all_runs(b.repo.to_str().unwrap()).is_empty() && crate::all_runs(b.state.join("sync").to_str().unwrap()).is_empty());
    for p in [&file, &folder, file.parent().unwrap(), &b.state.join("sync/runs"), &b.state.join("sync")] {
        let p = p.to_str().unwrap();
        assert!(!crate::valid_space(p) && crate::own_run_in(&b.state, p).is_err(), "{p}");
        assert!(crate::permissions::known_in(&b.state, &b.state.join("chats"), p).is_err(), "{p}");
        assert!(crate::read_run(p.into(), None, None).is_err(), "{p}");
    }
    for bad in ["", "../state", "run-20261224-100000", &format!("{id}/x"), &id.replace('/', "/../")] {
        assert!(b.at(&net).run(bad).is_err(), "{bad}");
    }
    // it goes when it goes there
    fs::remove_dir_all(a.repo.join(".practorum")).unwrap();
    sync(&a, &net);
    sync(&b, &net);
    assert!(b.at(&net).rows().is_empty() && !file.exists());
}

#[test]
fn a_server_that_swaps_or_changes_items_or_gives_an_old_state_is_found_out() {
    let (a, b, net, _) = two();
    let same = "x".repeat(40);
    skill(&a.claude, "aaaa", &same);
    skill(&a.claude, "bbbb", &same);
    let before = net.d().clone();
    sync(&a, &net);
    let good = net.d().clone();
    let bad = |what: &str, f: &dyn Fn(&mut Data)| {
        f(&mut net.d());
        let got = b.at(&net).round();
        assert!(matches!(got, Err(Fault::Is("changed" | "old"))), "{what}: {got:?}");
        assert!(!b.at(&net).overview()["problem"].as_str().unwrap().is_empty());
        assert!(!b.claude.join("skills/aaaa").exists() || !b.claude.join("skills/bbbb").exists(), "{what}");
        for s in ["aaaa", "bbbb"] { let _ = fs::remove_dir_all(b.claude.join("skills").join(s)); }
        let calls = net.d().calls;
        *net.d() = Data { calls, ..good.clone() };
        let _ = fs::remove_dir_all(b.state.join("sync"));
        let (v, st) = (a.at(&net).vault("").unwrap().unwrap(), a.at(&net).load());
        b.at(&net).take_part(&v, b.name, st.n - 1, lock::hash(before.head.as_bytes())).unwrap();
    };
    // b knows the head before; the server now lies about the new one
    let ids: Vec<String> = good.items.keys().cloned().collect();
    bad("two swapped", &|d| { let (x, y) = (d.items[&ids[0]].clone(), d.items[&ids[1]].clone()); d.items.insert(ids[0].clone(), y); d.items.insert(ids[1].clone(), x); });
    bad("one byte", &|d| { let i = d.items.get_mut(&ids[0]).unwrap(); let c = if i.0.as_bytes()[60] == b'A' { "B" } else { "A" }; i.0.replace_range(60..61, c); });
    bad("one missing", &|d| { d.items.remove(&ids[0]); });
    bad("the head under a new number", &|d| d.n += 1);
    bad("an old head under the new number", &|d| d.head = before.head.clone());
    bad("a recovery text as head", &|d| d.head = d.recovery.clone());
    // the honest state still works, and then going back is refused, by number and by content
    sync(&b, &net);
    assert!(b.skill_text("aaaa").contains(&same) && b.skill_text("bbbb").contains(&same));
    let now = net.d().clone();
    *net.d() = before.clone();
    assert_eq!(b.at(&net).round(), Err(Fault::Is("old")));
    assert!(b.claude.join("skills/aaaa").exists(), "an old state deletes nothing");
    // another history with the same number
    *net.d() = before;
    a.at(&net).shown(&json!({ "theme": "dark" })).unwrap();
    let mut st = State { n: net.seen().n, h: lock::hash(net.seen().head.as_bytes()), ..a.at(&net).load() };
    let v = a.at(&net).vault("").unwrap().unwrap();
    let old = Head::read(&v.open(&Here::head_item(st.n), &net.d().head).unwrap()).unwrap();
    while net.seen().n < now.n + 1 { a.at(&net).commit(&v, &mut st, old.clone(), &[], &[]).unwrap(); }
    assert_eq!(b.at(&net).round(), Err(Fault::Is("old")));
    // an older version in place of a newer one, under the newer one's id
    *net.d() = now.clone();
    let h = a.at(&net);
    let mut st = b.at(&net).load();
    let mut head = b.at(&net).read_head(&v, &mut st).unwrap();
    let mut add = vec![];
    let e = h.send(&v, "skill", "aaaa", now_ms(), &st.me, b"new", &mut add).unwrap();
    let old = now.items[&Here::ids(&v, "skill", "aaaa", &head.skills["aaaa"])[0]].clone();
    head.skills.insert("aaaa".into(), e);
    h.commit(&v, &mut st, head, &add, &[]).unwrap();
    net.d().items.insert(add[0].clone(), old);
    assert_eq!(b.at(&net).round(), Err(Fault::Is("changed")));
}

#[test]
fn a_lost_computer_reads_nothing_after_the_new_key_and_the_rest_goes_up_again() {
    let (a, b, net, code) = two();
    skill(&a.claude, "hunt", "one");
    a.run("run-20261224-100000", "On a");
    b.run("run-20261224-110000", "On b");
    a.at(&net).shown(&json!({ "theme": "dark" })).unwrap();
    for pc in [&a, &b, &a] { sync(pc, &net); }
    let old = a.at(&net).vault("").unwrap().unwrap();
    // b is lost
    let p = Waiting { what: What::Remove, vault: Vault::new().unwrap(), code: crate::account::random_bytes().unwrap() };
    a.at(&net).begin(&p).unwrap();
    sync(&a, &net);
    let new = a.at(&net).vault("").unwrap().unwrap();
    assert!(new.key != old.key && a.keys.get("acc/next").unwrap().is_none());
    let (head, all) = opened(&a, &net);
    assert_eq!((head.computers.len(), head.settings.len(), head.skills.len(), head.runs.len(), all.len()), (1, 1, 1, 2, 3), "b's run is there again too");
    assert_eq!(b.at(&net).round(), Err(Fault::Is("replaced")));
    assert!(old.open(&Here::head_item(net.seen().n), &net.seen().head).is_none());
    assert!(b.at(&net).join_with_code("b", &code).is_err(), "the old recovery code opens nothing");
    // the computer is found: added again with the new code, its own run is its own again
    b.at(&net).join_with_code("b", &lock::code_text(&p.code)).unwrap();
    sync(&b, &net);
    assert_eq!(b.at(&net).rows().len(), 1);
}

#[test]
fn a_new_key_whose_answer_was_lost_is_taken_up_by_the_next_round() {
    let (a, _, net, _) = two();
    skill(&a.claude, "hunt", "one");
    sync(&a, &net);
    let (v, st) = (Vault::new().unwrap(), a.at(&net).load());
    // the server has it, the app ended before it knew
    a.keys.set("acc/next", &v.to_text()).unwrap();
    net.call("POST", "/v1/sync/vault", Some(&json!({ "vault": v.id, "old": st.vault, "recovery": "x" }))).unwrap();
    sync(&a, &net);
    assert_eq!(a.at(&net).load().vault, v.id);
    assert_eq!(opened(&a, &net).0.skills.len(), 1);
    // the user presses the button again: it has happened, nothing starts over
    let n = a.at(&net).load().n;
    a.at(&net).begin(&Waiting { what: What::Remove, vault: v, code: [3; 20] }).unwrap();
    assert!(n > 0 && a.at(&net).load().n == n && !a.at(&net).load().reseed);
}

#[test]
fn a_computer_that_joins_takes_the_settings_and_the_newer_of_two_skills() {
    let (a, b, net) = (Pc::new("a"), Pc::new("b"), Mem::default());
    skill(&b.claude, "both", "older on b");
    skill(&b.claude, "mine", "only b");
    std::thread::sleep(Duration::from_millis(20));
    skill(&a.claude, "both", "newer on a");
    let code = begin(&a, &net);
    sync(&a, &net);
    assert_eq!(b.at(&net).join_with_code("b", "0000-0000-0000-0000-0000-0000-0000-0000").unwrap_err().word(), "This code does not open the synced data. A newer code or a new key may have taken its place.");
    assert!(b.at(&net).on().is_none(), "a wrong code changes nothing here");
    b.at(&net).join_with_code("b", &code).unwrap();
    sync(&b, &net);
    sync(&a, &net);
    assert!(b.skill_text("both").contains("newer on a") && a.skill_text("mine").contains("only b"));
    let kept: Vec<_> = fs::read_dir(b.state.join("sync/kept")).unwrap().flatten().collect();
    assert!(kept.len() == 1 && fs::read_to_string(kept[0].path().join("SKILL.md")).unwrap().contains("older on b"));
}

#[test]
fn many_deletions_at_once_or_no_project_list_are_not_taken_for_deletions() {
    let (a, b, net, _) = two();
    for s in ["one", "two"] { skill(&a.claude, s, "x"); }
    a.run("run-20261224-100000", "Login");
    sync(&a, &net);
    sync(&b, &net);
    fs::remove_dir_all(a.claude.join("skills")).unwrap();
    fs::remove_file(a.state.join("projects.json")).unwrap();
    sync(&a, &net);
    sync(&b, &net);
    assert!(a.claude.join("skills/one").exists() && b.claude.join("skills/two").exists() && b.at(&net).rows().len() == 1);
}

#[test]
fn a_full_account_and_no_network_lose_nothing() {
    let (a, b, net, _) = two();
    a.run("run-20261224-100000", "Login");
    net.d().full = true;
    a.at(&net).shown(&json!({ "theme": "dark" })).unwrap();
    assert_eq!(a.at(&net).round(), Err(Fault::Is("full")));
    sync(&b, &net);
    assert_eq!(b.at(&net).shown(&json!({ "theme": "light" })).unwrap()["theme"], "dark", "what needs no room goes on");
    net.d().full = false;
    sync(&a, &net);
    sync(&b, &net);
    assert_eq!(b.at(&net).rows().len(), 1);
    net.d().offline = true;
    let log = a.at(&net).load().log.len();
    assert_eq!(a.at(&net).round(), Err(Fault::Offline));
    assert_eq!(a.at(&net).load().log.len(), log, "no network is not an event");
}

#[test]
fn a_change_whose_commit_did_not_get_through_goes_up_the_next_time() {
    let (a, b, net, _) = two();
    skill(&a.claude, "hunt", "one");
    sync(&a, &net);
    std::thread::sleep(Duration::from_millis(5));
    skill(&a.claude, "hunt", "two");
    a.run("run-20261224-100000", "Login");
    net.d().no_head = true;
    assert_eq!(a.at(&net).round(), Err(Fault::Offline));
    net.d().no_head = false;
    sync(&a, &net);
    sync(&b, &net);
    assert!(b.skill_text("hunt").contains("two") && b.at(&net).rows().len() == 1);
}

#[test]
fn many_runs_of_a_found_computer_go_into_the_new_vault_over_several_rounds() {
    let (a, b, net, _) = two();
    for i in 0..PER_ROUND + 5 { b.run(&format!("run-20261224-{i:06}"), "x"); }
    sync(&b, &net);
    sync(&a, &net);
    let p = Waiting { what: What::Remove, vault: Vault::new().unwrap(), code: [3; 20] };
    a.at(&net).begin(&p).unwrap();
    assert!(a.at(&net).round().unwrap(), "more to do");
    assert_eq!((net.seen().items.len(), a.at(&net).rows().len()), (PER_ROUND, PER_ROUND + 5), "nothing is dropped here in the middle");
    net.d().full = true;
    assert_eq!(a.at(&net).round(), Err(Fault::Is("full")));
    assert_eq!(a.at(&net).rows().len(), PER_ROUND + 5);
    net.d().full = false;
    sync(&a, &net);
    assert_eq!(opened(&a, &net).0.runs.len(), PER_ROUND + 5);
}

/// The app ends between the two renames of an update: `at` is the moment before the second one, or after it.
#[test]
fn an_update_that_broke_off_deletes_no_skill_and_no_hidden_file() {
    for second in [false, true] {
        let (a, b, net, _) = two();
        skill(&a.claude, "hunt", "one");
        sync(&a, &net);
        sync(&b, &net);
        fs::write(b.claude.join("skills/hunt/.env"), "TOKEN=1").unwrap();
        std::thread::sleep(Duration::from_millis(5));
        skill(&a.claude, "hunt", "two");
        sync(&a, &net);
        // as write_skill leaves it
        let (at, to) = (b.claude.join("skills/hunt"), b.state.join("sync/kept/hunt-1"));
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::rename(&at, &to).unwrap();
        if second { skill(&b.claude, "hunt", "two"); }
        let mut st = b.at(&net).load();
        st.writing = Some(("hunt".into(), to));
        b.at(&net).save(&st).unwrap();
        sync(&b, &net);
        sync(&a, &net);
        assert!(a.skill_text("hunt").contains("two") && b.skill_text("hunt").contains("two"), "{second}");
        assert!(at.join(".env").exists(), "{second}");
        assert!(b.at(&net).load().writing.is_none());
    }
}

#[test]
fn an_update_is_written_down_first_and_one_that_fails_changes_nothing() {
    let (a, b, net, _) = two();
    let h = b.at(&net);
    let mut st = h.load();
    assert!(h.replacing(&mut st, "hunt", |to| { assert_eq!(h.load().writing, Some(("hunt".into(), to.into()))); Ok(()) }).unwrap());
    skill(&a.claude, "hunt", "one");
    sync(&a, &net);
    // the write fails for good: a file is in the way of kept/
    fs::write(b.state.join("sync/kept"), "").unwrap();
    skill(&b.claude, "hunt", "older");
    let old = SystemTime::now() - Duration::from_secs(3600);
    for f in ["SKILL.md", "scripts/run.sh"] { fs::File::options().write(true).open(b.claude.join("skills/hunt").join(f)).unwrap().set_modified(old).unwrap(); }
    b.at(&net).round().unwrap();
    assert!(b.skill_text("hunt").contains("older"), "what could not be kept is not replaced");
    let kept = b.at(&net).load();
    assert!(kept.writing.is_none() && kept.left.iter().any(|l| l[1] == "hunt" && l[2] == "place"), "{:?}", kept.left);
    sync(&a, &net);
    assert!(a.skill_text("hunt").contains("one"));
}

#[test]
fn a_write_that_took_the_old_skill_away_and_failed_brings_it_back_or_forgets_it() {
    let (a, b, net, _) = two();
    skill(&a.claude, "hunt", "one");
    sync(&a, &net);
    sync(&b, &net);
    let h = b.at(&net);
    let (mut st, root) = (h.load(), b.claude.join("skills"));
    let gone = |to: &Path| { fs::create_dir_all(to.parent().unwrap()).unwrap(); fs::rename(root.join("hunt"), to).unwrap(); };
    assert!(!h.replacing(&mut st, "hunt", |to| { gone(to); Err("no".into()) }).unwrap());
    assert!(b.skill_text("hunt").contains("one") && st.skills.contains_key("hunt"));
    // nor can it come back: a file is where the skills folder was
    assert!(!h.replacing(&mut st, "hunt", |to| { gone(to); fs::remove_dir_all(&root).unwrap(); fs::write(&root, "").unwrap(); Err("no".into()) }).unwrap());
    h.save(&st).unwrap();
    fs::remove_file(&root).unwrap();
    fs::create_dir(&root).unwrap();
    sync(&b, &net);
    sync(&a, &net);
    assert!(a.skill_text("hunt").contains("one") && b.skill_text("hunt").contains("one"));
}

#[cfg(unix)]
#[test]
fn a_skills_folder_that_is_a_link_elsewhere_leaves_skills_out_and_the_rest_goes_on() {
    let (a, b, net, _) = two();
    skill(&a.claude, "hunt", "one");
    a.run("run-20261224-100000", "Login");
    sync(&a, &net);
    let other = tmp("dotfiles");
    fs::remove_dir_all(b.claude.join("skills")).unwrap();
    std::os::unix::fs::symlink(&other, b.claude.join("skills")).unwrap();
    sync(&b, &net);
    assert_eq!(b.at(&net).rows().len(), 1);
    assert!(b.at(&net).load().left.iter().any(|l| l[1] == "hunt" && l[2] == "place"));
    assert_eq!(fs::read_dir(&other).unwrap().count(), 0, "nothing is written where the link leads");
    let calls = |pc: &Pc| { let before = net.seen().calls; sync(pc, &net); net.seen().calls - before };
    assert_eq!(calls(&b), calls(&a), "and the skill does not come down in each round for nothing");
    sync(&a, &net);
    assert!(a.skill_text("hunt").contains("one"), "and nothing counts as deleted");
}

#[test]
fn a_false_other_vault_does_not_touch_the_key() {
    let (a, _, net, _) = two();
    let (old, next) = (a.at(&net).vault("").unwrap().unwrap(), Vault::new().unwrap());
    a.keys.set("acc/next", &next.to_text()).unwrap();   // from a new key that the server never took
    let real = net.d().vault.replace("another".into());
    assert_eq!(a.at(&net).round(), Err(Fault::Is("replaced")));
    // nor another vault that is still empty
    let n = std::mem::replace(&mut net.d().n, 0);
    assert_eq!(a.at(&net).round(), Err(Fault::Is("replaced")));
    assert!(a.at(&net).vault("").unwrap().unwrap() == old);
    net.d().n = n;
    // the server knows the next id, but has not one head that the next key opens
    net.d().vault = Some(next.id.clone());
    assert_eq!(a.at(&net).round(), Err(Fault::Is("replaced")));
    assert!(a.at(&net).vault("").unwrap().unwrap() == old && a.at(&net).load().vault == old.id);
    net.d().vault = real;
    sync(&a, &net);
}

#[test]
fn another_app_on_the_same_state_folder_waits_and_is_no_copied_computer() {
    let (a, _, net, _) = two();
    let me = a.at(&net).load().me;
    let other = fs::File::create(a.state.join("sync/round.lock")).unwrap();
    other.lock().unwrap();
    assert_eq!(a.at(&net).round(), Err(Fault::Is("busy")));
    other.unlock().unwrap();
    for _ in 0..5 {
        a.at(&net).shown(&json!({ "theme": "dark" })).unwrap();
        std::thread::scope(|s| for _ in 0..4 { s.spawn(|| a.at(&net).round()); });
    }
    sync(&a, &net);
    assert_eq!(a.at(&net).load().me, me);
}

#[test]
fn the_lock_goes_although_a_program_that_was_just_started_still_has_the_file() {
    let file = std::env::temp_dir().join(format!("sync-lock-{}", std::process::id()));
    let one = Alone::take(&file).unwrap().unwrap();
    let inherited = one.0.try_clone().unwrap();
    assert!(Alone::take(&file).unwrap().is_none());
    drop(one);
    assert!(Alone::take(&file).unwrap().is_some());
    drop(inherited);
    fs::remove_file(file).unwrap();
}

#[test]
fn a_copied_computer_becomes_its_own_and_neither_deletes_the_runs_of_the_other() {
    let (a, copy, net, _) = two();
    let login = a.run("run-20261224-100000", "On the first");
    sync(&a, &net);
    // the disk of a, on another machine: the same state and key, with other runs
    let _ = fs::remove_dir_all(copy.state.join("sync"));
    fs::create_dir_all(copy.state.join("sync")).unwrap();
    for f in ["state.json", "head.json", "settings.json"] { fs::copy(a.state.join("sync").join(f), copy.state.join("sync").join(f)).unwrap(); }
    copy.keys.set("acc", &a.keys.get("acc").unwrap().unwrap()).unwrap();
    copy.run("run-20261224-110000", "On the copy");
    for _ in 0..3 { sync(&copy, &net); sync(&a, &net); }
    assert_ne!(copy.at(&net).load().me, a.at(&net).load().me);
    let titles = |pc: &Pc| pc.at(&net).rows().iter().map(|r| r["title"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(titles(&a).contains(&"On the copy".into()) && titles(&copy).contains(&"On the first".into()), "{:?} {:?}", titles(&a), titles(&copy));
    assert!(login.exists());
    let n = net.seen().n;
    for _ in 0..2 { sync(&copy, &net); sync(&a, &net); }
    assert_eq!(net.seen().n, n, "and they come to rest");
}

#[test]
fn a_computer_stays_itself_when_an_answer_is_lost_or_sync_was_off() {
    let (a, _, net, code) = two();
    let me = a.at(&net).load().me;
    // the server took the head, the app never heard it
    let before = (fs::read(a.state.join("sync/state.json")).unwrap(), fs::read(a.state.join("sync/head.json")).unwrap());
    skill(&a.claude, "hunt", "one");
    sync(&a, &net);
    let sent = a.at(&net).load().tag;
    fs::write(a.state.join("sync/state.json"), before.0).unwrap();
    fs::write(a.state.join("sync/head.json"), before.1).unwrap();
    let mut st = a.at(&net).load();
    st.tag_next = sent;   // saved before the call
    a.at(&net).save(&st).unwrap();
    sync(&a, &net);
    assert_eq!(a.at(&net).load().me, me);
    a.at(&net).forget().unwrap();
    a.at(&net).join_with_code("a", &code).unwrap();
    sync(&a, &net);
    assert_eq!(a.at(&net).load().me, me);
}

#[test]
fn a_run_goes_up_again_also_when_its_log_is_larger_than_what_syncs() {
    let (a, b, net, _) = two();
    let log = a.run("run-20261224-100000", "Long").join("sessions/orch/records.jsonl");
    let more = |n: usize, word: &str| {
        use std::io::Write as _;
        let mut f = fs::OpenOptions::new().append(true).open(&log).unwrap();
        for _ in 0..n { writeln!(f, "{}", json!({ "ts": "2026-12-24T10:02:00Z", "event": "message", "text": word.repeat(500) })).unwrap(); }
    };
    more(600, "0123456789");
    sync(&a, &net);
    more(3, "THE END ");
    sync(&a, &net);
    sync(&b, &net);
    let id = b.at(&net).rows()[0]["id"].as_str().unwrap().to_string();
    assert!(b.at(&net).run(&id).unwrap().to_string().contains("THE END"));
}

#[cfg(unix)]
#[test]
fn a_system_without_the_bit_for_programs_does_not_take_it_away() {
    let (a, b, net, code) = two();
    let run = |pc: &Pc| pc.claude.join("skills/hunt/scripts/run.sh");
    let can = |pc: &Pc| std::os::unix::fs::PermissionsExt::mode(&fs::metadata(run(pc)).unwrap().permissions()) & 0o111 != 0;
    let set = |pc: &Pc, on: bool| fs::set_permissions(run(pc), std::os::unix::fs::PermissionsExt::from_mode(if on { 0o755 } else { 0o644 })).unwrap();
    let windows = || Here { bits: false, ..b.at(&net) };
    skill(&a.claude, "hunt", "one");
    set(&a, true);
    sync(&a, &net);
    windows().round().unwrap();
    for (joins, text) in [(false, "two"), (true, "three")] {
        std::thread::sleep(Duration::from_millis(5));
        fs::remove_dir_all(b.claude.join("skills/hunt")).unwrap();
        skill(&b.claude, "hunt", text);   // changed there, where no file has the bit
        if joins {
            windows().forget().unwrap();
            windows().join_with_code("b", &code).unwrap();
        }
        assert!(!can(&b));
        windows().round().unwrap();
        sync(&a, &net);
        assert!(a.skill_text("hunt").contains(text) && can(&a), "{text}");
    }
}

#[test]
fn joining_with_the_recovery_code_says_how_old_the_data_is() {
    let (a, _, net, code) = two();
    let old = net.seen();
    let then = opened(&a, &net).0.computers.values().map(|c| c.seen).max().unwrap();
    std::thread::sleep(Duration::from_millis(20));
    skill(&a.claude, "hunt", "one");
    sync(&a, &net);
    // a server that keeps the news back cannot be refused, but the date shows it
    *net.d() = old;
    let c = Pc::new("c");
    let at = c.at(&net).join_with_code("c", &code).unwrap();
    assert_eq!(at, then);
    assert!(c.at(&net).load().log.iter().any(|e| e["what"] == "joined" && e["name"] == at.to_string()));
    // what does not open leaves nothing on
    net.d().head = "AAAA".into();
    let d = Pc::new("d");
    assert!(d.at(&net).join_with_code("d", &code).is_err() && d.at(&net).on().is_none() && d.keys.0.lock().unwrap().is_empty());
}

#[test]
fn off_forgets_the_key_and_the_others_runs_and_another_account_sees_nothing() {
    let (a, b, net, _) = two();
    a.run("run-20261224-100000", "Login");
    sync(&a, &net);
    sync(&b, &net);
    let other = Here { account: "someone else".into(), ..b.at(&net) };
    assert!(other.on().is_none() && other.rows().is_empty() && other.overview()["on"] == false && other.shown(&json!({ "theme": "dark" })).unwrap().is_empty());
    let calls = net.d().calls;
    assert!(!other.round().unwrap() && net.seen().calls == calls);
    b.at(&net).forget().unwrap();
    assert!(b.keys.0.lock().unwrap().is_empty() && b.at(&net).rows().is_empty() && !b.state.join("sync/runs").exists() && !b.state.join("sync/head.json").exists());
    assert!(!b.at(&net).round().unwrap());
}

// ---------- giving the key to another computer ----------

fn code(p: &pair::Pairing) -> String {
    let v = p.view();
    assert_eq!(v["stage"], "show", "{v}");
    v["code"].as_str().unwrap().to_string()
}

/// Both sides up to the first code, over two views of the mailbox (one server that is honest has the same twice).
fn meet(to_new: &Mem, to_old: &Mem, id: &str, between: &dyn Fn()) -> (pair::Pairing, pair::Pairing) {
    let mut new = pair::Pairing::ask(to_new, id).unwrap();
    let mut old = pair::Pairing::offer(id);
    between();
    old.step(to_old).unwrap();
    between();
    new.step(to_new).unwrap();
    between();
    old.step(to_old).unwrap();
    (new, old)
}

#[test]
fn a_computer_is_added_with_two_codes() {
    let (net, v) = (Mem::default(), Vault::new().unwrap());
    let (mut new, mut old) = meet(&net, &net, &v.id, &|| {});
    assert_eq!(old.view()["stage"], "type");
    assert!(old.view()["code"].is_null(), "it does not show what has to be read on the other one");
    assert_eq!(old.give(&net, "12", &v, 7, "hh").unwrap(), pair::Typed::Again);
    assert!(!net.seen().pair.contains_key("key"), "nothing goes out before the right code");
    let first = code(&new);
    assert_eq!(old.give(&net, &format!("{} {}", &first[..3], &first[3..]), &v, 7, "hh").unwrap(), pair::Typed::Sent);
    new.step(&net).unwrap();
    assert_eq!(new.view()["stage"], "type");
    assert!(new.take("000").unwrap().is_none());
    let (got, n, h) = new.take(&code(&old)).unwrap().unwrap();
    assert!(got == v && n == 7 && h == "hh");
    let raw = Value::Object(net.d().pair.clone()).to_string();
    assert!(!raw.contains(v.to_text().split_once('.').unwrap().1) && !raw.contains(&first));
}

#[test]
fn a_key_whose_answer_got_lost_is_sent_again() {
    /// The server takes the call, and its answer does not arrive.
    struct Lost<'a>(&'a Mem);
    impl Net for Lost<'_> {
        fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Fault> {
            self.0.call(method, path, body).and_then(|_| Err(fault(0, "", String::new())))
        }
    }
    let (net, v) = (Mem::default(), Vault::new().unwrap());
    let (mut new, mut old) = meet(&net, &net, &v.id, &|| {});
    let first = code(&new);
    assert!(old.give(&Lost(&net), &first, &v, 7, "hh").is_err());
    assert!(net.seen().pair.contains_key("key"));
    assert_eq!(old.give(&net, &first, &v, 7, "hh").unwrap(), pair::Typed::Sent);
    new.step(&net).unwrap();
    assert!(new.take(&code(&old)).unwrap().unwrap().0 == v);
}

#[test]
fn three_wrong_codes_end_the_try_and_send_nothing() {
    let (net, v) = (Mem::default(), Vault::new().unwrap());
    let (new, mut old) = meet(&net, &net, &v.id, &|| {});
    let wrong = if code(&new) == "111111" { "222222" } else { "111111" };
    for _ in 0..2 { assert_eq!(old.give(&net, wrong, &v, 1, "").unwrap(), pair::Typed::Again); }
    assert!(old.give(&net, wrong, &v, 1, "").is_err());
    assert!(!net.seen().pair.contains_key("key"));
}

#[test]
fn a_server_in_the_middle_makes_the_codes_differ() {
    let v = Vault::new().unwrap();
    let (n, o) = (Mem::default(), Mem::default());   // what the server says to the new computer, and to the one with the key
    // the server plays the old computer to the new one and a new computer to the old one
    let mut fake_old = pair::Pairing::offer(&v.id);
    let mut fake_new = pair::Pairing::ask(&o, &v.id).unwrap();
    let mut new = pair::Pairing::ask(&n, &v.id).unwrap();
    let mut old = pair::Pairing::offer(&v.id);
    fake_old.step(&n).unwrap();
    new.step(&n).unwrap();
    fake_old.step(&n).unwrap();
    old.step(&o).unwrap();
    fake_new.step(&o).unwrap();
    old.step(&o).unwrap();
    assert_ne!(code(&new), code(&fake_new));
    // the person types what the new computer shows: the key stays
    assert_eq!(old.give(&o, &code(&new), &v, 1, "").unwrap(), pair::Typed::Again);
    assert!(!o.seen().pair.contains_key("key"));
    // and a key made up by the server is not taken: the first code it can make itself, the second one the person never sees
    let made_up = Vault { id: v.id.clone(), key: [1; 32] };
    fake_old.give(&n, &code(&new), &made_up, 1, "").unwrap();
    new.step(&n).unwrap();
    assert!(new.take("123456").map_or(true, |got| got.is_none()) || code(&fake_old) == "123456");
}

#[test]
fn a_changed_message_or_another_vault_ends_in_different_codes_or_an_error() {
    let v = Vault::new().unwrap();
    // the reveal is not what was committed to
    let net = Mem::default();
    let mut new = pair::Pairing::ask(&net, &v.id).unwrap();
    let mut old = pair::Pairing::offer(&v.id);
    old.step(&net).unwrap();
    new.step(&net).unwrap();
    let answer = net.d().pair["answer"].clone();
    net.d().pair.insert("reveal".into(), answer);
    assert!(old.step(&net).is_err());
    // the server names another vault to the new computer
    let net = Mem::default();
    let mut new = pair::Pairing::ask(&net, &Vault::new().unwrap().id).unwrap();
    let mut old = pair::Pairing::offer(&v.id);
    for _ in 0..2 { old.step(&net).unwrap(); new.step(&net).unwrap(); }
    assert_eq!(old.give(&net, &code(&new), &v, 1, "").unwrap(), pair::Typed::Again);
    // a message that got lost is sent again
    let net = Mem::default();
    let mut new = pair::Pairing::ask(&net, &v.id).unwrap();
    let mut old = pair::Pairing::offer(&v.id);
    old.step(&net).unwrap();
    net.d().pair.remove("answer");
    old.step(&net).unwrap();
    new.step(&net).unwrap();
    net.d().pair.remove("reveal");
    new.step(&net).unwrap();
    old.step(&net).unwrap();
    assert_eq!(old.give(&net, &code(&new), &v, 1, "").unwrap(), pair::Typed::Sent);
}

// ---------- against a real server ----------

/// The server over HTTP, with a session; `lie` changes its answers on the way back.
struct Http {
    token: String,
    lie: Mutex<Option<Box<dyn Fn(&str, Value) -> Value + Send>>>,
}

impl Net for Http {
    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Fault> {
        let got = crate::account::send(&crate::account::api_base().unwrap(), method, path, Some(&self.token), body, Duration::from_secs(60)).map_err(|(s, c, m)| fault(s, &c, m))?;
        Ok(match &*self.lie.lock().unwrap() { Some(lie) => lie(path, got), None => got })
    }
}

/// Two state folders against practorum-cloud under `wrangler dev`. PRACTORUM_API: its address; PRACTORUM_SYNC_TRY: four app
/// sessions with the entitlement, the last one of another account.
#[test]
#[ignore = "needs a local server"]
fn two_state_folders_and_a_real_server() {
    let tokens: Vec<Http> = std::env::var("PRACTORUM_SYNC_TRY").unwrap().split(',').map(|t| Http { token: t.into(), lie: Mutex::new(None) }).collect();
    let [na, nb, nc, other] = &tokens[..] else { panic!("four tokens") };
    let (a, b) = (Pc::new("Ann's Mac"), Pc::new("Desk PC"));
    let at = |pc: &'static Pc, net: &'static Http| Here { state: pc.state.clone(), claude: pc.claude.clone(), keys: &pc.keys, net, account: "acc".into(), bits: true };
    let leak = |pc: Pc| -> &'static Pc { Box::leak(Box::new(pc)) };
    let net = |n: &Http| -> &'static Http { Box::leak(Box::new(Http { token: n.token.clone(), lie: Mutex::new(None) })) };
    let (a, b, na, nb, nc, other) = (leak(a), leak(b), net(na), net(nb), net(nc), net(other));
    let (ha, hb) = (at(a, na), at(b, nb));
    let go = |h: &Here| while h.round().unwrap() {};
    ha.net.call("DELETE", "/v1/sync", None).unwrap();

    let p = Waiting { what: What::Start { name: a.name.into(), old: String::new() }, vault: Vault::new().unwrap(), code: crate::account::random_bytes().unwrap() };
    ha.begin(&p).unwrap();
    ha.begin(&p).unwrap();   // twice, as after a lost answer
    ha.shown(&json!({ "theme": "dark" })).unwrap();
    skill(&a.claude, "hunt", "one");
    let space = a.run("run-20261224-100000", "Add login");
    // a long run: more than one part
    let line = json!({ "ts": "2026-12-24T10:02:00Z", "event": "message", "text": "x".repeat(4000) }).to_string();
    use std::io::Write as _;
    let mut log = fs::OpenOptions::new().append(true).open(space.join("sessions/orch/records.jsonl")).unwrap();
    for _ in 0..450 { writeln!(log, "{line}").unwrap(); }
    go(&ha);

    // the other computer is added with the two codes
    let mut new = pair::Pairing::ask(nb, &p.vault.id).unwrap();
    let mut old = pair::Pairing::offer(&p.vault.id);
    old.step(na).unwrap();
    new.step(nb).unwrap();
    old.step(na).unwrap();
    let st = ha.load();
    assert_eq!(old.give(na, "1", &p.vault, st.n, &st.h).unwrap(), pair::Typed::Again);
    assert_eq!(old.give(na, &code(&new), &p.vault, st.n, &st.h).unwrap(), pair::Typed::Sent);
    new.step(nb).unwrap();
    let (v, n, h) = new.take(&code(&old)).unwrap().unwrap();
    hb.take_part(&v, b.name, n, h).unwrap();
    go(&hb);
    assert_eq!(hb.shown(&json!({ "theme": "light" })).unwrap()["theme"], "dark");
    assert!(b.skill_text("hunt").contains("one"));
    let id = hb.rows()[0]["id"].as_str().unwrap().to_string();
    assert_eq!(hb.run(&id).unwrap()["log"].as_array().unwrap().len(), 452);
    println!("A to B: settings, a skill and a run of {} records arrived", 452);

    // both change
    hb.shown(&json!({ "theme": "dark" })).unwrap();
    ha.shown(&json!({ "theme": "light" })).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    hb.shown(&json!({ "theme": "system" })).unwrap();
    std::thread::scope(|s| { for _ in 0..2 { s.spawn(|| at(a, na).round()); s.spawn(|| at(b, nb).round()); } });
    go(&ha); go(&hb); go(&ha);
    assert_eq!(ha.shown(&json!({ "theme": "light" })).unwrap()["theme"], "system");
    println!("both changed: the newer one won on both");

    // the server swaps two items, then gives an old head
    let old_head = na.call("GET", "/v1/sync?known=0", None).unwrap();
    skill(&a.claude, "one", &"y".repeat(50));
    skill(&a.claude, "two", &"y".repeat(50));
    go(&ha);
    let (head, _) = { let (v, mut st) = (ha.vault("").unwrap().unwrap(), ha.load()); (ha.read_head(&v, &mut st).unwrap(), 0) };
    let (one, two) = (Here::ids(&v, "skill", "one", &head.skills["one"])[0].clone(), Here::ids(&v, "skill", "two", &head.skills["two"])[0].clone());
    let (d1, d2) = (na.call("GET", &format!("/v1/sync/item/{one}"), None).unwrap(), na.call("GET", &format!("/v1/sync/item/{two}"), None).unwrap());
    *nb.lie.lock().unwrap() = Some(Box::new(move |path, got| if path.ends_with(&one) { d2.clone() } else if path.ends_with(&two) { d1.clone() } else { got }));
    assert_eq!(hb.round(), Err(Fault::Is("changed")));
    assert!(!b.claude.join("skills/one").exists());
    *nb.lie.lock().unwrap() = Some(Box::new(move |path, got| if path.starts_with("/v1/sync?") { old_head.clone() } else { got }));
    assert_eq!(hb.round(), Err(Fault::Is("old")));
    *nb.lie.lock().unwrap() = None;
    go(&hb);
    assert!(b.claude.join("skills/one").exists() && b.claude.join("skills/two").exists());
    println!("swapped items and an old head were refused, the honest answer went on");

    // another account, a wrong code, a lost computer
    assert!(other.call("GET", "/v1/sync", None).unwrap()["vault"].is_null());
    assert!(at(b, nb).join_with_code("b", &lock::code_text(&[7; 20])).is_err());
    let q = Waiting { what: What::Remove, vault: Vault::new().unwrap(), code: crate::account::random_bytes().unwrap() };
    ha.begin(&q).unwrap();
    go(&ha);
    assert_eq!(hb.round(), Err(Fault::Is("signed_out")));
    let _ = nc;   // its session ended with b's
    assert_eq!(nc.call("GET", "/v1/sync", None), Err(Fault::Is("signed_out")));
    let (v, mut st) = (ha.vault("").unwrap().unwrap(), State { n: 0, h: String::new(), ..ha.load() });
    let head = ha.read_head(&v, &mut st).unwrap();
    assert_eq!((head.computers.len(), head.skills.len(), head.runs.len()), (1, 3, 1));
    println!("a lost computer was signed out, and everything went up again under a new key");
    ha.net.call("DELETE", "/v1/sync", None).unwrap();
    assert_eq!(ha.round(), Err(Fault::Is("gone")));
}

/// A server that answers only when it is let go.
struct Slow(std::sync::Barrier, std::sync::Barrier);

impl Net for Slow {
    fn call(&self, _: &str, _: &str, _: Option<&Value>) -> Result<Value, Fault> {
        self.0.wait();
        self.1.wait();
        Ok(json!({}))
    }
}

#[test]
fn a_slow_server_holds_up_neither_cancel_nor_the_next_look() {
    let x = Exchange(Mutex::new(Held { no: 0, p: None, view: Value::Null, name: String::new() }));
    let slow = Slow(std::sync::Barrier::new(2), std::sync::Barrier::new(2));
    let look = |x: &Exchange| x.with(false, |p, _| { p.step(&slow)?; Ok(p.view()) });
    let no = x.cancel();
    x.start(no, pair::Pairing::offer("v"), "b".into()).unwrap();
    std::thread::scope(|s| {
        let first = s.spawn(|| look(&x));
        slow.0.wait();   // the call is under way
        assert!(x.0.try_lock().is_ok(), "nothing is locked during it");
        assert_eq!(x.with(false, |_, _| panic!("a second look at the same time")).unwrap()["stage"], "wait");
        x.cancel();
        slow.1.wait();
        assert!(first.join().unwrap().is_err(), "what was cancelled does not come back");
    });
    assert!(x.with(false, |p, _| Ok(p.view())).is_err());
    assert!(x.start(no, pair::Pairing::offer("v"), String::new()).is_err(), "nor does one that was still starting");
    assert!(PAIR_SERVER.0 <= Duration::from_secs(15));
}
