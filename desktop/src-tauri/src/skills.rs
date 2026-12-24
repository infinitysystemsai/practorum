// Skills and plugins the agent CLIs use, for Settings → Skills.
//
// The `claude` CLI reads skills from `~/.claude/skills/<name>/SKILL.md` (user) and
// `<repo>/.claude/skills/<name>/SKILL.md` (project). Its plugins are listed in
// `~/.claude/plugins/installed_plugins.json` (`{"plugins": {"<name>@<marketplace>": [{"scope", "installPath",
// "version", "projectPath"?}]}}`), each with skills in `<installPath>/skills/<name>/SKILL.md`. `enabledPlugins` in the
// scope's settings file says which plugins are on; `claude plugin enable|disable` changes it. A user or project
// skill is turned off with `"skillOverrides": {"<name>": "off"}` in `~/.claude/settings.json`.
// Codex reads `~/.codex/skills/<name>/SKILL.md` (its own in `skills/.system`) and plugins in
// `~/.codex/plugins/cache/<marketplace>/<plugin>/<version>/`. Those are shown read-only.
//
// Reads and writes stay inside these roots: a path is canonicalized and must lie under a root's canonical
// path, so `..` and symlinks that lead out are refused. A skill folder that links out is listed without
// being read. `PRACTORUM_CLAUDE_HOME` and `PRACTORUM_CODEX_HOME` point the app at other folders.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Map, Value};

use super::{files::read_capped, read_json};
use crate::grants::NoGrants as _;

pub(crate) struct Homes {
    claude: PathBuf,
    codex: PathBuf,
}

fn homes() -> Homes {
    let home = crate::wsl::home();
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    Homes {
        claude: var("PRACTORUM_CLAUDE_HOME").unwrap_or_else(|| home.join(".claude")),
        codex: var("PRACTORUM_CODEX_HOME").or_else(|| var("CODEX_HOME")).unwrap_or_else(|| home.join(".codex")),
    }
}

/// The folder of the `claude` CLI, whose `skills` are the user's own.
pub(crate) fn claude_home() -> PathBuf {
    homes().claude
}

/// `name: value` pairs of a SKILL.md front matter (the block between the first two `---` lines).
/// Handles plain, quoted and `>` / `|` block values: enough for name and description.
pub(crate) fn front_matter(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return out;
    }
    let block: Vec<&str> = lines.take_while(|l| l.trim_end() != "---").collect();
    let indented = |l: &str| l.starts_with([' ', '\t']);
    let mut i = 0;
    while i < block.len() {
        let line = block[i];
        i += 1;
        if indented(line) || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim();
        let mut more = Vec::new();
        while i < block.len() && (indented(block[i]) || block[i].trim().is_empty()) {
            more.push(block[i].trim());
            i += 1;
        }
        let value = if v.starts_with('|') {
            more.join("\n").trim().to_string()
        } else if v.starts_with('>') || (!v.starts_with(['"', '\'']) && !more.is_empty()) {
            let head = if v.starts_with('>') { "" } else { v };
            std::iter::once(head).chain(more).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
        } else if v.starts_with('"') {
            serde_json::from_str::<String>(v).unwrap_or_else(|_| v.trim_matches('"').to_string())
        } else if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
            v[1..v.len() - 1].replace("''", "'")
        } else {
            v.to_string()
        };
        out.insert(k.trim().to_string(), value);
    }
    out
}

/// The text after the front matter.
fn body_of(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else { return text };
    match rest.find("\n---") {
        Some(end) => rest[end + 4..].split_once('\n').map(|(_, b)| b).unwrap_or(""),
        None => text,
    }
}

/// `path` canonicalized, if it lies inside `root` (also canonicalized).
fn under(root: &Path, path: &Path) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    path.canonicalize().ok().filter(|p| p.starts_with(&root))
}

fn settings_of(path: &Path) -> Value {
    read_json(path).unwrap_or(json!({}))
}

/// The settings file that holds `enabledPlugins` for a plugin installed in `scope`.
fn plugin_settings(h: &Homes, scope: &str, project: &str) -> PathBuf {
    match scope {
        "project" => Path::new(project).join(".claude").join("settings.json"),
        "local" => Path::new(project).join(".claude").join("settings.local.json"),
        _ => h.claude.join("settings.json"),
    }
}

/// `enabled = true|false` under `[plugins."<id>"]` in Codex's config.toml; None when not set.
fn codex_enabled(config: &str, id: &str) -> Option<bool> {
    let head = format!("[plugins.\"{id}\"]");
    let mut lines = config.lines().skip_while(|l| l.trim() != head).skip(1);
    lines.by_ref().take_while(|l| !l.trim_start().starts_with('['))
        .find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == "enabled").map(|(_, v)| v.trim() == "true"))
}

fn plugin_description(dir: &Path, manifests: &[&str]) -> String {
    manifests.iter().find_map(|m| read_json(&dir.join(m)))
        .and_then(|v| v.get("description").and_then(Value::as_str).map(String::from)).unwrap_or_default()
}

/// Installed plugins, each with the folder its skills are in (`skills_dir`, not sent on).
fn plugins(h: &Homes, repo: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let installed = read_json(&h.claude.join("plugins").join("installed_plugins.json")).unwrap_or(json!({}));
    let repo_real = fs::canonicalize(repo).ok();
    for (id, entries) in installed["plugins"].as_object().into_iter().flatten() {
        for e in entries.as_array().into_iter().flatten() {
            let scope = e["scope"].as_str().unwrap_or("user");
            let project = e["projectPath"].as_str().unwrap_or("");
            // a plugin installed for another project is not used here
            if scope != "user" && (project.is_empty() || fs::canonicalize(project).ok() != repo_real) {
                continue;
            }
            let Some(dir) = e["installPath"].as_str().and_then(|p| under(&h.claude.join("plugins"), Path::new(p))) else { continue };
            let enabled = settings_of(&plugin_settings(h, scope, project))["enabledPlugins"][id].as_bool().unwrap_or(false);
            out.push(json!({ "id": id, "name": id.split('@').next().unwrap_or(id), "cli": "claude", "scope": scope,
                             "project": project, "version": e["version"].as_str().unwrap_or(""), "enabled": enabled,
                             "description": plugin_description(&dir, &[".claude-plugin/plugin.json"]),
                             "path": dir, "skills_dir": dir.join("skills") }));
        }
    }
    let config = fs::read_to_string(h.codex.join("config.toml")).unwrap_or_default();
    let cache = h.codex.join("plugins").join("cache");
    for market in sorted_dirs(&cache) {
        for plugin in sorted_dirs(&market) {
            // the newest version folder is the one in use
            let Some(dir) = sorted_dirs(&plugin).into_iter()
                .max_by_key(|d| fs::metadata(d).and_then(|m| m.modified()).ok()) else { continue };
            let Some(dir) = under(&cache, &dir) else { continue };
            let id = format!("{}@{}", file_name(&plugin), file_name(&market));
            out.push(json!({ "id": id, "name": file_name(&plugin), "cli": "codex", "scope": "user", "project": "",
                             "version": file_name(&dir), "enabled": codex_enabled(&config, &id),
                             "description": plugin_description(&dir, &[".codex-plugin/plugin.json", "plugin.json"]),
                             "path": dir, "skills_dir": dir.join("skills") }));
        }
    }
    out
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Folders in `dir` (following links), hidden ones left out, by name.
fn sorted_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.is_dir() && !file_name(p).starts_with('.')).collect();
    v.sort();
    v
}

/// The skills in one folder of skill folders.
fn scan(root: &Path, base: Value, off: &Map<String, Value>, out: &mut Vec<Value>) {
    let Ok(real_root) = root.canonicalize() else { return };
    for dir in sorted_dirs(root) {
        let md = dir.join("SKILL.md");
        let Ok(real) = md.canonicalize() else { continue };
        let mut s = base.clone();
        let folder = file_name(&dir);
        s["dir"] = json!(dir);
        s["path"] = json!(md);
        if real.starts_with(&real_root) && real.is_file() {
            let fm = read_capped(&real).map(|t| front_matter(&t)).unwrap_or_default();
            s["name"] = json!(fm.get("name").filter(|n| !n.is_empty()).cloned().unwrap_or(folder));
            s["description"] = json!(fm.get("description").cloned().unwrap_or_default());
        } else {
            // a link out of the root: named, never read
            s["name"] = json!(folder);
            s["description"] = json!("");
            s["linked"] = json!(real.parent());
        }
        if s["enabled"] == true {
            s["enabled"] = json!(off.get(s["name"].as_str().unwrap_or("")).and_then(Value::as_str) != Some("off"));
        }
        out.push(s);
    }
}

fn list_in(h: &Homes, repo: &str) -> Value {
    let settings = settings_of(&h.claude.join("settings.json"));
    let off = settings["skillOverrides"].as_object().cloned().unwrap_or_default();
    let mut skills = Vec::new();
    let base = |source: &str, cli: &str, plugin: &str, toggles: bool| {
        json!({ "source": source, "cli": cli, "plugin": plugin, "enabled": if toggles { json!(true) } else { Value::Null } })
    };
    scan(&h.claude.join("skills"), base("user", "claude", "", true), &off, &mut skills);
    if !repo.is_empty() {
        scan(&Path::new(repo).join(".claude").join("skills"), base("project", "claude", "", true), &off, &mut skills);
    }
    scan(&h.codex.join("skills"), base("codex", "codex", "", false), &off, &mut skills);
    scan(&h.codex.join("skills").join(".system"), base("codex", "codex", "", false), &off, &mut skills);
    let mut plugins = plugins(h, repo);
    for p in &mut plugins {
        let dir = PathBuf::from(p["skills_dir"].as_str().unwrap_or(""));
        let before = skills.len();
        scan(&dir, base("plugin", p["cli"].as_str().unwrap_or(""), p["id"].as_str().unwrap_or(""), false), &off, &mut skills);
        p["skills"] = json!(skills.len() - before);
        p.as_object_mut().unwrap().remove("skills_dir");
    }
    json!({ "skills": skills, "plugins": plugins })
}

/// The models the installed Codex offers, as (id, name): the CLI's own catalog cache (no network call), the entries it
/// lists, then the model set in config.toml. At most 20; an id of anything but letters, digits and `._:-` is left out.
fn codex_models_in(h: &Homes) -> Vec<(String, String)> {
    let ok = |id: &str| (1..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || "._:-".contains(c));
    let mut out: Vec<(String, String)> = Vec::new();
    let cache = read_json(&h.codex.join("models_cache.json")).unwrap_or_default();
    for m in cache["models"].as_array().into_iter().flatten().filter(|m| m["visibility"] == "list") {
        let id = m["slug"].as_str().unwrap_or("");
        if ok(id) {
            out.push((id.to_string(), m["display_name"].as_str().filter(|n| !n.is_empty()).unwrap_or(id).to_string()));
        }
    }
    let config = fs::read_to_string(h.codex.join("config.toml")).unwrap_or_default();
    let model = config.lines().take_while(|l| !l.trim_start().starts_with('['))
        .find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == "model").map(|(_, v)| v.trim().trim_matches(['"', '\'']).to_string()));
    if let Some(m) = model.filter(|m| ok(m) && !out.iter().any(|(id, _)| id == m)) {
        out.push((m.clone(), m));
    }
    out.truncate(20);
    out
}

#[tauri::command(async)]
pub fn codex_models() -> Vec<(String, String)> {
    codex_models_in(&homes())
}

/// Seconds since 1970 of a time as the catalog gives one: seconds or milliseconds, or an ISO date ("2026-01-02",
/// "2026-01-02T03:04:05Z", with a fraction or an offset such as "+01:00"); None for anything else.
fn when(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_f64() { return Some(if n > 1e11 { (n / 1000.0) as i64 } else { n as i64 }) }
    let s = v.as_str()?;
    let num = |a: usize, b: usize| s.get(a..b).filter(|x| x.bytes().all(|c| c.is_ascii_digit())).and_then(|x| x.parse::<i64>().ok());
    if s.get(4..5) != Some("-") || s.get(7..8) != Some("-") { return None }
    let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hh, mm, ss, rest) = if s.len() > 10 {
        if !matches!(s.get(10..11), Some("T" | " ")) || s.get(13..14) != Some(":") || s.get(16..17) != Some(":") { return None }
        (num(11, 13)?, num(14, 16)?, num(17, 19)?, s.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit()))
    } else { (0, 0, 0, "") };
    let off = match rest {
        "" | "Z" => 0,
        o if o.len() == 6 && o.as_bytes()[3] == b':' => {
            let n: i64 = o.get(1..3)?.parse::<i64>().ok()? * 3600 + o.get(4..6)?.parse::<i64>().ok()? * 60;  // get: a multi-byte char must not panic
            if o.starts_with('-') { -n } else if o.starts_with('+') { n } else { return None }
        }
        _ => return None,
    };
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };   // days from the civil date, March-based years
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * m + 2) / 5 + d - 1 - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss - off)
}

/// Codex's retired models as (old id, the id it runs as): catalog entries whose "upgrade" names another model and whose
/// retirement time has come (an upgrade alone is only offered); as practorum/engine/cli_agent.py codex_retired.
fn codex_retired_in(h: &Homes) -> Vec<(String, String)> {
    let ok = |id: &str| (1..=64).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || "._:-".contains(c));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let cache = read_json(&h.codex.join("models_cache.json")).unwrap_or_default();
    cache["models"].as_array().into_iter().flatten().filter_map(|m| {
        let (old, new) = (m["slug"].as_str()?, m["upgrade"]["model"].as_str()?);
        (old != new && ok(old) && ok(new) && when(&m["upgrade"]["retirement_at"]).is_some_and(|t| t <= now)).then(|| (old.to_string(), new.to_string()))
    }).collect()
}

#[tauri::command(async)]
pub fn codex_retired() -> Vec<(String, String)> {
    codex_retired_in(&homes())
}

/// The claude agent profiles (`agents/*.md`) of the user and, given, of a project, by name; a project's replaces the
/// user's of the same name. A name the CLI rule refuses, or a file whose real path leaves its folder, is left out.
fn agents_in(h: &Homes, project: Option<&Path>) -> Vec<Value> {
    let mut found: std::collections::BTreeMap<String, Value> = Default::default();
    let dirs = [(h.claude.join("agents"), "user")].into_iter().chain(project.map(|p| (p.join(".claude").join("agents"), "project")));
    for (dir, source) in dirs {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("md") || under(&dir, &path).is_none() {
                continue;
            }
            let fm = front_matter(&read_capped(&path).unwrap_or_default());
            let stem = file_name(&path).trim_end_matches(".md").to_string();
            let name = fm.get("name").cloned().filter(|n| !n.is_empty()).unwrap_or(stem);
            if valid_name(&name) {
                let description = fm.get("description").cloned().unwrap_or_default();
                found.insert(name.clone(), json!({ "name": name, "description": description, "source": source }));
            }
        }
    }
    found.into_values().collect()
}

/// The agent profiles a chat may run as: its folder's own too when that folder is trusted, the user's own while it is
/// undecided, and none when it is untrusted (the CLI finds a profile by name in the folder and the ones above it, and
/// the engine passes none there).
pub(crate) fn agents_for(h: &Homes, state: &Path, meta: &Value) -> Vec<Value> {
    let cwd = meta["cwd"].as_str().unwrap_or("");
    match crate::permissions::chat_untrusted_in(state, cwd, meta["untrusted"] == true) {
        Ok(true) => Vec::new(),
        Ok(false) if !cwd.is_empty() => agents_in(h, Some(Path::new(cwd))),
        _ => agents_in(h, None),
    }
}

/// The folders a SKILL.md may be read from.
fn roots(h: &Homes, repo: &str) -> Vec<PathBuf> {
    let mut v = vec![h.claude.join("skills"), h.claude.join("plugins"), h.codex.join("skills"), h.codex.join("plugins")];
    if !repo.is_empty() {
        v.push(Path::new(repo).join(".claude").join("skills"));
    }
    v
}

/// `path` if it is a SKILL.md inside one of the roots.
fn allowed(h: &Homes, repo: &str, path: &str) -> Result<PathBuf, String> {
    let p = Path::new(path);
    if !p.is_absolute() || p.file_name().is_none_or(|n| n != "SKILL.md") {
        return Err("not a SKILL.md".into());
    }
    let real = roots(h, repo).iter().find_map(|r| under(r, p)).ok_or("this file is not inside a skills folder")?;
    if !real.is_file() {
        return Err("not a file".into());
    }
    Ok(real)
}

fn read_in(h: &Homes, repo: &str, path: &str) -> Result<Value, String> {
    let text = read_capped(&allowed(h, repo, path)?)?;
    let fm = front_matter(&text);
    Ok(json!({ "name": fm.get("name").cloned().unwrap_or_default(), "description": fm.get("description").cloned().unwrap_or_default(),
               "body": body_of(&text) }))
}

/// Lower-case letters, digits and single hyphens, at most 64: the skill name rule of the agent CLIs.
pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && !name.starts_with('-') && !name.ends_with('-') && !name.contains("--")
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn create_in(h: &Homes, scope: &str, repo: &str, name: &str, description: &str, body: &str) -> Result<String, String> {
    if !valid_name(name) {
        return Err("name: lower-case letters, digits and hyphens (at most 64)".into());
    }
    let description = description.trim();
    if description.is_empty() || description.chars().count() > 1024 || description.chars().any(char::is_control) {
        return Err("description: one line, at most 1024 characters".into());
    }
    if body.len() > 100_000 {
        return Err("the instructions are too long (over 100 kB)".into());
    }
    let (home, root) = match scope {
        "user" => (h.claude.clone(), h.claude.join("skills")),
        "project" if !repo.is_empty() && Path::new(repo).is_dir() => (PathBuf::from(repo), Path::new(repo).join(".claude").join("skills")),
        "project" => return Err("open a project first".into()),
        _ => return Err("scope is user or project".into()),
    };
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    // `.claude` or `skills` must not be a link that leads elsewhere
    let root = under(&home, &root).ok_or("the skills folder leads outside its place")?;
    let dir = root.join(name);
    fs::create_dir(&dir).map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists {
        format!("a skill named {name} already exists")
    } else {
        e.to_string()
    })?;
    let text = format!("---\nname: {name}\ndescription: {}\n---\n\n{}\n", serde_json::to_string(description).unwrap(), body.trim_end());
    let md = dir.join("SKILL.md");
    fs::OpenOptions::new().write(true).create_new(true).open(&md)
        .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
        .map_err(|e| e.to_string())?;
    Ok(md.to_string_lossy().into_owned())
}

/// Turn a user or project skill on or off in `~/.claude/settings.json` (`skillOverrides`), keeping the rest
/// (its keys come back sorted: serde_json has no order-keeping map in this build).
fn set_enabled_in(h: &Homes, name: &str, enabled: bool) -> Result<(), String> {
    if name.is_empty() || name.len() > 128 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b)) {
        return Err("not a skill name".into());
    }
    let path = h.claude.join("settings.json");
    let mut doc = if path.exists() {
        read_json(&path).filter(Value::is_object).ok_or("settings.json could not be read, so it was left as it is")?
    } else {
        json!({})
    };
    let over = doc.as_object_mut().unwrap().entry("skillOverrides").or_insert(json!({}));
    let Some(over) = over.as_object_mut() else { return Err("skillOverrides in settings.json is not an object".into()) };
    if enabled {
        over.remove(name);
    } else {
        over.insert(name.into(), json!("off"));
    }
    fs::create_dir_all(&h.claude).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.practorum-tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&doc).unwrap() + "\n")
        .and_then(|_| fs::rename(&tmp, &path))
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn list_agents(id: String) -> Result<Vec<Value>, String> {
    let dir = crate::chat_dir(&crate::chats_root(), &id)?;
    let meta = read_json(&dir.join("meta.json")).ok_or("no such chat")?;
    Ok(agents_for(&homes(), &crate::state_dir(), &meta))
}

#[tauri::command(async)]
pub fn list_skills(repo: Option<String>) -> Value {
    let repo = repo.filter(|r| crate::permissions::known(r).is_ok());   // an unknown folder: the user's own skills only
    list_in(&homes(), repo.as_deref().unwrap_or(""))
}

/// A SKILL.md: its name and description and the text after the front matter.
#[tauri::command(async)]
pub fn read_skill(path: String, repo: Option<String>) -> Result<Value, String> {
    crate::permissions::known(repo.as_deref().unwrap_or(""))?;
    read_in(&homes(), repo.as_deref().unwrap_or(""), &path)
}

/// Show a skill's SKILL.md in its folder (only reveals; it never runs anything).
#[tauri::command(async)]
pub fn reveal_skill(path: String, repo: Option<String>) -> Result<(), String> {
    crate::permissions::known(repo.as_deref().unwrap_or(""))?;
    let full = allowed(&homes(), repo.as_deref().unwrap_or(""), &path)?;
    crate::files::reveal(&full)
}

/// A new skill folder with a SKILL.md, in `~/.claude/skills` (user) or `<repo>/.claude/skills` (project).
#[tauri::command(async)]
pub fn create_skill(scope: String, repo: Option<String>, name: String, description: String, body: String) -> Result<String, String> {
    crate::permissions::known(repo.as_deref().unwrap_or(""))?;
    create_in(&homes(), &scope, repo.as_deref().unwrap_or(""), &name, &description, &body)
}

#[tauri::command(async)]
pub fn set_skill_enabled(name: String, enabled: bool) -> Result<(), String> {
    set_enabled_in(&homes(), &name, enabled)
}

/// `claude plugin enable|disable <id> --scope <scope>`, run in the project for a project or local plugin.
#[tauri::command(async)]
pub fn set_plugin_enabled(id: String, enabled: bool, scope: String, project: Option<String>) -> Result<(), String> {
    crate::permissions::known(project.as_deref().unwrap_or(""))?;
    // a leading "-" would make an option of it
    let ok = |s: &str| s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    if !id.split_once('@').is_some_and(|(a, b)| ok(a) && ok(b)) {
        return Err("not a plugin id".into());
    }
    if !["user", "project", "local"].contains(&scope.as_str()) {
        return Err("scope is user, project or local".into());
    }
    let mut cmd = Command::new("claude");
    cmd.args(["plugin", if enabled { "enable" } else { "disable" }, &id, "--scope", &scope]);
    if scope != "user" {
        let dir = project.filter(|p| Path::new(p).is_dir()).ok_or("the plugin's project folder is missing")?;
        // the CLI reads the folder's own settings there (its marketplaces, hooks, helpers): only in a folder the user trusts
        crate::permissions::require_trusted_in(&crate::state_dir(), &dir)?;
        cmd.current_dir(dir);
    }
    let out = crate::wsl::inside(cmd).no_grants().output().map_err(|e| format!("could not start claude: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().chars().take(400).collect::<String>())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("practorum-skills-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn a_project_plugin_is_switched_only_in_a_trusted_folder() {
        let d = tmp("plugin-trust");   // nobody decided on it: no claude starts, the app asks first
        let e = set_plugin_enabled("p@m".into(), true, "project".into(), Some(d.to_string_lossy().into())).unwrap_err();
        assert!(e.starts_with(crate::permissions::ASK) || e.contains("not trusted"), "{e}");
    }

    fn skill(root: &Path, folder: &str, text: &str) {
        fs::create_dir_all(root.join(folder)).unwrap();
        fs::write(root.join(folder).join("SKILL.md"), text).unwrap();
    }

    fn homes_in(base: &Path) -> Homes {
        Homes { claude: base.join("claude"), codex: base.join("codex") }
    }

    #[test]
    fn codex_models_come_from_its_cache_and_config() {
        let base = std::env::temp_dir().join(format!("practorum-codex-models-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let h = homes_in(&base);
        assert!(codex_models_in(&h).is_empty());
        fs::create_dir_all(base.join("codex")).unwrap();
        fs::write(base.join("codex/config.toml"), "model = \"gpt-c\"\n[profiles.x]\nmodel = \"other\"\n").unwrap();
        fs::write(base.join("codex/models_cache.json"), json!({ "models": [
            { "slug": "gpt-a", "display_name": "GPT-A", "visibility": "list" },
            { "slug": "gpt-h", "display_name": "Hidden", "visibility": "hide" },
            { "slug": "gpt-b", "visibility": "list" },
            { "slug": "bad slug", "visibility": "list" }] }).to_string()).unwrap();
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(codex_models_in(&h), [s("gpt-a", "GPT-A"), s("gpt-b", "gpt-b"), s("gpt-c", "gpt-c")]);
    }

    #[test]
    fn codex_retired_models_are_those_past_their_retirement_with_an_upgrade() {
        let base = std::env::temp_dir().join(format!("practorum-codex-retired-{}", std::process::id()));
        let h = homes_in(&base);
        assert!(codex_retired_in(&h).is_empty());
        fs::create_dir_all(base.join("codex")).unwrap();
        let up = |to: &str, at: Value| json!({ "model": to, "migration_markdown": "Meet it", "retirement_at": at });
        fs::write(base.join("codex/models_cache.json"), json!({ "models": [
            { "slug": "gpt-old", "upgrade": up("gpt-new", json!("2020-01-01T00:00:00Z")) },
            { "slug": "gpt-ms", "upgrade": up("gpt-new", json!(1_000_000_000_000u64)) },
            { "slug": "gpt-off", "upgrade": up("gpt-new", json!("2020-01-01T10:00:00+02:00")) },
            { "slug": "gpt-later", "upgrade": up("gpt-new", json!("2999-01-01")) },
            { "slug": "gpt-offer", "upgrade": up("gpt-new", Value::Null) },
            { "slug": "gpt-bad", "upgrade": up("gpt new; rm", json!("2020-01-01")) },
            { "slug": "gpt-self", "upgrade": up("gpt-self", json!("2020-01-01")) },
            { "slug": "x", "upgrade": "gpt-new" }, "not a model"] }).to_string()).unwrap();
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(codex_retired_in(&h), [s("gpt-old", "gpt-new"), s("gpt-ms", "gpt-new"), s("gpt-off", "gpt-new")]);
        assert_eq!(when(&json!("1970-01-02")), Some(86400));
        assert_eq!(when(&json!("2000-03-01T00:00:00Z")), Some(951868800));
        assert_eq!(when(&json!("2000-03-01T01:00:00+01:00")), Some(951868800));
        assert_eq!(when(&json!("2000-03-01T00:00:00.123Z")), Some(951868800));
        assert_eq!(when(&json!("soon")), None);
        assert_eq!(when(&json!("2000-03-01T00:00:00é0:00")), None, "a multi-byte offset is refused, not a panic");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn agents_are_listed_from_the_user_and_only_a_trusted_project() {
        let base = std::env::temp_dir().join(format!("practorum-agents-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let h = homes_in(&base);
        let (user, repo, state) = (base.join("claude/agents"), base.join("repo"), base.join("state"));
        fs::create_dir_all(&user).unwrap();
        fs::create_dir_all(repo.join(".claude/agents")).unwrap();
        fs::create_dir_all(&state).unwrap();
        fs::write(user.join("reviewer.md"), "---\nname: reviewer\ndescription: Reviews code\n---\nYou review.").unwrap();
        fs::write(user.join("Bad Name.md"), "---\ndescription: x\n---\n").unwrap();
        fs::write(repo.join(".claude/agents/deploy.md"), "---\ndescription: Deploys\n---\n").unwrap();
        fs::write(repo.join(".claude/agents/notes.txt"), "not an agent").unwrap();
        let names = |v: &[Value]| v.iter().map(|a| a["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names(&agents_in(&h, None)), ["reviewer"]);
        let both = agents_in(&h, Some(&repo));
        assert_eq!(names(&both), ["deploy", "reviewer"]);
        assert_eq!(both[0]["source"], "project");
        let key = repo.canonicalize().unwrap().to_string_lossy().into_owned();
        let meta = json!({ "cwd": repo.to_string_lossy() });
        let trust = |v: Value| fs::write(state.join("trusted.json"), v.to_string()).unwrap();
        trust(json!({ &key: true }));
        assert_eq!(names(&agents_for(&h, &state, &meta)), ["deploy", "reviewer"]);
        trust(json!({ &key: false }));
        assert!(agents_for(&h, &state, &meta).is_empty(), "untrusted: none, since the CLI reads the folder's own by name");
        trust(json!({}));
        assert_eq!(names(&agents_for(&h, &state, &meta)), ["reviewer"], "undecided: the user's own only");
        trust(json!({ &key: true }));
        assert!(agents_for(&h, &state, &json!({ "cwd": repo.to_string_lossy(), "untrusted": true })).is_empty());
    }

    #[test]
    fn front_matter_reads_plain_quoted_and_block_values() {
        let fm = front_matter("---\nname: pdf\ndescription: >\n  Read PDFs\n  and forms.\nlicense: 'MIT'\n---\n# Body\n");
        assert_eq!(fm["name"], "pdf");
        assert_eq!(fm["description"], "Read PDFs and forms.");
        assert_eq!(fm["license"], "MIT");
        let fm = front_matter("---\nname: a\ndescription: \"Say \\\"hi\\\": now\"\n---\n");
        assert_eq!(fm["description"], "Say \"hi\": now");
        let fm = front_matter("---\ndescription: Long text\n  goes on here\nkeep: |\n  one\n  two\n---\n");
        assert_eq!(fm["description"], "Long text goes on here");
        assert_eq!(fm["keep"], "one\ntwo");
        assert!(front_matter("no front matter").is_empty());
        assert_eq!(body_of("---\nname: a\n---\n\nHello\n"), "\nHello\n");
        assert_eq!(body_of("plain"), "plain");
    }

    #[test]
    fn lists_user_project_plugin_and_codex_skills() {
        let base = tmp("list");
        let h = homes_in(&base);
        let repo = base.join("repo");
        skill(&h.claude.join("skills"), "writer", "---\nname: writer\ndescription: Writes things\n---\nbody");
        skill(&h.claude.join("skills"), "quiet", "---\nname: quiet\ndescription: Off\n---\n");
        skill(&repo.join(".claude").join("skills"), "deploy", "---\nname: deploy\ndescription: Ships it\n---\n");
        skill(&h.codex.join("skills"), "tables", "---\nname: tables\ndescription: Codex one\n---\n");
        let plug = h.claude.join("plugins").join("cache").join("mk").join("kit").join("1.0.0");
        skill(&plug.join("skills"), "lint", "---\nname: lint\ndescription: Lints\n---\n");
        fs::create_dir_all(plug.join(".claude-plugin")).unwrap();
        fs::write(plug.join(".claude-plugin").join("plugin.json"), r#"{"description": "A kit"}"#).unwrap();
        fs::write(h.claude.join("plugins").join("installed_plugins.json"), json!({"version": 2, "plugins": {
            "kit@mk": [{"scope": "user", "installPath": plug, "version": "1.0.0"}],
            "other@mk": [{"scope": "local", "installPath": plug, "projectPath": "/somewhere/else"}],
            "escape@mk": [{"scope": "user", "installPath": base.join("repo")}]}}).to_string()).unwrap();
        fs::write(h.claude.join("settings.json"), json!({"enabledPlugins": {"kit@mk": true}, "skillOverrides": {"quiet": "off"}}).to_string()).unwrap();
        let cp = h.codex.join("plugins").join("cache").join("bundled").join("pics").join("2.0");
        skill(&cp.join("skills"), "draw", "---\nname: draw\ndescription: Draws\n---\n");
        fs::write(h.codex.join("config.toml"), "[plugins.\"pics@bundled\"]\nenabled = false\n").unwrap();
        // a skill folder that links out of its root is listed, not read
        let outside = base.join("outside");
        skill(&outside, "x", "---\nname: secret\ndescription: never read\n---\n");
        std::os::unix::fs::symlink(outside.join("x"), h.claude.join("skills").join("linked")).unwrap();

        let v = list_in(&h, repo.to_str().unwrap());
        let by = |n: &str| v["skills"].as_array().unwrap().iter().find(|s| s["name"] == n).cloned().unwrap_or(Value::Null);
        assert_eq!(by("writer")["source"], "user");
        assert_eq!(by("writer")["description"], "Writes things");
        assert_eq!(by("writer")["enabled"], true);
        assert_eq!(by("quiet")["enabled"], false);
        assert_eq!(by("deploy")["source"], "project");
        assert_eq!(by("tables")["cli"], "codex");
        assert_eq!(by("tables")["enabled"], Value::Null);
        assert_eq!(by("lint")["plugin"], "kit@mk");
        assert_eq!(by("draw")["plugin"], "pics@bundled");
        assert_eq!(by("linked")["description"], "");
        assert!(by("linked")["linked"].as_str().unwrap().ends_with("outside/x"));
        assert!(by("secret").is_null());
        let plugins = v["plugins"].as_array().unwrap();
        let ids: Vec<&str> = plugins.iter().map(|p| p["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["kit@mk", "pics@bundled"], "other projects' and out-of-place plugins are left out");
        assert_eq!(plugins[0]["enabled"], true);
        assert_eq!(plugins[0]["description"], "A kit");
        assert_eq!(plugins[0]["skills"], 1);
        assert_eq!(plugins[1]["enabled"], false);
    }

    #[test]
    fn reading_stays_inside_the_skill_roots() {
        let base = tmp("read");
        let h = homes_in(&base);
        skill(&h.claude.join("skills"), "writer", "---\nname: writer\ndescription: Writes\n---\n# Writer\n");
        let md = h.claude.join("skills").join("writer").join("SKILL.md");
        let v = read_in(&h, "", md.to_str().unwrap()).unwrap();
        assert_eq!(v["description"], "Writes");
        assert_eq!(v["body"], "# Writer\n");
        // traversal, other files and links out are refused
        skill(&base.join("outside"), "x", "secret");
        let up = h.claude.join("skills").join("..").join("..").join("outside").join("x").join("SKILL.md");
        assert!(read_in(&h, "", up.to_str().unwrap()).is_err());
        fs::write(h.claude.join("skills").join("writer").join("notes.md"), "x").unwrap();
        assert!(read_in(&h, "", h.claude.join("skills").join("writer").join("notes.md").to_str().unwrap()).is_err());
        std::os::unix::fs::symlink(base.join("outside").join("x"), h.claude.join("skills").join("link")).unwrap();
        assert!(read_in(&h, "", h.claude.join("skills").join("link").join("SKILL.md").to_str().unwrap()).is_err());
        assert!(read_in(&h, "", "SKILL.md").is_err());
    }

    #[test]
    fn creating_a_skill_checks_the_name_and_place() {
        let base = tmp("create");
        let h = homes_in(&base);
        let repo = base.join("repo");
        fs::create_dir_all(&repo).unwrap();
        let p = create_in(&h, "user", "", "release-notes", "Write \"notes\": short", "# Steps\n").unwrap();
        let text = fs::read_to_string(&p).unwrap();
        assert!(p.ends_with("claude/skills/release-notes/SKILL.md"));
        assert_eq!(front_matter(&text)["description"], "Write \"notes\": short");
        assert_eq!(front_matter(&text)["name"], "release-notes");
        let p = create_in(&h, "project", repo.to_str().unwrap(), "deploy", "Ships", "go").unwrap();
        assert!(Path::new(&p).starts_with(repo.join(".claude").join("skills")));
        for bad in ["../up", "Bad", "a/b", "-a", "a--b", "", "x.y"] {
            assert!(create_in(&h, "user", "", bad, "d", "").is_err(), "{bad}");
        }
        assert!(create_in(&h, "user", "", "release-notes", "again", "").unwrap_err().contains("already exists"));
        assert!(create_in(&h, "user", "", "ok", "two\nlines", "").is_err());
        assert!(create_in(&h, "project", "", "ok", "d", "").is_err());
        assert!(create_in(&h, "elsewhere", "", "ok", "d", "").is_err());
        // a `.claude` that links out of the repo is refused
        let repo2 = base.join("repo2");
        fs::create_dir_all(&repo2).unwrap();
        fs::create_dir_all(base.join("away")).unwrap();
        std::os::unix::fs::symlink(base.join("away"), repo2.join(".claude")).unwrap();
        assert!(create_in(&h, "project", repo2.to_str().unwrap(), "ok", "d", "").is_err());
        assert!(!base.join("away").join("skills").join("ok").exists());
    }

    #[test]
    fn turning_a_skill_off_keeps_the_rest_of_the_settings() {
        let base = tmp("toggle");
        let h = homes_in(&base);
        fs::create_dir_all(&h.claude).unwrap();
        fs::write(h.claude.join("settings.json"), r#"{"model": "x", "skillOverrides": {"a": "name-only"}}"#).unwrap();
        set_enabled_in(&h, "writer", false).unwrap();
        let doc = read_json(&h.claude.join("settings.json")).unwrap();
        assert_eq!(doc["model"], "x");
        assert_eq!(doc["skillOverrides"], json!({"a": "name-only", "writer": "off"}));
        set_enabled_in(&h, "writer", true).unwrap();
        assert_eq!(read_json(&h.claude.join("settings.json")).unwrap()["skillOverrides"], json!({"a": "name-only"}));
        assert!(set_enabled_in(&h, "../x", false).is_err());
        // an unreadable settings file is never overwritten
        fs::write(h.claude.join("settings.json"), "{oops").unwrap();
        assert!(set_enabled_in(&h, "writer", false).is_err());
        assert_eq!(fs::read_to_string(h.claude.join("settings.json")).unwrap(), "{oops");
    }
}
