// A preview page's link to another app (vscode://…, zoommtg://…, mailto:…): the Browser panel shows a bar naming the
// app that would open it, and only the user's click opens it, in that app. Links that run commands, change the
// system, install software or reach files are refused, and so are links that would open a terminal, a script runner,
// System Settings, a password manager or Practorum itself.

use std::process::{Command, Stdio};
use crate::grants::NoGrants as _;

/// Schemes never opened from a page: web and file addresses (they go elsewhere), and ones that run commands, change
/// the system, install apps or reach other machines' files.
const REFUSED: &[&str] = &["http", "https", "file", "javascript", "data", "blob", "about", "ftp", "ftps", "sftp", "ssh", "telnet",
    "rlogin", "x-man-page", "applescript", "x-apple.systempreferences", "x-apple-helpviewer", "vnc", "smb", "afp", "nfs", "cifs",
    "itms-services", "itms-apps", "macappstore", "practorum", "tauri", "asset", "ipc", "x-apple-reminderkit", "shortcuts", "x-callback-url",
    "com.apple.configurator", "ms-settings", "jar", "view-source", "chrome", "safari", "x-safari-https", "x-safari-http", "help",
    "macappstores", "launchpad", "x-launchpad",
    // automation apps: a link runs one of the user's macros, workflows or scripts
    "kmtrigger", "keyboardmaestro", "btt", "bettertouchtool", "raycast", "hammerspoon", "alfred", "alfredpreferences", "scriptable",
    "drafts", "drafts5", "workflow", "x-launchbar", "launchbar", "qsinstall", "x-keyboardmaestro", "shortery", "lingon"];
/// Code editors: only a link that opens a file ("vscode://file/…"); any other host routes to an extension, which may run code.
const EDITORS: &[&str] = &["vscode", "vscode-insiders", "vscodium", "cursor", "windsurf", "trae", "kiro", "positron"];
/// Apps a page's link never opens, by bundle identifier (a trailing "." covers a vendor's every app).
const DENIED_APPS: &[&str] = &["com.apple.terminal", "com.googlecode.iterm2", "dev.warp.", "com.mitchellh.ghostty", "net.kovidgoyal.kitty",
    "org.alacritty", "com.github.wez.wezterm", "com.apple.scripteditor2", "com.apple.automator", "com.apple.shortcuts", "com.apple.systempreferences",
    "com.apple.keychainaccess", "com.apple.installer", "com.apple.archiveutility", "com.agilebits.", "com.1password.", "com.bitwarden.",
    "com.lastpass.", "com.dashlane.", "dev.practorum.", "com.apple.helpviewer", "com.apple.appstore", "com.apple.configurator.",
    // automation apps, whatever scheme they take: Keyboard Maestro, BetterTouchTool, Raycast, Hammerspoon, Alfred, Drafts, LaunchBar, Quicksilver, Scriptable
    "com.stairways.", "com.hegenberg.", "com.raycast.", "org.hammerspoon.", "com.runningwithcrayons.", "com.agiletortoise.", "at.obdev.launchbar",
    "com.obdev.launchbar", "com.blacktree.", "com.qsapp.", "dk.simonbs.scriptable", "com.peterborgapps.lingon", "com.lingon."];

/// The link's scheme when a page may ask to open it; else why not.
fn allowed(url: &str) -> Result<String, String> {
    if url.len() > 2048 || url.chars().any(char::is_control) { return Err("not a link Practorum opens".into()) }
    let u = url::Url::parse(url).map_err(|_| "not a link".to_string())?;
    let s = u.scheme().to_ascii_lowercase();
    if REFUSED.contains(&s.as_str()) || s.starts_with("x-apple") { return Err(format!("{s}: links are not opened from a page")) }
    if EDITORS.contains(&s.as_str()) && !file_link(url) { return Err(format!("{s}: only links that open a file")) }
    // x-callback-url chains: the app would open the x-success (…) link itself, past every check here
    let chained = u.host_str().is_some_and(|h| h.eq_ignore_ascii_case("x-callback-url"))
        || u.query_pairs().any(|(k, _)| k.to_ascii_lowercase().starts_with("x-"));
    if chained { return Err(format!("{s}: links that hand on another link are not opened from a page")) }
    Ok(s)
}

/// Code editors by bundle identifier (a trailing "." covers a vendor's apps): whatever scheme reaches them, only a link
/// that opens a file ("<scheme>://file/…"); any other routes to an extension or a project action.
const EDITOR_APPS: &[&str] = &["com.microsoft.vscode", "com.microsoft.vscodeinsiders", "com.vscodium", "com.visualstudio.code.oss",
    "com.todesktop.", "com.exafunction.windsurf", "dev.zed.", "com.jetbrains.", "com.sublimetext.", "com.trae.", "dev.kiro.", "com.rstudio.positron",
    "com.google.antigravity", "com.voideditor.", "ai.pearai.", "com.panic.nova", "com.macromates.textmate"];

/// A link that opens a file in an editor, spelled exactly "<scheme>://file/…": no user, password or port to fool a parser.
fn file_link(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| u.host_str() == Some("file") && u.username().is_empty() && u.password().is_none() && u.port().is_none()
        && url.get(..u.scheme().len()).is_some_and(|s| s.eq_ignore_ascii_case(u.scheme())) && url[u.scheme().len()..].starts_with("://file/"))
}

/// `fork`: the app is built on the Code-OSS base (it ships Contents/Resources/app/product.json), whatever its name.
fn editor_ok(id: &str, fork: bool, url: &str) -> bool {
    let id = id.to_ascii_lowercase();
    let editor = fork || EDITOR_APPS.iter().any(|d| if d.ends_with('.') { id.starts_with(d) } else { id == *d || id.starts_with(&format!("{d}.")) });
    !editor || file_link(url)
}

fn denied(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    DENIED_APPS.iter().any(|d| if d.ends_with('.') { id.starts_with(d) } else { id == *d })
}

/// The app that opens `url`: (bundle identifier, name), from LaunchServices; never one on the deny list.
fn handler(url: &str) -> Result<(String, String), String> {
    allowed(url)?;
    // xdg-open does not say which app a link reaches, so the deny list above could not be checked
    if cfg!(not(target_os = "macos")) { return Err("links to other apps open from a page on macOS only".into()) }
    const JXA: &str = "ObjC.import('AppKit'); function run(argv) { const u = $.NSURL.URLWithString(argv[0]); if (!u) return '';
        const app = $.NSWorkspace.sharedWorkspace.URLForApplicationToOpenURL(u); if (!app || app.isNil()) return '';
        const b = $.NSBundle.bundleWithURL(app); const name = $.NSFileManager.defaultManager.displayNameAtPath(app.path).js.replace(/\\.app$/, '');
        const fork = $.NSFileManager.defaultManager.fileExistsAtPath(app.path.js + '/Contents/Resources/app/product.json');
        return JSON.stringify({ id: b.isNil() ? '' : b.bundleIdentifier.js, name, fork }) }";
    let out = Command::new("/usr/bin/osascript").args(["-l", "JavaScript", "-e", JXA, "--", url]).stdin(Stdio::null()).no_grants().output()
        .map_err(|e| format!("could not ask macOS: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (id, name) = parse_handler(&text)?;
    let fork = serde_json::from_str::<serde_json::Value>(text.trim()).is_ok_and(|v| v["fork"].as_bool() != Some(false));   // not known: an editor
    if !editor_ok(&id, fork, url) { return Err(format!("{name}: only links that open a file")) }
    Ok((id, name))
}

fn parse_handler(out: &str) -> Result<(String, String), String> {
    let v: serde_json::Value = serde_json::from_str(out.trim()).map_err(|_| "no app on this Mac opens these links".to_string())?;
    let (id, name) = (v["id"].as_str().unwrap_or_default(), v["name"].as_str().unwrap_or_default());
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') { return Err("no app on this Mac opens these links".into()) }
    if denied(id) { return Err(format!("{name} is not opened from a page")) }
    Ok((id.into(), name.chars().filter(|c| !c.is_control()).take(80).collect()))
}

/// The name of the app a page's link would open; an error when the link or its app is refused.
#[tauri::command(async)]
pub fn app_for_link(url: String) -> Result<String, String> {
    handler(&url).map(|(_, name)| name)
}

/// Open a page's link in its app, once the user clicked (both checks are made again).
#[tauri::command(async)]
pub fn open_app_link(url: String) -> Result<(), String> {
    let (id, _) = handler(&url)?;
    let ok = Command::new("/usr/bin/open").args(["-b", &id, &url]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .status().map_err(|e| e.to_string())?.success();
    if ok { Ok(()) } else { Err("the app did not open the link".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_links_to_ordinary_apps_may_be_offered() {
        for ok in ["vscode://file/x.ts", "zoommtg://zoom.us/join?confno=1", "mailto:a@b.test", "slack://open", "figma://file/1"] {
            assert!(allowed(ok).is_ok(), "{ok}");
        }
        for bad in ["https://example.com", "file:///etc/passwd", "javascript:alert(1)", "ssh://host", "x-man-page://ls", "practorum://new?draft=x",
                    "x-apple.systempreferences:com.apple.preference.security", "x-apple-reminderkit://x", "applescript://com.apple.scripteditor?action=new", "help:openbook=x", "macappstores://apps.apple.com/app/id1",
                    "vscode://ms-vscode-remote.remote-ssh/connect", "cursor://anysphere.x/run", "VSCODE://vscode.git/clone?url=x",
                    "itms-services://?action=download-manifest", "smb://server/share", "not a link", "vscode://\u{7}",
                    "bear://x-callback-url/open-note?id=1&x-success=shortcuts://run-shortcut?name=X", "things:///add?title=a&X-Error=x-apple.systempreferences:",
                    "obsidian://open?vault=a&%78-success=ssh://h", "kmtrigger://macro=Deploy", "btt://execute_assigned_actions_for_trigger/?uuid=1",
                    "raycast://extensions/raycast/script-commands/x", "hammerspoon://run", "alfred://runtrigger/com.x/y", "RAYCAST://x"] {
            assert!(allowed(bad).is_err(), "{bad}");
        }
        assert!(allowed(&format!("vscode://{}", "a".repeat(3000))).is_err(), "too long");
    }

    #[test]
    fn a_terminal_script_runner_settings_password_manager_or_practorum_never_opens_one() {
        for bad in ["com.apple.Terminal", "com.googlecode.iterm2", "dev.warp.Warp-Stable", "com.apple.ScriptEditor2", "com.apple.systempreferences",
                    "com.1password.1password", "dev.practorum.desktop", "com.apple.AppStore", "com.apple.helpviewer", "com.stairways.keyboardmaestro.engine",
                    "com.hegenberg.BetterTouchTool", "com.raycast.macos", "org.hammerspoon.Hammerspoon", "com.runningwithcrayons.Alfred"] {
            assert!(parse_handler(&format!(r#"{{"id":"{bad}","name":"X"}}"#)).is_err(), "{bad}");
        }
        assert_eq!(parse_handler(r#"{"id":"com.microsoft.VSCode","name":"Visual Studio Code"}"#).unwrap(), ("com.microsoft.VSCode".into(), "Visual Studio Code".into()));
        for none in ["", "{}", r#"{"id":"a b","name":"x"}"#, r#"{"id":"","name":"x"}"#] { assert!(parse_handler(none).is_err(), "{none}") }
    }

    #[test]
    fn an_editor_opens_only_file_links_whatever_the_scheme() {
        assert!(editor_ok("com.microsoft.VSCode", false, "code-oss://file/x.ts") && editor_ok("com.apple.mail", false, "mailto:a@b.test"));
        for trick in ["vscode:x://file/y", "vscode:/\\/file/x", "vscode://user@file/x", "vscode://file:1/x", "vscode://File/x", "vscode://filex/y", "vscode://ext.id/file/x"] {
            assert!(!editor_ok("com.microsoft.VSCode", false, trick) && allowed(trick).is_err(), "{trick}");
        }
        assert!(!editor_ok("com.example.someFork", true, "fork://ext/run") && editor_ok("com.example.someFork", true, "fork://file/a"), "a Code-OSS fork by its bundle");
        for (id, url) in [("com.microsoft.VSCode", "code-oss://ms-vscode-remote.remote-ssh/x"), ("com.todesktop.230313mzl4w4u92", "anysphere://ext/run"),
                          ("com.jetbrains.intellij", "jetbrains://idea/navigate"), ("com.microsoft.VSCodeInsiders", "vscode-insiders://ext/x")] {
            assert!(!editor_ok(id, false, url), "{id} {url}");
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn macos_names_the_app_for_mail_links() {
        // mailto has an app on every Mac (Mail, or the one the user chose)
        let name = app_for_link("mailto:someone@example.test".into()).unwrap();
        assert!(!name.is_empty());
        assert!(app_for_link("ssh://host".into()).is_err());
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn elsewhere_no_page_link_opens_another_app() {
        assert!(app_for_link("mailto:someone@example.test".into()).unwrap_err().contains("macOS only"));
        assert!(open_app_link("zoommtg://zoom.us/join?confno=1".into()).is_err());
    }
}
