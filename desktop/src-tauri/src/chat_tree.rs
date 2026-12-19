// A chat's fork family: forks, rewinds and hand-offs record their parent chat (`parent`) and the message they branch
// off at (`parent_at`) in meta.json; the tree is read back from those files (older chats: see `parents_of`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use super::{chat_dir, chats_root, read_json};

const MAX_NODES: usize = 500;

/// The family of a chat, from its oldest ancestor still there: {id, title, at, archived, updated, children: [...]}.
#[tauri::command(async)]
pub fn chat_tree(id: String) -> Result<Value, String> {
    chat_tree_in(&chats_root(), &id)
}

pub(crate) fn chat_tree_in(root: &Path, id: &str) -> Result<Value, String> {
    chat_dir(root, id)?;
    let metas: HashMap<String, Value> = fs::read_dir(root).into_iter().flatten().flatten()
        .filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), read_json(&e.path().join("meta.json"))?)))
        .collect();
    if !metas.contains_key(id) {
        return Err("no such chat".into());
    }
    let parents = parents_of(root, &metas);
    let parent = |c: &str| parents.get(c).cloned();
    let (mut top, mut seen) = (id.to_string(), HashSet::from([id.to_string()]));
    while let Some(p) = parent(&top) {
        if !seen.insert(p.clone()) {
            break;   // a loop of parents (a hand-edited file): stop where it closes
        }
        top = p;
    }
    let mut kids: HashMap<String, Vec<String>> = HashMap::new();
    for c in metas.keys() {
        if let Some(p) = parent(c) {
            kids.entry(p).or_default().push(c.clone());
        }
    }
    let mut placed = HashSet::new();
    Ok(node(&top, &metas, &kids, &mut placed))
}

/// Each chat's parent: the one its meta names, else (a chat from before chats named it) a guess from its thread: a
/// hand-off starts with the notice naming its chat; an old fork or rewind copy has its chat's title plus a suffix and
/// starts with the same record.
fn parents_of(root: &Path, metas: &HashMap<String, Value>) -> HashMap<String, String> {
    const SUFFIXES: [&str; 2] = [" (fork)", " (before rewind)"];
    let mut firsts: HashMap<String, Option<String>> = HashMap::new();
    let mut first = |c: &str| firsts.entry(c.to_string()).or_insert_with(|| first_record(&root.join(c))).clone();
    let mut out = HashMap::new();
    let mut ids: Vec<&String> = metas.keys().collect();
    ids.sort();
    for c in ids {
        let m = &metas[c];
        if let Some(p) = m["parent"].as_str() {
            if metas.contains_key(p) {
                out.insert(c.clone(), p.to_string());
            }
            continue;
        }
        let Some(line) = first(c) else { continue };
        let rec: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        if rec["event"] == "notice" && rec["kind"] == "handoff" && rec.get("summary").is_some() {
            if let Some(p) = rec["chat"].as_str().filter(|p| *p != c && metas.contains_key(*p)) {
                out.insert(c.clone(), p.to_string());
            }
            continue;
        }
        let title = m["title"].as_str().unwrap_or("");
        let Some(stem) = SUFFIXES.iter().find_map(|s| title.strip_suffix(s)) else { continue };
        let mut cands: Vec<&String> = metas.iter().filter(|(k, v)| *k != c && v["title"].as_str() == Some(stem)).map(|(k, _)| k).collect();
        cands.sort();
        if let Some(p) = cands.into_iter().find(|k| first(k).as_deref() == Some(line.as_str())) {
            out.insert(c.clone(), p.clone());
        }
    }
    out
}

/// The first line of a chat's thread (read at most 1 MB of it).
fn first_record(dir: &Path) -> Option<String> {
    use std::io::{BufRead, Read};
    let mut line = String::new();
    std::io::BufReader::new(fs::File::open(dir.join("messages.jsonl")).ok()?.take(1 << 20)).read_line(&mut line).ok()?;
    Some(line.trim_end().to_string()).filter(|l| !l.is_empty())
}

fn node(id: &str, metas: &HashMap<String, Value>, kids: &HashMap<String, Vec<String>>, placed: &mut HashSet<String>) -> Value {
    placed.insert(id.to_string());
    let m = &metas[id];
    let mut children: Vec<&String> = kids.get(id).into_iter().flatten().filter(|c| !placed.contains(*c)).collect();
    children.sort_by_key(|c| (metas[*c]["parent_at"].as_u64().unwrap_or(0), (*c).clone()));
    let mut out = Vec::new();
    for c in children {
        if placed.len() >= MAX_NODES {
            break;
        }
        out.push(node(c, metas, kids, placed));
    }
    json!({ "id": id, "title": m["title"], "at": m["parent_at"], "archived": m["archived"].as_bool().unwrap_or(false),
            "updated": m["updated"], "children": out })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::chat_tools::{fork_in, rewind_in};
    use serde_json::{json, Value};
    use std::fs;

    fn root(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("practorum-tree-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("a1")).unwrap();
        fs::write(root.join("a1/meta.json"), json!({"id": "a1", "title": "Plan", "session_id": "s1"}).to_string()).unwrap();
        let recs = [json!({"event": "turn_start"}), json!({"event": "user", "text": "one"}), json!({"event": "agent_message", "text": "ok"}),
                    json!({"event": "turn_done"}), json!({"event": "turn_start"}), json!({"event": "user", "text": "two"}),
                    json!({"event": "turn_done"})];
        fs::write(root.join("a1/messages.jsonl"), recs.iter().map(|r| format!("{r}\n")).collect::<String>()).unwrap();
        root
    }

    #[test]
    fn fork_records_its_parent_and_the_tree_lists_the_family() {
        let root = root("family");
        let f1 = fork_in(&root, "a1").unwrap();
        let f2 = fork_in(&root, "a1").unwrap();
        let grand = fork_in(&root, &f1).unwrap();
        let meta = crate::read_json(&root.join(&f1).join("meta.json")).unwrap();
        assert_eq!((meta["parent"].as_str(), meta["parent_at"].as_u64()), (Some("a1"), Some(7)));
        // a rewind keeps what it drops in an archived copy: a branch off where the rewind cut
        rewind_in(&root, "a1", 5).unwrap();
        fs::create_dir_all(root.join("ff")).unwrap();
        fs::write(root.join("ff/meta.json"), json!({"id": "ff", "title": "other"}).to_string()).unwrap();

        // asked from anywhere in the family, the tree starts at its root
        let t = chat_tree_in(&root, &grand).unwrap();
        assert_eq!(t["id"], "a1");
        let kids: Vec<&str> = t["children"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
        assert_eq!(kids.len(), 3, "two forks and the rewind's copy: {t}");
        assert!(kids.contains(&f1.as_str()) && kids.contains(&f2.as_str()));
        let copy = t["children"].as_array().unwrap().iter().find(|c| c["archived"] == true).unwrap();
        assert_eq!(copy["at"].as_u64(), Some(4));
        let one = t["children"].as_array().unwrap().iter().find(|c| c["id"] == f1.as_str()).unwrap();
        assert_eq!(one["children"][0]["id"], grand.as_str());
        assert!(!t.to_string().contains("\"ff\""), "a chat outside the family is not in it");

        // a parent that is gone: the oldest one still there is the root; a loop of parents ends
        fs::remove_dir_all(root.join("a1")).unwrap();
        assert_eq!(chat_tree_in(&root, &grand).unwrap()["id"], f1.as_str());
        crate::chat_tools::update_meta(&root.join(&f1), |m| { m.insert("parent".into(), json!(grand)); }).unwrap();
        let t = chat_tree_in(&root, &grand).unwrap();
        assert!(t["id"] == f1.as_str() || t["id"] == grand.as_str());
        assert!(chat_tree_in(&root, "../x").is_err());
    }

    #[test]
    fn older_hand_offs_and_copies_without_a_parent_are_placed_under_their_chat() {
        let root = root("older");
        let first = fs::read_to_string(root.join("a1/messages.jsonl")).unwrap().lines().next().unwrap().to_string();
        let chat = |id: &str, title: &str, lines: &[String], extra: Value| {
            fs::create_dir_all(root.join(id)).unwrap();
            let mut m = json!({"id": id, "title": title});
            m.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            fs::write(root.join(id).join("meta.json"), m.to_string()).unwrap();
            fs::write(root.join(id).join("messages.jsonl"), lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        };
        // a hand-off made before chats named their parent: its thread starts with the hand-off notice
        let notice = json!({"event": "notice", "kind": "handoff", "chat": "a1", "text": "Handed off from \u{201c}Plan\u{201d} with this summary", "summary": "s"});
        chat("b1", "Plan (hand-off)", &[notice.to_string(), json!({"event": "turn_done"}).to_string()], json!({}));
        // an old fork and an old rewind copy: the title of their chat plus a suffix, and its first record
        chat("c1", "Plan (fork)", &[first.clone(), json!({"event": "user", "text": "more"}).to_string()], json!({"fork": true}));
        chat("d1", "Plan (before rewind)", &[first.clone()], json!({"archived": true}));
        // the same title but another thread, and a notice that names a chat that is gone: not placed
        chat("e1", "Plan (fork)", &[json!({"event": "user", "text": "other"}).to_string()], json!({}));
        chat("f0", "Gone (hand-off)", &[json!({"event": "notice", "kind": "handoff", "chat": "zz", "summary": "s"}).to_string()], json!({}));

        let t = chat_tree_in(&root, "b1").unwrap();
        assert_eq!(t["id"], "a1", "{t}");
        let mut kids: Vec<&str> = t["children"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
        kids.sort();
        assert_eq!(kids, ["b1", "c1", "d1"], "{t}");
        assert_eq!(chat_tree_in(&root, "e1").unwrap()["children"].as_array().unwrap().len(), 0);
        assert_eq!(chat_tree_in(&root, "f0").unwrap()["id"], "f0");
        // a recorded parent wins over a guess
        crate::chat_tools::update_meta(&root.join("c1"), |m| { m.insert("parent".into(), json!("b1")); }).unwrap();
        let t = chat_tree_in(&root, "a1").unwrap();
        let h = t["children"].as_array().unwrap().iter().find(|c| c["id"] == "b1").unwrap();
        assert_eq!(h["children"][0]["id"], "c1", "{t}");
    }
}
