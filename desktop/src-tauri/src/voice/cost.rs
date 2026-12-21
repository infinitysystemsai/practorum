// What a talk costs, in dollars, and the sum of the day. The service tells its tokens with each answer; when it does not,
// the time of the talk counts, so the limit of the day always comes.
//
// prices.json: dollars for 1 million tokens; `heard_minute`: a minute of the user's sound written down by a second model;
// `talk_minute`: a minute of sound in and a minute of sound out. Read on 2026-12-20 from ai.google.dev/gemini-api/docs/pricing
// and developers.openai.com/api/docs/pricing (its minutes: 600 tokens in, 1,200 out, from its guide on voice cost).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::{json, Value};

use super::wire::Used;

/// So long may a talk go on without numbers.
const QUIET: Duration = Duration::from_secs(120);

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Price {
    in_text: f64, in_sound: f64, in_picture: f64,
    cached_text: f64, cached_sound: f64, cached_picture: f64,
    out_text: f64, out_sound: f64,
    heard_minute: f64, talk_minute: f64,
}

/// Counts one session. `talked` is how long its talk lasts by now, by the caller's clock.
pub struct Meter {
    price: Price,
    /// Up to here the talk is paid for.
    told: Duration,
}

impl Meter {
    /// No price, no talk: its limit could not be kept.
    pub fn new(model: &str) -> Result<Meter, String> {
        let mut all: HashMap<String, Price> = serde_json::from_str(include_str!("prices.json")).map_err(|e| e.to_string())?;
        let price = all.remove(model).ok_or_else(|| format!("the price of {model} is not known, so voice cannot keep to your limit"))?;
        Ok(Meter { price, told: Duration::ZERO })
    }

    /// The dollars for what the service told.
    pub fn used(&mut self, u: &Used, talked: Duration) -> f64 {
        let p = &self.price;
        let answer = [(u.in_text, p.in_text), (u.in_sound, p.in_sound), (u.in_picture, p.in_picture),
                      (u.cached_text, p.cached_text), (u.cached_sound, p.cached_sound), (u.cached_picture, p.cached_picture),
                      (u.out_text, p.out_text), (u.out_sound, p.out_sound)].iter().map(|(n, usd)| *n as f64 * usd / 1e6).sum::<f64>();
        if answer > 0.0 { self.told = talked }   // the words alone do not tell what the answers cost
        answer + u.heard_ms as f64 / 60_000.0 * p.heard_minute
    }

    /// The dollars for a talk the service tells nothing about; ask now and then.
    pub fn quiet(&mut self, talked: Duration) -> f64 {
        if talked.saturating_sub(self.told) < QUIET { 0.0 } else { self.end(talked) }
    }

    /// The dollars for the last part of a talk that ends: what the service did not tell, also when it is short.
    pub fn end(&mut self, talked: Duration) -> f64 {
        let gap = talked.saturating_sub(self.told);
        self.told = talked;
        gap.as_secs_f64() / 60.0 * self.price.talk_minute
    }
}

fn file(state: &Path) -> PathBuf { state.join("voice").join("spent.json") }

/// The sum that counts for `day`. One of a newer day counts too: the clock can go back, and a talk can keep its first day.
/// shortcut: after a clock that was far ahead the sum grows until that day; keep one sum for each day if that happens.
fn saved(state: &Path, day: &str) -> Result<(String, f64), String> {
    let bad = |e: String| format!("the sum of today's voice cost (voice/spent.json) cannot be read: {e}");
    let text = match std::fs::read_to_string(file(state)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((day.into(), 0.0)),
        t => t.map_err(|e| bad(e.to_string()))?,
    };
    let v: Value = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
    match (v["day"].as_str(), v["usd"].as_f64()) {
        (Some(d), Some(usd)) if usd.is_finite() && usd >= 0.0 => Ok(if d >= day { (d.into(), usd) } else { (day.into(), 0.0) }),
        _ => Err(bad("it is not complete, or no sum".into())),
    }
}

/// What voice cost on `day` (as 2026-12-20, by the user's clock), in every session.
pub fn spent(state: &Path, day: &str) -> Result<f64, String> {
    saved(state, day).map(|(_, usd)| usd)
}

/// Adds to the sum of `day`, and gives it.
/// shortcut: the lock is inside one app, so two apps on one state folder can lose a part; lock the file if that is allowed.
pub fn spend(state: &Path, day: &str, usd: f64) -> Result<f64, String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let (day, sum) = saved(state, day)?;
    let sum = sum + usd.max(0.0);
    crate::permissions::write_json(&file(state), &json!({ "day": day, "usd": sum }))?;
    Ok(sum)
}

#[cfg(test)]
mod tests {
    use super::super::{wire, wire::In, Service};
    use super::*;

    fn near(a: f64, b: f64) { assert!((a - b).abs() < 1e-9, "{a} is not {b}") }
    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn a_saved_usage_message_of_each_service_gives_the_right_dollars() {
        let openai = json!({ "type": "response.done", "response": { "status": "completed", "usage": { "input_tokens": 1132, "output_tokens": 121,
            "input_token_details": { "text_tokens": 119, "audio_tokens": 13, "image_tokens": 1000, "cached_tokens": 564, "cached_tokens_details": { "text_tokens": 64, "audio_tokens": 0, "image_tokens": 500 } },
            "output_token_details": { "text_tokens": 30, "audio_tokens": 91 } } } });
        let gemini = json!({ "usageMetadata": { "promptTokenCount": 1000, "cachedContentTokenCount": 600, "responseTokenCount": 50, "thoughtsTokenCount": 17,
            "promptTokensDetails": [{ "modality": "TEXT", "tokenCount": 300 }, { "modality": "AUDIO", "tokenCount": 420 }, { "modality": "IMAGE", "tokenCount": 280 }],
            "cacheTokensDetails": [{ "modality": "TEXT", "tokenCount": 300 }, { "modality": "AUDIO", "tokenCount": 200 }, { "modality": "IMAGE", "tokenCount": 100 }],
            "responseTokensDetails": [{ "modality": "AUDIO", "tokenCount": 50 }] } });
        let heard: Value = json!({ "type": "conversation.item.input_audio_transcription.completed", "item_id": "u", "transcript": "Hi", "usage": { "type": "duration", "seconds": 60 } });
        for (service, model, message, millionths) in [
            (Service::Gemini, "gemini-live-1", &gemini, 660.0 + 180.0 + 11.25 + 30.0 + 5.0 + 76.5 + 600.0),
            (Service::OpenAi, "gpt-realtime-2.1", &openai, 220.0 + 416.0 + 2500.0 + 25.6 + 250.0 + 720.0 + 5824.0),
            (Service::OpenAi, "gpt-realtime-2.1-mini", &openai, 33.0 + 130.0 + 400.0 + 3.84 + 40.0 + 72.0 + 1820.0),
            (Service::OpenAi, "gpt-realtime-2.1", &heard, 4500.0),
        ] {
            let used = wire(service).read(message).into_iter().find_map(|i| if let In::Used(u) = i { Some(u) } else { None }).unwrap();
            near(Meter::new(model).unwrap().used(&used, MIN), millionths / 1e6);
        }
    }

    #[test]
    fn a_model_without_a_price_does_not_start() {
        for m in ["", "gpt-realtime-9", "read"] {
            assert!(Meter::new(m).is_err(), "{m}");
        }
    }

    #[test]
    fn two_minutes_without_numbers_cost_the_published_price_and_never_nothing() {
        let some = Used { out_sound: 1, ..Default::default() };
        let mut m = Meter::new("gemini-live-1").unwrap();
        near(m.quiet(MIN), 0.0);
        near(m.quiet(MIN * 2), 0.046);
        near(m.quiet(MIN * 3), 0.0);   // counted once
        m.used(&some, MIN * 3);
        near(m.quiet(MIN * 4), 0.0);
        near(m.quiet(MIN * 8), 5.0 * 0.023);   // the app slept: all of it
        // the end of the talk counts what is left, also a short rest
        m.used(&some, MIN * 9);
        near(m.end(MIN * 9 + MIN / 2), 0.0115);
        near(m.end(MIN * 9 + MIN / 2), 0.0);
        // the price of the words alone does not stand for the answers
        let mut m = Meter::new("gpt-realtime-2.1").unwrap();
        m.used(&Used { heard_ms: 1000, ..Default::default() }, MIN);
        near(m.quiet(MIN * 2), 0.201);
    }

    #[test]
    fn the_sum_of_the_day_counts_every_session_outlives_a_restart_and_starts_again_at_zero() {
        let d = std::env::temp_dir().join(format!("practorum-voice-cost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        near(spent(&d, "2026-12-20").unwrap(), 0.0);
        near(spend(&d, "2026-12-20", 3.0).unwrap(), 3.0);
        near(spend(&d, "2026-12-20", 2.5).unwrap(), 5.5);   // another session
        near(spent(&d, "2026-12-20").unwrap(), 5.5);   // a new start reads the file
        std::thread::scope(|s| for _ in 0..8 { s.spawn(|| for _ in 0..25 { spend(&d, "2026-12-20", 0.01).unwrap(); }); });
        near(spent(&d, "2026-12-20").unwrap(), 7.5);
        near(spent(&d, "2026-12-21").unwrap(), 0.0);
        near(spend(&d, "2026-12-21", 1.0).unwrap(), 1.0);
        near(spend(&d, "2026-12-21", -5.0).unwrap(), 1.0);
        // the clock goes back over midnight, or a talk keeps its first day: the limit of the newer day still counts all
        near(spend(&d, "2026-12-20", 0.1).unwrap(), 1.1);
        near(spent(&d, "2026-12-20").unwrap(), 1.1);
        near(spent(&d, "2026-12-21").unwrap(), 1.1);
        // a sum that cannot be read is not zero
        for bad in ["{\"day\":\"2026-12-21\",\"usd\":-100}", "{\"day\":\"2026-12-21\",\"usd\":1e999}", "{\"day\":\"2026-12-21\",\"usd\":null}", "", "{}", "{\"day\":\"2026-12-21\"}", "{\"day\":\"2026-12-21\",\"usd\":\"1\"}"] {
            std::fs::write(d.join("voice").join("spent.json"), bad).unwrap();
            assert!(spent(&d, "2026-12-21").is_err() && spend(&d, "2026-12-21", 1.0).is_err(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(d);
    }
}
