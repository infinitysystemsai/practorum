// Connector secrets in the macOS Keychain, through the `security` CLI (no extra crates); on Linux in the
// Secret Service (GNOME Keyring, KWallet), through libsecret's `secret-tool` with attributes `service` and
// `account` holding the same strings, which the engine reads the same way. On Windows in the Credential Manager:
// a generic credential named "<service>/<account>".
//
// Items are generic passwords with service `SERVICE` ("practorum.connectors") and account
// "<server>/<KEY>" for an env or header value (see `account`), or one of three items of a
// sign-in (see `oauth_accounts`):
//   "<server>/oauth"               JSON {expires_at, token_endpoint, client_id, resource, issuer}
//                                  (`expires_at`: unix seconds, or null when the server gave no lifetime)
//   "<server>/oauth/access_token"  the access token
//   "<server>/oauth/refresh_token" the refresh token (absent when the server gave none)
// Each token has its own item because one item holds about 4000 bytes at most (`LINE_MAX`).
//
// A secret never goes on a command line (other users can read those with `ps`): `set` writes
// the whole `add-generic-password` command to `security -i` on stdin.

#[cfg(unix)]
use std::io::Write as _;
#[cfg(unix)]
use std::process::{Command, Stdio};

pub const SERVICE: &str = "practorum.connectors";
/// Model source keys (providers.rs): service "practorum.providers", account `provider_account(id)`.
pub const PROVIDERS_SERVICE: &str = "practorum.providers";

/// Run secrets hidden from the agent: a service of its own, so that an app from before it finds no value to give away.
pub const HIDDEN_SERVICE: &str = "practorum.hidden-secrets";

/// Keys of the live voice services (voice/mod.rs), account `provider_account(id)`. Not among the model sources: those keys go to the engine.
pub const VOICE_SERVICE: &str = "practorum.voice";

pub fn provider_account(id: &str) -> String {
    format!("{id}/api_key")
}

/// The account of one env or header value of a server.
pub fn account(server: &str, key: &str) -> String {
    format!("{server}/{key}")
}

/// The accounts of a server's sign-in: [details, access token, refresh token] (written by the sign-in flow).
pub fn oauth_accounts(server: &str) -> [String; 3] {
    [format!("{server}/oauth"), format!("{server}/oauth/access_token"), format!("{server}/oauth/refresh_token")]
}

/// Where secrets live. The app uses `SystemKeychain`; tests use `MemKeychain`, never the login keychain.
pub trait Keychain: Send + Sync {
    fn set(&self, account: &str, secret: &str) -> Result<(), String>;
    /// `Ok(None)` when there is no such item.
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    /// Deleting an item that does not exist is not an error.
    fn delete(&self, account: &str) -> Result<(), String>;
}

pub struct SystemKeychain {
    pub service: String,
}

impl Default for SystemKeychain {
    fn default() -> Self {
        SystemKeychain { service: SERVICE.into() }
    }
}

#[cfg(target_os = "macos")]
/// `security -i` reads one command per line and splits it like a shell: quote and escape.
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

// shortcut: `security -i` reads at most 4096 bytes per line, so a secret is limited to about 4000 bytes; store it in parts if a longer token shows up.
#[cfg(target_os = "macos")]
const LINE_MAX: usize = 4096;

/// One command for `security -i`, on stdin, so that what it holds is on no command line.
#[cfg(target_os = "macos")]
fn security(line: &str) -> Result<(), String> {
    if line.len() > LINE_MAX {
        return Err("it is too long for the Keychain (about 4000 characters at most)".into());
    }
    let mut child = Command::new("/usr/bin/security").arg("-i")
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped())
        .spawn().map_err(|e| format!("could not run security: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(line.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    // `security -i` can exit 0 after a failed command: its message on stderr says so
    if !out.status.success() || !err.is_empty() { Err(if err.is_empty() { "unknown error".into() } else { err }) } else { Ok(()) }
}

/// The items of `service` in the user's login keychain, or in a keychain file of our own (HiddenKeychain).
#[cfg(target_os = "macos")]
fn set_item(service: &str, file: Option<&str>, account: &str, secret: &str) -> Result<(), String> {
    if secret.contains(['\n', '\r']) {
        return Err("a secret cannot contain a line break".into());
    }
    let at = file.map(|f| format!(" {}", quoted(f))).unwrap_or_default();
    security(&format!("add-generic-password -U -s {} -a {} -w {}{at}\n", quoted(service), quoted(account), quoted(secret)))
        .map_err(|e| format!("could not save {account} in the Keychain: {e}"))
}

#[cfg(target_os = "macos")]
fn get_item(service: &str, file: Option<&str>, account: &str) -> Result<Option<String>, String> {
    let out = Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", service, "-a", account, "-g"]).args(file)
        .stdin(Stdio::null()).output().map_err(|e| format!("could not run security: {e}"))?;
    if out.status.code() == Some(44) {
        return Ok(None); // errSecItemNotFound
    }
    if !out.status.success() {
        return Err(format!("could not read {account} from the Keychain"));
    }
    let text = String::from_utf8_lossy(&out.stderr);
    let line = text.lines().find_map(|l| l.strip_prefix("password: ")).ok_or("the Keychain item has no password")?;
    Ok(Some(parse_password(line)))
}

#[cfg(target_os = "macos")]
fn delete_item(service: &str, file: Option<&str>, account: &str) -> Result<(), String> {
    let out = Command::new("/usr/bin/security")
        .args(["delete-generic-password", "-s", service, "-a", account]).args(file)
        .stdin(Stdio::null()).output().map_err(|e| format!("could not run security: {e}"))?;
    match out.status.code() {
        Some(0) | Some(44) => Ok(()),
        _ => Err(format!("could not delete {account} from the Keychain")),
    }
}

#[cfg(target_os = "macos")]
impl Keychain for SystemKeychain {
    fn set(&self, account: &str, secret: &str) -> Result<(), String> { set_item(&self.service, None, account, secret) }
    fn get(&self, account: &str) -> Result<Option<String>, String> { get_item(&self.service, None, account) }
    fn delete(&self, account: &str) -> Result<(), String> { delete_item(&self.service, None, account) }
}

/// macOS: the run secrets hidden from the agent, in a keychain file of our own in a folder the build sandbox closes. Its
/// random password is in `passwords` (the login keychain): an agent that uses its own sign-in may read that, but not the
/// file. The engine reads it the same way (connectors.py `hidden_get`). The file is never put on the user's list of keychains.
#[cfg(target_os = "macos")]
pub struct HiddenKeychain {
    pub folder: std::path::PathBuf,
    pub passwords: Box<dyn Keychain>,
}

#[cfg(target_os = "macos")]
impl HiddenKeychain {
    /// The file, unlocked, made first when `make`; None when there is none. Every use of it comes after this one went
    /// well: a read of a keychain that is still locked opens a password window.
    fn open(&self, make: bool) -> Result<Option<String>, String> {
        use std::os::unix::fs::DirBuilderExt as _;
        let why = |e: String| format!("the store of hidden secrets did not open: {e}");
        if !make && !self.folder.is_dir() {
            return Ok(None);
        }
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.folder).map_err(|e| why(e.to_string()))?;
        let path = self.folder.canonicalize().map_err(|e| why(e.to_string()))?.join("keys.keychain-db");
        let file = path.to_str().filter(|f| !f.contains(['\n', '\r'])).ok_or("the state folder's name cannot be used")?.to_string();
        let mut password = self.passwords.get(&file)?;
        if path.exists() && password.is_none() {
            if !make { return Ok(None) }
            // nothing opens this file any more: it makes place for a new one
            std::fs::rename(&path, path.with_extension(format!("old-{}", std::process::id()))).map_err(|e| why(e.to_string()))?;
        }
        if !path.exists() {
            if !make { return Ok(None) }
            let mut random = [0u8; 32];
            ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut random).map_err(|_| "no random bytes".to_string())?;
            let new: String = random.iter().map(|b| format!("{b:02x}")).collect();
            self.passwords.set(&file, &new)?;
            security(&format!("create-keychain -p {} {}\n", quoted(&new), quoted(&file))).map_err(why)?;
            security(&format!("set-keychain-settings {}\n", quoted(&file))).map_err(why)?;   // it does not lock itself after a while
            password = Some(new);
        }
        security(&format!("unlock-keychain -p {} {}\n", quoted(&password.unwrap_or_default()), quoted(&file))).map_err(why)?;
        Ok(Some(file))
    }
}

#[cfg(target_os = "macos")]
impl Keychain for HiddenKeychain {
    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        let file = self.open(true)?;
        set_item(HIDDEN_SERVICE, file.as_deref(), account, secret)
    }
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        match self.open(false)? { Some(file) => get_item(HIDDEN_SERVICE, Some(&file), account), None => Ok(None) }
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        match self.open(false)? { Some(file) => delete_item(HIDDEN_SERVICE, Some(&file), account), None => Ok(()) }
    }
}

/// Where the run secrets hidden from the agent live. Besides macOS the system's own store has them: the Linux sandbox
/// closes it, and nothing inside WSL reads the Credential Manager.
pub fn hidden() -> Box<dyn Keychain> {
    #[cfg(target_os = "macos")]
    return Box::new(HiddenKeychain { folder: crate::state_dir().join("hidden"), passwords: Box::new(SystemKeychain { service: HIDDEN_SERVICE.into() }) });
    #[cfg(not(target_os = "macos"))]
    Box::new(SystemKeychain { service: HIDDEN_SERVICE.into() })
}

#[cfg(target_os = "macos")]
/// `find-generic-password -g` prints `"text"` for printable ASCII, else `0x<HEX>  "<escaped>"`.
fn parse_password(rest: &str) -> String {
    if let Some(hex) = rest.strip_prefix("0x") {
        let hex = hex.split_whitespace().next().unwrap_or("");
        let bytes: Vec<u8> = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()).collect();
        return String::from_utf8_lossy(&bytes).into_owned();
    }
    rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(rest).to_string()
}

#[cfg(target_os = "linux")]
fn secret_tool(args: &[&str]) -> Result<std::process::Child, String> {
    Command::new("secret-tool").args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound {
            "secret-tool was not found: install the libsecret-tools package (Ubuntu, Debian) or libsecret (Fedora)".to_string()
        } else { format!("could not run secret-tool: {e}") })
}

#[cfg(target_os = "linux")]
impl Keychain for SystemKeychain {
    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        // the secret goes on stdin, never on the command line (other users can read those with `ps`)
        let mut child = secret_tool(&["store", &format!("--label={}", self.service), "service", &self.service, "account", account])?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(secret.as_bytes());
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(format!("could not save {account} in the keyring: {}", if err.is_empty() { "unknown error" } else { &err }));
        }
        Ok(())
    }

    fn get(&self, account: &str) -> Result<Option<String>, String> {
        let out = secret_tool(&["lookup", "service", &self.service, "account", account])?.wait_with_output().map_err(|e| e.to_string())?;
        // exit 1 with nothing said: no such item; a message means the keyring could not answer (locked, no service)
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        match (out.status.success(), err.is_empty()) {
            (true, _) => Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned())),
            (false, true) => Ok(None),
            (false, false) => Err(format!("could not read {account} from the keyring: {err}")),
        }
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        let out = secret_tool(&["clear", "service", &self.service, "account", account])?.wait_with_output().map_err(|e| e.to_string())?;
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if out.status.success() || err.is_empty() { Ok(()) } else { Err(format!("could not delete {account} from the keyring: {err}")) }
    }
}

/// Windows: the credential's name in the Credential Manager, NUL-terminated UTF-16.
#[cfg(windows)]
fn target(service: &str, account: &str) -> Vec<u16> {
    format!("{service}/{account}").encode_utf16().chain([0]).collect()
}

#[cfg(windows)]
impl Keychain for SystemKeychain {
    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        use windows_sys::Win32::Security::Credentials::*;
        // shortcut: one credential holds 2560 bytes; store a longer token in parts if one shows up
        if secret.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize { return Err(format!("{account} is too long for the Credential Manager")) }
        let mut name = target(&self.service, account);
        let mut blob = secret.as_bytes().to_vec();
        let cred = CREDENTIALW { Type: CRED_TYPE_GENERIC, TargetName: name.as_mut_ptr(), CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(), Persist: CRED_PERSIST_LOCAL_MACHINE, ..Default::default() };
        // SAFETY: every pointer in `cred` points into `name` and `blob`, which outlive the call
        if unsafe { CredWriteW(&cred, 0) } == 0 {
            return Err(format!("could not save {account} in the Credential Manager: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }

    fn get(&self, account: &str) -> Result<Option<String>, String> {
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
        use windows_sys::Win32::Security::Credentials::*;
        let name = target(&self.service, account);
        let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `name` is NUL-terminated; a credential read is freed with CredFree once copied
        unsafe {
            if CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred) == 0 {
                if GetLastError() == ERROR_NOT_FOUND { return Ok(None) }
                return Err(format!("could not read {account} from the Credential Manager: {}", std::io::Error::last_os_error()));
            }
            let c = &*cred;
            let bytes = if c.CredentialBlob.is_null() { &[][..] } else { std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize) };
            let secret = String::from_utf8_lossy(bytes).into_owned();
            CredFree(cred as *const _);
            Ok(Some(secret))
        }
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
        use windows_sys::Win32::Security::Credentials::*;
        let name = target(&self.service, account);
        // SAFETY: `name` is NUL-terminated
        if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 && unsafe { GetLastError() } != ERROR_NOT_FOUND {
            return Err(format!("could not delete {account} from the Credential Manager: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }
}

#[cfg(test)]
#[derive(Default)]
pub struct MemKeychain(pub std::sync::Mutex<std::collections::HashMap<String, String>>);

#[cfg(test)]
impl Keychain for MemKeychain {
    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(account.into(), secret.into());
        Ok(())
    }
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "macos")]
    fn password_lines_parse_in_both_forms() {
        assert_eq!(parse_password("\"pl\"ain x\""), "pl\"ain x");
        assert_eq!(parse_password("0xC3A931  \"\\303\\2511\""), "é1");
        assert_eq!(parse_password("\"\""), "");
    }

    /// A keychain file of its own in a temp folder; its password stays in memory, and the login keychain is not asked.
    #[test]
    #[cfg(target_os = "macos")]
    fn hidden_values_are_in_a_file_of_our_own_that_is_on_no_list() {
        let lists = || ["list-keychains", "default-keychain"].map(|c| Command::new("security").arg(c).output().unwrap().stdout);
        let before = lists();
        let folder = std::env::temp_dir().join(format!("practorum-hidden-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let kc = HiddenKeychain { folder: folder.clone(), passwords: Box::<MemKeychain>::default() };
        assert_eq!(kc.get("A_KEY").unwrap(), None, "no store yet");
        kc.delete("A_KEY").unwrap();
        assert!(!folder.exists(), "a look makes nothing");
        let secret = "sk_test_\"made up\"\\0123456789";
        kc.set("A_KEY", secret).unwrap();
        kc.set("B_KEY", "other").unwrap();
        let file = folder.canonicalize().unwrap().join("keys.keychain-db");
        security(&format!("lock-keychain {}\n", quoted(file.to_str().unwrap()))).unwrap();
        assert_eq!(kc.get("A_KEY").unwrap().as_deref(), Some(secret));
        // an item is read by who signed `security`, not by who answers for it: the engine reads its keys without the app's permissions
        let read = crate::grants::NoGrants::no_grants(Command::new("/usr/bin/security").args(["find-generic-password", "-s", HIDDEN_SERVICE, "-a", "B_KEY", "-w"]).arg(&file)).output().unwrap();
        assert_eq!(read.stdout, b"other\n", "{}", String::from_utf8_lossy(&read.stderr));
        assert!(!std::fs::read(&file).unwrap().windows(8).any(|w| w == b"sk_test_"));
        kc.delete("A_KEY").unwrap();
        assert_eq!((kc.get("A_KEY").unwrap(), kc.get("B_KEY").unwrap().as_deref()), (None, Some("other")));
        // a password that does not open it is an error, with no read after it, so no window
        kc.passwords.set(file.to_str().unwrap(), "wrong").unwrap();
        security(&format!("lock-keychain {}\n", quoted(file.to_str().unwrap()))).unwrap();
        assert!(kc.get("B_KEY").unwrap_err().contains("did not open"));
        // and when the password is gone, a save starts a new file beside the old one
        kc.passwords.delete(file.to_str().unwrap()).unwrap();
        assert_eq!(kc.get("B_KEY").unwrap(), None);
        kc.set("C_KEY", "new").unwrap();
        assert_eq!((kc.get("C_KEY").unwrap().as_deref(), kc.get("B_KEY").unwrap()), (Some("new"), None));
        assert_eq!(lists(), before, "the user's list of keychains is as it was");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    #[ignore = "uses the real login keychain, keyring or Credential Manager (with a throwaway service)"]
    fn real_keychain_round_trip() {
        let kc = SystemKeychain { service: format!("practorum.test.{}", std::process::id()) };
        let acct = account("srv", "TOKEN");
        for secret in ["plain", "with \"quotes\" \\ and $HOME 'x'", "é ünï", ""] {
            kc.set(&acct, secret).unwrap();
            assert_eq!(kc.get(&acct).unwrap().as_deref(), Some(secret));
        }
        let long = "x".repeat(5000);
        if cfg!(any(target_os = "macos", windows)) {
            assert!(kc.set(&acct, &long).is_err(), "too long must fail, not be cut");
        } else {
            kc.set(&acct, &long).unwrap();
            assert_eq!(kc.get(&acct).unwrap().as_deref(), Some(long.as_str()));
        }
        kc.delete(&acct).unwrap();
        assert_eq!(kc.get(&acct).unwrap(), None);
        kc.delete(&acct).unwrap(); // a second delete is fine
    }
}
