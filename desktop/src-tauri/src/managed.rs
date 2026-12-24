// The settings a company put on this computer (docs/managed-settings.md): what they say, for everything the app does itself.
//
// The engine reads them too (practorum/managed.py), so they also hold for `prac` and for automations while the app is closed.
// Both sides turn the raw values into the same answer: tests/fixtures/managed-cases.json has the cases that both must pass.
//
// Where they come from: a place only an administrator can write. No variable, no file of the user and no setting of the app adds
// to them, replaces them or switches them off.
// - macOS: /Library/Managed Preferences/[<user>/]dev.practorum.desktop.plist, where the system writes what a configuration
//   profile forces, and nothing else: `defaults write` goes to the user's own Library. The files are read and not asked for with
//   CFPreferencesAppValueIsForced, so that the app and the engine do the same: a program in a sandbox may not reach the
//   preferences service, and would then be told that nothing is forced.
// - Windows: HKLM\Software\Policies\Practorum, never HKCU. wsl.rs hands them to the engine.
// - Linux: /etc/practorum/managed.json.
//
// They are read again at each question, so a change counts at once. A value that is wrong counts as the strictest one, with a
// text that says what an administrator must correct. No account and no plan is asked for: they work offline and for everybody.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value};

pub(crate) const LEVELS: [&str; 5] = ["off", "low", "medium", "high", "full"];
const AGENTS: [&str; 3] = ["claude-code", "codex", "grok"];
#[cfg(any(windows, unix))]
const MAX: usize = 64 * 1024;

const ADDRESS: &str = "write an https address without a path, like https://practorum.example.com";
const AUDIT: &str = "write an https address without a user name, a question mark or a #, like https://audit.example.com/practorum";
const SWITCH: &str = "write true or false (1 or 0 on Windows)";

/// What counts while a value is wrong; a key that is not in the source at all is not limited.
fn closed() -> Map<String, Value> {
    let v = json!({ "ServerAddress": null, "ServerKey": null, "CompanyDomain": null, "RequireCompanySignIn": true, "AllowedAgents": [],
        "HighestAccessLevel": "off", "DisableModelSources": true, "DisableConnectors": true, "AuditAddress": null, "AuditHeader": null, "DisableUpdates": true });
    match v { Value::Object(m) => m, _ => Map::new() }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Managed {
    values: Map<String, Value>,
    problems: Map<String, Value>,
    unknown: Vec<String>,
    /// Why the source as a whole cannot be used; every key is then closed.
    damaged: Option<String>,
}

// ---------- what the values mean ----------

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("").trim_matches([' ', '\t', '\r', '\n'])
}

fn whole(re: &str) -> Regex {
    Regex::new(&format!("^(?:{re})$")).expect("a fixed pattern")
}

const LABEL: &str = "[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?";
static URL: LazyLock<Regex> = LazyLock::new(|| whole(&format!(
    r"(?i:https)://((?i:{LABEL}(?:\.{LABEL})*))(?::([0-9]{{1,5}}))?(/[A-Za-z0-9._~:/\[\]@!$&'()*+,;=%-]*)?")));
static DOMAIN: LazyLock<Regex> = LazyLock::new(|| whole(&format!(r"(?i:{LABEL}(?:\.{LABEL})+)")));
static KEY: LazyLock<Regex> = LazyLock::new(|| whole("[A-Za-z0-9_-]{43}"));
static HEADER: LazyLock<Regex> = LazyLock::new(|| whole(r"([A-Za-z0-9!#$%&'*+.^_`|~-]+):[ \t]*([!-~](?:[ -~]*[!-~])?)"));

fn https(v: &Value, path: bool) -> Option<String> {
    let m = URL.captures(text(v))?;
    let (host, port, rest) = (m[1].to_ascii_lowercase(), m.get(2).map(|p| p.as_str()), m.get(3).map_or("", |p| p.as_str()));
    let port_ok = port.is_none_or(|p| p.parse::<u32>().is_ok_and(|p| (1..65536).contains(&p)));
    let rest = if rest == "/" { "" } else { rest };
    (host.len() <= 253 && port_ok && (path || rest.is_empty()))
        .then(|| format!("https://{host}{}{rest}", port.map(|p| format!(":{p}")).unwrap_or_default()))
}

fn parse(raw: &Map<String, Value>) -> Managed {
    let (shut, mut m) = (closed(), Managed::default());
    fn bad(m: &mut Managed, key: &str, why: impl Into<String>) {
        m.values.insert(key.into(), closed()[key].clone());
        m.problems.insert(key.into(), Value::String(why.into()));
    }
    let set = |m: &mut Managed, key: &str, v: Value| { m.values.insert(key.into(), v); };

    for (key, path, why) in [("ServerAddress", false, ADDRESS), ("AuditAddress", true, AUDIT)] {
        match raw.get(key).map(|v| https(v, path)) {
            None => {}
            Some(Some(v)) => set(&mut m, key, v.into()),
            Some(None) => bad(&mut m, key, why),
        }
    }
    if let Some(v) = raw.get("ServerKey").map(text) {
        if KEY.is_match(v) { set(&mut m, "ServerKey", v.into()) } else { bad(&mut m, "ServerKey", "write the server's public key: 43 letters, digits, - and _") }
    }
    for (key, other) in [("ServerAddress", "ServerKey"), ("ServerKey", "ServerAddress")] {
        if raw.contains_key(key) && !raw.contains_key(other) {
            bad(&mut m, key, format!("set {other} too: the app takes a server only with both"));
            bad(&mut m, other, format!("set it too: {key} is set, and the app takes a server only with both"));
        } else if m.problems.contains_key(key) && !m.problems.contains_key(other) {
            bad(&mut m, other, format!("correct {key}: the app takes a server only with both"));
        }
    }

    if let Some(v) = raw.get("CompanyDomain").map(|v| text(v).to_ascii_lowercase()) {
        if DOMAIN.is_match(&v) && v.len() <= 253 { set(&mut m, "CompanyDomain", v.into()) }
        else { bad(&mut m, "CompanyDomain", "write the domain of your company, like example.com") }
    }
    for key in ["RequireCompanySignIn", "DisableModelSources", "DisableConnectors", "DisableUpdates"] {
        match raw.get(key).map(|v| v.as_bool().or(v.as_u64().filter(|n| *n < 2).map(|n| n == 1))) {
            None => {}
            Some(Some(v)) => set(&mut m, key, v.into()),
            Some(None) => bad(&mut m, key, SWITCH),
        }
    }
    if m.is("RequireCompanySignIn") && !m.problems.contains_key("RequireCompanySignIn") && m.text("CompanyDomain").is_none() {
        bad(&mut m, "RequireCompanySignIn", "set CompanyDomain to the domain of your company");
    }

    if let Some(v) = raw.get("AllowedAgents") {
        let said: Vec<String> = v.as_array().into_iter().flatten().map(|n| text(n).to_ascii_lowercase()).collect();
        let mut known: Vec<&String> = Vec::new();
        for n in said.iter().filter(|n| AGENTS.contains(&n.as_str())) {
            if !known.contains(&n) { known.push(n) }
        }
        if known.is_empty() || said.iter().any(|n| !known.contains(&n)) {
            m.problems.insert("AllowedAgents".into(), "write a list with one or more of claude-code, codex and grok, and nothing else".into());
        }
        set(&mut m, "AllowedAgents", json!(known));
    }
    if let Some(v) = raw.get("HighestAccessLevel").map(|v| text(v).to_ascii_lowercase()) {
        if LEVELS.contains(&v.as_str()) { set(&mut m, "HighestAccessLevel", v.into()) }
        else { bad(&mut m, "HighestAccessLevel", "write off, low, medium, high or full") }
    }

    if let Some(v) = raw.get("AuditHeader").map(text) {   // never in a text: it holds a secret
        match HEADER.captures(v) {
            None => bad(&mut m, "AuditHeader", "write one header as Name: value"),
            Some(_) if !raw.contains_key("AuditAddress") => bad(&mut m, "AuditHeader", "set AuditAddress too: a header alone sends nothing"),
            Some(h) => set(&mut m, "AuditHeader", format!("{}: {}", &h[1], &h[2]).into()),
        }
    }
    m.unknown = raw.keys().filter(|k| !shut.contains_key(*k)).cloned().collect();
    m.unknown.sort();
    m
}

impl Managed {
    fn is(&self, key: &str) -> bool {
        self.values.get(key) == Some(&Value::Bool(true))
    }

    fn text(&self, key: &str) -> Option<&str> {
        self.values.get(key)?.as_str()
    }

    /// A value that must be there and right to be used: Ok(None) when the company did not set it, Err when it is wrong.
    fn sure(&self, key: &str) -> Result<Option<&str>, String> {
        match (self.values.get(key), self.problems.get(key).and_then(Value::as_str)) {
            (_, Some(why)) => Err(format!("The setting {key} of your organization is wrong, and an administrator must correct it: {why}")),
            (v, None) => Ok(v.and_then(Value::as_str)),
        }
    }
}

pub(crate) fn load() -> Managed {
    match source() {
        Ok(raw) => parse(&raw),
        Err(why) => {
            let why = format!("the settings of your organization cannot be used. {why}");
            Managed { problems: closed().keys().map(|k| (k.clone(), why.clone().into())).collect(), values: closed(), unknown: Vec::new(), damaged: Some(why) }
        }
    }
}

// ---------- where they are ----------

/// The raw settings; none at all is an empty map. Err: they are there and cannot be trusted or read.
#[cfg(not(test))]
fn source() -> Result<Map<String, Value>, String> {
    system()
}

#[cfg(target_os = "macos")]
#[cfg_attr(test, allow(dead_code))]
fn system() -> Result<Map<String, Value>, String> {
    mac(std::path::Path::new("/Library/Managed Preferences"), &user_name().ok_or("this computer has no name for the user who runs the app")?, 0)
}

#[cfg(target_os = "linux")]
#[cfg_attr(test, allow(dead_code))]
fn system() -> Result<Map<String, Value>, String> {
    Ok(table(std::path::Path::new("/etc/practorum/managed.json"), 0, |b| serde_json::from_slice(b).ok())?.unwrap_or_default())
}

/// As macOS does: the profile of the user before the one of the computer.
#[cfg(target_os = "macos")]
fn mac(top: &std::path::Path, user: &str, owner: u32) -> Result<Map<String, Value>, String> {
    const APP: &str = "dev.practorum.desktop.plist";
    let read = |b: &[u8]| plist::from_bytes::<plist::Value>(b).ok().map(plain);
    let mut all = table(&top.join(APP), owner, read)?.unwrap_or_default();
    all.extend(table(&top.join(user).join(APP), owner, read)?.unwrap_or_default());
    Ok(all)
}

/// A property list's value as JSON; a date or bytes, which no setting has, as null.
#[cfg(target_os = "macos")]
fn plain(v: plist::Value) -> Value {
    match v {
        plist::Value::Dictionary(d) => Value::Object(d.into_iter().map(|(k, v)| (k, plain(v))).collect()),
        plist::Value::Array(a) => a.into_iter().map(plain).collect(),
        plist::Value::String(s) => s.into(),
        plist::Value::Boolean(b) => b.into(),
        plist::Value::Integer(n) => n.as_signed().map_or(Value::Null, Value::from),
        plist::Value::Real(n) => json!(n),
        _ => Value::Null,
    }
}

/// The name of the user who runs the app, from the system and not from a variable.
#[cfg(target_os = "macos")]
fn user_name() -> Option<String> {
    let (mut found, mut buf) = (std::ptr::null_mut(), vec![0 as libc::c_char; 16 * 1024]);
    // SAFETY: the buffer outlives `pw`, whose texts point into it, and `found` is null when there is no such user
    unsafe {
        let mut pw: libc::passwd = std::mem::zeroed();
        libc::getpwuid_r(libc::getuid(), &mut pw, buf.as_mut_ptr(), buf.len(), &mut found);
        (!found.is_null()).then(|| std::ffi::CStr::from_ptr(pw.pw_name).to_string_lossy().into_owned())
    }
}

/// The settings in a file that only an administrator (`owner`: root) can have written; None when there is none.
#[cfg(unix)]
fn table(path: &std::path::Path, owner: u32, read: impl Fn(&[u8]) -> Option<Value>) -> Result<Option<Map<String, Value>>, String> {
    use std::os::unix::fs::MetadataExt as _;
    let unread = |e: std::io::Error| format!("{} cannot be read ({e}): every user of this computer must be able to read it", path.display());
    let folder = path.parent().unwrap_or(path);
    for (p, is_folder) in [(folder, true), (path, false)] {
        let m = match std::fs::symlink_metadata(p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            m => m.map_err(unread)?,
        };
        if !(if is_folder { m.is_dir() } else { m.is_file() }) {
            return Err(format!("{} is a link or something else than expected: put a plain {} there", p.display(), if is_folder { "folder" } else { "file" }));
        }
        if m.uid() != owner || m.mode() & 0o022 != 0 {
            return Err(format!("{} must belong to root, and only root may write it", p.display()));
        }
        if !is_folder && m.len() > MAX as u64 {
            return Err(format!("{} is larger than {} KB", p.display(), MAX / 1024));
        }
    }
    match read(&std::fs::read(path).map_err(unread)?) {
        Some(Value::Object(m)) => Ok(Some(m)),
        _ => Err(format!("{} is damaged: write it again", path.display())),
    }
}

/// A registry value as JSON (`kind`: the REG_ number). A kind that no setting has is null, which is wrong for every key.
#[cfg(any(windows, test))]
fn reg_value(kind: u32, data: &[u8]) -> Value {
    let words: Vec<u16> = data.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    let mut texts = words.split(|w| *w == 0).map(String::from_utf16_lossy);
    match (kind, data) {
        (1 | 2, _) => texts.next().unwrap_or_default().into(),
        (4, &[a, b, c, d]) => u32::from_le_bytes([a, b, c, d]).into(),
        (7, _) => texts.filter(|t| !t.is_empty()).collect::<Vec<_>>().into(),
        _ => Value::Null,
    }
}

#[cfg(windows)]
#[cfg_attr(test, allow(dead_code))]
fn system() -> Result<Map<String, Value>, String> {
    use windows::core::{w, PWSTR};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ};
    const AT: &str = r"HKLM\Software\Policies\Practorum";
    let mut key = HKEY::default();
    // SAFETY: each pointer is to a local that outlives the call, with its true length beside it
    let opened = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, w!(r"Software\Policies\Practorum"), None, KEY_READ, &mut key) };
    if opened == ERROR_FILE_NOT_FOUND {
        return Ok(Map::new());
    }
    if opened != ERROR_SUCCESS {
        return Err(format!("{AT} cannot be read (error {}): every user of this computer must be able to read it", opened.0));
    }
    let (mut all, mut name, mut data) = (Map::new(), vec![0u16; 16 * 1024], vec![0u8; MAX]);
    let mut end = ERROR_SUCCESS;
    for i in 0.. {
        let (mut chars, mut bytes, mut kind) = (name.len() as u32, data.len() as u32, 0u32);
        // SAFETY: as above
        end = unsafe { RegEnumValueW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut chars, None, Some(&mut kind), Some(data.as_mut_ptr()), Some(&mut bytes)) };
        if end != ERROR_SUCCESS {
            break;
        }
        all.insert(String::from_utf16_lossy(&name[..chars as usize]), reg_value(kind, &data[..bytes as usize]));
    }
    // SAFETY: the key was opened above
    let _ = unsafe { RegCloseKey(key) };
    if end == ERROR_NO_MORE_ITEMS { Ok(all) } else { Err(format!("{AT} cannot be read (error {})", end.0)) }
}

/// The raw settings for the engine inside WSL, which may not be able to ask Windows itself (practorum/managed.py): None when there are none.
#[cfg(windows)]
pub(crate) fn for_wsl() -> Option<Value> {
    match source() {
        Ok(raw) => (!raw.is_empty()).then(|| json!({ "raw": raw })),
        Err(why) => Some(json!({ "damaged": why })),
    }
}

// ---------- what the rest of the app asks ----------

/// Whether the company set anything here. Then what a tester may change with a variable (the server) or in Settings (the
/// engine's location) no longer counts: another server or engine would keep to nothing.
pub(crate) fn on() -> bool {
    !load().values.is_empty()
}

/// The company's own server and the public key (base64url) of what it signs. None: the built-in ones.
pub(crate) fn server() -> Result<Option<(String, String)>, String> {
    let m = load();
    Ok(m.sure("ServerAddress")?.zip(m.sure("ServerKey")?).map(|(a, k)| (a.to_string(), k.to_string())))
}

/// How people sign in here: the company's domain, and whether that is the only way in. For the sign-in screen and the company
/// sign-in; None: the company set nothing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CompanySignIn {
    pub(crate) domain: Option<String>,
    pub(crate) required: bool,
}

pub(crate) fn company_sign_in() -> Result<Option<CompanySignIn>, String> {
    let m = load();
    m.sure("RequireCompanySignIn")?;
    let domain = m.sure("CompanyDomain")?.map(String::from);
    let required = m.is("RequireCompanySignIn");
    Ok((domain.is_some() || required).then_some(CompanySignIn { domain, required }))
}

/// Whether an account may be used here. `domain`: the company domain it signed in with; None for one of GitHub.
pub(crate) fn account_fits(domain: Option<&str>) -> Result<(), String> {
    match company_sign_in()? {
        Some(CompanySignIn { domain: Some(ours), required: true }) if domain.is_none_or(|d| !d.eq_ignore_ascii_case(&ours)) =>
            Err(format!("Your organization allows only its own sign-in here. Sign in with your {ours} account.")),
        _ => Ok(()),
    }
}

/// Where the company wants the audit lines, and the header (`Name: value`, a secret) to send with them. Err: it wants them, and
/// the address or the header is wrong.
#[allow(dead_code)]   // the audit export asks for it
pub(crate) fn audit() -> Result<Option<(String, Option<String>)>, String> {
    let m = load();
    let header = m.sure("AuditHeader")?.map(String::from);
    Ok(m.sure("AuditAddress")?.map(|a| (a.to_string(), header)))
}

/// Refuses what the company turned off.
pub(crate) fn sources() -> Result<(), String> {
    if load().is("DisableModelSources") { Err("Your organization turned model sources off on this computer.".into()) } else { Ok(()) }
}

pub(crate) fn connectors() -> Result<(), String> {
    if load().is("DisableConnectors") { Err("Your organization turned connectors off on this computer.".into()) } else { Ok(()) }
}

pub(crate) fn updates() -> Result<(), String> {
    if load().is("DisableUpdates") { Err("Your organization installs the updates of Practorum on this computer.".into()) } else { Ok(()) }
}

/// For the screens: `values` without the audit header's secret, `problems` ({key: what an administrator must correct}),
/// `unknown` names, and `damaged` when the whole source cannot be used.
#[tauri::command]
pub fn managed_settings() -> Value {
    shown(load())
}

/// For a bug report: which settings there are and which are wrong, without a value.
pub(crate) fn names() -> Vec<String> {
    let m = load();
    m.values.keys().map(|k| if m.problems.contains_key(k) { format!("{k} (wrong)") } else { k.clone() }).chain(m.unknown.iter().map(|k| format!("{k} (unknown)"))).collect()
}

fn shown(mut m: Managed) -> Value {
    if let Some(v) = m.values.get_mut("AuditHeader")
        && let Some(name) = v.as_str().and_then(|h| h.split_once(':')).map(|(n, _)| format!("{n}: …")) {
        *v = name.into();
    }
    json!({ "values": m.values, "problems": m.problems, "unknown": m.unknown, "damaged": m.damaged })
}

// ---------- tests ----------

#[cfg(test)]
thread_local! {
    static HERE: std::cell::RefCell<Result<Map<String, Value>, String>> = std::cell::RefCell::new(Ok(Map::new()));
}

/// A test's settings are those of its own thread; the ones of the computer it runs on never count.
#[cfg(test)]
fn source() -> Result<Map<String, Value>, String> {
    HERE.with_borrow(Clone::clone)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// This thread's computer has these settings from now on.
    pub(crate) fn company(raw: Value) {
        HERE.set(serde_json::from_value(raw).map_err(|e| e.to_string()));
    }

    #[test]
    fn the_cases_that_the_engine_shares() {
        let cases: Vec<Value> = serde_json::from_str(include_str!("../../../tests/fixtures/managed-cases.json")).unwrap();
        assert!(cases.len() > 20);
        for c in cases {
            let m = parse(c["raw"].as_object().unwrap());
            assert_eq!(json!({ "values": m.values, "problems": m.problems, "unknown": m.unknown }),
                       json!({ "values": c["values"], "problems": c["problems"], "unknown": c["unknown"] }), "{}", c["name"]);
        }
    }

    #[test]
    fn every_key_that_is_wrong_is_closed_and_so_is_everything_in_a_damaged_source() {
        let m = parse(&closed().keys().map(|k| (k.clone(), json!({ "no": "value" }))).collect());
        assert_eq!((&m.values, m.problems.len()), (&closed(), closed().len()));
        HERE.set(Err("x must belong to root".into()));
        assert_eq!(load().values, closed());
        for e in [server().err(), company_sign_in().err(), account_fits(Some("example.com")).err(), audit().err(), sources().err(), connectors().err(), updates().err()] {
            assert!(e.is_some());
        }
        assert!(server().unwrap_err().contains("x must belong to root"));
        assert!(on());
    }

    #[test]
    fn nothing_set_limits_nothing() {
        assert!(!on());
        assert_eq!((server(), company_sign_in(), account_fits(None), audit()), (Ok(None), Ok(None), Ok(()), Ok(None)));
        assert_eq!((sources(), connectors(), updates()), (Ok(()), Ok(()), Ok(())));
        company(json!({ "Zebra": 1 }));
        assert!(!on(), "a name nobody knows is no setting");
    }

    #[test]
    fn the_answers_for_the_other_parts() {
        company(json!({ "CompanyDomain": "example.com" }));
        assert_eq!(company_sign_in(), Ok(Some(CompanySignIn { domain: Some("example.com".into()), required: false })));
        assert_eq!(account_fits(None), Ok(()));
        company(json!({ "CompanyDomain": "example.com", "RequireCompanySignIn": true }));
        assert_eq!((account_fits(Some("Example.com")), account_fits(None).is_err(), account_fits(Some("example.org")).is_err()), (Ok(()), true, true));
        company(json!({ "RequireCompanySignIn": true }));
        assert!(account_fits(None).is_err() && company_sign_in().is_err());
        company(json!({ "AuditAddress": "https://a.example.com/x", "AuditHeader": "X-Key: abc" }));
        assert_eq!(audit(), Ok(Some(("https://a.example.com/x".into(), Some("X-Key: abc".into())))));
        company(json!({ "AuditAddress": "https://a.example.com/x", "AuditHeader": "abc" }));
        assert!(audit().is_err(), "never sent without the header the company wanted");
    }

    #[test]
    fn nothing_that_the_company_turned_off_goes_on_behind_the_screen() {
        let off = |r: Result<(), String>| assert!(r.unwrap_err().contains("Your organization"));
        company(json!({ "DisableConnectors": true, "DisableModelSources": true }));
        let server = json!({ "command": "x" });
        off(crate::connectors::save_connector("x".into(), server, None));
        off(crate::connectors::set_connector_enabled("x".into(), true));
        off(crate::connectors::test_connector("x".into()).map(drop));
        off(crate::connectors::import_connectors(vec![]).map(drop));
        off(crate::connectors::oauth::connect_connector("x".into()));
        assert!(!crate::connectors::set_connector_enabled("x".into(), false).is_err_and(|e| e.contains("organization")), "off is always allowed");
        off(crate::providers::test_provider("x".into()).map(drop));
        assert_eq!((crate::connectors::engine_config_without(&[]), crate::providers::engine_env()), (None, None));
    }

    #[test]
    fn a_managed_computer_runs_only_the_engine_that_came_with_the_app() {
        let own = Some("/tmp/own".to_string());
        assert_eq!(crate::engine_home_of(own.clone()), Ok("/tmp/own".into()));
        company(json!({ "DisableUpdates": true }));
        assert_eq!(crate::engine_home_of(own), Ok(crate::practorum_home()));
        assert_eq!(crate::tracks::engine_home(), "");
    }

    #[test]
    fn the_screens_never_get_the_audit_secret() {
        company(json!({ "AuditAddress": "https://a.example.com/x", "AuditHeader": "Authorization: Bearer hush", "Odd": 1 }));
        let v = managed_settings();
        assert_eq!((v["values"]["AuditHeader"].as_str(), &v["unknown"]), (Some("Authorization: …"), &json!(["Odd"])));
        company(json!({ "AuditHeader": "hush" }));
        assert!(!v.to_string().contains("hush") && !managed_settings().to_string().contains("hush"));
    }

    #[test]
    fn a_registry_value_as_json() {
        let wide = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        assert_eq!(reg_value(1, &wide("medium\0")), json!("medium"));
        assert_eq!(reg_value(1, &wide("medium")), json!("medium"), "without its end");
        assert_eq!(reg_value(4, &[1, 0, 0, 0]), json!(1));
        assert_eq!(reg_value(4, &[1]), Value::Null);
        assert_eq!(reg_value(7, &wide("codex\0grok\0\0")), json!(["codex", "grok"]));
        assert_eq!(reg_value(1, &[]), json!(""));
        assert_eq!(reg_value(3, &[1]), Value::Null);
    }

    #[cfg(unix)]
    #[test]
    fn only_a_plain_file_that_nobody_else_can_write_counts() {
        use std::os::unix::fs::{symlink, PermissionsExt as _};
        let (me, top) = (unsafe { libc::getuid() }, crate::tests::tmp("managed"));
        let (dir, file) = (top.join("practorum"), top.join("practorum/managed.json"));
        let chmod = |p: &std::path::Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        let read = |owner| table(&file, owner, |b| serde_json::from_slice(b).ok());
        assert_eq!(read(me), Ok(None), "no folder");
        std::fs::create_dir(&dir).unwrap();
        chmod(&dir, 0o755);
        assert_eq!(read(me), Ok(None), "no file");
        std::fs::write(&file, r#"{"DisableUpdates": true}"#).unwrap();
        chmod(&file, 0o644);
        assert_eq!(read(me).unwrap().unwrap()["DisableUpdates"], true);
        let says = |owner, what: &str| { let e = read(owner).unwrap_err(); assert!(e.contains(what), "{e}") };
        says(me + 1, "must belong to root");
        chmod(&file, 0o664);
        says(me, "only root may write it");
        chmod(&file, 0o644);
        chmod(&dir, 0o777);
        says(me, "only root may write it");
        chmod(&dir, 0o755);
        if me != 0 {
            chmod(&file, 0o200);
            says(me, "cannot be read");
            chmod(&file, 0o644);
        }
        for text in ["{", "[]"] {
            std::fs::write(&file, text).unwrap();
            says(me, "is damaged");
        }
        std::fs::write(&file, " ".repeat(MAX + 1)).unwrap();
        says(me, "is larger than 64 KB");
        std::fs::rename(&file, top.join("other.json")).unwrap();
        symlink(top.join("other.json"), &file).unwrap();
        says(me, "is a link");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_profile_of_the_user_comes_before_the_one_of_the_computer() {
        use std::os::unix::fs::PermissionsExt as _;
        let (me, top) = (unsafe { libc::getuid() }, crate::tests::tmp("managed-mac"));
        std::fs::set_permissions(&top, std::fs::Permissions::from_mode(0o755)).unwrap();
        let write = |f: std::path::PathBuf, keys: &str| {
            std::fs::write(&f, format!(r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>{keys}</dict></plist>"#)).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        };
        write(top.join("dev.practorum.desktop.plist"), "<key>HighestAccessLevel</key><string>high</string><key>DisableUpdates</key><true/><key>When</key><date>2027-01-01T00:00:00Z</date>");
        std::fs::create_dir(top.join("sam")).unwrap();
        std::fs::set_permissions(top.join("sam"), std::fs::Permissions::from_mode(0o755)).unwrap();
        write(top.join("sam/dev.practorum.desktop.plist"), "<key>HighestAccessLevel</key><string>low</string><key>AllowedAgents</key><array><string>codex</string></array>");
        assert_eq!(Value::Object(mac(&top, "sam", me).unwrap()),
                   json!({ "HighestAccessLevel": "low", "DisableUpdates": true, "AllowedAgents": ["codex"], "When": null }));
        assert_eq!(mac(&top, "alex", me).unwrap()["HighestAccessLevel"], "high");
        assert!(mac(&top, "sam", me + 1).is_err());
        assert!(user_name().is_some_and(|n| !n.is_empty()));
    }
}
