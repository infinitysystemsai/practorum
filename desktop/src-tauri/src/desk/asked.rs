// The acts of jobs nobody was there to allow, for the Inbox: `<state>/desk-jobs/asked/<job>-<n>.json` and, when there is one, the
// picture `<job>-<n>.jpg`. They outlive their job: both go when the user is done with them, or after a week. Like the records
// beside them, no agent can reach them.

use super::session::Skipped;
use super::*;

const KEPT: Duration = Duration::from_secs(7 * 24 * 3600);
const RECORD_MAX: u64 = 64 * 1024;
const PICTURE_MAX: u64 = 4 << 20;

fn folder(state: &Path) -> Option<Folder> {
    Folder::open(&state.join("desk-jobs"))?.sub("asked")
}

/// Not `Folder::names`, which stops after a thousand: here only the app writes.
fn names(state: &Path) -> Vec<String> {
    fs::read_dir(state.join("desk-jobs/asked")).into_iter().flatten().flatten().filter_map(|f| f.file_name().into_string().ok()).collect()
}

/// The job and the number in the name of a file here.
fn of(name: &str) -> Option<(&str, u8)> {
    let (job, n) = name.split_once('.')?.0.split_once('-')?;
    jobs::valid_id(job).then_some((job, n.parse().ok()?))
}

/// `of`: what the job is (`space`, `repo`, `title`). A full disk loses the record: the act is skipped all the same.
pub(super) fn keep(state: &Path, job: &str, of: Value, s: &Skipped) {
    let Some(dir) = Folder::open(&state.join("desk-jobs")) else { return };
    let file = |end: &str| format!("{job}-{}.{end}", s.n);
    // the picture first: the record says whether it is there
    let picture = s.picture.as_ref().map_err(String::clone)
        .and_then(|jpeg| dir.put("asked", &file("jpg"), jpeg).map_err(|_| "it could not be saved".into()));
    let mut v = json!({ "job": job, "n": s.n, "at": seconds(), "app": s.app, "what": s.what, "says": s.says, "why": s.why, "no_picture": picture.err() });
    v.as_object_mut().into_iter().for_each(|v| v.extend(of.as_object().cloned().unwrap_or_default()));
    if dir.put("asked", &file("json"), v.to_string().as_bytes()).is_err() {
        remove(state, |j, n| j == job && n == s.n);
    }
}

fn remove(state: &Path, which: impl Fn(&str, u8) -> bool) {
    let Some(dir) = folder(state) else { return };
    names(state).iter().filter(|f| of(f).is_some_and(|(job, n)| which(job, n))).for_each(|f| dir.remove(f));
}

/// The user is done with the acts of a job up to this one: a later one was not seen yet.
pub(crate) fn done(state: &Path, job: &str, last: u8) {
    remove(state, |j, n| j == job && n <= last);
}

/// What is there, by job and number, after what is too old went.
pub(crate) fn all(state: &Path) -> Vec<Value> {
    let Some(dir) = folder(state) else { return vec![] };
    for name in names(state) {
        if dir.modified(&name).and_then(|m| m.elapsed().ok()).is_some_and(|age| age > KEPT) {
            dir.remove(&name);
        }
    }
    let mut all: Vec<Value> = names(state).iter().filter(|n| n.ends_with(".json") && of(n).is_some())
        .filter_map(|n| serde_json::from_slice(&dir.read(n, RECORD_MAX)?).ok()).collect();
    all.sort_by_key(|v| (v["job"].as_str().unwrap_or("").to_string(), v["n"].as_u64()));
    all
}

/// The picture of one act.
pub(crate) fn picture(state: &Path, job: &str, n: u8) -> Option<Vec<u8>> {
    if !jobs::valid_id(job) {
        return None;
    }
    folder(state)?.read(&format!("{job}-{n}.jpg"), PICTURE_MAX)
}
