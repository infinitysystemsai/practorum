// "Open in…": a file or the folder in one of the editors or terminals installed on this Mac.
//
// Only apps from a fixed list, by bundle identifier, and only a path inside the folder (files.rs inside()). A terminal
// gets the file's folder, never the file: `open -b <terminal> script.sh` would run the script.

use serde::Serialize;
use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

/// (bundle identifier, name, is a terminal)
const APPS: &[(&str, &str, bool)] = &[
    ("com.microsoft.VSCode", "VS Code", false), ("com.todesktop.230313mzl4w4u92", "Cursor", false), ("dev.zed.Zed", "Zed", false),
    ("com.apple.dt.Xcode", "Xcode", false), ("com.mitchellh.ghostty", "Ghostty", true), ("com.googlecode.iterm2", "iTerm2", true),
    ("dev.warp.Warp-Stable", "Warp", true), ("com.apple.Terminal", "Terminal", true),
];

#[derive(Serialize)]
pub struct App { id: &'static str, name: &'static str, terminal: bool }

/// argv for /usr/bin/open: the app by its bundle identifier, then the file (an editor) or its folder (a terminal).
fn argv(full: &Path, bundle: &str) -> Result<Vec<OsString>, String> {
    let (_, _, terminal) = APPS.iter().find(|a| a.0 == bundle).ok_or("not an app Practorum opens files in")?;
    let target = if *terminal && !full.is_dir() { full.parent().unwrap_or(full) } else { full };
    Ok(vec!["-b".into(), bundle.into(), target.as_os_str().to_owned()])
}

/// The file (or, with an empty path, the folder itself) under `root`: inside it once links are followed.
fn target(root: &str, path: &str) -> Result<std::path::PathBuf, String> {
    crate::still_there(Path::new(root))?;
    if path.is_empty() { Path::new(root).canonicalize().map_err(|_| "folder not found".to_string()) } else { crate::files::inside(root, path) }
}

/// The editors and terminals of the list that are installed here.
#[tauri::command(async)]
pub fn open_in_apps() -> Vec<App> {
    APPS.iter().filter(|a| installed(a.0)).map(|a| App { id: a.0, name: a.1, terminal: a.2 }).collect()
}

#[tauri::command(async)]
pub fn open_in(root: String, path: String, bundle: String) -> Result<(), String> {
    crate::permissions::known(&root)?;
    let args = argv(&target(&root, &path)?, &bundle)?;
    // a terminal gets a folder: check again just before it starts that the folder is still a real one, not a link or a file
    if APPS.iter().any(|a| a.0 == bundle && a.2) && !std::fs::symlink_metadata(&args[2]).is_ok_and(|m| m.is_dir()) {
        return Err("the folder changed: try again".into());
    }
    let st = Command::new("/usr/bin/open").args(args).status().map_err(|e| e.to_string())?;
    if st.success() { Ok(()) } else { Err(format!("could not open it ({st})")) }
}

/// "Save as": a copy of a file of the folder where the user picks in the save dialog the core shows itself (a page
/// cannot name the place). Returns that place; none when the user cancels.
#[tauri::command(async)]
pub fn save_file_as(app: tauri::AppHandle, root: String, path: String) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    crate::permissions::known(&root)?;
    crate::files::inside(&root, &path)?;
    let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(dest) = app.dialog().file().set_file_name(name).set_title("Save a copy as").blocking_save_file() else { return Ok(None) };
    let dest = dest.into_path().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
    copy_to(&root, &path, &dest)?;
    Ok(Some(dest))
}

/// The copy, at `dest` (a full path, not over a folder; onto the file itself it does nothing).
fn copy_to(root: &str, path: &str, dest: &str) -> Result<(), String> {
    let from = crate::files::inside(root, path)?;
    if !from.is_file() { return Err("not a file".into()) }
    let to = Path::new(dest);
    if !to.is_absolute() || to.is_dir() { return Err("not a place to save a file".into()) }
    if to.canonicalize().is_ok_and(|t| t == from) { return Ok(()) }
    std::fs::copy(&from, to).map(|_| ()).map_err(|e| e.to_string())
}

/// A file's text as the folder's last commit has it, for a file deleted on disk (the Files panel puts it in the editor;
/// nothing is written until Save). At most 1 MB; git runs as the app always runs it (lib.rs git: no textconv, no hooks
/// or filters of an untrusted folder).
#[tauri::command(async)]
pub fn file_at_head(root: String, path: String) -> Result<String, String> {
    crate::permissions::known(&root)?;
    let rel = Path::new(&path);
    if path.is_empty() || rel.is_absolute() || rel.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Err("path must be relative and stay inside the folder".into());
    }
    let dir = crate::git_dir(&root)?;
    let text = crate::git(&dir, &["show", &format!("HEAD:{path}")]).map_err(|_| "this file is not in the last commit".to_string())?;
    if text.len() > 1024 * 1024 { return Err("the file is too large to restore here".into()) }
    Ok(text)
}

#[cfg(target_os = "macos")]
fn installed(bundle: &str) -> bool {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::NSString;
    NSWorkspace::sharedWorkspace().URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle)).is_some()
}

#[cfg(not(target_os = "macos"))]
fn installed(_: &str) -> bool { false }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_in_argv_names_the_bundle_and_never_runs_the_file() {
        let t = std::env::temp_dir().join(format!("open-in-{}", std::process::id()));
        std::fs::create_dir_all(t.join("src")).unwrap();
        std::fs::write(t.join("src/run.sh"), "rm -rf ~").unwrap();
        let root = t.to_string_lossy().into_owned();
        let full = target(&root, "src/run.sh").unwrap();
        let s = |v: Vec<OsString>| v.into_iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(s(argv(&full, "com.microsoft.VSCode").unwrap()), ["-b", "com.microsoft.VSCode", &full.to_string_lossy()]);
        assert_eq!(s(argv(&full, "com.apple.Terminal").unwrap()), ["-b", "com.apple.Terminal", &full.parent().unwrap().to_string_lossy()],
                   "a terminal gets the folder, never the script");
        assert!(argv(&full, "com.apple.ScriptEditor2").is_err() && argv(&full, "").is_err(), "only apps of the list");
        assert!(target(&root, "../x").is_err() && target(&root, "/etc/hosts").is_err());
        assert_eq!(s(argv(&target(&root, "").unwrap(), "dev.zed.Zed").unwrap())[2], Path::new(&root).canonicalize().unwrap().to_string_lossy());
        assert!(open_in_apps().iter().all(|a| APPS.iter().any(|x| x.0 == a.id)));
    }

    #[test]
    fn a_deleted_file_comes_back_from_the_last_commit_as_text() {
        let t = std::env::temp_dir().join(format!("at-head-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("src")).unwrap();
        std::fs::write(t.join("src/a.txt"), "first\n").unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&t).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args).output().unwrap().status.success(), "{args:?}");
        git(&["init", "-q"]); git(&["add", "."]); git(&["commit", "-qm", "x"]);
        std::fs::remove_file(t.join("src/a.txt")).unwrap();
        let root = t.to_string_lossy().into_owned();
        assert_eq!(file_at_head(root.clone(), "src/a.txt".into()).unwrap(), "first\n");
        assert!(file_at_head(root.clone(), "src/none.txt".into()).is_err(), "not in the last commit");
        for bad in ["../a.txt", "/etc/hosts", "", "src/../../x", "HEAD~1:src/a.txt"] {
            assert!(file_at_head(root.clone(), bad.into()).is_err(), "{bad}");
        }
    }

    #[test]
    fn save_as_copies_a_file_of_the_folder_to_the_picked_place() {
        let t = std::env::temp_dir().join(format!("save-as-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("repo/src")).unwrap();
        std::fs::create_dir_all(t.join("out")).unwrap();
        std::fs::write(t.join("repo/src/a.txt"), "hello").unwrap();
        std::fs::write(t.join("secret.txt"), "secret").unwrap();
        let root = t.join("repo").to_string_lossy().into_owned();
        let dest = |n: &str| t.join(n).to_string_lossy().into_owned();
        copy_to(&root, "src/a.txt", &dest("out/b.txt")).unwrap();
        assert_eq!(std::fs::read_to_string(t.join("out/b.txt")).unwrap(), "hello");
        assert!(copy_to(&root, "../secret.txt", &dest("out/c.txt")).is_err(), "only a file of the folder");
        assert!(copy_to(&root, "src", &dest("out/d")).is_err(), "a file, not a folder");
        assert!(copy_to(&root, "src/a.txt", &dest("out")).is_err(), "not over a folder");
        assert!(copy_to(&root, "src/a.txt", "out/e.txt").is_err(), "a full path only");
        copy_to(&root, "src/a.txt", &dest("repo/src/a.txt")).unwrap();
        assert_eq!(std::fs::read_to_string(t.join("repo/src/a.txt")).unwrap(), "hello", "onto itself leaves it as it is");
    }
}
