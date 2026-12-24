// Mac app polish: whether this build can update itself, and the commands the UI's Mac shell uses.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::AppHandle;

/// Whether this build has an updater (its public key) and the company leaves updates to it: the update menu item, badge and switch show only then.
#[tauri::command]
pub fn updater_configured(app: AppHandle) -> bool {
    super::updater_configured(app.config()) && crate::managed::updates().is_ok()
}

const AUDIO: &[&str] = &["aiff", "aif", "aifc", "wav", "mp3", "m4a", "caf", "aac"];

/// What a notification sound plays: a macOS system sound by name, or an audio file the user picked (an absolute
/// path to an existing file with an audio extension). Nothing else ever reaches afplay.
fn sound_file(sound: &str) -> Result<PathBuf, String> {
    let p = if sound.starts_with('/') {
        PathBuf::from(sound)
    } else if !sound.is_empty() && sound.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Path::new("/System/Library/Sounds").join(format!("{sound}.aiff"))
    } else {
        return Err("not a sound".into());
    };
    let audio = p.extension().and_then(|e| e.to_str()).is_some_and(|e| AUDIO.contains(&e.to_ascii_lowercase().as_str()));
    if audio && p.is_file() { Ok(p) } else { Err(format!("{sound} is not an audio file")) }
}

fn volume(v: f64) -> f64 {
    if v.is_nan() { 1.0 } else { v.clamp(0.0, 1.0) }
}

/// True the first time an event asks for its sound; every window of the app notifies, but one plays it.
fn first_play(seen: &mut HashMap<String, Instant>, id: &str, now: Instant) -> bool {
    seen.retain(|_, at| now.duration_since(*at) < Duration::from_secs(30));
    seen.insert(id.to_string(), now).is_none()
}

static PLAYED: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

/// A notification's sound at the chosen volume, for an own sound file or a volume below full (the notification
/// itself is sent silent then). `id` names the event, so it plays once.
#[tauri::command]
pub fn play_sound(sound: String, volume: f64, id: String) -> Result<(), String> {
    let file = sound_file(&sound)?;
    if !first_play(PLAYED.lock().map_err(|e| e.to_string())?.get_or_insert_default(), &id, Instant::now()) {
        return Ok(());
    }
    let mut child = Command::new("/usr/bin/afplay").arg("-v").arg(self::volume(volume).to_string()).arg(&file)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// The translucent sidebar: macOS blurs the desktop behind the window (the page leaves only the sidebar partly
/// clear), or nothing when it is off. The window is see-through for this (`transparent` in tauri.conf.json).
#[tauri::command]
pub fn set_vibrancy(window: tauri::Window, on: bool) -> Result<(), String> {
    use tauri::window::{Effect, EffectState, EffectsBuilder};
    let effects = on.then(|| EffectsBuilder::new().effect(Effect::Sidebar).state(EffectState::FollowsWindowActiveState).build());
    window.set_effects(effects).map_err(|e| e.to_string())
}

/// ⌘W with no tile to close: the window closes, still through the quit guard when it is the last one.
#[tauri::command]
pub fn close_window(window: tauri::Window) -> Result<(), String> {
    window.close().map_err(|e| e.to_string())
}

/// The app's notifications still in Notification Center go once the app is in front again. The notification
/// plugin delivers them through NSUserNotificationCenter (mac-notification-sys), so they are removed there.
#[tauri::command]
pub fn clear_notifications(app: AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.run_on_main_thread(|| unsafe {
        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject};
        let Some(cls) = AnyClass::get(c"NSUserNotificationCenter") else { return };
        let center: *mut AnyObject = msg_send![cls, defaultUserNotificationCenter];
        if !center.is_null() {
            let () = msg_send![center, removeAllDeliveredNotifications];
        }
    });
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    #[cfg(target_os = "macos")]   // /System/Library/Sounds
    fn a_sound_is_a_system_sound_or_an_audio_file_the_user_picked() {
        assert_eq!(sound_file("Glass"), Ok(PathBuf::from("/System/Library/Sounds/Glass.aiff")));
        for bad in ["", "../Glass", "Glass; rm -rf ~", "NoSuchSound", "-v"] {
            assert!(sound_file(bad).is_err(), "{bad:?}");
        }
        let dir = std::env::temp_dir().join(format!("practorum-sound-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (ding, text) = (dir.join("ding.AIFF"), dir.join("notes.txt"));
        fs::write(&ding, b"FORM").unwrap();
        fs::write(&text, b"hi").unwrap();
        let s = |p: &Path| p.to_string_lossy().into_owned();
        assert_eq!(sound_file(&s(&ding)), Ok(ding.clone()));
        assert!(sound_file(&s(&text)).is_err(), "not an audio file");
        assert!(sound_file(&s(&dir.join("gone.wav"))).is_err(), "a file that is not there");
        assert!(sound_file("relative/ding.wav").is_err());
        assert!(sound_file(&s(&dir)).is_err(), "a folder");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_event_plays_once_however_many_windows_ask() {
        let (mut seen, t0) = (HashMap::new(), Instant::now());
        assert!(first_play(&mut seen, "done:/r/.practorum/run-1", t0));
        assert!(!first_play(&mut seen, "done:/r/.practorum/run-1", t0 + Duration::from_secs(1)), "the second window");
        assert!(first_play(&mut seen, "done:/r/.practorum/run-2", t0));
        assert!(first_play(&mut seen, "done:/r/.practorum/run-1", t0 + Duration::from_secs(60)), "the same event much later");
        assert_eq!((volume(0.4), volume(-1.0), volume(7.0), volume(f64::NAN)), (0.4, 0.0, 1.0, 1.0));
    }
}
