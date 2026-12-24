// Cloud triggers (Pro and Team, entitlement `cloud_triggers`): an automation of kind `cloud` has an address on the server. A
// service posts its events there; the server checks who sent them and keeps each at most 24 hours. While the relay is connected
// (relay.rs) the events come over its socket as `trigger.event`, and `trigger.ack` says which ones this computer has.
//
// The server binds a trigger to the computer that made it, by a random id kept in `<state>/computer-id`. An event comes locked
// with a key made from the trigger's address, of which the server keeps only a hash. The app opens it and hands it to the
// engine (`automation event`), which treats it as the local webhook's body: outside input, filter, cap, cooldown, one run at a
// time. The engine remembers the ids, so an event that comes again starts nothing. The signing secret is shown once and goes
// nowhere else here: only the server needs it.

use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use crate::account::{authed, b64url_decode, entitled, random_token, token_like};

/// How long an event waits here after its automation was busy or the engine could not take it.
const AGAIN: Duration = Duration::from_secs(30);
/// More than the server keeps for one account.
const WAITING_MAX: usize = 300;
/// Seconds an event may wait, by the server's clock.
const HOLD: i64 = 24 * 3600;
const ACK_MAX: usize = 100;

pub(crate) fn may() -> bool {
    entitled("cloud_triggers") && entitled("relay")
}

/// This computer for the server: a random id, made when the first one is needed.
pub(crate) fn computer_id() -> Result<String, String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let file = crate::state_dir().join("computer-id");
    match std::fs::read_to_string(&file) {
        Ok(id) if token_like(id.trim()) => return Ok(id.trim().into()),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("could not read {}: {e}", file.display())),
        _ => {}
    }
    let id = random_token()?;
    std::fs::create_dir_all(crate::state_dir()).and_then(|_| std::fs::write(&file, &id)).map_err(|e| format!("could not write {}: {e}", file.display()))?;
    Ok(id)
}

// ---------- events ----------

#[derive(Clone, Debug, PartialEq)]
struct Event {
    id: String,
    trigger: String,
    event: String,
    at: i64,
    sealed: String,
}

fn parse(text: &str) -> Option<Event> {
    let m: Value = serde_json::from_str(text).ok().filter(|m: &Value| m["type"] == "trigger.event")?;
    let s = |k: &str| m[k].as_str().map(String::from);
    Some(Event { id: s("id")?, trigger: s("trigger")?, event: s("event")?, at: m["at"].as_i64()?, sealed: s("sealed")? })
}

/// The body of an event: AES-256-GCM, base64url(iv, text, tag), with the key from the token in the address (practorum-cloud
/// triggers.ts `eventKey`).
fn unseal(address: &str, id: &str, sealed: &str) -> Option<String> {
    use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
    let token = address.rsplit('/').next().filter(|t| token_like(t))?;
    let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &Sha256::digest(format!("practorum event {token}"))).ok()?);
    let mut b = b64url_decode(sealed).filter(|b| b.len() > 12)?;
    let mut text = b.split_off(12);
    let open = key.open_in_place(Nonce::try_assume_unique_for_key(&b).ok()?, Aad::from(id), &mut text).ok()?;
    String::from_utf8(open.to_vec()).ok()
}

/// Whether this computer is done with the event: true also for one that starts nothing. False: its automation is busy.
fn pass_on(e: &Event) -> Result<bool, String> {
    let state = crate::state_dir();
    // no list is not an empty one (WSL not up yet, a broken file): the event waits
    crate::read_json(&state.join("automations.json")).filter(Value::is_object).ok_or("the automations cannot be read")?;
    let Some((name, a)) = crate::automations(&state).into_iter().find(|(_, a)| a["kind"] == "cloud" && a["trigger"] == e.trigger.as_str()) else {
        // removed while the server could not be reached, or outside the app: its address goes now
        let _ = authed("DELETE", &format!("/v1/triggers/{}", e.trigger), None);
        return Ok(true);
    };
    crate::automation_repo_trusted(&state, a["repo"].as_str().unwrap_or(""))?;
    let Some(body) = unseal(a["address"].as_str().unwrap_or(""), &e.id, &e.sealed) else {
        eprintln!("cloud triggers: an event for {name} could not be opened");
        return Ok(true);
    };
    // engine_py: without the model sources of the app, as the local webhook's run
    let mut cmd = crate::engine_py(&crate::engine_home_of(Some(crate::tracks::engine_home()))?);
    cmd.arg("automation").arg("event").arg(format!("--name={name}"));
    let input = json!({ "id": e.id, "trigger": e.trigger, "event": e.event, "body": body }).to_string();
    let out = crate::run_with_stdin(cmd, &input).map_err(|e| format!("could not start the engine: {e}"))?;
    match String::from_utf8_lossy(&out.stdout).trim() {
        "busy" => Ok(false),
        "started" | "skipped" | "seen" | "unknown" => Ok(true),
        _ => Err(String::from_utf8_lossy(&out.stderr).trim().chars().take(300).collect()),
    }
}

/// The events of one connection. A new connection gets again what this computer did not confirm.
pub(crate) struct Inbox {
    waiting: Vec<(Event, Instant)>,   // and when to try it
    running: Option<(Event, Receiver<Result<bool, String>>)>,
    done: Vec<String>,   // for the next `trigger.ack`
    pass_on: fn(&Event) -> Result<bool, String>,
}

impl Inbox {
    pub(crate) fn new() -> Self {
        Inbox { waiting: Vec::new(), running: None, done: Vec::new(), pass_on }
    }

    /// Whether the message was an event.
    pub(crate) fn take(&mut self, text: &str) -> bool {
        let Some(e) = parse(text) else { return false };
        let here = self.waiting.iter().any(|(w, _)| w.id == e.id) || self.running.as_ref().is_some_and(|(r, _)| r.id == e.id) || self.done.contains(&e.id);
        if !here && self.waiting.len() < WAITING_MAX {
            self.waiting.push((e, Instant::now()));
        }
        true
    }

    /// One event at a time goes to the engine, in the background: the relay goes on meanwhile.
    /// `now`: the server's clock. What is too old goes without an `ack`: the server deletes it itself, counts it as lost and
    /// lets the service send it again.
    pub(crate) fn work(&mut self, now: i64) {
        if let Some((e, result)) = self.running.take() {
            match result.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.running = Some((e, result));
                    return;
                }
                Ok(Ok(true)) => self.done.push(e.id),
                other => {
                    if let Ok(Err(why)) = other {
                        eprintln!("cloud triggers: {why}");
                    }
                    // all of its automation wait, so that the oldest goes first again
                    let later = Instant::now() + AGAIN;
                    self.waiting.iter_mut().filter(|(w, _)| w.trigger == e.trigger).for_each(|(_, due)| *due = later);
                    self.waiting.insert(0, (e, later));
                }
            }
        }
        self.waiting.retain(|(e, _)| now - e.at < HOLD);
        if let Some(i) = self.waiting.iter().position(|(_, due)| *due <= Instant::now()) {
            let (e, _) = self.waiting.remove(i);
            let (tx, rx) = std::sync::mpsc::channel();
            let (pass_on, event) = (self.pass_on, e.clone());
            std::thread::spawn(move || { let _ = tx.send(pass_on(&event)); });
            self.running = Some((e, rx));
        }
    }

    pub(crate) fn ack(&mut self) -> Option<Value> {
        let n = self.done.len().min(ACK_MAX);
        (n > 0).then(|| json!({ "type": "trigger.ack", "ids": self.done.drain(..n).collect::<Vec<_>>() }))
    }
}

// ---------- the triggers of the automations ----------

/// The server's trigger of a saved automation.
pub(crate) fn of(name: &str) -> Option<String> {
    crate::automations(&crate::state_dir()).get(name)?["trigger"].as_str().map(String::from)
}

/// After a change of `name`: the trigger it had before goes, with the events that wait for it, when it has it no more. When
/// the server cannot be reached, the next event that comes for it deletes it (pass_on).
pub(crate) fn drop_unused(before: Option<String>, name: &str) {
    if let Some(id) = before.filter(|id| of(name).as_ref() != Some(id)) {
        std::thread::spawn(move || authed("DELETE", &format!("/v1/triggers/{id}"), None));
    }
}

/// Save an automation that a cloud event starts: a new one, or one whose service changed, gets its address from the server first.
/// `{made, secret}`: whether there is a new address, and its signing secret, shown once (null: the service gives it).
#[tauri::command(async)]
pub fn save_cloud_automation(automation: crate::AppTask) -> Result<Value, String> {
    let a = automation;
    let mut extra = a.extra.unwrap_or_default();
    let source = extra.get("cloud-source").cloned().unwrap_or_default();
    extra.retain(|k, _| k != "cloud-trigger" && k != "cloud-address");   // only the server gives these
    let same = crate::automations(&crate::state_dir()).get(&a.name).is_some_and(|b| b["kind"] == "cloud" && b["source"] == source.as_str());
    let made = if same { Value::Null } else { authed("POST", "/v1/triggers", Some(&json!({ "source": source, "computer": computer_id()? })))? };
    if let (Some(id), Some(address)) = (made["id"].as_str(), made["address"].as_str()) {
        extra.insert("cloud-trigger".into(), id.into());
        extra.insert("cloud-address".into(), address.into());
    }
    let saved = crate::create_automation("cloud".into(), a.repo, a.brief, a.name.clone(), a.engine, None, None, None, None, None, None, None, None, None, Some(extra), a.home_override);
    if let Err(e) = saved {
        drop_unused(made["id"].as_str().map(String::from), &a.name);
        return Err(e);
    }
    Ok(json!({ "made": !same, "secret": made["secret"] }))
}

/// What the screen shows: whether the account may use cloud triggers, whether the relay is connected, and what the server says
/// about each trigger (last event, how many wait, how many were lost); `error` when it does not answer.
#[tauri::command(async)]
pub fn cloud_trigger_status() -> Value {
    let may = may();
    let list = if may { authed("GET", "/v1/triggers", None) } else { Ok(Value::Null) };
    let (triggers, error) = match list {
        Ok(v) => (v["triggers"].clone(), Value::Null),
        Err(e) => (Value::Null, e.into()),
    };
    json!({ "entitled": may, "relay": crate::relay::state(), "triggers": triggers, "error": error })
}

/// Rotate the signing secret (the new one, shown once), or save the one that Linear or Slack made (null).
#[tauri::command(async)]
pub fn cloud_trigger_secret(name: String, secret: Option<String>) -> Result<Value, String> {
    let id = of(&name).ok_or("This automation has no cloud trigger.")?;
    let body = secret.map_or_else(|| json!({}), |s| json!({ "secret": s.trim() }));
    Ok(authed("POST", &format!("/v1/triggers/{id}/secret"), Some(&body))?["secret"].take())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, trigger: &str) -> String {
        json!({ "type": "trigger.event", "id": id, "trigger": trigger, "event": "push", "at": 1, "sealed": "x" }).to_string()
    }

    /// Works until nothing runs.
    fn settle(inbox: &mut Inbox) {
        loop {
            inbox.work(1);
            if inbox.running.is_none() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn an_event_opens_only_with_its_address_and_id() {
        // made by practorum-cloud's `seal` and `eventKey` (its test/triggers.test.ts opens the same example)
        let address = format!("https://api.practorum.com/v1/hooks/{}", "t".repeat(43));
        let sealed = include_str!("../testdata/cloud-event.txt").trim();
        assert_eq!(unseal(&address, "evt_1", sealed).as_deref(), Some(r#"{"title":"čaj"}"#));
        assert_eq!(unseal(&address, "evt_2", sealed), None, "another event's");
        assert_eq!(unseal(&address.replace("ttt", "tta"), "evt_1", sealed), None);
        for bad in ["", "x", "AAAAAAAAAAAAAAAA", "not base64!"] {
            assert_eq!(unseal(&address, "evt_1", bad), None, "{bad}");
        }
        assert_eq!(unseal("", "evt_1", sealed), None);
    }

    #[test]
    fn each_event_goes_to_the_engine_once_and_is_confirmed_after_it() {
        let mut inbox = Inbox::new();
        inbox.pass_on = |_| Ok(true);
        assert!(!inbox.take(r#"{"type":"resend"}"#) && !inbox.take("x") && !inbox.take(r#"{"type":"trigger.event","id":"evt_1"}"#));
        assert!(inbox.take(&message("evt_1", "a")) && inbox.take(&message("evt_1", "a")) && inbox.take(&message("evt_2", "a")));
        assert_eq!(inbox.waiting.len(), 2);
        assert_eq!(inbox.ack(), None, "nothing is confirmed before the engine has it");
        settle(&mut inbox);
        assert!(inbox.take(&message("evt_1", "a")) && inbox.waiting.is_empty(), "sent again before our answer came");
        assert_eq!(inbox.ack(), Some(json!({ "type": "trigger.ack", "ids": ["evt_1", "evt_2"] })));
        assert_eq!(inbox.ack(), None);
        inbox.done = (0..150).map(|i| i.to_string()).collect();
        assert_eq!(inbox.ack().unwrap()["ids"].as_array().unwrap().len(), ACK_MAX, "the server takes 100 at once");
        assert_eq!(inbox.done.len(), 50);
    }

    #[test]
    fn a_busy_automation_keeps_its_events_in_order_and_holds_up_no_other() {
        let mut inbox = Inbox::new();
        inbox.pass_on = |e| match e.trigger.as_str() { "busy" => Ok(false), "broken" => Err("no engine".into()), _ => Ok(true) };
        for (id, trigger) in [("1", "busy"), ("2", "busy"), ("3", "broken"), ("4", "free")] {
            inbox.take(&message(id, trigger));
        }
        settle(&mut inbox);
        assert_eq!(inbox.ack(), Some(json!({ "type": "trigger.ack", "ids": ["4"] })), "the others stay on the server");
        let order = |i: &Inbox, t: &str| i.waiting.iter().filter(|(e, _)| e.trigger == t).map(|(e, _)| e.id.clone()).collect::<Vec<_>>();
        assert_eq!((order(&inbox, "busy"), order(&inbox, "broken")), (vec!["1".into(), "2".into()], vec!["3".into()]));
        assert!(inbox.waiting.iter().all(|(_, due)| *due > Instant::now() + AGAIN / 2), "tried again later, not at once");
        inbox.pass_on = |_| Ok(true);
        inbox.waiting.iter_mut().for_each(|(_, due)| *due = Instant::now());
        settle(&mut inbox);
        assert_eq!(inbox.done.len(), 3);
        for i in 0..400 {
            inbox.take(&message(&format!("n{i}"), "a"));
        }
        assert_eq!(inbox.waiting.len(), WAITING_MAX);
    }

    #[test]
    fn an_event_older_than_a_day_starts_nothing_and_is_not_confirmed() {
        let mut inbox = Inbox::new();
        inbox.pass_on = |_| Ok(false);
        inbox.take(&message("evt_1", "a"));
        inbox.work(HOLD);   // `at` is 1: the last second in which it counts
        assert!(inbox.running.is_some());
        settle(&mut inbox);
        assert_eq!(inbox.waiting.len(), 1, "busy: it waits");
        inbox.pass_on = |_| panic!("too old");
        inbox.waiting[0].1 = Instant::now();
        inbox.work(1 + HOLD);
        assert!(inbox.waiting.is_empty() && inbox.running.is_none() && inbox.ack().is_none());
    }

    #[test]
    fn the_computers_id_is_random_and_stays() {
        let id = computer_id().unwrap();
        assert!(token_like(&id));
        assert_eq!(computer_id().unwrap(), id);
    }
}
