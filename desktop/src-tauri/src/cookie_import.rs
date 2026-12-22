// Import one site's cookies from Chrome or Safari into the Browser panel's cookie jar (preview_cookies.rs), so a dev
// app the user is signed in to in their browser opens signed in in the panel too.
//
// Only on the user's click, after a native dialog (shown by the core, not the page) that names the site, and only for the preview's own sites (localhost and
// 127.0.0.1: the proxy never sends a cookie anywhere else). Only that host's cookies are kept; they go into the
// in-memory jar and nowhere else (no file, no log). Chrome's cookie values are encrypted with a key in the Keychain item
// "Chrome Safe Storage": that one item is read (macOS asks the user first), nothing else. A value that does not
// decrypt, or whose Chrome host check does not match, is dropped. Safari's cookie file needs Full Disk Access.
// macOS only (CommonCrypto, the Keychain, Safari): elsewhere the import says so and the UI does not offer it.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use crate::preview_cookies::{store, Cookie};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use crate::grants::NoGrants as _;

const SITES: &[&str] = &["localhost", "127.0.0.1"];
const MAX_FILE: u64 = 256 * 1024 * 1024;

/// One cookie as a browser's store has it, before it is checked.
#[derive(Debug, Clone, PartialEq)]
struct Raw { host: String, name: String, value: String, path: String, expires: Option<i64>, http_only: bool }

/// The cookies of exactly `site` (a browser files them as "localhost" or ".localhost"); every other host is dropped.
fn of_site(site: &str, rows: Vec<Raw>) -> Vec<Cookie> {
    rows.into_iter().filter(|r| r.host.trim_start_matches('.').eq_ignore_ascii_case(site) && !r.name.is_empty())
        .filter_map(|r| {
            let path = if r.path.starts_with('/') { r.path } else { "/".into() };
            let c = crate::preview_cookies::parse(&format!("{}={}; Path={path}", r.name, r.value), "/")?;
            Some(Cookie { expires: r.expires, http_only: r.http_only, ..c })
        }).collect()
}

// ---------- Chrome ----------

#[cfg(target_os = "macos")]
#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    fn CCKeyDerivationPBKDF(algorithm: u32, password: *const u8, password_len: usize, salt: *const u8, salt_len: usize,
                            prf: u32, rounds: u32, derived: *mut u8, derived_len: usize) -> i32;
    fn CCCrypt(op: u32, alg: u32, options: u32, key: *const u8, key_len: usize, iv: *const u8, data_in: *const u8,
               data_in_len: usize, data_out: *mut u8, data_out_avail: usize, moved: *mut usize) -> i32;
}

#[cfg(target_os = "macos")]
/// Chrome's AES key on macOS: PBKDF2-HMAC-SHA1 of the Keychain password, salt "saltysalt", 1003 rounds, 16 bytes.
fn chrome_key(password: &[u8]) -> Option<[u8; 16]> {
    let mut key = [0u8; 16];
    // SAFETY: every pointer is to a live buffer of the length passed with it.
    let r = unsafe { CCKeyDerivationPBKDF(2, password.as_ptr(), password.len(), b"saltysalt".as_ptr(), 9, 1, 1003, key.as_mut_ptr(), 16) };
    (r == 0).then_some(key)
}

#[cfg(target_os = "macos")]
/// AES-128-CBC with Chrome's IV (16 spaces) and PKCS#7 padding; `encrypt` for the tests.
fn aes(key: &[u8; 16], data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    let mut out = vec![0u8; data.len() + 16];
    let mut moved = 0usize;
    // SAFETY: as above; `out` has room for one more block than `data`.
    let r = unsafe { CCCrypt(if encrypt { 0 } else { 1 }, 0, 1, key.as_ptr(), 16, [b' '; 16].as_ptr(), data.as_ptr(), data.len(),
                             out.as_mut_ptr(), out.len(), &mut moved) };
    if r != 0 { return None }
    out.truncate(moved);
    Some(out)
}

#[cfg(target_os = "macos")]
/// A Chrome cookie value: plain `value`, or `encrypted` ("v10" + AES). From store version 24 on, the plain text starts
/// with SHA-256 of the cookie's host, which must match (else the value belongs to another host and is dropped).
fn chrome_value(key: &[u8; 16], host: &str, value: &str, encrypted: &[u8], version: u32) -> Option<String> {
    if encrypted.is_empty() { return Some(value.to_string()) }
    let body = encrypted.strip_prefix(b"v10")?;
    let plain = aes(key, body, false)?;
    let plain = if version >= 24 {
        use sha2::Digest;
        let (hash, rest) = (plain.get(..32)?, plain.get(32..)?);
        if hash != sha2::Sha256::digest(host.as_bytes()).as_slice() { return None }
        rest.to_vec()
    } else { plain };
    String::from_utf8(plain).ok()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (s.len() % 2 == 0).then(|| (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect())?
}

/// The Chrome profile in use: "profile.last_used" of Chrome's Local State, else Default; a plain folder name only.
fn chrome_profile(chrome: &Path) -> PathBuf {
    let last = std::fs::read_to_string(chrome.join("Local State")).ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v["profile"]["last_used"].as_str().map(str::to_string))
        .filter(|p| !p.is_empty() && !p.contains('/') && !p.starts_with('.'));
    chrome.join(last.unwrap_or_else(|| "Default".into()))
}

/// A private temp folder, removed when dropped.
struct Tmp(PathBuf);
impl Drop for Tmp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

/// `site`'s rows of a Chrome cookie store (a copy is read: Chrome keeps the file locked), with the store's version.
fn chrome_rows(db: &Path, site: &str) -> Result<(Vec<(Raw, Vec<u8>)>, u32), String> {
    if !SITES.contains(&site) { return Err("only a dev server's own site".into()) }  // the query below names it as is
    let len = std::fs::metadata(db).map_err(|_| "Chrome has no cookies for this profile".to_string())?.len();
    if len > MAX_FILE { return Err("Chrome's cookie file is too large".into()) }
    let tmp = Tmp(std::env::temp_dir().join(format!("practorum-cookies-{}-{}", std::process::id(), crate::preview::prefix()?)));
    std::fs::create_dir(&tmp.0).map_err(|e| e.to_string())?;
    #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(&tmp.0, std::fs::Permissions::from_mode(0o700)); }
    let copy = tmp.0.join("Cookies");
    std::fs::copy(db, &copy).map_err(|e| format!("could not read Chrome's cookies: {e}"))?;
    let sql = format!("SELECT host_key, name, value, hex(encrypted_value) AS enc, path, expires_utc, is_httponly FROM cookies \
                       WHERE host_key IN ('{site}', '.{site}');");
    let out = Command::new("/usr/bin/sqlite3").args(["-readonly", "-json"]).arg(&copy).arg(&sql).stdin(Stdio::null()).no_grants().output()   // ~/.sqliterc can name commands
        .map_err(|e| format!("could not read Chrome's cookies: {e}"))?;
    if !out.status.success() { return Err("could not read Chrome's cookies".into()) }
    let ver = Command::new("/usr/bin/sqlite3").args(["-readonly"]).arg(&copy).arg("SELECT value FROM meta WHERE key='version';")
        .stdin(Stdio::null()).no_grants().output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok()).unwrap_or(0);
    let rows: Vec<serde_json::Value> = if out.stdout.iter().all(u8::is_ascii_whitespace) { vec![] }
        else { serde_json::from_slice(&out.stdout).map_err(|_| "could not read Chrome's cookies".to_string())? };
    Ok((rows.iter().filter_map(|r| {
        let s = |k: &str| r[k].as_str().unwrap_or_default().to_string();
        let exp = r["expires_utc"].as_i64().unwrap_or(0);   // microseconds since 1601; 0: a session cookie
        let raw = Raw { host: s("host_key"), name: s("name"), value: s("value"), path: s("path"),
                        expires: (exp > 0).then(|| exp / 1_000_000 - 11_644_473_600), http_only: r["is_httponly"].as_i64() == Some(1) };
        Some((raw, unhex(&s("enc"))?))
    }).collect(), ver))
}

/// The one Keychain item Chrome keeps its cookie key in (macOS asks the user before giving it). Read by the app itself: with
/// the `security` tool an "Always Allow" would hold for every program that starts that tool.
#[cfg(target_os = "macos")]
fn chrome_password() -> Result<Vec<u8>, String> {
    keychain_password("Chrome Safe Storage").ok_or_else(|| "Chrome's cookie key was not given (the Keychain asked, or Chrome is not set up)".into())
}

/// The password of the first Keychain item of `service`; None when there is none or the user said no.
#[cfg(target_os = "macos")]
fn keychain_password(service: &str) -> Option<Vec<u8>> {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecKeychainFindGenericPassword(keychain: *const c_void, service_len: u32, service: *const u8, account_len: u32, account: *const u8,
                                          len: *mut u32, data: *mut *mut c_void, item: *mut *mut c_void) -> i32;
        fn SecKeychainItemFreeContent(attributes: *mut c_void, data: *mut c_void) -> i32;
    }
    let (mut len, mut data) = (0u32, null_mut::<c_void>());
    // SAFETY: `service` is read for its length only; on 0 `data` holds `len` bytes, copied and then given back
    unsafe {
        if SecKeychainFindGenericPassword(null(), service.len() as u32, service.as_ptr(), 0, null(), &mut len, &mut data, null_mut()) != 0 || data.is_null() {
            return None;
        }
        let got = std::slice::from_raw_parts(data.cast::<u8>(), len as usize).to_vec();
        SecKeychainItemFreeContent(null_mut(), data);
        Some(got)
    }
}

#[cfg(target_os = "macos")]
fn chrome(site: &str) -> Result<Vec<Cookie>, String> {
    let home = std::env::var("HOME").map_err(|_| "no home folder".to_string())?;
    let db = chrome_profile(&Path::new(&home).join("Library/Application Support/Google/Chrome")).join("Cookies");
    let (rows, ver) = chrome_rows(&db, site)?;
    if rows.is_empty() { return Ok(vec![]) }
    let key = chrome_key(&chrome_password()?).ok_or("could not make Chrome's cookie key")?;
    Ok(of_site(site, rows.into_iter().filter_map(|(r, enc)| {
        let value = chrome_value(&key, &r.host, &r.value, &enc, ver)?;
        Some(Raw { value, ..r })
    }).collect()))
}

// ---------- Safari ----------

/// Safari's Cookies.binarycookies: "cook", pages of cookies, each with flags, its host, name, path, value and expiry
/// (seconds since 2001). Anything that does not fit the format ends the read (the cookies read so far are kept).
fn safari_rows(b: &[u8]) -> Result<Vec<Raw>, String> {
    let bad = || "Safari's cookie file is not in the format Practorum knows".to_string();
    let be = |at: usize| b.get(at..at + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]) as usize);
    if b.get(..4) != Some(b"cook") { return Err(bad()) }
    let pages = be(4).ok_or_else(bad)?;
    if pages > 100_000 { return Err(bad()) }
    let (mut at, mut out) = (8 + 4 * pages, Vec::new());
    for i in 0..pages {
        let size = be(8 + 4 * i).ok_or_else(bad)?;
        let Some(page) = b.get(at..at.saturating_add(size)) else { break };
        at += size;
        let le = |p: &[u8], o: usize| p.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize);
        let n = le(page, 4).unwrap_or(0).min(10_000);
        for k in 0..n {
            let Some(off) = le(page, 8 + 4 * k) else { break };
            let Some(c) = page.get(off..off.saturating_add(le(page, off).unwrap_or(0))) else { continue };
            let text = |o: usize| -> Option<String> {
                let s = c.get(le(c, o)?..)?;
                Some(String::from_utf8_lossy(&s[..s.iter().position(|&x| x == 0)?]).into_owned())
            };
            let f64_at = |o: usize| c.get(o..o + 8).map(|x| f64::from_le_bytes(x.try_into().unwrap_or([0; 8])));
            let (Some(host), Some(name), Some(path), Some(value), Some(exp)) = (text(16), text(20), text(24), text(28), f64_at(40)) else { continue };
            let flags = le(c, 8).unwrap_or(0);
            out.push(Raw { host, name, value, path, expires: (exp > 0.0).then(|| exp as i64 + 978_307_200), http_only: flags & 4 != 0 });
        }
    }
    Ok(out)
}

#[cfg(target_os = "macos")]
fn safari(site: &str) -> Result<Vec<Cookie>, String> {
    let home = std::env::var("HOME").map_err(|_| "no home folder".to_string())?;
    let file = ["Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies", "Library/Cookies/Cookies.binarycookies"]
        .iter().map(|p| Path::new(&home).join(p)).find(|p| p.exists());
    let Some(file) = file else { return Err("Safari's cookies could not be read: give Practorum Full Disk Access in System Settings › Privacy & Security, then try again".into()) };
    if std::fs::metadata(&file).map(|m| m.len() > MAX_FILE).unwrap_or(true) { return Err("Safari's cookie file is too large".into()) }
    let b = std::fs::read(&file).map_err(|_| "Safari's cookies could not be read: give Practorum Full Disk Access in System Settings › Privacy & Security, then try again".to_string())?;
    Ok(of_site(site, safari_rows(&b)?))
}

/// The consent dialog's title and text, naming the site.
fn consent_text(browser: &str, site: &str) -> (String, String, String) {
    let name = if browser == "chrome" { "Chrome" } else { "Safari" };
    let fill = |en: &str| en.replace("{browser}", name).replace("{site}", site);
    let hint = if browser == "chrome" {
        fill("macOS then asks whether Practorum may use “Chrome Safe Storage” from your Keychain: Chrome's cookies are locked with it. Choose Allow, not Always Allow: macOS asks on behalf of its security tool, so Always Allow would let any program of yours read that key without asking.")
    } else { fill("Safari's cookies need Full Disk Access for Practorum (System Settings › Privacy & Security).") };
    (fill("Import cookies from {browser}?"),
     format!("{}\n\n{hint}", fill("Practorum reads {browser}'s cookies for {site} only and keeps them in the Browser panel until the app quits. Nothing else is read or saved.")),
     fill("Import"))
}

/// The import once the checks pass: the site, the browser, then the user's answer to `ask` (title, text, button), before
/// anything is read.
fn import(browser: &str, site: &str, ask: impl FnOnce(&str, &str, &str) -> bool) -> Result<usize, String> {
    let site = site.to_ascii_lowercase();
    if !SITES.contains(&site.as_str()) { return Err("only the cookies of a dev server's own site (localhost or 127.0.0.1) are imported".into()) }
    if !matches!(browser, "chrome" | "safari") { return Err("only Chrome and Safari".into()) }
    let (title, text, yes) = consent_text(browser, &site);
    if cfg!(not(target_os = "macos")) { return Err("importing browser cookies works on macOS only".into()) }
    if !ask(&title, &text, &yes) { return Err("not imported: the user did not agree".into()) }
    #[cfg(target_os = "macos")]
    let got = if browser == "chrome" { chrome(&site)? } else { safari(&site)? };
    #[cfg(not(target_os = "macos"))]
    let got: Vec<Cookie> = vec![];
    let n = got.len();
    for c in got { store(&site, c, false) }
    Ok(n)
}

/// Import `site`'s cookies from `browser` ("chrome" or "safari") into the panel's cookie jar; gives how many. The core
/// asks the user itself (a native dialog that names the site), so no page can import without the user's yes.
#[tauri::command(async)]
pub fn preview_import_cookies(app: tauri::AppHandle, browser: String, site: String) -> Result<usize, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    import(&browser, &site, |title, text, yes| {
        app.dialog().message(text).title(title).kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(yes.into(), "Cancel".into())).blocking_show()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(host: &str, name: &str) -> Raw {
        Raw { host: host.into(), name: name.into(), value: "v".into(), path: "/".into(), expires: None, http_only: false }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_item_that_is_not_there_is_no_password() {
        assert_eq!(keychain_password("com.practorum.test.not-there"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "uses the real login keychain (with a throwaway service)"]
    fn the_password_of_an_item_comes_whole() {
        let service = format!("com.practorum.test.{}", std::process::id());
        let security = |args: &[&str]| Command::new("/usr/bin/security").args(args).output().unwrap().status.success();
        assert!(security(&["add-generic-password", "-A", "-a", "test", "-s", &service, "-w", "not a secret \u{e9}"]));
        let got = keychain_password(&service);
        assert!(security(&["delete-generic-password", "-s", &service]));
        assert_eq!(got.as_deref(), Some("not a secret \u{e9}".as_bytes()));
    }

    #[test]
    fn only_the_named_sites_cookies_are_kept() {
        let rows = vec![raw("localhost", "a"), raw(".localhost", "b"), raw("evil.localhost", "c"), raw("example.com", "d"),
                        raw("127.0.0.1", "e"), raw("LOCALHOST", "f"), raw("localhost", "")];
        let names: Vec<String> = of_site("localhost", rows).into_iter().map(|c| c.name).collect();
        assert_eq!(names, vec!["a", "b", "f"]);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_chrome_value_decrypts_only_with_its_key_and_its_host() {
        use sha2::Digest;
        let key = chrome_key(b"peanuts").unwrap();
        let mut plain = sha2::Sha256::digest(b"localhost").to_vec();
        plain.extend_from_slice(b"session-42");
        let enc = [b"v10".as_slice(), &aes(&key, &plain, true).unwrap()].concat();
        assert_eq!(chrome_value(&key, "localhost", "", &enc, 24).as_deref(), Some("session-42"));
        assert_eq!(chrome_value(&key, "example.com", "", &enc, 24), None, "a value made for another host is dropped");
        assert_eq!(chrome_value(&chrome_key(b"other").unwrap(), "localhost", "", &enc, 24), None, "the wrong key gives nothing");
        assert_eq!(chrome_value(&key, "localhost", "", b"v11xxxxxxxxxxxxxxxxx", 24), None, "another format is dropped");
        let old = [b"v10".as_slice(), &aes(&key, b"plain-old", true).unwrap()].concat();
        assert_eq!(chrome_value(&key, "localhost", "", &old, 23).as_deref(), Some("plain-old"), "older stores have no host hash");
        assert_eq!(chrome_value(&key, "localhost", "clear", b"", 24).as_deref(), Some("clear"));
    }

    #[test]
    #[cfg_attr(windows, ignore = "runs /usr/bin/sqlite3")]
    fn reads_a_chrome_store_for_one_site_only() {
        let d = std::env::temp_dir().join(format!("cookie-import-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        let db = d.join("Cookies");
        let _ = std::fs::remove_file(&db);
        let sql = "CREATE TABLE meta(key TEXT, value TEXT); INSERT INTO meta VALUES('version','24');\
                   CREATE TABLE cookies(host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB, path TEXT, expires_utc INTEGER, is_httponly INTEGER);\
                   INSERT INTO cookies VALUES('localhost','a','1',x'',  '/', 13400000000000000, 1);\
                   INSERT INTO cookies VALUES('.localhost','b','',x'763130', '/app', 0, 0);\
                   INSERT INTO cookies VALUES('github.com','gh','secret',x'', '/', 0, 0);";
        assert!(Command::new("/usr/bin/sqlite3").arg(&db).arg(sql).status().unwrap().success());
        let (rows, ver) = chrome_rows(&db, "localhost").unwrap();
        assert_eq!(ver, 24);
        assert_eq!(rows.len(), 2, "github.com is never read: {rows:?}");
        assert_eq!((rows[0].0.name.as_str(), rows[0].0.http_only, rows[0].0.expires), ("a", true, Some(13400000000000000 / 1_000_000 - 11_644_473_600)));
        assert_eq!(rows[1].1, b"v10");
        assert!(chrome_rows(&db, "github.com").is_err(), "only the preview's sites");
        assert!(chrome_rows(&d.join("none"), "localhost").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A Cookies.binarycookies file with one page of these cookies (host, name, path, value, flags, expiry since 2001).
    fn binarycookies(cookies: &[(&str, &str, &str, &str, u32, f64)]) -> Vec<u8> {
        let mut recs = Vec::new();
        for (host, name, path, value, flags, exp) in cookies {
            let mut strings = Vec::new();
            let base = 56u32;
            let mut offs = Vec::new();
            for s in [host, name, path, value] { offs.push(base + strings.len() as u32); strings.extend_from_slice(s.as_bytes()); strings.push(0); }
            let size = base + strings.len() as u32;
            let mut c = Vec::new();
            for v in [size, 0, *flags, 0, offs[0], offs[1], offs[2], offs[3], 0, 0] { c.extend_from_slice(&v.to_le_bytes()); }
            c.extend_from_slice(&exp.to_le_bytes());
            c.extend_from_slice(&0f64.to_le_bytes());
            c.extend_from_slice(&strings);
            recs.push(c);
        }
        let head = 8 + 4 * recs.len() + 4;
        let mut page = vec![0, 0, 1, 0];
        page.extend_from_slice(&(recs.len() as u32).to_le_bytes());
        let mut at = head;
        for r in &recs { page.extend_from_slice(&(at as u32).to_le_bytes()); at += r.len(); }
        page.extend_from_slice(&[0; 4]);
        for r in &recs { page.extend_from_slice(r); }
        let mut f = b"cook".to_vec();
        f.extend_from_slice(&1u32.to_be_bytes());
        f.extend_from_slice(&(page.len() as u32).to_be_bytes());
        f.extend_from_slice(&page);
        f
    }

    #[test]
    fn reads_safaris_cookie_file_and_keeps_one_site() {
        let f = binarycookies(&[("localhost", "sid", "/", "s1", 4, 900_000_000.0), ("example.com", "x", "/", "y", 0, 0.0), (".localhost", "pref", "/app", "p", 0, 0.0)]);
        let rows = safari_rows(&f).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[0].http_only, rows[0].expires), (true, Some(900_000_000 + 978_307_200)));
        let kept: Vec<(String, String)> = of_site("localhost", rows).into_iter().map(|c| (c.name, c.path)).collect();
        assert_eq!(kept, vec![("sid".into(), "/".into()), ("pref".into(), "/app".into())]);
        assert!(safari_rows(b"nope").is_err());
        assert!(safari_rows(&f[..f.len() - 30]).is_ok(), "a cut file keeps what it could read");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn asks_first_naming_the_site_and_refuses_another_site_or_browser() {
        let mut asked = String::new();
        let r = import("chrome", "LOCALHOST", |title, text, yes| { asked = format!("{title}|{text}|{yes}"); false });
        assert!(r.unwrap_err().contains("did not agree"), "no yes: nothing is read");
        assert!(asked.starts_with("Import cookies from Chrome?|") && asked.contains("for localhost only") && asked.contains("Chrome Safe Storage") && asked.contains("not Always Allow"), "{asked}");
        for site in ["github.com", "localhost.evil.test", "", "192.168.1.5"] {
            assert!(import("chrome", site, |_, _, _| panic!("asked for {site}")).unwrap_err().contains("own site"), "{site}");
        }
        assert!(import("firefox", "localhost", |_, _, _| panic!("asked")).is_err());
    }
}
