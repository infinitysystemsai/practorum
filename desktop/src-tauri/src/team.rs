// The team of the signed-in account (Settings → Account): its members and their roles. The server decides who may do
// what; the app only shows and hides.

use serde_json::{json, Value};

use crate::account::authed;

/// The address of one member. A GitHub login has only letters, digits and hyphens, so nothing else gets into the path.
fn member_path(login: &str) -> Result<String, String> {
    let login = login.trim().trim_start_matches('@');
    let ok = (1..=39).contains(&login.len()) && !login.starts_with('-') && login.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if ok { Ok(format!("/v1/org/members/{login}")) } else { Err("That is not a GitHub user name.".into()) }
}

#[tauri::command(async)]
pub fn team_invite(login: String) -> Result<(), String> {
    let path = member_path(&login)?;
    authed("POST", "/v1/org/members", Some(&json!({ "login": path.rsplit('/').next() }))).map(|_: Value| ())
}

/// Removes a member, or leaves the team with one's own login.
#[tauri::command(async)]
pub fn team_remove(login: String) -> Result<(), String> {
    authed("DELETE", &member_path(&login)?, None).map(|_| ())
}

#[tauri::command(async)]
pub fn team_set_role(login: String, role: String) -> Result<(), String> {
    authed("PATCH", &member_path(&login)?, Some(&json!({ "role": role }))).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_address_takes_only_a_github_login() {
        assert_eq!(member_path(" @Ann-1 ").unwrap(), "/v1/org/members/Ann-1");
        for bad in ["", "-a", "a/b", "../me", "a b", "a%2f", "a?x", &"a".repeat(40)] {
            assert!(member_path(bad).is_err(), "{bad:?}");
        }
    }
}
