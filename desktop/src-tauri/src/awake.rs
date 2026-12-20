//! Keep the Mac awake while agents work: every engine (runs, chats, track orchestrators) gets a `caffeinate -w`
//! that ends with it, unless the user turned "Keep the Mac awake while agents work" off (`<state>/keep-awake.off`).

use std::path::Path;

/// Whether engines keep the Mac awake (on unless the user turned it off).
pub(crate) fn on(state: &Path) -> bool {
    !state.join("keep-awake.off").exists()
}

/// What the Settings switch shows: the file, not the window's own copy (it may be cleared).
#[tauri::command]
pub fn keep_awake() -> bool {
    on(&crate::state_dir())
}

/// Settings: "Keep the Mac awake while agents work".
#[tauri::command]
pub fn set_keep_awake(on: bool) -> Result<(), String> {
    let off = crate::state_dir().join("keep-awake.off");
    if on {
        std::fs::remove_file(&off).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
    } else {
        std::fs::create_dir_all(crate::state_dir()).and_then(|_| std::fs::write(&off, ""))
    }.map_err(|e| e.to_string())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::process::Command;

    fn caffeinated(pid: u32) -> bool {
        let out = Command::new("pgrep").args(["-f", &format!("caffeinate -i -w {pid}")]).output().unwrap();
        !String::from_utf8_lossy(&out.stdout).trim().is_empty()
    }

    #[test]
    fn a_chat_engine_gets_caffeinate() {
        let dir = std::env::temp_dir().join(format!("practorum-awake-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 20"]);
        crate::spawn_engine_with(cmd, &dir, "chat.pid", None, None).unwrap();
        let pid: u32 = std::fs::read_to_string(dir.join("chat.pid")).unwrap().trim().parse().unwrap();
        let seen = (0..40).any(|_| { std::thread::sleep(std::time::Duration::from_millis(50)); caffeinated(pid) });
        let answers = crate::grants::probe::answers_for(pid as i32);
        unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        assert_eq!(answers, pid as i32, "an engine does not go by the app's macOS permissions");
        assert!(seen, "a chat engine keeps the Mac awake");
    }
}
