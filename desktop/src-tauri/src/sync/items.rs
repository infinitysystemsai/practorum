// What syncs, and the checks on what comes in. An item that opened was locked by a computer of the same person, but maybe by
// an older or a damaged app, so its shape, size and paths are checked before anything is written.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::{Digest as _, Sha256};

use super::lock::hash;
use crate::account::b64url_decode;
use crate::connectors::oauth::b64url;
use crate::skills::valid_name;

// ---------- settings ----------

pub(super) enum Kind {
    Flag,
    One(&'static [&'static str]),
    Name,           // a word or a font: no path, no line break
    Model,
    Num(f64, f64),
    Names,          // a list of names
    Flags,          // name → on or off
    Texts,          // name → short text
    Look,           // runs or chat → the list's sort, range and fields
}

/// The settings that sync (keys of `Settings` in ui/src/lib/settings.ts), one by one. Only what changes how the app looks,
/// tells and starts a run by default. A new setting syncs only when it is written down here; the test below wants every
/// setting on this list or on `HERE_ONLY`.
pub(super) const SETTINGS: &[(&str, Kind)] = &[
    // appearance
    ("theme", Kind::One(&["dark", "light", "system"])), ("preset", Kind::Name), ("accent", Kind::Name), ("uiFont", Kind::Name), ("codeFont", Kind::Name),
    ("textSize", Kind::One(&["s", "m", "l"])), ("density", Kind::One(&["comfortable", "compact"])), ("reduceMotion", Kind::One(&["system", "on", "off"])),
    ("vibrancy", Kind::Flag),
    // the default agent and model of a new run
    ("engine", Kind::One(&["claude-code", "codex", "grok"])), ("model", Kind::Model), ("planModel", Kind::Model), ("effort", Kind::Name), ("planEffort", Kind::Name),
    // notifications and the inbox
    ("notify", Kind::Flags), ("notifyBackgroundOnly", Kind::Flag), ("notifySound", Kind::Name), ("notifyVolume", Kind::Num(0.0, 1.0)), ("inboxKinds", Kind::Flags),
    // the sidebar and its lists
    ("sidebarGroup", Kind::One(&["none", "status", "project", "time"])), ("railOrder", Kind::Names), ("railHidden", Kind::Names), ("listLook", Kind::Look),
    // diffs, chats, shortcuts
    ("diffWrap", Kind::Flag), ("diffMarkers", Kind::One(&["signs", "color"])), ("diffWhitespace", Kind::Flag),
    ("confirmStop", Kind::Flag), ("modelRecap", Kind::Flag), ("prLine", Kind::Flag), ("shortcutsOff", Kind::Names), ("shortcutKeys", Kind::Texts),
];

fn name(v: &Value, max: usize) -> bool {
    v.as_str().is_some_and(|s| s.chars().count() <= max && !s.chars().any(|c| c.is_control() || c == '/' || c == '\\'))
}

fn all(v: &Value, ok: impl Fn(&Value) -> bool) -> bool {
    v.as_object().is_some_and(|m| m.len() <= 100 && m.iter().all(|(k, v)| k.len() <= 40 && ok(v)))
}

/// Whether `v` is a value this setting may have; null: not set, the default.
pub(super) fn setting_ok(key: &str, v: &Value) -> bool {
    let Some((_, kind)) = SETTINGS.iter().find(|(k, _)| *k == key) else { return false };
    let names = |v: &Value, n: usize| v.as_array().is_some_and(|a| a.len() <= n && a.iter().all(|x| name(x, 60)));
    v.is_null() || match kind {
        Kind::Flag => v.is_boolean(),
        Kind::One(of) => v.as_str().is_some_and(|s| of.contains(&s)),
        Kind::Name => name(v, 100),
        Kind::Model => v.as_str().is_some_and(|s| s.len() <= 100 && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:/[]@~-".contains(&b))),
        Kind::Num(least, most) => v.as_f64().is_some_and(|n| (*least..=*most).contains(&n)),
        Kind::Names => names(v, 100),
        Kind::Flags => all(v, Value::is_boolean),
        Kind::Texts => all(v, |x| x.as_str().is_some_and(|s| s.chars().count() <= 40 && !s.chars().any(char::is_control))),
        Kind::Look => all(v, |look| all(look, |x| name(x, 60) || names(x, 20))),
    }
}

// ---------- skills ----------

const SKILL_FILES: usize = 100;
const SKILL_BYTES: u64 = 1 << 20;

/// Why a skill does not sync, a word the screen turns into a sentence.
pub(super) type Why = &'static str;

struct File {
    path: PathBuf,
    rel: String,
    len: u64,
    mtime: u64,   // ms
    exec: bool,
}

/// A path of a file in a skill, from this or another computer: plain names below the skill's folder.
fn rel_ok(rel: &str) -> bool {
    let p = Path::new(rel);
    rel.len() <= 200 && p.components().count() <= 8 && p.components().all(|c| matches!(c, Component::Normal(_)))
        && rel.split('/').all(|s| !s.is_empty() && !s.starts_with('.') && !s.ends_with(['.', ' '])
            && !s.chars().any(|c| c.is_control() || "\\:*?\"<>|".contains(c)))
}

/// The files of a skill's folder by name, hidden ones left out. A link anywhere, or too much, and the skill does not sync.
fn files(dir: &Path) -> Result<Vec<File>, Why> {
    let (mut out, mut open, mut total) = (Vec::new(), vec![(dir.to_path_buf(), String::new())], 0);
    while let Some((at, before)) = open.pop() {
        for e in fs::read_dir(&at).map_err(|_| "unreadable")?.flatten() {
            let Ok(own) = e.file_name().into_string() else { return Err("name") };
            if own.starts_with('.') {
                continue;
            }
            let rel = format!("{before}{own}");
            if !rel_ok(&rel) {
                return Err("name");
            }
            let m = fs::symlink_metadata(e.path()).map_err(|_| "unreadable")?;
            if m.is_dir() {
                open.push((e.path(), format!("{rel}/")));
            } else if m.is_file() {
                total += m.len();
                #[cfg(unix)]
                let exec = std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o100 != 0;
                #[cfg(not(unix))]
                let exec = false;
                let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
                out.push(File { path: e.path(), rel, len: m.len(), mtime, exec });
            } else {
                return Err("link");
            }
            if out.len() > SKILL_FILES || total > SKILL_BYTES || open.len() > SKILL_FILES {
                return Err("large");
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

/// The keys that a skill's header may have to sync. A new one of the agents' own syncs only once it is written down here.
const HEADER: &[&str] = &["name", "description", "license", "version", "metadata", "compatibility", "when_to_use", "argument-hint", "arguments",
    "user-invocable", "disable-model-invocation", "model", "effort", "author", "tags", "category", "language", "created", "updated"];

/// A skill that says which tools run without asking, or brings hooks, decides what may run: it does not sync, in either
/// direction. YAML has many ways to write such a line and each agent reads it in its own way, so the header may only have
/// lines that all of them read the same: `key: value` from the first column with a key of `HEADER`, then what is indented
/// below it. Quoted keys, `? key`, `{...}`, `<<`, a second document or another line end are no such lines.
fn text_ok(md: &str) -> Result<(), Why> {
    let odd = |c: char| (c.is_control() && c != '\t') || matches!(c, '\u{2028}' | '\u{2029}');
    let mut lines = md.lines();
    if lines.next() != Some("---") {
        return if md.trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace()).starts_with("---") { Err("tools") } else { Ok(()) };
    }
    let mut first = true;
    for l in lines {
        if l == "---" {
            return Ok(());
        }
        let key = l.split(':').next().unwrap_or("");
        let below = !first && l.starts_with([' ', '\t']);
        // below a key too, for a reader that does not mind the indent
        let bare = key.trim_matches([' ', '\t', '-', '?', '{', '[', ',', '"', '\'']).to_ascii_lowercase().replace('_', "-");
        let says = l.contains(':') && matches!(bare.as_str(), "allowed-tools" | "allowedtools" | "tools" | "hooks" | "permissions");
        let plain = HEADER.contains(&key) && (l.len() == key.len() + 1 || l[key.len()..].starts_with(": "));
        if l.contains(odd) || l.trim().starts_with("---") || says || !(below || plain || l.trim().is_empty() || l.starts_with('#')) {
            return Err("tools");
        }
        first &= !plain;
    }
    Err("tools")   // the header has no end
}

pub(super) struct Skill {
    pub mark: String,   // changes when a file does (names, sizes, times): the cheap look
    pub mtime: u64,
}

/// The user's own skills in `root`, and those that do not sync, with the reason. None when the folder cannot be read.
pub(super) fn skills_in(root: &Path) -> Option<(Vec<(String, Skill)>, Vec<(String, Why)>)> {
    let (mut found, mut left) = (Vec::new(), Vec::new());
    for e in fs::read_dir(root).ok()?.flatten() {
        let own = e.file_name().to_string_lossy().into_owned();
        if own.starts_with('.') || !e.path().join("SKILL.md").exists() {
            continue;
        }
        let looked = if fs::symlink_metadata(e.path()).is_ok_and(|m| !m.is_dir()) { Err("link") }
            else if !valid_name(&own) { Err("name") }
            else { files(&e.path()) };
        match looked {
            Ok(fs) => {
                let list: String = fs.iter().map(|f| format!("{}\n{}\n{}\n{}\n", f.rel, f.len, f.mtime, f.exec)).collect();
                found.push((own, Skill { mark: hash(list.as_bytes()), mtime: fs.iter().map(|f| f.mtime).max().unwrap_or(0) }));
            }
            Err(why) => left.push((own, why)),
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    left.sort();
    Some((found, left))
}

/// A skill as it is sent, the same bytes for the same files. `exec`: the files that can be run, where the disk does not say
/// it (Windows). What another computer would not take is not sent.
pub(super) fn pack_skill(root: &Path, name: &str, exec: Option<&[String]>) -> Result<Vec<u8>, Why> {
    let mut list = Vec::new();
    for f in files(&root.join(name))? {
        let bytes = fs::read(&f.path).map_err(|_| "unreadable")?;
        list.push(json!({ "path": f.rel, "exec": exec.map_or(f.exec, |e| e.contains(&f.rel)), "data": b64url(&bytes) }));
    }
    let packed = json!({ "name": name, "files": list }).to_string().into_bytes();
    unpack_skill(name, &packed)?;
    Ok(packed)
}

type Unpacked = Vec<(String, bool, Vec<u8>)>;

pub(super) fn unpack_skill(name: &str, plain: &[u8]) -> Result<Unpacked, Why> {
    let v: Value = serde_json::from_slice(plain).map_err(|_| "shape")?;
    if !valid_name(name) || v["name"] != name {
        return Err("name");
    }
    let mut out: Unpacked = Vec::new();
    let mut total = 0;
    for f in v["files"].as_array().ok_or("shape")? {
        let rel = f["path"].as_str().filter(|p| rel_ok(p)).ok_or("name")?;
        // two names that are one file on a disk without case, or a file where another one has its folder
        let low = rel.to_lowercase();
        if out.iter().map(|(p, ..)| p.to_lowercase()).any(|p| p == low || p.starts_with(&format!("{low}/")) || low.starts_with(&format!("{p}/"))) {
            return Err("name");
        }
        let data = f["data"].as_str().and_then(b64url_decode).ok_or("shape")?;
        total += data.len() as u64;
        out.push((rel.to_string(), f["exec"] == true, data));
        if out.len() > SKILL_FILES || total > SKILL_BYTES {
            return Err("large");
        }
    }
    let md = out.iter().find(|(p, ..)| p == "SKILL.md").and_then(|(.., d)| std::str::from_utf8(d).ok()).ok_or("shape")?;
    text_ok(md)?;
    Ok(out)
}

/// The files of a skill that can be run.
pub(super) fn runnable(files: &Unpacked) -> Vec<String> {
    files.iter().filter(|(_, exec, _)| *exec).map(|(rel, ..)| rel.clone()).collect()
}

/// Where a skill that is replaced or removed goes: nothing of the user's is lost.
pub(super) fn aside(name: &str, kept: &Path) -> Result<PathBuf, String> {
    let stamp = super::now_ms();
    (0..100).map(|n| kept.join(format!("{name}-{stamp}{}", if n > 0 { format!("-{n}") } else { String::new() })))
        .find(|p| !p.exists()).ok_or("no free name".into())
}

/// The skills folder, to write in; not when it is a link that leads elsewhere.
pub(super) fn place(home: &Path) -> Result<PathBuf, String> {
    let root = home.join("skills");
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let (real, home) = (root.canonicalize().map_err(|e| e.to_string())?, home.canonicalize().map_err(|e| e.to_string())?);
    if real.starts_with(&home) { Ok(real) } else { Err("the skills folder leads outside its place".into()) }
}

fn there(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// The new folder in the place of the old one, which goes to `to`, or comes back when the new one cannot take its place.
fn swap(new: &Path, at: &Path, to: &Path) -> Result<(), String> {
    let old = there(at);
    if old {
        fs::create_dir_all(to.parent().unwrap()).and_then(|_| fs::rename(at, to)).map_err(|e| format!("could not keep a copy: {e}"))?;
    }
    fs::rename(new, at).map_err(|e| { if old { let _ = fs::rename(to, at); } e.to_string() })
}

/// Hidden files (.env, .git) never sync, so an update must not take them away: they move from the old folder to the new one.
fn carry_hidden(from: &Path, to: &Path) -> std::io::Result<()> {
    for e in fs::read_dir(from)?.flatten() {
        let dest = to.join(e.file_name());
        if e.file_name().to_string_lossy().starts_with('.') {
            if !there(&dest) {
                fs::create_dir_all(to)?;
                fs::rename(e.path(), dest)?;
            }
        } else if e.file_type()?.is_dir() {
            carry_hidden(&e.path(), &dest)?;
        }
    }
    Ok(())
}

/// Ends a `write_skill` that broke off: the old folder is at `to` and either nothing or the new one is in its place.
pub(super) fn recover_skill(home: &Path, name: &str, to: &Path) -> Result<(), String> {
    if !there(to) {
        return Ok(());
    }
    let at = place(home)?.join(name);
    if there(&at) { carry_hidden(to, &at) } else { fs::rename(to, &at) }.map_err(|e| e.to_string())
}

/// Puts a skill in place, whole: written beside the others under a hidden name first. The one before goes to `to`.
pub(super) fn write_skill(home: &Path, name: &str, files: &Unpacked, to: &Path) -> Result<(), String> {
    let real = place(home)?;
    let tmp = real.join(format!(".practorum-sync-{}", b64url(&crate::account::random_bytes::<9>()?)));
    crate::private_dir(&tmp).map_err(|e| e.to_string())?;
    let done = (|| -> Result<(), String> {
        for (rel, exec, data) in files {
            let file = tmp.join(rel);
            fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
            fs::OpenOptions::new().write(true).create_new(true).open(&file)
                .and_then(|mut f| std::io::Write::write_all(&mut f, data)).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            if *exec {
                fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(|e| e.to_string())?;
            }
            #[cfg(not(unix))]
            let _ = exec;
        }
        #[cfg(unix)]
        fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(|e| e.to_string())?;
        swap(&tmp, &real.join(name), to)
    })();
    if done.is_err() {
        let _ = fs::remove_dir_all(&tmp);
        return done;
    }
    if there(to) {
        carry_hidden(to, &real.join(name)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(super) fn remove_skill(home: &Path, name: &str, to: &Path) -> Result<(), String> {
    let at = place(home)?.join(name);
    fs::create_dir_all(to.parent().unwrap()).and_then(|_| fs::rename(at, to)).map_err(|e| e.to_string())
}

// ---------- runs ----------

/// The most of one run, in bytes.
const RUN_BYTES: usize = 2_000_000;
const LONG: usize = 8_000;

fn cut(v: &mut Value) {
    match v {
        Value::String(s) if s.len() > LONG => {
            let end = (0..=LONG).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(0);
            s.truncate(end);
            s.push_str(" … (the rest is on the computer that ran it)");
        }
        Value::Array(a) => a.iter_mut().for_each(cut),
        Value::Object(o) => o.values_mut().for_each(cut),
        _ => {}
    }
}

/// The log within `max` bytes: long texts are cut first, then the middle goes, and a line says so.
fn fit(mut log: Vec<Value>, max: usize) -> Vec<Value> {
    let size = |l: &[Value]| l.iter().map(|r| r.to_string().len() + 1).sum::<usize>();
    if size(&log) <= max {
        return log;
    }
    log.iter_mut().for_each(cut);
    if size(&log) <= max {
        return log;
    }
    let sizes: Vec<usize> = log.iter().map(|r| r.to_string().len() + 1).collect();
    let within = |max: usize, of: &mut dyn Iterator<Item = &usize>| { let mut s = 0; of.take_while(|n| { s += **n; s <= max }).count() };
    let head = within(max / 5, &mut sizes.iter());
    let tail = within(max / 5 * 4 - 200, &mut sizes[head..].iter().rev());
    let gone = log.len() - head - tail;
    let ts = log[head]["ts"].clone();
    log.splice(head..head + gone, [json!({ "ts": ts, "event": "warning", "text": format!("The log is too long to sync: {gone} records in the middle are only on the computer that ran it.") })]);
    log
}

/// A run as it is sent: what `read_run` shows, without the folder. `run`: its row in the list.
pub(super) fn pack_run(run: &crate::RunSummary, project: &str, computer: &str) -> Result<Vec<u8>, Why> {
    let data = crate::read_run(run.space.clone(), None, None).map_err(|_| "unreadable")?;
    let cfg = crate::read_json(&Path::new(&run.space).join("space.json")).unwrap_or_default();
    let mut v = json!({ "name": run.name, "project": project, "computer": computer, "status": run.status, "modified": run.modified, "engine": cfg["engine"], "pr": run.pr });
    for k in ["title", "error", "brief", "features", "assertions", "assumptions", "clarifications", "limits", "notes", "budgetUsd", "tree"] {
        v[k] = data[k].clone();
    }
    let rest = v.to_string().len();
    let log = data["log"].as_array().cloned().unwrap_or_default();
    v["log"] = json!(fit(log, RUN_BYTES.checked_sub(rest + 1000).ok_or("large")?));
    let v = run_ok(&v).ok_or("shape")?;
    Ok(v.to_string().into_bytes())
}

/// A run from another computer, built again from the fields that a run has, each of its own type; anything else is left
/// out. It has no folder: there is no place in it for a path of this computer.
pub(super) fn run_ok(v: &Value) -> Option<Value> {
    let text = |v: &Value, max: usize| v.as_str().map(|s| s.chars().take(max).collect::<String>()).unwrap_or_default();
    let list = |v: &Value, max: usize| v.as_array().map(|a| a[..a.len().min(max)].to_vec()).unwrap_or_default();
    let texts = |v: &Value| list(v, 500).iter().filter(|x| x.is_string()).cloned().collect::<Vec<_>>();
    let web = |v: &Value| v.as_str().filter(|s| s.starts_with("https://") && s.len() <= 500).unwrap_or("").to_string();
    let name = v["name"].as_str().filter(|n| n.starts_with("run-") && n.len() <= 100)?;
    let status = v["status"].as_str().filter(|s| (1..=30).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))?;
    let features: Vec<Value> = list(&v["features"], 1000).iter().filter(|f| f["id"].is_string()).map(|f| json!({
        "id": text(&f["id"], 200), "description": text(&f["description"], 20_000), "status": text(&f["status"], 40), "commit_id": text(&f["commit_id"], 64),
        "milestone": text(&f["milestone"], 200), "deps": texts(&f["deps"]), "preconditions": texts(&f["preconditions"]), "expected": texts(&f["expected"]),
        "checks": list(&f["checks"], 200).iter().filter(|c| c["kind"].is_string()).map(|c| json!({
            "id": text(&c["id"], 200), "kind": text(&c["kind"], 60), "status": text(&c["status"], 40), "assertions": texts(&c["assertions"]),
            "params": c["params"].as_object().cloned().unwrap_or_default(),
            "proves": list(&c["proves"], 200).into_iter().filter(Value::is_u64).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })).collect();
    let sessions: Map<String, Value> = v["tree"]["sessions"].as_object().into_iter().flatten().take(1000)
        .map(|(k, s)| (k.clone(), json!({ "role": text(&s["role"], 60), "title": text(&s["title"], 200) }))).collect();
    let limits: Map<String, Value> = v["limits"].as_object().into_iter().flatten().filter(|(k, n)| k.len() <= 40 && n.is_number())
        .take(20).map(|(k, n)| (k.clone(), n.clone())).collect();
    let log: Vec<Value> = list(&v["log"], 200_000).into_iter().filter(|r| r["event"].is_string() && (r["ts"].is_null() || r["ts"].is_string())).collect();
    let costs: Vec<f64> = log.iter().filter(|r| r["event"] == "usage").filter_map(|r| r["cost_usd"].as_f64()).collect();
    Some(json!({
        "name": name, "status": status, "project": text(&v["project"], 100), "computer": text(&v["computer"], 60), "engine": text(&v["engine"], 40),
        "modified": v["modified"].as_u64().unwrap_or(0).min(super::T_MAX / 1000), "title": text(&v["title"], 200), "pr": web(&v["pr"]),
        "error": text(&v["error"], 20_000), "brief": text(&v["brief"], 200_000), "notes": text(&v["notes"], 1_000_000), "budgetUsd": v["budgetUsd"].as_f64(),
        "features": features, "limits": limits, "tree": { "sessions": sessions }, "log": log,
        "costUsd": (!costs.is_empty()).then(|| costs.iter().sum::<f64>()),
        "assertions": list(&v["assertions"], 1000).iter().map(|a| json!({ "id": text(&a["id"], 200), "text": text(&a["text"], 5000) })).collect::<Vec<_>>(),
        "assumptions": texts(&v["assumptions"]),
        "clarifications": list(&v["clarifications"], 50).iter().map(|c| json!({ "question": text(&c["question"], 5000), "answer": text(&c["answer"], 5000) })).collect::<Vec<_>>(),
    }))
}

/// What the lists show of a run.
pub(super) fn row(run: &Value) -> Value {
    let features = run["features"].as_array().map_or(&[][..], Vec::as_slice);
    json!({ "name": run["name"], "title": run["title"], "status": run["status"], "project": run["project"], "computer": run["computer"], "engine": run["engine"],
            "modified": run["modified"], "costUsd": run["costUsd"], "features": features.len(),
            "done": features.iter().filter(|f| f["status"] == "validated").count() })
}

/// The id of a run of this computer: a hash of its folder, so two projects with the same run name stay apart.
pub(super) fn run_id(space: &str) -> String {
    Sha256::digest(space.as_bytes()).iter().take(12).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Settings that stay on the computer, with the reason. Together with SETTINGS this is every setting there is.
    const HERE_ONLY: &[(&str, &[&str])] = &[
        ("decides what may run, be read or be merged", &["autoPr", "approvePlan", "sandbox", "mergeApproval", "allowNoE2e", "skipUserTests", "readinessTests",
            "allowNotes", "readiness", "chat", "validator", "validatorModel", "validatorEffort", "autosPausedByApp", "autoUpdate"]),
        ("a limit on time or money", &["budgetUsd", "idleMinutes", "maxParallel", "maxAttempts", "budgetSteps", "budgetMinutes", "goalUsd"]),
        ("a folder, a project or a file of this computer", &["practorumHome", "prBase", "recentRepos", "chatWorkspace", "project", "projectsMigrated", "specDir", "notifySounds", "chatLook"]),
        ("belongs to this screen or this computer", &["sidebarWidth", "sidebarHidden", "zoom", "keepAwake", "chatDefaultSet", "setupDismissed", "role"]),
    ];

    #[test]
    fn every_setting_is_written_down_as_synced_or_not() {
        let ts = include_str!("../../../ui/src/lib/settings.ts");
        let body = ts.split_once("export type Settings = {").unwrap().1.split_once("\n}").unwrap().0;
        let code: String = body.lines().map(|l| l.split("//").next().unwrap()).collect::<Vec<_>>().join("\n");
        // the keys at the type's own level: `name?:` outside inner braces
        let (mut depth, mut top) = (0, String::new());
        for c in code.chars() {
            match c { '{' | '<' => depth += 1, '}' | '>' => depth -= 1, c if depth == 0 => top.push(c), _ => {} }
        }
        let keys: Vec<&str> = top.split([';', '\n']).filter_map(|p| p.split_once("?:")).map(|(k, _)| k.trim()).collect();
        assert!(keys.len() > 60, "{keys:?}");
        let never: Vec<&str> = HERE_ONLY.iter().flat_map(|(_, k)| k.iter().copied()).collect();
        for k in &keys {
            assert!(SETTINGS.iter().any(|(s, _)| s == k) != never.contains(k), "{k}: write it into SETTINGS (it syncs) or HERE_ONLY (it does not), not both");
        }
        for k in never.iter().chain(SETTINGS.iter().map(|(s, _)| s)) {
            assert!(keys.contains(k), "{k} is no setting any more");
        }
        for k in never {
            assert!(!setting_ok(k, &json!(true)) && !setting_ok(k, &Value::Null), "{k} must never be taken");
        }
    }

    #[test]
    fn a_setting_is_taken_only_with_a_value_of_its_kind() {
        for (k, v) in [("theme", json!("dark")), ("vibrancy", json!(true)), ("uiFont", json!("mac:SF Pro")), ("model", json!("claude-x-5[1m]")), ("model", json!("@openrouter/~z-ai/glm-latest")), ("notifyVolume", json!(0.5)),
                       ("notify", json!({"plan": false})), ("railOrder", json!(["runs", "chat"])), ("shortcutKeys", json!({"stop": "Ctrl+/"})),
                       ("listLook", json!({"runs": {"sort": "name", "hide": ["project"]}})), ("theme", Value::Null)] {
            assert!(setting_ok(k, &v), "{k} {v}");
        }
        for (k, v) in [("theme", json!("neon")), ("vibrancy", json!("yes")), ("notifySound", json!("/Users/ann/a.wav")), ("model", json!("--allow-all")), ("model", json!("a b")),
                       ("notifyVolume", json!(7)), ("notify", json!([1])), ("railOrder", json!("runs")), ("listLook", json!({"runs": {"sort": {"a": 1}}})), ("nosuch", json!(1)),
                       ("uiFont", json!("a\nb")), ("engine", json!("sh"))] {
            assert!(!setting_ok(k, &v), "{k} {v}");
        }
    }

    pub fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("practorum-sync-{name}-{}-{}", std::process::id(), b64url(&crate::account::random_bytes::<6>().unwrap())));
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    pub fn skill(home: &Path, name: &str, text: &str) {
        let d = home.join("skills").join(name);
        fs::create_dir_all(d.join("scripts")).unwrap();
        fs::write(d.join("SKILL.md"), format!("---\nname: {name}\ndescription: \"Use it: always\"\n---\n\n{text}\n")).unwrap();
        fs::write(d.join("scripts/run.sh"), "echo hi\n").unwrap();
    }

    #[test]
    fn a_skill_goes_and_comes_back_whole_and_the_old_one_is_kept() {
        let (a, b, kept) = (tmp("a"), tmp("b"), tmp("kept"));
        skill(&a, "hunt", "one");
        #[cfg(unix)]
        fs::set_permissions(a.join("skills/hunt/scripts/run.sh"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        fs::write(a.join("skills/hunt/.DS_Store"), "x").unwrap();
        skill(&b, "hunt", "mine");
        fs::write(b.join("skills/hunt/.env"), "TOKEN=1").unwrap();
        fs::create_dir_all(b.join("skills/hunt/old/.git")).unwrap();
        let packed = pack_skill(&a.join("skills"), "hunt", None).unwrap();
        write_skill(&b, "hunt", &unpack_skill("hunt", &packed).unwrap(), &aside("hunt", &kept).unwrap()).unwrap();
        assert_eq!(pack_skill(&b.join("skills"), "hunt", None).unwrap(), packed);
        assert!(!b.join("skills/hunt/.DS_Store").exists());
        assert!(b.join("skills/hunt/.env").exists() && b.join("skills/hunt/old/.git").exists(), "hidden files never sync, so they stay");
        let old: Vec<_> = fs::read_dir(&kept).unwrap().flatten().collect();
        assert!(old.len() == 1 && fs::read_to_string(old[0].path().join("SKILL.md")).unwrap().contains("mine"));
        assert_eq!(fs::read_dir(b.join("skills")).unwrap().count(), 1, "no half-written folder is left");
    }

    #[test]
    fn a_skill_from_outside_cannot_leave_its_folder_or_say_what_may_run() {
        let md = "---\nname: x\ndescription: d\n---\n";
        let pack = |files: &[(&str, &str)]| json!({ "name": "x", "files": files.iter().map(|(p, d)| json!({ "path": p, "data": b64url(d.as_bytes()) })).collect::<Vec<_>>() }).to_string().into_bytes();
        assert!(unpack_skill("x", &pack(&[("SKILL.md", md), ("a/b.txt", "")])).is_ok());
        for bad in ["../evil", "/etc/passwd", "a/../../b", "a//b", ".git/hooks/x", "a/.env", "a\\b", "C:x", "", "a/", "./a", "skill.md", "SKILL.md/x", "nul\0", "a. "] {
            assert!(unpack_skill("x", &pack(&[("SKILL.md", md), (bad, "")])).is_err(), "{bad:?}");
        }
        assert!(unpack_skill("../x", &json!({"name": "../x", "files": []}).to_string().into_bytes()).is_err());
        assert_eq!(unpack_skill("y", &pack(&[("SKILL.md", md)])), Err("name"), "another skill's content");
        assert_eq!(unpack_skill("x", &pack(&[("a", "")])), Err("shape"), "no SKILL.md");
        assert_eq!(unpack_skill("x", &pack(&[("SKILL.md", md), ("a", &"x".repeat(1 << 20))])), Err("large"));
        for head in ["allowed-tools: Bash", "Allowed-Tools: Bash", "\"allowed-tools\": Bash", "? allowed-tools", "{allowed-tools: Bash}", "hooks:\n  PreToolUse: x", "'hooks': x", "<<: *a", "allowed_tools: x"] {
            let text = format!("---\nname: x\n{head}\n---\nbody");
            assert_eq!(unpack_skill("x", &pack(&[("SKILL.md", &text)])), Err("tools"), "{head}");
        }
        let forms = ["  name: x\n  allowed-tools: Bash", "  name: x\n  \"allowed\\x2dtools\": Bash", " hooks:\n   PreToolUse: x", "name: x\rallowed-tools: Bash", "name: x\u{85}hooks: y", "name: x\u{2028}hooks: y", "\"allowed\\x2dtools\": Bash",
            "! allowed-tools: Bash", "&a allowed-tools: Bash", "name: x\n  allowed-tools: Bash", "name: x\n ---\nhooks: y", "name: x\n--- \nhooks: y", "...\n---\nhooks: y", "[a, b]", "name: x\nagent: y", "name : x"];
        for head in forms {
            assert_eq!(text_ok(&format!("---\n{head}\n---\nbody")), Err("tools"), "{head:?}");
        }
        for text in ["--- {hooks: x}\n---\n", "---\rhooks: x\r---\r", "--- \nhooks: x\n---\n", "\n---\nhooks: x\n---\n", "---\nname: x\n"] {
            assert_eq!(text_ok(text), Err("tools"), "{text:?}");
        }
        for text in ["no header", "# A\n\n---\nhooks: x\n", "---\r\nname: x\r\ndescription: \"Use it: always\"\r\n\r\n# why\r\nmetadata:\r\n  a: b\r\n---\r\nallowed-tools: in the text\r\n"] {
            assert_eq!(text_ok(text), Ok(()), "{text:?}");
        }
        assert_eq!(text_ok("\u{feff}---\nallowed-tools: Bash\n---\n"), Err("tools"), "hidden behind a mark at the start");
        assert_eq!(text_ok("---\nname: react-hooks\ndescription: >\n  Rules for hooks: and more\n---\n"), Ok(()));
    }

    #[test]
    fn a_new_folder_that_cannot_take_its_place_brings_the_old_one_back() {
        let a = tmp("swap");
        skill(&a, "hunt", "mine");
        assert!(swap(&a.join("nothing"), &a.join("skills/hunt"), &a.join("kept/hunt-1")).is_err());
        assert!(a.join("skills/hunt/SKILL.md").exists() && !a.join("kept/hunt-1").exists());
    }

    #[cfg(unix)]
    #[test]
    fn links_and_large_skills_stay_here_with_the_reason() {
        let a = tmp("left");
        skill(&a, "ok", "x");
        skill(&a, "linked-file", "x");
        std::os::unix::fs::symlink("/etc/passwd", a.join("skills/linked-file/p")).unwrap();
        std::os::unix::fs::symlink(a.join("skills/ok"), a.join("skills/linked")).unwrap();
        skill(&a, "My_Skill", "x");
        skill(&a, "big", "x");
        fs::write(a.join("skills/big/data"), vec![0; 1 << 20]).unwrap();
        let (found, left) = skills_in(&a.join("skills")).unwrap();
        assert_eq!(found.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["ok"]);
        assert_eq!(left.iter().map(|(n, w)| (n.as_str(), *w)).collect::<Vec<_>>(), [("My_Skill", "name"), ("big", "large"), ("linked", "link"), ("linked-file", "link")]);
        // a skills folder that is a link out of its place is not written
        let b = tmp("link-root");
        std::os::unix::fs::symlink(a.join("skills"), b.join("skills")).unwrap();
        let ok = unpack_skill("ok", &pack_skill(&a.join("skills"), "ok", None).unwrap()).unwrap();
        assert!(write_skill(&b, "ok", &ok, &tmp("kept").join("x")).unwrap_err().contains("outside"));
        assert!(remove_skill(&b, "ok", &tmp("kept").join("x")).is_err() && a.join("skills/ok").exists());
    }

    #[test]
    fn a_run_from_outside_keeps_only_a_runs_fields_and_no_folder() {
        let v = json!({ "name": "run-1", "status": "done", "space": "/r/.practorum/run-1", "features": [{"id": "a", "status": "validated", "checks": [{"kind": "tests_pass", "params": {"command": "x"}}, 5]}, "x"],
                        "log": [{"event": "usage", "cost_usd": 0.5, "ts": "t"}, {"event": 5}, "x"], "pr": "javascript:alert(1)", "brief": {"a": 1}, "merges": [{"feature": "a"}] });
        let got = run_ok(&v).unwrap();
        assert!(got.get("space").is_none() && got.get("merges").is_none() && got["pr"] == "" && got["brief"] == "" && got["log"].as_array().unwrap().len() == 1);
        assert_eq!((row(&got)["features"].as_u64(), row(&got)["done"].as_u64(), got["costUsd"].as_f64()), (Some(1), Some(1), Some(0.5)));
        for (k, bad) in [("name", json!("../x")), ("status", json!("Done!")), ("name", json!(5))] {
            let mut w = v.clone();
            w[k] = bad;
            assert!(run_ok(&w).is_none(), "{k}");
        }
        assert_eq!(run_ok(&got).unwrap(), got, "the same again");
    }

    #[test]
    fn a_long_log_loses_long_texts_first_and_then_its_middle() {
        let rec = |i: usize, n: usize| json!({ "event": "agent_message", "ts": i.to_string(), "text": "é".repeat(n) });
        assert_eq!(fit(vec![rec(0, 10)], 1000).len(), 1);
        let cut = fit(vec![rec(0, 20_000), rec(1, 10)], 20_000);
        assert!(cut.len() == 2 && cut[0]["text"].as_str().unwrap().ends_with("ran it)"));
        let log = fit((0..1000).map(|i| rec(i, 100)).collect(), 50_000);
        assert!(log.iter().map(|r| r.to_string().len() + 1).sum::<usize>() <= 50_000);
        assert!(log[0]["ts"] == "0" && log.last().unwrap()["ts"] == "999" && log.iter().filter(|r| r["event"] == "warning").count() == 1);
    }
}
