// Settings → Account → Usage data: opt-in and off by default. With the switch on, once a week one POST to
// `<api>/v1/telemetry` of exactly {install_id, os, app_version, week, runs, green_merges} for the week before: an id
// made at random on this machine, the OS, the app's version, the ISO week, how many runs this app started that week and
// how many features merged after their checks passed. No code, prompts, names, paths or account; no account needed.
//
// `<state>/telemetry.json`: {"on": bool, "install_id": "<random>", "sent": "<the last ISO week sent>"}.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::stats::{civil_from_days, days_from_civil, ts_ms};

const DAY_MS: i64 = 86_400_000;

fn file(state: &Path) -> PathBuf {
    state.join("telemetry.json")
}

/// Monday = 0 (1970-01-01, day 0, was a Thursday).
fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

/// The ISO 8601 week of a day ("2026-W51"): the week of its Thursday, in that Thursday's year.
fn iso_week(day: i64) -> String {
    let thursday = day - weekday(day) + 3;
    let (y, _, _) = civil_from_days(thursday);
    format!("{y}-W{:02}", (thursday - days_from_civil(y, 1, 1)) / 7 + 1)
}

/// Runs this app started in [from, to) and features merged then (epoch ms), over every project.
fn counts(state: &Path, from: i64, to: i64) -> (u64, u64) {
    let (mut runs, mut merges, mut repos) = (0, 0, HashSet::new());
    for p in crate::projects::load_or_empty(state) {
        let Some(repo) = p["repo"].as_str().filter(|r| repos.insert(r.to_string())) else { continue };
        for r in crate::list_runs_in(state, repo) {
            let (start, merged) = crate::with_log(Path::new(&r.space), |_, log| {
                let t = |x: &Value| ts_ms(crate::ts(x));
                (log.iter().filter_map(t).min(),
                 log.iter().filter(|x| crate::event(x) == Some("merged")).filter_map(t).filter(|t| (from..to).contains(t)).count())
            });
            runs += u64::from(start.is_some_and(|t| (from..to).contains(&t)));
            merges += merged as u64;
        }
    }
    (runs, merges)
}

/// Exactly what is sent for the week before `today` (a UTC day number).
fn report(state: &Path, today: i64, install_id: &str) -> Value {
    let monday = today - weekday(today);
    let (runs, green_merges) = counts(state, (monday - 7) * DAY_MS, monday * DAY_MS);
    json!({ "install_id": install_id, "os": std::env::consts::OS, "app_version": env!("CARGO_PKG_VERSION"),
            "week": iso_week(monday - 7), "runs": runs, "green_merges": green_merges })
}

fn today() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64).div_euclid(DAY_MS)
}

fn load(state: &Path) -> Value {
    crate::read_json(&file(state)).unwrap_or_else(|| json!({}))
}

/// Send last week's counts once, if the switch is on.
fn tick(state: &Path) {
    let mut c = load(state);
    let Some(id) = c["install_id"].as_str().filter(|_| c["on"] == true) else { return };
    let r = report(state, today(), id);
    if c["sent"] == r["week"] {
        return;
    }
    // a company's own server takes none
    if crate::managed::server().is_ok_and(|own| own.is_none()) && crate::account::api_base().is_ok_and(|base| crate::account::call(&base, "POST", "/v1/telemetry", None, Some(&r)).is_ok()) {
        c["sent"] = r["week"].clone();
        let _ = crate::permissions::write_json(&file(state), &c);
    }
}

pub fn start() {
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(120));
        tick(&crate::state_dir());
        std::thread::sleep(Duration::from_secs(6 * 3600));
    });
}

/// Whether it is on, and the report as it would go out now.
#[tauri::command(async)]
pub fn telemetry_get() -> Value {
    let state = crate::state_dir();
    let c = load(&state);
    json!({ "on": c["on"] == true, "report": report(&state, today(), c["install_id"].as_str().unwrap_or("(made when you turn this on)")) })
}

#[tauri::command(async)]
pub fn telemetry_set(on: bool) -> Result<Value, String> {
    let state = crate::state_dir();
    let mut c = load(&state);
    c["on"] = json!(on);
    if on && c["install_id"].as_str().is_none() {
        c["install_id"] = json!(crate::account::random_token()?);
    }
    crate::permissions::write_json(&file(&state), &c)?;
    Ok(telemetry_get())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weeks_are_iso_weeks() {
        let day = |y, m, d| days_from_civil(y, m, d);
        assert_eq!(iso_week(day(2026, 12, 18)), "2026-W51");
        assert_eq!(iso_week(day(2026, 1, 1)), "2026-W01");
        assert_eq!(iso_week(day(2021, 1, 3)), "2020-W53", "a Sunday in the last week of the year before");
        assert_eq!(iso_week(day(2024, 12, 30)), "2025-W01", "a Monday in the first week of the next year");
        assert_eq!(weekday(day(2026, 12, 14)), 0);
    }

    #[test]
    fn the_report_holds_exactly_the_six_fields_for_last_week() {
        let state = std::env::temp_dir().join(format!("practorum-telemetry-{}", std::process::id()));
        std::fs::create_dir_all(&state).unwrap();
        let r = report(&state, days_from_civil(2026, 12, 18), "abcdefghijklmnop");
        let mut keys: Vec<&str> = r.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["app_version", "green_merges", "install_id", "os", "runs", "week"]);
        assert_eq!((r["week"].as_str(), r["runs"].as_u64(), r["green_merges"].as_u64()), (Some("2026-W50"), Some(0), Some(0)));
        assert!(["macos", "linux", "windows"].contains(&r["os"].as_str().unwrap()));
        let _ = std::fs::remove_dir_all(&state);
    }
}
