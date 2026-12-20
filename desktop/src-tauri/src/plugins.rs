// Settings → Plugins: the claude CLI's plugin marketplaces and the plugins they offer.
//
// Everything goes through the CLI (checked with claude 2.1.345):
//   claude plugin marketplace list --json              [{name, source: "github"|"directory"|…, repo?, path?, installLocation}]
//   claude plugin list --json --available              {installed: [{id, version, scope, enabled, projectPath?}],
//                                                       available: [{pluginId, name, description, marketplaceName, version?, installCount?}]}
//   claude plugin install <name@marketplace> --scope <user|project|local>
//   claude plugin uninstall <name@marketplace> --scope <scope>
//   claude plugin enable|disable <name@marketplace> --scope <scope>
//   claude plugin marketplace add <owner/repo | https URL | absolute path>
//   claude plugin marketplace remove <name>
//   claude plugin marketplace update [<name>]
// No `-y`: a plugin that installs by running a command the marketplace declares needs that command shown to a
// person, so the CLI refuses it here and the error says so. Project and local scopes run in the project folder.

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use crate::grants::NoGrants as _;

const SCOPES: [&str; 3] = ["user", "project", "local"];

/// A name part: starts with a letter or digit (a leading "-" would make an option of it), then letters, digits, - _ .
fn plain(s: &str) -> bool {
    s.len() <= 128 && s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

fn plugin_id(id: &str) -> Result<(), String> {
    if id.split_once('@').is_some_and(|(a, b)| plain(a) && plain(b)) { Ok(()) } else { Err("not a plugin id (name@marketplace)".into()) }
}

/// A marketplace source the CLI takes: owner/repo, an https or git URL, or an absolute folder. Never an option.
fn source_ok(s: &str) -> Result<(), String> {
    let s = s.trim();
    let gh = s.split_once('/').is_some_and(|(o, r)| plain(o) && plain(r));
    let url = (s.starts_with("https://") || s.starts_with("git@")) && !s.chars().any(char::is_whitespace);
    let dir = s.starts_with('/') && Path::new(s).is_dir();
    if gh || url || dir { Ok(()) } else { Err("give owner/repo, an https URL or a folder".into()) }
}

/// The CLI arguments of one action, checked. `target` is a plugin id, a marketplace name or a source.
fn action_args(action: &str, target: &str, scope: &str) -> Result<Vec<String>, String> {
    let with_scope = |verb: &str| -> Result<Vec<String>, String> {
        plugin_id(target)?;
        if !SCOPES.contains(&scope) {
            return Err("scope is user, project or local".into());
        }
        Ok(vec!["plugin".into(), verb.into(), target.into(), "--scope".into(), scope.into()])
    };
    match action {
        "install" | "uninstall" | "enable" | "disable" => with_scope(action),
        "marketplace-add" => { source_ok(target)?; Ok(vec!["plugin".into(), "marketplace".into(), "add".into(), target.trim().into()]) }
        "marketplace-remove" if plain(target) => Ok(vec!["plugin".into(), "marketplace".into(), "remove".into(), target.into()]),
        "marketplace-update" if target.is_empty() || plain(target) => {
            let mut a: Vec<String> = vec!["plugin".into(), "marketplace".into(), "update".into()];
            if !target.is_empty() { a.push(target.into()) }
            Ok(a)
        }
        "marketplace-remove" | "marketplace-update" => Err("not a marketplace name".into()),
        _ => Err(format!("unknown plugin action {action:?}")),
    }
}

fn run(bin: &str, args: &[String], cwd: Option<&Path>) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    let out = crate::wsl::inside(cmd).stdin(Stdio::null()).no_grants_if_held().output().map_err(|e| format!("could not start claude: {e}"))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().chars().take(600).collect::<String>();
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = text(&out.stderr);
        Err(if err.is_empty() { text(&out.stdout) } else { err })
    }
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Marketplaces, installed plugins and what the marketplaces offer, in the shapes the page uses.
fn catalog_with(bin: &str) -> Result<Value, String> {
    let parse = |t: String| serde_json::from_str::<Value>(&t).map_err(|_| "the claude CLI gave no plugin list".to_string());
    let markets = parse(run(bin, &["plugin".into(), "marketplace".into(), "list".into(), "--json".into()], None)?)?;
    let plugins = parse(run(bin, &["plugin".into(), "list".into(), "--json".into(), "--available".into()], None)?)?;
    let markets: Vec<Value> = markets.as_array().into_iter().flatten().map(|m| {
        let place = [s(m, "repo"), s(m, "url"), s(m, "path")].into_iter().find(|x| !x.is_empty()).unwrap_or("");
        json!({ "name": s(m, "name"), "source": s(m, "source"), "where": place })
    }).collect();
    let installed: Vec<Value> = plugins["installed"].as_array().into_iter().flatten().map(|p| json!({
        "id": s(p, "id"), "version": s(p, "version"), "scope": s(p, "scope"), "enabled": p["enabled"].as_bool(),
        "project": s(p, "projectPath"),
    })).collect();
    let available: Vec<Value> = plugins["available"].as_array().into_iter().flatten().map(|p| json!({
        "id": s(p, "pluginId"), "name": s(p, "name"), "marketplace": s(p, "marketplaceName"), "version": s(p, "version"),
        "description": s(p, "description").chars().take(300).collect::<String>(), "installs": p["installCount"].as_u64(),
    })).collect();
    Ok(json!({ "marketplaces": markets, "installed": installed, "available": available }))
}

fn act_with(bin: &str, action: &str, target: &str, scope: &str, project: Option<&str>) -> Result<String, String> {
    let args = action_args(action, target, scope)?;
    let cwd = if !action.starts_with("marketplace") && scope != "user" {
        Some(project.filter(|p| Path::new(p).is_dir()).ok_or("open a project first: this scope belongs to a project folder")?)
    } else {
        None
    };
    run(bin, &args, cwd.map(Path::new)).map(|o| o.trim().lines().last().unwrap_or("").to_string())
}

#[tauri::command(async)]
pub fn plugin_catalog() -> Result<Value, String> {
    catalog_with("claude")
}

/// install, uninstall, enable, disable (a plugin id and scope), marketplace-add (a source), marketplace-remove
/// and marketplace-update (a name; empty updates all). Returns the CLI's last line.
#[tauri::command(async)]
pub fn plugin_action(action: String, target: String, scope: Option<String>, project: Option<String>) -> Result<String, String> {
    crate::permissions::known(project.as_deref().unwrap_or(""))?;
    act_with("claude", &action, &target, scope.as_deref().unwrap_or("user"), project.as_deref())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    #[test]
    fn actions_check_their_target_and_never_pass_an_option() {
        assert_eq!(action_args("install", "kit@mk", "user").unwrap(), ["plugin", "install", "kit@mk", "--scope", "user"]);
        for dash in ["-x@mk", "kit@-mk", "--help@mk"] { assert!(action_args("install", dash, "user").is_err(), "{dash}") }
        assert!(action_args("marketplace-remove", "-rf", "").is_err() && action_args("marketplace-add", "-o/x", "").is_err());
        assert_eq!(action_args("disable", "kit@mk", "project").unwrap()[1], "disable");
        assert!(action_args("install", "--yes", "user").is_err());
        assert!(action_args("install", "kit", "user").is_err(), "a bare name could pick any marketplace");
        assert!(action_args("install", "kit@mk", "everywhere").is_err());
        assert_eq!(action_args("marketplace-add", "owner/repo", "").unwrap(), ["plugin", "marketplace", "add", "owner/repo"]);
        assert!(action_args("marketplace-add", "https://example.test/m.git", "").is_ok());
        assert!(action_args("marketplace-add", "-rf", "").is_err());
        assert!(action_args("marketplace-add", "/no/such/folder/anywhere", "").is_err());
        assert!(action_args("marketplace-add", "https://x.test/a b", "").is_err());
        assert_eq!(action_args("marketplace-update", "", "").unwrap(), ["plugin", "marketplace", "update"]);
        assert!(action_args("marketplace-remove", "../x", "").is_err());
        assert!(action_args("rm", "kit@mk", "user").is_err());
    }

    /// A stand-in `claude` that records its arguments and answers the two list commands.
    fn fake_claude(dir: &Path) -> String {
        let bin = dir.join("claude");
        std::fs::write(&bin, format!(r#"#!/bin/sh
echo "$@" >> "{log}"
case "$*" in
  "plugin marketplace list --json") echo '[{{"name":"mk","source":"github","repo":"o/mk","installLocation":"/x"}}]' ;;
  "plugin list --json --available") echo '{{"installed":[{{"id":"kit@mk","version":"1.0","scope":"user","enabled":true}}],"available":[{{"pluginId":"pics@mk","name":"pics","description":"Pictures","marketplaceName":"mk","installCount":7}}]}}' ;;
  "plugin install bad@mk --scope user") echo "needs a command shown to a person" >&2; exit 1 ;;
  *) echo "done: $*" ;;
esac
"#, log = dir.join("calls.log").display())).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        bin.to_string_lossy().into_owned()
    }

    #[test]
    #[ignore = "reads the real claude CLI's plugin lists (read-only)"]
    fn the_real_catalog_parses() {
        let c = catalog_with("claude").unwrap();
        let n = |k: &str| c[k].as_array().map_or(0, Vec::len);
        println!("marketplaces {} installed {} available {}", n("marketplaces"), n("installed"), n("available"));
        assert!(c["available"].as_array().unwrap().iter().all(|p| p["id"].as_str().is_some_and(|i| i.contains('@'))));
    }

    #[test]
    fn the_catalog_and_actions_go_through_the_cli() {
        let dir = std::env::temp_dir().join(format!("practorum-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = fake_claude(&dir);
        let c = catalog_with(&bin).unwrap();
        assert_eq!(c["marketplaces"], json!([{ "name": "mk", "source": "github", "where": "o/mk" }]));
        assert_eq!(c["installed"][0]["id"], "kit@mk");
        assert_eq!(c["available"][0], json!({ "id": "pics@mk", "name": "pics", "marketplace": "mk", "version": "", "description": "Pictures", "installs": 7 }));
        assert_eq!(act_with(&bin, "install", "pics@mk", "user", None).unwrap(), "done: plugin install pics@mk --scope user");
        assert!(act_with(&bin, "install", "bad@mk", "user", None).unwrap_err().contains("shown to a person"));
        assert!(act_with(&bin, "uninstall", "kit@mk", "project", None).is_err(), "a project scope needs the project folder");
        act_with(&bin, "uninstall", "kit@mk", "project", Some(dir.to_str().unwrap())).unwrap();
        act_with(&bin, "marketplace-remove", "mk", "", None).unwrap();
        let calls = std::fs::read_to_string(dir.join("calls.log")).unwrap();
        assert_eq!(calls.lines().collect::<Vec<_>>(), ["plugin marketplace list --json", "plugin list --json --available",
            "plugin install pics@mk --scope user", "plugin install bad@mk --scope user", "plugin uninstall kit@mk --scope project",
            "plugin marketplace remove mk"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
