// The font families installed on this Mac, for the font fields in Settings → Appearance.

use std::process::Command;
use std::sync::Mutex;

use serde_json::Value;
use crate::grants::NoGrants as _;

/// `fc-list : family` (Linux): one font per line, its family names comma-separated; the same order and rules.
fn fc_families(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text.lines().flat_map(|l| l.split(','))
        .map(|f| f.replace("\\-", "-").trim().to_string()).filter(|s| !s.is_empty() && !s.starts_with('.')).collect();
    out.sort_by_key(|s| s.to_lowercase());
    out.dedup();
    out
}

/// The family names in `system_profiler SPFontsDataType -json`: enabled ones, sorted, once each, without the
/// hidden system families (their names start with a dot).
fn families(json: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let mut out: Vec<String> = v["SPFontsDataType"].as_array().into_iter().flatten()
        .filter(|f| f["enabled"] != "no")
        .flat_map(|f| f["typefaces"].as_array().cloned().unwrap_or_default())
        .filter(|t| t["enabled"] != "no")
        .filter_map(|t| t["family"].as_str().map(str::trim).filter(|s| !s.is_empty() && !s.starts_with('.')).map(String::from))
        .collect();
    out.sort_by_key(|s| s.to_lowercase());
    out.dedup();
    out
}

/// What `cell` holds, else `scan`'s answer, kept only when it found fonts: a failed scan is tried again next time.
/// The lock is held during the scan, so callers that come meanwhile wait for it instead of scanning too.
fn kept(cell: &Mutex<Vec<String>>, scan: impl FnOnce() -> Vec<String>) -> Vec<String> {
    let mut held = cell.lock().unwrap_or_else(|e| e.into_inner());
    if held.is_empty() {
        *held = scan();
    }
    held.clone()
}

/// The installed font families. The scan takes some 20 s, so it runs on a worker thread, once per launch when it works.
#[tauri::command(async)]
pub fn list_fonts() -> Vec<String> {
    static FONTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    kept(&FONTS, || {
        if cfg!(target_os = "macos") {
            Command::new("/usr/sbin/system_profiler").args(["SPFontsDataType", "-json"]).no_grants().output().ok().filter(|o| o.status.success())
                .map(|o| families(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
        } else {
            Command::new("fc-list").args([":", "family"]).no_grants().output().ok().filter(|o| o.status.success())
                .map(|o| fc_families(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_are_sorted_once_each_without_hidden_or_disabled_ones() {
        let json = r#"{ "SPFontsDataType": [
            { "_name": "Menlo.ttc", "typefaces": [ { "family": "Menlo", "style": "Regular" }, { "family": "Menlo", "style": "Bold" } ] },
            { "_name": "SFNS.ttf", "typefaces": [ { "family": ".SF NS" } ] },
            { "_name": "Off.ttf", "enabled": "no", "typefaces": [ { "family": "Gone" } ] },
            { "_name": "Avenir.ttc", "typefaces": [ { "family": "Avenir", "enabled": "yes" }, { "family": "avenir next", "enabled": "no" } ] },
            { "_name": "Broken.ttf" }
        ] }"#;
        assert_eq!(families(json), ["Avenir", "Menlo"]);
        assert!(families("not json").is_empty());
    }

    #[test]
    fn fc_list_families_split_sorted_once_each() {
        assert_eq!(fc_families("DejaVu Sans\nUbuntu,Ubuntu Light\nUbuntu\n.Hidden\n\nNoto Sans Mono\\-x\n"),
                   ["DejaVu Sans", "Noto Sans Mono-x", "Ubuntu", "Ubuntu Light"]);
    }

    #[test]
    fn a_failed_font_scan_is_tried_again() {
        let cell = Mutex::new(Vec::new());
        let mut scans = 0;
        assert!(kept(&cell, || { scans += 1; vec![] }).is_empty());
        assert_eq!(kept(&cell, || { scans += 1; vec!["Menlo".into()] }), ["Menlo"], "an empty scan is not kept");
        assert_eq!(kept(&cell, || { scans += 1; vec!["Other".into()] }), ["Menlo"], "a good one is");
        assert_eq!(scans, 2);
    }
}
