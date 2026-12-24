// The team of the signed-in account (Settings → Account): its members and their roles, and its rules for runs. The server
// decides who may do what; the app only shows and hides.
//
// The rules come signed with the entitlement key (payload {typ: "team_rules", sub, org, name, version, rules, library, salt,
// exp}, 14 days). The signature is checked here, then the token goes to `<state>/team-rules.json`, where the engine reads it
// for every run (practorum/team.py). `<state>/team-accepted.json` holds what the user said yes to: a hash for each command.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use crate::account::{authed, entitlement, now, public_key, send, session, signed_in, signed_payload, TIMEOUT};
use crate::permissions::write_json;

/// A GitHub login, which has only letters, digits and hyphens.
fn github_login(login: &str) -> Result<&str, String> {
    let login = login.trim().trim_start_matches('@');
    let ok = (1..=39).contains(&login.len()) && !login.starts_with('-') && login.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if ok { Ok(login) } else { Err("That is not a GitHub user name.".into()) }
}

/// The address of something by its id, as the server gave the id: a team's invite, or an account that was removed.
fn path(of: &str, id: &str) -> Result<String, String> {
    let ok = (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok { Ok(format!("/v1/{of}/{id}")) } else { Err("That is not an id.".into()) }
}

/// The user's answer to an invite. Only a yes makes them a member; the plan and the rules come with the next refresh.
#[tauri::command(async)]
pub fn team_answer(org: String, join: bool) -> Result<(), String> {
    authed(if join { "POST" } else { "DELETE" }, &path("invites", &org)?, None).map(|_| ())
}

#[tauri::command(async)]
pub fn team_invite(login: String) -> Result<(), String> {
    authed("POST", "/v1/org/members", Some(&json!({ "login": github_login(&login)? }))).map(|_: Value| ())
}

/// Removes a member, or leaves the team with one's own id: the number that the list gives (GitHub's, or the server's own for a
/// company member), since a login can pass to another person.
#[tauri::command(async)]
pub fn team_remove(id: u64) -> Result<(), String> {
    authed("DELETE", &format!("/v1/org/members/{id}"), None).map(|_| ())
}

/// Somebody who came through the company's sign-in and was removed may sign in again.
#[tauri::command(async)]
pub fn team_let_in(account: String) -> Result<(), String> {
    authed("DELETE", &path("org/removed", &account)?, None).map(|_| ())
}

// ---------- company sign-in, for the team's owner (practorum-cloud's sso.ts says what each call means) ----------

#[tauri::command(async)]
pub fn sso_get() -> Result<Value, String> {
    authed("GET", "/v1/org/sso", None)
}

/// One of {domain}, {issuer, client_id, client_secret}, {company_only}. The secret goes to the server and is not kept here.
#[tauri::command(async)]
pub fn sso_save(change: Value) -> Result<Value, String> {
    authed("PUT", "/v1/org/sso", Some(&change))
}

#[tauri::command(async)]
pub fn sso_check_domain() -> Result<Value, String> {
    authed("POST", "/v1/org/sso/check", None)
}

/// The company's page in the browser; how it ended comes with the next `sso_get`.
#[tauri::command(async)]
pub fn sso_try() -> Result<(), String> {
    crate::account::open_https(&authed("POST", "/v1/org/sso/try", None)?["url"])
}

#[tauri::command(async)]
pub fn sso_remove() -> Result<(), String> {
    authed("DELETE", "/v1/org/sso", None).map(|_| ())
}

/// Turns SCIM on, or makes a new token in place of the old one: {address, token}. The token is only in this answer, and is not kept here.
#[tauri::command(async)]
pub fn scim_token() -> Result<Value, String> {
    authed("POST", "/v1/org/scim", None)
}

#[tauri::command(async)]
pub fn scim_off() -> Result<(), String> {
    authed("DELETE", "/v1/org/scim", None).map(|_| ())
}

#[tauri::command(async)]
pub fn team_set_role(id: u64, role: String) -> Result<(), String> {
    authed("PATCH", &format!("/v1/org/members/{id}"), Some(&json!({ "role": role }))).map(|_| ())
}

// ---------- the rules ----------

fn rules_file() -> PathBuf {
    crate::state_dir().join("team-rules.json")
}

fn accepted_file() -> PathBuf {
    crate::state_dir().join("team-accepted.json")
}

fn hex(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// The payload of a rules token, and of nothing else that the same key signed.
fn verify(token: &str, key: &[u8]) -> Option<Value> {
    signed_payload(token, key).filter(|p| p["typ"] == "team_rules" && p["exp"].is_u64() && p["rules"].is_string())
}

/// Keeps a rules answer of the server: signed, for this account and not older than the rules that are here.
fn keep(answer: &Value, key: &[u8], account: &str) -> Result<(), String> {
    let token = answer["token"].as_str().unwrap_or_default();
    let p = verify(token, key).filter(|p| p["sub"] == account && !account.is_empty() && p["exp"].as_u64() > Some(now()))
        .ok_or("The team's rules from the server are not signed as they should be, so they were not taken.")?;
    if let Some(old) = kept(key).filter(|o| o["org"] == p["org"] && o["sub"] == p["sub"]) {
        if old["version"].as_u64() > p["version"].as_u64() {
            return Err("The server sent older rules of the team than the ones that are here, so they were not taken.".into());
        }
    }
    write_json(&rules_file(), &json!({ "token": token }))?;
    // no library.json: nothing was taken yet, and a first fetch may be at work in there
    if crate::read_json(&library_dir().join("library.json")).is_some_and(|v| v["address"] != p["library"]) {
        drop_library();   // the team names another repo, or none: what agents had from the old one goes
    }
    Ok(())
}

fn kept(key: &[u8]) -> Option<Value> {
    verify(crate::read_json(&rules_file())?["token"].as_str()?, key)
}

/// Whether the server's code says that there are no rules for this account. Any other refusal, of the server or of something in
/// between, says nothing about the team.
fn says_none(code: &str) -> bool {
    matches!(code, "no_org" | "entitlement_required")
}

/// The team's rules from the server. Only an answer that says there are none removes the ones that are here.
pub(crate) fn refresh() -> Result<(), String> {
    let ent = entitlement().ok_or("The server sent no plan.")?;
    let has = |f: &str| ent["ent"].as_array().is_some_and(|a| a.iter().any(|x| x == f));
    let began = signed_in().ok_or("Sign in first.")?;
    let got = if has("team_policies") || has("shared_library") { send(&began.0, "GET", "/v1/team/rules", Some(&began.1), None, TIMEOUT) }
        else { Err((403, "entitlement_required".into(), String::new())) };
    if signed_in().as_ref() != Some(&began) {
        return Err("The account changed meanwhile.".into());   // signed out: the rules went, and must not come back
    }
    match got {
        Ok(answer) => keep(&answer, &public_key(), ent["sub"].as_str().unwrap_or_default()),
        Err((_, code, _)) if says_none(&code) => {
            forget();
            crate::account::no_team_rules()
        }
        Err((_, _, e)) => Err(e),
    }
}

/// Signed out, or out of the team: its rules go, and what was accepted stays for the next time.
pub(crate) fn forget() {
    let _ = std::fs::remove_file(rules_file());
    drop_library();
}

fn accept_id(org: &str, repo: &str, command: &str) -> String {
    hex(&format!("{org}\n{repo}\n{command}"))   // as practorum/team.py has it
}

fn accepted() -> Vec<String> {
    let list = crate::read_json(&accepted_file()).map(|v| v["commands"].clone()).unwrap_or_default();
    serde_json::from_value(list).unwrap_or_default()
}

fn engine(module: &str, input: &Value) -> Result<Value, String> {
    let out = crate::run_with_stdin(crate::engine_module(&crate::practorum_home(), module), &input.to_string()).map_err(|e| e.to_string())?;
    serde_json::from_slice(&out.stdout).map_err(|_| format!("The engine could not look at the repo: {}", String::from_utf8_lossy(&out.stderr).trim()))
}

/// The engine's answer about folders and a command: {"ids": {folder: [hash]}, "shell"}. The engine of Windows runs in WSL and has
/// its own names for the folders.
fn ask_engine(salt: &str, repos: &[String], command: &str) -> Result<Value, String> {
    let there: Vec<String> = repos.iter().map(|r| crate::wsl::to_wsl(r)).collect();
    let mut said = engine("practorum.team", &json!({ "salt": salt, "repos": there, "command": command }))?;
    said["ids"] = repos.iter().zip(&there).map(|(r, t)| (r.clone(), said["ids"][t].clone())).collect::<serde_json::Map<_, _>>().into();
    Ok(said)
}

/// The projects on this computer.
fn projects() -> Vec<String> {
    let v = crate::read_json(&crate::state_dir().join("projects.json")).unwrap_or_default();
    v["projects"].as_array().into_iter().flatten().filter_map(|p| p["repo"].as_str()).filter(|r| !r.is_empty()).take(200).map(String::from).collect()
}

/// The checks of the rules: the command, the repo's hash ("" for every repo), its project here if there is one, and whether the user
/// accepted the command.
fn checks(p: &Value, rules: &Value, folders: &HashMap<String, String>, accepted: &[String]) -> Vec<Value> {
    let org = p["org"].as_str().unwrap_or_default();
    rules["checks"].as_array().into_iter().flatten().filter_map(|c| {
        let (repo, command) = (c["repo"].as_str()?, c["command"].as_str()?);
        Some(json!({ "repo": repo, "command": command, "folder": folders.get(repo), "accepted": accepted.contains(&accept_id(org, repo, command)) }))
    }).collect()
}

/// {state: "none" | "ok" | "expired" | "damaged" | "missing", …the rules when they can be read}. `repos`: also which project a
/// rule for one repo is about, which asks git in every project.
#[tauri::command(async)]
pub fn team_rules(repos: bool) -> Value {
    let Some(p) = kept(&public_key()) else {
        let due = rules_file().exists() || crate::read_json(&crate::state_dir().join("account.json")).is_some_and(|c| c["teamRules"] == true);
        return json!({ "state": if rules_file().exists() { "damaged" } else if due { "missing" } else { "none" } });
    };
    let text = p["rules"].as_str().unwrap_or_default();
    let rules: Value = serde_json::from_str(text).unwrap_or_default();
    let named = repos && rules["checks"].as_array().is_some_and(|a| a.iter().any(|c| c["repo"] != ""));
    let mut folders = HashMap::new();
    if named {
        let ids = ask_engine(p["salt"].as_str().unwrap_or_default(), &projects(), "").map(|v| v["ids"].clone()).unwrap_or_default();
        for (folder, hashes) in ids.as_object().into_iter().flatten() {
            for h in hashes.as_array().into_iter().flatten().filter_map(Value::as_str) {
                folders.entry(h.to_string()).or_insert_with(|| folder.clone());
            }
        }
    }
    json!({
        "state": if p["exp"].as_u64() > Some(now()) { "ok" } else { "expired" },
        "org": p["org"], "name": p["name"], "version": p["version"], "exp": p["exp"], "hash": hex(text), "library": p["library"],
        "rules": { "budget_usd": rules["budget_usd"], "merge_approval": rules["merge_approval"], "other_vendor": rules["other_vendor"] },
        "checks": checks(&p, &rules, &folders, &accepted()),
    })
}

/// Owner and admins: new rules for the team, made from version `base`. A repo is "" (every repo), a hash that the rules have
/// already, or a project's folder, which goes to the server only as its hash.
#[tauri::command(async)]
pub fn team_rules_save(base: u64, mut rules: Value) -> Result<Value, String> {
    let p = kept(&public_key()).ok_or("The team's rules are not here yet. Go online, then try again.")?;
    for c in rules["checks"].as_array_mut().into_iter().flatten() {
        let (repo, command) = (c["repo"].as_str().unwrap_or_default().to_string(), c["command"].as_str().unwrap_or_default().trim().to_string());
        let folder = !repo.is_empty() && !(repo.len() == 64 && repo.bytes().all(|b| b.is_ascii_hexdigit()));
        let asked: Vec<String> = if folder { vec![crate::permissions::known(&repo).map(|_| repo.clone())?] } else { vec![] };
        let said = ask_engine(p["salt"].as_str().unwrap_or_default(), &asked, &command)?;
        if let Some(shell) = said["shell"].as_str() {
            return Err(format!("A check runs without a shell, so `{shell}` does not work in it. Put the commands into a script of the repo and name the script."));
        }
        if folder {
            c["repo"] = said["ids"][&repo][0].as_str().ok_or("This project has no remote address, so the others in the team could not be told which one it is.")?.into();
        }
        c["command"] = command.into();
    }
    save(json!({ "base": base, "rules": rules }))
}

fn save(body: Value) -> Result<Value, String> {
    let answer = authed("PUT", "/v1/team/rules", Some(&body))?;
    keep(&answer, &public_key(), entitlement().ok_or("Sign in first.")?["sub"].as_str().unwrap_or_default())?;
    Ok(team_rules(true))
}

/// The user's yes to one command of the team, asked in a native dialog that shows it whole.
#[tauri::command(async)]
pub fn team_accept(app: tauri::AppHandle, repo: String, command: String) -> Result<Value, String> {
    let scope = if repo.is_empty() { "in EVERY repo on this computer" } else { "in one repo, which the team chose" };
    accept(&public_key(), &repo, &command, |name, shown| crate::permissions::confirm_new(&app, ["Run this check of your team?",
        &format!("{name} wants this command to pass before a run merges, {scope}. It runs on this computer, in the run's own copy of the repo:"), "Accept"], &[shown]))?;
    Ok(team_rules(true))
}

fn accept(key: &[u8], repo: &str, command: &str, ask: impl FnOnce(&str, String) -> bool) -> Result<(), String> {
    if command.is_empty() || command.len() > 500 || !command.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        return Err("This command has signs that do not show, so it cannot be accepted.".into());
    }
    let p = kept(key).ok_or("The team's rules are not here any more.")?;
    let rules: Value = serde_json::from_str(p["rules"].as_str().unwrap_or_default()).unwrap_or_default();
    if !rules["checks"].as_array().is_some_and(|a| a.iter().any(|c| c["repo"] == repo && c["command"] == command)) {
        return Err("The team's rules changed meanwhile. Look at them again.".into());
    }
    if ask(p["name"].as_str().unwrap_or("Your team"), command.to_string()) {
        note_yes(accept_id(p["org"].as_str().unwrap_or_default(), repo, command))?;
    }
    Ok(())
}

fn note_yes(id: String) -> Result<(), String> {
    let mut all = accepted();
    if !all.contains(&id) {
        all.push(id);
        write_json(&accepted_file(), &json!({ "commands": all }))?;
    }
    Ok(())
}

/// Signed out and still with the rules of a team (the session ended by itself): the user does not go back to it.
#[tauri::command(async)]
pub fn team_rules_forget() -> Result<Value, String> {
    if session().is_some() {
        return Err("Leave the team first: its rules count while you are in it.".into());
    }
    forget();
    crate::account::no_team_rules()?;   // else every run waits for rules that will not come (practorum/team.py)
    Ok(team_rules(true))
}

// ---------- the shared skills and templates (practorum/team_library.py) ----------

/// One at a time: a fetch in the background, and what the user does in Settings.
static LIBRARY: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn library_dir() -> PathBuf {
    crate::state_dir().join("team-library")
}

fn drop_library() {
    let _ = std::fs::remove_dir_all(library_dir());
}

/// The address of the team's library, and whether the user agreed that git on this computer contacts it. None: the team has none.
fn library(key: &[u8]) -> Option<(String, bool)> {
    let p = kept(key)?;
    let address = p["library"].as_str().filter(|a| !a.is_empty())?.to_string();
    let yes = accepted().contains(&library_id(&p, &address));
    Some((address, yes))
}

/// No check has "library" as its repo, so this yes never counts for a command.
fn library_id(p: &Value, address: &str) -> String {
    accept_id(p["org"].as_str().unwrap_or_default(), "library", address)
}

/// One call to the engine about the library, once the user agreed to its address.
fn library_do(op: &str, path: &str, hash: &str) -> Result<Value, String> {
    let _one = LIBRARY.lock().unwrap_or_else(|e| e.into_inner());
    let (address, yes) = library(&public_key()).ok_or("Your team has no shared skills.")?;
    if !yes {
        return Err("Accept the address of the team's repo first.".into());
    }
    let said = engine("practorum.team_library", &json!({ "op": op, "address": address, "path": path, "hash": hash }))?;
    match said["error"].as_str() {
        Some(e) => Err(e.to_string()),
        None => Ok(said),
    }
}

/// Quietly, at launch and every 6 hours: what is new then waits in Settings → Account.
pub(crate) fn fetch_library() {
    if library(&public_key()).is_some_and(|(_, yes)| yes) {
        let _ = library_do("fetch", "", "");
    }
}

/// {address, accepted, fetched, items: [{path, kind, name, status, hash, about, own, problem}], error}; null when the team has none.
#[tauri::command(async)]
pub fn team_library(fetch: bool) -> Value {
    let Some((address, accepted)) = library(&public_key()) else { return Value::Null };
    let mut out = json!({ "address": address, "accepted": accepted, "fetched": 0, "items": [] });
    if accepted {
        let failed = if fetch { library_do("fetch", "", "").err() } else { None };
        match library_do("list", "", "") {
            Ok(v) => { out["fetched"] = v["fetched"].clone(); out["items"] = v["items"].clone(); out["error"] = json!(failed); }
            Err(e) => out["error"] = json!(failed.unwrap_or(e)),
        }
    }
    out
}

/// Owner and admins: the repo with the team's skills and templates; "" for none. The server checks its form.
#[tauri::command(async)]
pub fn team_library_set(base: u64, address: String) -> Result<Value, String> {
    save(json!({ "base": base, "library": address.trim() }))
}

/// The user's yes to the address: from now on git contacts it with the user's own sign-in.
#[tauri::command(async)]
pub fn team_library_use(app: tauri::AppHandle) -> Result<Value, String> {
    use_library(&public_key(), |name, address| crate::permissions::confirm_new(&app, ["Read your team's skills from this repo?",
        &format!("{name} keeps shared skills and templates in this git repo. Practorum will read it, and never write to it, with git and your own sign-in on this \
                  computer. Our server can read this address, and nothing in the repo:"), "Read it"], &[address]))?;
    Ok(team_library(true))
}

fn use_library(key: &[u8], ask: impl FnOnce(&str, String) -> bool) -> Result<(), String> {
    let p = kept(key).ok_or("The team's rules are not here any more.")?;
    let (address, _) = library(key).ok_or("Your team has no shared skills.")?;
    if ask(p["name"].as_str().unwrap_or("Your team"), address.clone()) {
        note_yes(library_id(&p, &address))?;
    }
    Ok(())
}

/// Every line that a yes to this skill or template would change, and the hash that the yes is for: {hash, diff}.
#[tauri::command(async)]
pub fn team_library_diff(path: String) -> Result<Value, String> {
    library_do("diff", &path, "")
}

/// The user's yes to the content with this hash, which the page showed.
#[tauri::command(async)]
pub fn team_library_accept(app: tauri::AppHandle, path: String, hash: String) -> Result<Value, String> {
    let yes = crate::permissions::confirm_new(&app, ["Let agents use this?",
        "Agents and new automations on this computer can use it from now on, as you have just seen it. A later change asks again:", "Accept"], &[path.clone()]);
    if yes {
        library_do("accept", &path, &hash)?;
    }
    Ok(team_library(false))
}

/// The accepted templates of the team, for New from template.
#[tauri::command(async)]
pub fn team_templates() -> Value {
    library_do("templates", "", "").map(|v| v["templates"].clone()).unwrap_or(json!([]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invite_takes_only_a_github_login_and_a_teams_id() {
        assert_eq!(github_login(" @Ann-1 ").unwrap(), "Ann-1");
        for bad in ["", "-a", "a/b", "../me", "a b", "a%2f", "a?x", &"a".repeat(40)] {
            assert!(github_login(bad).is_err(), "{bad:?}");
        }
        assert_eq!(path("invites", "org_a1-B").unwrap(), "/v1/invites/org_a1-B");
        assert_eq!(path("org/removed", "acc_1").unwrap(), "/v1/org/removed/acc_1");
        for bad in ["", "a/b", "..", "a%2f", "a?x", &"a".repeat(65)] {
            assert!(path("invites", bad).is_err(), "{bad:?}");
        }
    }

    use crate::account::tests::{keypair, token};
    use ring::signature::KeyPair as _;

    fn rules(version: u64, exp: u64, command: &str) -> Value {
        json!({ "typ": "team_rules", "sub": "me", "org": "o1", "name": "Acme", "version": version, "salt": "s", "library": "", "exp": exp,
            "rules": json!({ "budget_usd": 0, "checks": [{ "command": command, "repo": "" }], "merge_approval": "high", "other_vendor": false }).to_string() })
    }

    #[test]
    fn only_the_servers_own_no_removes_the_rules() {
        assert!(says_none("no_org") && says_none("entitlement_required"));
        for code in ["", "not_found", "forbidden", "internal", "unauthorized"] {
            assert!(!says_none(code), "{code}");
        }
    }

    #[test]
    fn rules_and_plan_tokens_never_pass_for_each_other() {
        let kp = keypair();
        let key = kp.public_key().as_ref();
        let later = now() + 60;
        assert!(verify(&token(&kp, &rules(1, later, "x")), key).is_some());
        assert!(verify(&token(&keypair(), &rules(1, later, "x")), key).is_none(), "another key");
        assert!(verify(&token(&kp, &json!({ "sub": "me", "plan": "team", "ent": ["team_policies"], "exp": later })), key).is_none());
        let mut both = rules(1, later, "x");
        both["ent"] = json!(["team_policies"]);
        assert!(!crate::account::tests::is_plan(&token(&kp, &both), key), "a rules token is no plan");
    }

    #[test]
    fn rules_are_kept_for_this_account_and_never_go_back_and_a_command_needs_a_yes() {
        let _files = crate::account::tests::FILES.lock().unwrap_or_else(|e| e.into_inner());
        let kp = keypair();
        let key = kp.public_key().as_ref();
        let later = now() + 60;
        let put = |p: &Value, who: &str| keep(&json!({ "token": token(&kp, p) }), key, who);
        // "Stop using them" also ends the mark that rules are due, or every run would wait for them. Not `true` before: other tests start runs
        let account = crate::state_dir().join("account.json");
        write_json(&account, &json!({ "teamRules": "due" })).unwrap();
        team_rules_forget().unwrap();
        assert_eq!(crate::read_json(&account).unwrap()["teamRules"], false);
        let _ = std::fs::remove_file(account);
        forget();
        let _ = std::fs::remove_file(accepted_file());
        assert!(put(&rules(2, later, "make test"), "somebody").is_err());
        assert!(put(&rules(2, later, "make test"), "").is_err());
        assert!(put(&rules(2, now() - 1, "make test"), "me").is_err());
        assert!(kept(key).is_none());
        put(&rules(2, later, "make test"), "me").unwrap();
        assert!(put(&rules(1, later, "make all"), "me").is_err(), "an older version");
        assert_eq!(kept(key).unwrap()["version"], 2);

        assert!(accept(key, "", "rm -rf x", |_, _| panic!("not a rule of the team")).is_err());
        accept(key, "", "make test", |name, shown| { assert_eq!((name, shown.as_str()), ("Acme", "make test")); false }).unwrap();
        assert!(accepted().is_empty());
        accept(key, "", "make test", |_, _| true).unwrap();
        // the hash that practorum/team.py accept_id("o1", "", "make test") gives
        assert_eq!(accepted(), ["24063196cceb22162025643428bd2c99eed62d7386cfbf8397c91b30cd1adf88"]);
        let p = kept(key).unwrap();
        let shown = checks(&p, &serde_json::from_str(p["rules"].as_str().unwrap()).unwrap(), &HashMap::new(), &accepted());
        assert_eq!(shown[0]["accepted"], true);
        let mut with = rules(3, later, "make test all");
        with["library"] = json!("git@h:a/b");
        std::fs::create_dir_all(library_dir()).unwrap();
        std::fs::write(library_dir().join("library.json"), r#"{"address":"git@h:a/b"}"#).unwrap();
        put(&with, "me").unwrap();
        assert!(library_dir().exists(), "the same repo keeps what was accepted");
        assert_eq!(library(key), Some(("git@h:a/b".into(), false)));
        use_library(key, |_, _| false).unwrap();
        assert_eq!(library(key), Some(("git@h:a/b".into(), false)));
        use_library(key, |_, address| address == "git@h:a/b").unwrap();
        assert_eq!(library(key), Some(("git@h:a/b".into(), true)));
        with["library"] = json!("git@h:a/c");
        put(&with, "me").unwrap();
        assert_eq!(library(key), Some(("git@h:a/c".into(), false)), "another address asks again");
        assert!(!library_dir().exists());
        assert!(!accepted().contains(&accept_id("o1", "", "make test all")), "a changed command asks again");
        forget();
    }

    #[test]
    fn the_engine_names_a_repo_by_its_hash_and_knows_a_shell_command() {
        let dir = std::env::temp_dir().join(format!("practorum-test-team-ids-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(args).status().unwrap().success());
        git(&["init", "-q"]);
        git(&["remote", "add", "origin", "https://github.com/Acme/App.git"]);
        let folder = dir.to_string_lossy().into_owned();
        let said = ask_engine("s", &[folder.clone()], "a | b").unwrap();
        assert_eq!(said["ids"][&folder][0], hex("s\ngithub.com/acme/app"));
        assert!(said["shell"].is_string());
        // the app of Windows: the engine is told its own name for the folder, and the answer has the app's
        #[cfg(unix)]
        {
            let windows = format!(r"\\wsl.localhost\Ubuntu{}", folder.replace('/', r"\"));
            assert_eq!(ask_engine("s", &[windows.clone()], "").unwrap()["ids"][&windows][0], hex("s\ngithub.com/acme/app"));
        }
    }
}
