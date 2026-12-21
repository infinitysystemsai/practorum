// The acts of jobs nobody was there to allow, for the Inbox: `<state>/desk-jobs/asked/<job>-<n>.json` and, when there is one, the
// picture `<job>-<n>.jpg`. They outlive their job: both go when the user is done with them, or after a week. Like the records
// beside them, no agent can reach them.

use super::session::Skipped;
use super::*;

const KEPT: Duration = Duration::from_secs(7 * 24 * 3600);
const RECORD_MAX: u64 = 64 * 1024;
const PICTURE_MAX: u64 = 4 << 20;
/// Of all jobs: an automation that runs every few minutes would fill the disk.
const MOST: usize = 200;

fn folder(state: &Path) -> Option<Folder> {
    Folder::open(&state.join("desk-jobs"))?.sub("asked")
}

/// Not `Folder::names`, which stops after a thousand: here only the app writes.
fn names(state: &Path) -> Vec<String> {
    fs::read_dir(state.join("desk-jobs/asked")).into_iter().flatten().flatten().filter_map(|f| f.file_name().into_string().ok()).collect()
}

/// The job and the number in the name of a file here.
fn of_name(name: &str) -> Option<(&str, u8)> {
    let (job, n) = name.split_once('.')?.0.split_once('-')?;
    jobs::valid_id(job).then_some((job, n.parse().ok()?))
}

/// `of`: what the job is (`kind`, `space`, `repo`, `title`). A full disk loses the record: the act is skipped all the same. The
/// same act again only counts in its record, whose picture stays; when that went meanwhile, the act is a new one for the user.
pub(super) fn keep(state: &Path, job: &str, of: Value, s: &Skipped) {
    let Some(dir) = Folder::open(&state.join("desk-jobs")) else { return };
    let file = |end: &str| format!("{job}-{}.{end}", s.n);
    let there = dir.sub("asked").and_then(|d| d.read(&file("json"), RECORD_MAX)).and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    if let Some(mut v) = there {
        (v["times"], v["at"]) = (json!(s.times), json!(seconds()));
        let _ = dir.put("asked", &file("json"), v.to_string().as_bytes());
        return;
    }
    // the picture first: the record says whether it is there
    let picture = s.picture.as_ref().map_err(String::clone).and_then(|jpeg| match jpeg.len() as u64 {
        0..=PICTURE_MAX => dir.put("asked", &file("jpg"), jpeg).map_err(|_| "it could not be saved".into()),
        _ => Err("it is too large to keep".into()),
    });
    let mut v = json!({ "job": job, "n": s.n, "times": s.times, "at": seconds(), "app": s.app, "what": s.what, "says": s.says, "why": s.why, "no_picture": picture.err() });
    v.as_object_mut().into_iter().for_each(|v| v.extend(of.as_object().cloned().unwrap_or_default()));
    if dir.put("asked", &file("json"), v.to_string().as_bytes()).is_err() {
        remove(state, |j, n| j == job && n == s.n);
    }
    let at = |name: &String| fs::metadata(state.join("desk-jobs/asked").join(name)).and_then(|m| m.modified()).ok();
    let mut records: Vec<_> = names(state).into_iter().filter(|n| n.ends_with(".json") && of_name(n).is_some()).map(|n| (at(&n), n)).collect();
    records.sort();
    for (_, old) in records.iter().rev().skip(MOST) {
        remove(state, |j, n| of_name(old) == Some((j, n)));
    }
}

/// The highest number of a job that has a file here, 0: none.
pub(super) fn last(state: &Path, job: &str) -> u8 {
    names(state).iter().filter_map(|f| of_name(f)).filter(|f| f.0 == job).map(|f| f.1).max().unwrap_or(0)
}

fn remove(state: &Path, which: impl Fn(&str, u8) -> bool) {
    let Some(dir) = folder(state) else { return };
    names(state).iter().filter(|f| of_name(f).is_some_and(|(job, n)| which(job, n))).for_each(|f| dir.remove(f));
}

/// Whose acts are one thing for the user: those of an automation, or of a run.
pub(crate) fn whose(v: &Value) -> String {
    let text = |k: &str| v[k].as_str().filter(|t| !t.is_empty());
    let by = if v["kind"] == "task" { "title" } else { "space" };
    format!("{}:{}", text("kind").unwrap_or(""), text(by).or(text("job")).unwrap_or(""))
}

/// When an act was last tried, in ms since 1970.
pub(crate) fn time(v: &Value) -> u64 {
    (v["at"].as_f64().unwrap_or(0.0) * 1000.0) as u64
}

/// The user is done with these acts up to this time: what was tried later they did not see yet.
pub(crate) fn done(state: &Path, of: &str, until: u64) {
    for v in all(state).iter().filter(|v| whose(v) == of && time(v) <= until) {
        remove(state, |j, n| v["job"] == j && v["n"] == n);
    }
}

/// What is there, with the acts of one run or automation together, the newest first, after what is too old went.
pub(crate) fn all(state: &Path) -> Vec<Value> {
    let Some(dir) = folder(state) else { return vec![] };
    for name in names(state) {
        if dir.modified(&name).and_then(|m| m.elapsed().ok()).is_some_and(|age| age > KEPT) {
            dir.remove(&name);
        }
    }
    let mut all: Vec<Value> = names(state).iter().filter(|n| n.ends_with(".json") && of_name(n).is_some())
        .filter_map(|n| serde_json::from_slice(&dir.read(n, RECORD_MAX)?).ok()).collect();
    all.sort_by_key(|v| (whose(v), std::cmp::Reverse(time(v))));
    all
}

/// The picture of one act.
pub(crate) fn picture(state: &Path, job: &str, n: u8) -> Option<Vec<u8>> {
    if !jobs::valid_id(job) {
        return None;
    }
    folder(state)?.read(&format!("{job}-{n}.jpg"), PICTURE_MAX)
}
