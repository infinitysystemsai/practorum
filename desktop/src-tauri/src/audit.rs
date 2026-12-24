//! The audit export (docs/audit.md). For Settings › Account: the lines of the team that the server keeps, and the address it sends
//! them on to. For Diagnostics: how this computer's own lines go, which the engine writes and sends (practorum/audit.py). Those
//! never pass our server, and the server's never pass this computer but as a download.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use crate::account::{authed, signed_in, call};
use crate::grants::NoGrants as _;
use crate::{managed, state_dir};

// ---------- the team's lines ----------

#[tauri::command(async)]
pub fn audit_get() -> Result<Value, String> {
    authed("GET", "/v1/org/audit", None)
}

/// {address, header?}. The header goes to the server and is not kept here.
#[tauri::command(async)]
pub fn audit_save(change: Value) -> Result<Value, String> {
    authed("PUT", "/v1/org/audit", Some(&change))
}

#[tauri::command(async)]
pub fn audit_remove() -> Result<(), String> {
    authed("DELETE", "/v1/org/audit", None).map(|_| ())
}

/// The lines of a time range (unix seconds) in a new file in ~/Downloads. Returns its path.
#[tauri::command(async)]
pub fn audit_download(format: String, from: u64, to: u64) -> Result<String, String> {
    let (base, session) = signed_in().ok_or("Sign in first.")?;
    let file = PathBuf::from(crate::diagnostics::home()).join("Downloads");
    let file = download(&file, &format, from, to, |path| {
        let mut tries = 0;
        loop {
            match call(&base, "GET", path, Some(&session), None) {
                Err((429, _)) if tries < 8 => { tries += 1; std::thread::sleep(Duration::from_secs(10)) }   // many pages: the server's limit is one of a minute
                r => return r.map_err(|(_, m)| m),
            }
        }
    })?;
    let _ = crate::files::reveal(&file);
    Ok(file.to_string_lossy().into_owned())
}

fn download(folder: &Path, format: &str, from: u64, to: u64, mut get: impl FnMut(&str) -> Result<Value, String>) -> Result<PathBuf, String> {
    if !matches!(format, "jsonl" | "csv") {
        return Err("the format is jsonl or csv".into());
    }
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let mut n = 1;
    let (path, mut out) = loop {   // never over a file that is there
        let path = folder.join(format!("practorum-audit-{to}{}.{format}", if n > 1 { format!("-{n}") } else { String::new() }));
        let mut new = fs::OpenOptions::new();
        new.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o600);   // it names people
        match new.open(&path) {
            Ok(f) => break (path, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 100 => n += 1,
            Err(e) => return Err(format!("could not make {}: {e}", path.display())),
        }
    };
    let mut after = 0;
    let done = loop {
        let page = match get(&format!("/v1/org/audit/lines?format={format}&from={from}&to={to}&after={after}")) {
            Ok(p) => p,
            Err(e) => break Err(e),
        };
        let Some(text) = page["text"].as_str() else { break Err("The server gave no lines.".into()) };
        if let Err(e) = out.write_all(text.as_bytes()) {
            break Err(e.to_string());
        }
        match page["next"].as_u64() {
            Some(n) if n > after => after = n,
            _ => break Ok(()),
        }
    };
    done.map(|()| path.clone()).inspect_err(|_| { let _ = fs::remove_file(&path); })   // half a log would pass for a whole one
}

// ---------- this computer's lines ----------

/// How the lines of this computer go to the address of the organization: {waiting, lost, ok_at, error, error_at}. Null when it
/// wants none.
#[tauri::command(async)]
pub fn audit_status() -> Option<Value> {
    match managed::audit() {
        Ok(None) => None,
        Ok(Some(_)) => Some(status_in(&state_dir(), None)),
        Err(e) => Some(status_in(&state_dir(), Some(e))),
    }
}

fn waiting(state: &Path) -> usize {
    fs::read_dir(state.join("audit/queue")).map_or(0, |d| d.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "json")).count())
}

fn status_in(state: &Path, wrong: Option<String>) -> Value {
    let dir = state.join("audit");
    let last = crate::read_json(&dir.join("status.json")).unwrap_or_default();
    let lost: u64 = ["lost", "lost.told"].iter().filter_map(|n| fs::metadata(dir.join(n)).ok()).map(|m| m.len()).sum();
    json!({ "waiting": waiting(state), "lost": lost, "ok_at": last["ok_at"].as_u64(),
            "error": wrong.or_else(|| last["error"].as_str().map(String::from)).unwrap_or_default(), "error_at": last["error_at"].as_u64() })
}

/// Lines that wait since a break are tried again while the app is open, also when nothing runs.
pub fn start() {
    std::thread::spawn(|| loop {
        if !matches!(managed::audit(), Ok(None)) && waiting(&state_dir()) > 0
            && let Err(e) = crate::engine_module(&crate::practorum_home(), "practorum.audit").arg("start").no_grants().output() {
            eprintln!("audit: the lines that wait could not be sent: {e}");
        }
        std::thread::sleep(Duration::from_secs(600));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("practorum-audit-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_download_puts_the_pages_together_in_a_new_file() {
        let (d, mut asked) = (tmp("pages"), Vec::new());
        let mut pages = |path: &str| {
            asked.push(path.to_string());
            Ok(if path.ends_with("after=0") { json!({ "text": "a\nb\n", "next": 2 }) } else { json!({ "text": "c\n", "next": null }) })
        };
        let one = download(&d, "jsonl", 5, 9, &mut pages).unwrap();
        let two = download(&d, "jsonl", 5, 9, &mut pages).unwrap();
        assert_eq!(fs::read_to_string(&one).unwrap(), "a\nb\nc\n");
        assert_eq!((one.file_name().unwrap().to_str(), two.file_name().unwrap().to_str()), (Some("practorum-audit-9.jsonl"), Some("practorum-audit-9-2.jsonl")));
        assert_eq!(asked[..2], ["/v1/org/audit/lines?format=jsonl&from=5&to=9&after=0", "/v1/org/audit/lines?format=jsonl&from=5&to=9&after=2"]);
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&one).unwrap().permissions()) & 0o777, 0o600);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_download_that_broke_leaves_no_half_file() {
        let d = tmp("half");
        let no = download(&d, "csv", 0, 9, |p| if p.ends_with("after=0") { Ok(json!({ "text": "a\n", "next": 1 })) } else { Err("gone".into()) });
        assert_eq!(no, Err("gone".into()));
        assert!(download(&d, "../x", 0, 9, |_| panic!("asked")).is_err());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 0);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn diagnostics_counts_what_waits_and_has_no_header() {
        let d = tmp("status");
        assert_eq!(status_in(&d, None), json!({ "waiting": 0, "lost": 0, "ok_at": null, "error": "", "error_at": null }));
        fs::create_dir_all(d.join("audit/queue")).unwrap();
        for f in ["1-aud_a.json", "2-aud_b.json", ".3.tmp"] {
            fs::write(d.join("audit/queue").join(f), "{}").unwrap();
        }
        fs::write(d.join("audit/lost"), "...").unwrap();
        fs::write(d.join("audit/status.json"), r#"{"ok_at": 5, "error": "The address answered HTTP 403.", "error_at": 9}"#).unwrap();
        assert_eq!(status_in(&d, None), json!({ "waiting": 2, "lost": 3, "ok_at": 5, "error": "The address answered HTTP 403.", "error_at": 9 }));
        assert_eq!(status_in(&d, Some("wrong".into()))["error"], "wrong");
        let _ = fs::remove_dir_all(d);
    }
}
