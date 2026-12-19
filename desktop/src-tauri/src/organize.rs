// How the user organizes the sidebar and the inbox, saved in `<state>/organize.json`:
//
//   {"pinned":   ["run:<space>", "chat:<id>"],          shown on top of the run or chat list
//    "archived": ["<space>"],                           runs hidden from the list (the Archived filter shows them)
//    "sections": [{"name": "Release", "items": ["run:<space>", "chat:<id>"]}],
//    "views":    [{"name": "Failing", "mode": "runs", "filter": "failed", "q": "", "project": "<repo>", "icon": "flag", "color": "red",
//                  "sort": "name", "since": "week", "pr": "with", "hide": ["progress"]}],
//    "snoozed":  {"<inbox item id>": <unix ms>}}       hidden from the inbox until then
//
// Each key is replaced whole by `set_organize` after it is checked. A missing file is empty; an unreadable
// one reads as empty and is kept as `organize.json.bad` at the next save, so a bad file never costs data.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::{read_json, state_dir};

const NAME_MAX: usize = 60;
// a saved view's optional look: the UI draws these names, nothing else
const VIEW_ICONS: &[&str] = &["bookmark", "star", "flag", "bug", "rocket", "zap", "eye", "clock"];
const VIEW_COLORS: &[&str] = &["gray", "red", "orange", "yellow", "green", "teal", "blue", "purple", "pink"];
// how a view sorts and narrows the list, and the row fields it hides
const VIEW_SORTS: &[&str] = &["activity", "created", "name"];
const VIEW_SINCE: &[&str] = &["day", "week", "month"];
const VIEW_PR: &[&str] = &["with", "without"];
const VIEW_FIELDS: &[&str] = &["status", "project", "progress", "branch", "pr"];
const LIST_MAX: usize = 2000;

fn file(state: &Path) -> PathBuf {
    state.join("organize.json")
}

fn empty() -> Value {
    json!({ "pinned": [], "archived": [], "sections": [], "views": [], "snoozed": {} })
}

fn strings(v: &Value) -> Result<Vec<String>, String> {
    let list = v.as_array().ok_or("expected a list")?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for x in list {
        let s = x.as_str().ok_or("expected a list of text")?;
        if s.is_empty() || s.len() > 4096 {
            return Err("an entry is empty or too long".into());
        }
        if seen.insert(s) {
            out.push(s.to_string());
        }
    }
    if out.len() > LIST_MAX {
        return Err("too many entries".into());
    }
    Ok(out)
}

fn name(v: &Value) -> Result<String, String> {
    let n = v.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if n.is_empty() || n.chars().count() > NAME_MAX || n.chars().any(char::is_control) {
        return Err(format!("give it a name (at most {NAME_MAX} characters)"));
    }
    Ok(n)
}

fn text(v: &Value, key: &str, max: usize) -> Result<String, String> {
    let s = v.get(key).and_then(Value::as_str).unwrap_or("");
    if s.chars().count() > max {
        return Err(format!("{key} is too long"));
    }
    Ok(s.to_string())
}

/// `value` checked and cleaned for `key`; an error names what is wrong.
fn normalize(key: &str, value: &Value) -> Result<Value, String> {
    match key {
        "pinned" | "archived" => Ok(json!(strings(value)?)),
        "sections" | "views" => {
            let list = value.as_array().ok_or("expected a list")?;
            if list.len() > 50 {
                return Err("at most 50".into());
            }
            let (mut names, mut placed, mut out) = (HashSet::new(), HashSet::new(), Vec::new());
            for v in list {
                let n = name(v)?;
                if !names.insert(n.to_lowercase()) {
                    return Err(format!("the name {n:?} is used twice"));
                }
                out.push(if key == "sections" {
                    // an item sits in one section at most: the first one that lists it
                    let items: Vec<String> = strings(v.get("items").unwrap_or(&json!([])))?
                        .into_iter().filter(|i| placed.insert(i.clone())).collect();
                    json!({ "name": n, "items": items })
                } else {
                    let mode = v.get("mode").and_then(Value::as_str).unwrap_or("runs");
                    if mode != "runs" && mode != "chat" {
                        return Err("a view is of runs or chats".into());
                    }
                    let mut view = json!({ "name": n, "mode": mode, "filter": text(v, "filter", 20)?, "q": text(v, "q", 200)?,
                                           "project": text(v, "project", 4096)? });
                    for (k, allowed) in [("icon", VIEW_ICONS), ("color", VIEW_COLORS), ("sort", VIEW_SORTS), ("since", VIEW_SINCE), ("pr", VIEW_PR)] {
                        match v.get(k).and_then(Value::as_str) {
                            None | Some("") => {}
                            Some(x) if allowed.contains(&x) => view[k] = json!(x),
                            Some(x) => return Err(format!("unknown {k} {x:?}")),
                        }
                    }
                    if let Some(h) = v.get("hide").filter(|h| !h.is_null()) {
                        let hide = strings(h)?;
                        if let Some(bad) = hide.iter().find(|f| !VIEW_FIELDS.contains(&f.as_str())) {
                            return Err(format!("unknown field {bad:?}"));
                        }
                        if !hide.is_empty() {
                            view["hide"] = json!(hide);
                        }
                    }
                    view
                });
            }
            Ok(json!(out))
        }
        "snoozed" => {
            let m = value.as_object().ok_or("expected an object")?;
            if m.len() > LIST_MAX {
                return Err("too many entries".into());
            }
            let mut out = Map::new();
            for (id, until) in m {
                let t = until.as_u64().filter(|t| *t > 0).ok_or("a snooze time is a positive number of ms")?;
                out.insert(id.clone(), json!(t));
            }
            Ok(Value::Object(out))
        }
        _ => Err(format!("unknown key {key:?}")),
    }
}

/// The saved state with every key present; `None` when the file exists but cannot be read.
fn load(state: &Path) -> Option<Value> {
    let p = file(state);
    if !p.exists() {
        return Some(empty());
    }
    let raw = read_json(&p)?;
    let mut doc = empty();
    for (k, v) in doc.as_object_mut()? {
        // a key that does not check out keeps its default; the rest still count
        if let Some(n) = raw.get(k.as_str()).and_then(|x| normalize(k, x).ok()) {
            *v = n;
        }
    }
    Some(doc)
}

pub(crate) fn load_or_empty(state: &Path) -> Value {
    load(state).unwrap_or_else(empty)
}

/// Inbox ids snoozed until a time still ahead of `now` (unix ms).
pub(crate) fn snoozed(state: &Path, now: u64) -> HashMap<String, u64> {
    load_or_empty(state)["snoozed"].as_object().into_iter().flatten()
        .filter_map(|(k, v)| v.as_u64().filter(|t| *t > now).map(|t| (k.clone(), t)))
        .collect()
}

fn set_in(state: &Path, key: &str, value: &Value) -> Result<Value, String> {
    let clean = normalize(key, value)?;
    let p = file(state);
    fs::create_dir_all(state).map_err(|e| e.to_string())?;
    let mut doc = match load(state) {
        Some(d) => d,
        None => {
            fs::rename(&p, state.join("organize.json.bad")).map_err(|e| e.to_string())?;
            empty()
        }
    };
    doc[key] = clean;
    let tmp = state.join("organize.json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&doc).unwrap())
        .and_then(|_| fs::rename(&tmp, &p))
        .map_err(|e| e.to_string())?;
    Ok(doc)
}

#[tauri::command]
pub fn get_organize() -> Value {
    load_or_empty(&state_dir())
}

/// Replace one key (`pinned`, `archived`, `sections`, `views`, `snoozed`). Returns the whole state.
#[tauri::command]
pub fn set_organize(key: String, value: Value) -> Result<Value, String> {
    set_in(&state_dir(), &key, &value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-organize-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pins_archive_sections_views_and_snoozes_round_trip() {
        let st = tmp("trip");
        assert_eq!(load_or_empty(&st), empty());
        set_in(&st, "pinned", &json!(["run:/r/.practorum/run-1", "chat:c1", "chat:c1"])).unwrap();
        set_in(&st, "archived", &json!(["/r/.practorum/run-2"])).unwrap();
        set_in(&st, "sections", &json!([{"name": " Release ", "items": ["run:/a", "chat:c2"]},
                                        {"name": "Later", "items": ["run:/a", "run:/b"]}])).unwrap();
        set_in(&st, "views", &json!([{"name": "Failing", "mode": "runs", "filter": "failed", "q": "api", "project": "/r"}])).unwrap();
        set_in(&st, "snoozed", &json!({"failed:/r/.practorum/run-3": 2_000_000_000_000u64, "plan:/x": 5})).unwrap();

        let doc = load_or_empty(&st);
        assert_eq!(doc["pinned"], json!(["run:/r/.practorum/run-1", "chat:c1"]));
        assert_eq!(doc["archived"], json!(["/r/.practorum/run-2"]));
        // names are trimmed; an item is in one section only
        assert_eq!(doc["sections"], json!([{"name": "Release", "items": ["run:/a", "chat:c2"]}, {"name": "Later", "items": ["run:/b"]}]));
        assert_eq!(doc["views"][0], json!({"name": "Failing", "mode": "runs", "filter": "failed", "q": "api", "project": "/r"}));
        assert_eq!(doc["snoozed"]["failed:/r/.practorum/run-3"], 2_000_000_000_000u64);
        // only snoozes still ahead count
        let s = snoozed(&st, 1_000);
        assert_eq!(s.len(), 1);
        assert_eq!(s["failed:/r/.practorum/run-3"], 2_000_000_000_000u64);
    }

    #[test]
    fn bad_values_are_refused_and_change_nothing() {
        let st = tmp("bad");
        set_in(&st, "pinned", &json!(["chat:c1"])).unwrap();
        assert!(set_in(&st, "nope", &json!([])).is_err());
        assert!(set_in(&st, "pinned", &json!([1])).is_err());
        assert!(set_in(&st, "sections", &json!([{"name": ""}])).is_err());
        assert!(set_in(&st, "sections", &json!([{"name": "A"}, {"name": "a"}])).is_err());
        assert!(set_in(&st, "views", &json!([{"name": "x", "mode": "files"}])).is_err());
        assert!(set_in(&st, "snoozed", &json!({"a": "tomorrow"})).is_err());
        assert_eq!(load_or_empty(&st)["pinned"], json!(["chat:c1"]));
    }

    #[test]
    fn a_view_keeps_icon_and_color_and_refuses_unknown_ones() {
        let st = tmp("view-look");
        set_in(&st, "views", &json!([{"name": "Hot", "mode": "runs", "filter": "", "q": "", "project": "", "icon": "flag", "color": "red"},
                                     {"name": "Plain", "mode": "chat"}])).unwrap();
        let doc = load_or_empty(&st);
        assert_eq!((&doc["views"][0]["icon"], &doc["views"][0]["color"]), (&json!("flag"), &json!("red")));
        assert!(doc["views"][1].get("icon").is_none() && doc["views"][1].get("color").is_none());
        assert!(set_in(&st, "views", &json!([{"name": "x", "icon": "<svg>"}])).is_err());
        assert!(set_in(&st, "views", &json!([{"name": "x", "color": "#ff0000"}])).is_err());
        assert_eq!(load_or_empty(&st)["views"][0]["icon"], "flag");
    }

    #[test]
    fn a_view_keeps_its_sort_range_pr_and_hidden_fields() {
        let st = tmp("view-shape");
        set_in(&st, "views", &json!([{"name": "Tidy", "mode": "runs", "sort": "name", "since": "week", "pr": "with", "hide": ["progress", "branch"]}])).unwrap();
        let v = &load_or_empty(&st)["views"][0];
        assert_eq!((&v["sort"], &v["since"], &v["pr"], &v["hide"]), (&json!("name"), &json!("week"), &json!("with"), &json!(["progress", "branch"])));
        assert!(set_in(&st, "views", &json!([{"name": "x", "sort": "size"}])).is_err());
        assert!(set_in(&st, "views", &json!([{"name": "x", "hide": ["secret"]}])).is_err());
    }

    #[test]
    fn a_missing_or_corrupt_file_is_safe() {
        let st = tmp("corrupt");
        fs::write(file(&st), "{not json").unwrap();
        assert_eq!(load_or_empty(&st), empty());
        assert!(snoozed(&st, 0).is_empty());
        // the next save keeps the bad file aside
        set_in(&st, "pinned", &json!(["chat:c1"])).unwrap();
        assert_eq!(fs::read_to_string(st.join("organize.json.bad")).unwrap(), "{not json");
        assert_eq!(load_or_empty(&st)["pinned"], json!(["chat:c1"]));
        // a readable file with one bad key keeps the others
        fs::write(file(&st), r#"{"pinned": "x", "archived": ["/s"]}"#).unwrap();
        let doc = load_or_empty(&st);
        assert_eq!(doc["pinned"], json!([]));
        assert_eq!(doc["archived"], json!(["/s"]));
    }
}
