// The gate every act of an agent in the user's other apps passes. Pure functions: the caller reads the world into
// Session and Now, and this decides. Order: stop, switch, folder, read-only, lock; never list; app list; first yes;
// risk; the user using the app; go.

use std::time::Duration;

use super::driver::{Act, AppId};
use super::own::Own;
use super::risk::{Kinds, Risk};
use super::rules::Nobody;
use super::system::{never, never_named, System};

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Refuse(String),
    AskApp,
    AskAct(&'static str),
    /// Not done: nobody is there to ask, and the user did not allow it beforehand.
    Skip(&'static str),
    /// Nobody is there, but the user chose to be asked: a question waits for them.
    AskWait(&'static str),
    Wait,
    Go,
}

/// The world right now, as the caller read it.
#[derive(Clone, Debug, Default)]
pub struct Now {
    /// What the user chose for when nobody is there: for the agent of a run, a QA pass or an app task. None: a chat.
    pub nobody: Option<Nobody>,
    pub stopped: bool,
    pub on: bool,
    pub trusted: bool,
    pub read_only: bool,
    pub locked: bool,
    /// The target is in front: the time since the user's last input in it.
    pub idle: Option<Duration>,
    /// The time since the target left the front.
    pub left: Option<Duration>,
    /// Whether the app is one that this app started for this job: a run built it.
    pub own: Own,
    /// Why nobody but the job it was started for may use it, or not even that one.
    pub barred: Option<String>,
    /// The user just said "Allow once" to exactly this act. It skips only the question about risk.
    pub approved: bool,
}

/// What the user said, for one process: a restarted app is a new one and asks again.
#[derive(Clone, Debug, Default)]
struct Procs(Vec<(String, i32, u64)>);

impl Procs {
    fn key(app: &AppId) -> (String, i32, u64) {
        (app.id.to_lowercase(), app.pid, app.started)
    }
    fn add(&mut self, app: &AppId) {
        if !self.has(app) {
            self.0.push(Self::key(app));
        }
    }
    fn remove(&mut self, app: &AppId) {
        self.0.retain(|k| *k != Self::key(app));
    }
    fn has(&self, app: &AppId) -> bool {
        self.0.contains(&Self::key(app))
    }
}

/// One session of one chat, run or automation. A changed list or a Stop ends it: the caller makes a new one.
#[derive(Clone, Debug, Default)]
pub struct Session {
    apps: Vec<String>,
    yes: Procs,
    unnamed: Procs,
    front: Procs,
}

impl Session {
    /// `apps`: the bundle ids of the list the user confirmed.
    pub fn new(apps: Vec<String>) -> Self {
        Session { apps, ..Default::default() }
    }
    pub fn is_for(&self, apps: &[String]) -> bool {
        self.apps == apps
    }
    fn listed(&self, app: &AppId) -> bool {
        self.apps.iter().any(|a| a.to_lowercase() == app.id.to_lowercase())
    }
    /// "Allow in this app"
    pub fn allow_app(&mut self, app: &AppId) {
        self.yes.add(app);
    }
    pub fn allowed(&self, app: &AppId) -> bool {
        self.yes.has(app)
    }
    /// An app that did not run was opened: the yes goes to the process that runs now, and none is left for the next one.
    pub fn opened(&mut self, was: &AppId, now: Option<&AppId>) {
        if self.yes.has(was) {
            self.yes.remove(was);
            now.into_iter().for_each(|n| self.yes.add(n));
        }
    }
    /// "Allow unclear clicks and keys", in this app for this session
    pub fn allow_unnamed(&mut self, app: &AppId) {
        self.unnamed.add(app);
    }
    /// The user said yes to moving the mouse and bringing this app forward.
    pub fn use_front_mode(&mut self, app: &AppId) {
        self.front.add(app);
    }
    pub fn end_front_mode(&mut self, app: &AppId) {
        self.front.remove(app);
    }
    pub fn in_front_mode(&self, app: &AppId) -> bool {
        self.front.has(app)
    }
}

/// What refuses every app, before anything is asked about one.
pub fn closed(now: &Now) -> Option<Verdict> {
    let no = |t: &str| Some(Verdict::Refuse(t.into()));
    let whose = if now.nobody.is_some() { "job" } else { "chat" };
    if now.stopped {
        return no("The user pressed Stop");
    }
    if !now.on {
        return no(&format!("Computer use is off for this {whose}"));
    }
    if !now.trusted {
        return no(&format!("This {whose}'s folder is not trusted"));
    }
    if now.read_only {
        return no("This turn is read-only");
    }
    if now.locked {
        return no("The screen is locked");
    }
    None
}

/// Steps 1 to 4: whether the agent may use this app at all. None: it may. Looking uses this too.
pub fn access(sys: System, s: &Session, app: &AppId, now: &Now) -> Option<Verdict> {
    let no = |t: &str| Some(Verdict::Refuse(t.into()));
    let whose = if now.nobody.is_some() { "job" } else { "chat" };
    if let Some(v) = closed(now) {
        return Some(v);
    }
    if let Some(why) = &now.barred {
        return no(why);
    }
    // a program that a run built may have no id; its names count all the same
    let own = now.own != Own::No;
    let forbidden = if own { never_named(sys, &app.name, &app.id) } else { never(sys, &app.name, &app.id) };
    if forbidden {
        return no(&format!("{} is never used by an agent", app.name));
    }
    if own {
        return None;   // no list and no first yes: the run made it, and the user let testers use it
    }
    if !s.listed(app) {
        return no(&format!("{} is not on this {whose}'s app list", app.name));
    }
    // the list of a job is the one the user confirmed for it: that was the first yes
    if !s.allowed(app) && now.nobody.is_none() {
        return Some(Verdict::AskApp);
    }
    None
}

/// Whether this act may go now. Steps 1 to 4 first (`access`), then risk, then the user using the same app.
pub fn decide(sys: System, s: &Session, app: &AppId, _act: &Act, risk: Risk, now: &Now) -> Verdict {
    if let Some(v) = access(sys, s, app, now) {
        return v;
    }
    if !now.approved && now.own != Own::Yes {
        let asks = match risk {
            Risk::Risky(why, kinds) => Some((why, kinds)),
            Risk::Unsure(why) if !s.unnamed.has(app) => Some((why, Kinds::default())),
            _ => None,
        };
        match (asks, &now.nobody) {
            (Some((_, kinds)), Some(Nobody::Allow(ticks))) if kinds.ticked(ticks) => {}
            (Some((why, _)), Some(Nobody::Wait)) => return Verdict::AskWait(why),
            (Some((why, _)), Some(_)) => return Verdict::Skip(why),
            (Some((why, _)), None) => return Verdict::AskAct(why),
            (None, _) => {}
        }
    }
    // in front mode we brought the app forward ourselves
    if !s.in_front_mode(app) {
        if now.idle.is_some_and(|t| t < Duration::from_secs(10)) || now.left.is_some_and(|t| t < Duration::from_secs(3)) {
            return Verdict::Wait;
        }
    }
    Verdict::Go
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::risk::Kind;
    use super::super::rules::Kind as Tick;

    const SEND: Kinds = Kinds::of(Kind::Send);
    const S10: Duration = Duration::from_secs(10);

    fn app(name: &str, id: &str) -> AppId {
        AppId { name: name.into(), id: id.into(), pid: 100, started: 5 }
    }
    fn notes() -> AppId {
        app("Notes", "com.apple.Notes")
    }
    fn ok_now() -> Now {
        Now { on: true, trusted: true, ..Default::default() }
    }
    fn session() -> Session {
        let mut s = Session::new(vec!["com.apple.notes".into()]);
        s.allow_app(&notes());
        s
    }
    fn go(s: &Session, a: &AppId, risk: Risk, now: &Now) -> Verdict {
        decide(System::Mac, s, a, &Act::Press("c1".into()), risk, now)
    }
    fn refused(v: Verdict) -> String {
        match v {
            Verdict::Refuse(t) => t,
            v => panic!("{v:?}"),
        }
    }

    #[test]
    fn a_plain_act_in_a_listed_app_after_a_yes_goes() {
        assert_eq!(go(&session(), &notes(), Risk::Plain, &ok_now()), Verdict::Go);
        assert_eq!(access(System::Mac, &session(), &notes(), &ok_now()), None);
    }

    #[test]
    fn a_job_needs_no_first_yes_but_everything_else_and_is_not_called_a_chat() {
        let s = Session::new(vec!["com.apple.notes".into()]);
        let job = |f: fn(&mut Now)| { let mut n = Now { nobody: Some(Nobody::Skip), ..ok_now() }; f(&mut n); n };
        assert_eq!(go(&s, &notes(), Risk::Plain, &job(|_| {})), Verdict::Go);
        assert_eq!(go(&s, &notes(), Risk::Plain, &ok_now()), Verdict::AskApp);
        assert!(matches!(go(&s, &notes(), Risk::Risky("it sends", SEND), &job(|_| {})), Verdict::Skip(_)));
        assert!(refused(go(&s, &app("Terminal", "com.apple.Terminal"), Risk::Plain, &job(|_| {}))).contains("never"));
        for n in [job(|n| n.on = false), job(|n| n.trusted = false), job(|n| n.locked = true), job(|n| n.stopped = true)] {
            assert!(!refused(go(&s, &notes(), Risk::Plain, &n)).contains("chat"));
        }
        assert_eq!(refused(go(&s, &app("Mail", "com.apple.mail"), Risk::Plain, &job(|_| {}))), "Mail is not on this job's app list");
    }

    #[test]
    fn what_the_run_built_needs_no_list_and_no_first_yes_but_all_that_comes_before_and_after() {
        let s = Session::new(vec![]);
        let shop = app("Shop", "");
        let job = |own: Own, f: fn(&mut Now)| { let mut n = Now { nobody: Some(Nobody::Skip), own, ..ok_now() }; f(&mut n); n };
        let risky = Risk::Risky("it sends", SEND);
        assert_eq!(go(&s, &shop, risky, &job(Own::Yes, |_| {})), Verdict::Go);
        for own in [Own::IdNotKnown, Own::SameIdInstalled] {
            assert_eq!(go(&s, &shop, Risk::Plain, &job(own, |_| {})), Verdict::Go);
            assert!(matches!(go(&s, &shop, risky, &job(own, |_| {})), Verdict::Skip(_)), "{own:?}");
            assert!(matches!(go(&s, &shop, risky, &job(own, |n| n.nobody = Some(Nobody::Wait))), Verdict::AskWait(_)), "{own:?}");
        }
        for f in [|n: &mut Now| n.stopped = true, |n: &mut Now| n.on = false, |n: &mut Now| n.trusted = false, |n: &mut Now| n.read_only = true, |n: &mut Now| n.locked = true] {
            refused(go(&s, &shop, Risk::Plain, &job(Own::Yes, f)));
        }
        for (name, id) in [("Terminal", ""), ("Shop", "com.apple.Terminal"), ("Practorum", "")] {
            assert!(refused(go(&s, &app(name, id), Risk::Plain, &job(Own::Yes, |_| {}))).contains("never"), "{name} {id}");
        }
        assert_eq!(go(&s, &shop, Risk::Plain, &job(Own::Yes, |n| n.idle = Some(Duration::from_secs(1)))), Verdict::Wait);
        assert_eq!(go(&s, &shop, Risk::Plain, &job(Own::Yes, |n| n.left = Some(Duration::from_secs(1)))), Verdict::Wait);
        // a program of another job: also when its id is on the list
        assert_eq!(refused(go(&session(), &notes(), Risk::Plain, &Now { barred: Some("not yours".into()), ..ok_now() })), "not yours");
    }

    #[test]
    fn each_of_the_first_five_refuses_with_its_own_text() {
        let cases: [(&str, fn(&mut Now)); 5] = [
            ("stopped", |n| n.stopped = true),
            ("off", |n| n.on = false),
            ("folder", |n| n.trusted = false),
            ("read-only", |n| n.read_only = true),
            ("locked", |n| n.locked = true),
        ];
        let mut texts = vec![];
        for (name, f) in cases {
            let mut n = ok_now();
            f(&mut n);
            texts.push(refused(go(&session(), &notes(), Risk::Plain, &n)));
            assert!(!texts.last().unwrap().is_empty(), "{name}");
        }
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), 5, "{texts:?}");
    }

    // One failing rule per step, from the first to the last; each earlier rule beats every later one.
    #[test]
    fn an_earlier_rule_wins_over_every_later_one() {
        struct Fix {
            s: Session,
            app: AppId,
            now: Now,
            risk: Risk,
        }
        let steps: Vec<(&str, fn(&mut Fix))> = vec![
            ("stopped", |f| f.now.stopped = true),
            ("off", |f| f.now.on = false),
            ("folder", |f| f.now.trusted = false),
            ("read-only", |f| f.now.read_only = true),
            ("locked", |f| f.now.locked = true),
            ("never", |f| {
                f.app = app("Terminal", "com.apple.Terminal");
                f.s = Session::new(vec!["com.apple.terminal".into()]);
                f.s.allow_app(&f.app);
            }),
            ("unlisted", |f| f.s = Session::new(vec![])),
            ("first act", |f| f.s = Session::new(f.s.apps.clone())),
            ("risky", |f| f.risk = Risk::Risky("x", SEND)),
            ("wait", |f| f.now.idle = Some(Duration::from_secs(1))),
        ];
        let make = |picked: &[usize]| {
            let mut f = Fix { s: session(), app: notes(), now: ok_now(), risk: Risk::Plain };
            for i in picked {
                steps[*i].1(&mut f);
            }
            decide(System::Mac, &f.s, &f.app, &Act::Open, f.risk, &f.now)
        };
        for i in 0..steps.len() {
            let only = make(&[i]);
            assert_ne!(only, Verdict::Go, "{}", steps[i].0);
            for j in i + 1..steps.len() {
                assert_eq!(make(&[i, j]), only, "{} before {}", steps[i].0, steps[j].0);
            }
        }
    }

    fn nobody(n: Nobody) -> Now {
        Now { nobody: Some(n), ..ok_now() }
    }

    // the user is asked in a chat, and only there
    #[test]
    fn with_nobody_there_an_act_goes_only_when_all_it_may_do_is_ticked() {
        let s = session();
        let of = |ks: &[Kind]| ks.iter().fold(Kinds::default(), |all, k| all.and(Kinds::of(*k)));
        let all = [Tick::Send, Tick::Delete, Tick::Pay];
        let says = |ticks: &[Tick], ks: &[Kind]| go(&s, &notes(), Risk::Risky("r", of(ks)), &nobody(Nobody::Allow(ticks.to_vec())));
        assert_eq!(says(&[Tick::Send], &[Kind::Send]), Verdict::Go);
        assert_eq!(says(&[Tick::Delete], &[Kind::Delete]), Verdict::Go);
        assert_eq!(says(&[Tick::Pay], &[Kind::Pay]), Verdict::Go);
        assert_eq!(says(&all, &[Kind::Send, Kind::Delete]), Verdict::Go);
        for (ticks, ks) in [
            (&all[..1], &[Kind::Delete][..]),
            (&all[..1], &[Kind::Send, Kind::Delete]),
            (&all[..2], &[Kind::Send, Kind::Pay]),
            (&all, &[Kind::Send, Kind::Secret]),
            (&all, &[Kind::Secret]),
            (&all, &[Kind::Other]),
            (&all, &[Kind::Delete, Kind::Other]),
            (&all, &[]),
            (&[], &[Kind::Send]),
        ] {
            assert_eq!(says(ticks, ks), Verdict::Skip("r"), "{ticks:?} {ks:?}");
        }
        // Skip answers at once; Wait asks the user and keeps the act until they do
        assert_eq!(go(&s, &notes(), Risk::Risky("r", SEND), &nobody(Nobody::Skip)), Verdict::Skip("r"));
        assert_eq!(go(&s, &notes(), Risk::Risky("r", SEND), &nobody(Nobody::Wait)), Verdict::AskWait("r"));
        for n in [Nobody::Skip, Nobody::Wait] {
            assert_eq!(go(&s, &notes(), Risk::Plain, &nobody(n)), Verdict::Go);
        }
        // not known: with every box
        let n = nobody(Nobody::Allow(all.to_vec()));
        assert_eq!(go(&s, &notes(), Risk::Unsure("u"), &n), Verdict::Skip("u"));
    }

    #[test]
    fn what_forbids_a_job_comes_before_what_is_ticked() {
        let ticked = || nobody(Nobody::Allow(vec![Tick::Send]));
        let send = |s: &Session, a: &AppId, n: &Now| go(s, a, Risk::Risky("r", SEND), n);
        assert_eq!(send(&session(), &notes(), &ticked()), Verdict::Go);
        let stops: [fn(&mut Now); 5] =
            [|n| n.stopped = true, |n| n.on = false, |n| n.trusted = false, |n| n.read_only = true, |n| n.locked = true];
        for f in stops {
            let mut n = ticked();
            f(&mut n);
            refused(send(&session(), &notes(), &n));
        }
        let t = app("Terminal", "com.apple.Terminal");
        refused(send(&Session::new(vec!["com.apple.terminal".into()]), &t, &ticked()));
        refused(send(&Session::new(vec![]), &notes(), &ticked()));
        // the user in the app is left alone, ticked or not
        assert_eq!(send(&session(), &notes(), &Now { idle: Some(Duration::ZERO), ..ticked() }), Verdict::Wait);
    }

    #[test]
    fn the_never_list_refuses_even_a_listed_app_with_a_yes() {
        let t = app("Terminal", "com.apple.Terminal");
        let mut s = Session::new(vec!["com.apple.terminal".into()]);
        s.allow_app(&t);
        assert_eq!(refused(go(&s, &t, Risk::Plain, &ok_now())), "Terminal is never used by an agent");
    }

    #[test]
    fn an_unlisted_app_is_refused_and_listing_is_by_bundle_id_not_name() {
        let s = session();
        assert_eq!(refused(go(&s, &app("Mail", "com.apple.mail"), Risk::Plain, &ok_now())), "Mail is not on this chat's app list");
        // the shown name is never matched: an app that calls itself Notes
        assert!(matches!(go(&s, &app("Notes", "com.evil.notes"), Risk::Plain, &ok_now()), Verdict::Refuse(_)));
        // the id is, in any case (same process, so the yes holds)
        assert_eq!(go(&s, &app("x", "COM.APPLE.NOTES"), Risk::Plain, &ok_now()), Verdict::Go);
        let mut s = Session::new(vec!["COM.Apple.NOTES".into()]);
        s.allow_app(&notes());
        assert_eq!(go(&s, &notes(), Risk::Plain, &ok_now()), Verdict::Go);
    }

    #[test]
    fn the_first_act_asks_once_and_looking_asks_too() {
        let s = Session::new(vec!["com.apple.notes".into()]);
        assert_eq!(go(&s, &notes(), Risk::Plain, &ok_now()), Verdict::AskApp);
        assert_eq!(access(System::Mac, &s, &notes(), &ok_now()), Some(Verdict::AskApp));
        let mut s = s;
        s.allow_app(&notes());
        assert_eq!(access(System::Mac, &s, &notes(), &ok_now()), None);
    }

    #[test]
    fn a_yes_holds_for_one_process_only() {
        let s = session();
        for other in [AppId { pid: 101, ..notes() }, AppId { started: 6, ..notes() }] {
            assert_eq!(go(&s, &other, Risk::Plain, &ok_now()), Verdict::AskApp, "{other:?}");
        }
        // the same process under another spelling of its id
        assert_eq!(go(&s, &AppId { id: "COM.APPLE.NOTES".into(), ..notes() }, Risk::Plain, &ok_now()), Verdict::Go);
    }

    #[test]
    fn unnamed_clicks_and_front_mode_hold_for_one_process_only() {
        let mut s = session();
        s.allow_unnamed(&notes());
        s.use_front_mode(&notes());
        let restarted = AppId { pid: 101, started: 9, ..notes() };
        s.allow_app(&restarted);
        assert!(matches!(go(&s, &restarted, Risk::Unsure("u"), &ok_now()), Verdict::AskAct(_)));
        let now = Now { idle: Some(Duration::from_secs(1)), ..ok_now() };
        assert_eq!(go(&s, &restarted, Risk::Plain, &now), Verdict::Wait);
        assert_eq!(go(&s, &notes(), Risk::Unsure("u"), &ok_now()), Verdict::Go);
        assert_eq!(go(&s, &notes(), Risk::Plain, &now), Verdict::Go);
        // and a pid reused by another app is not the same process
        let other = AppId { id: "com.apple.mail".into(), ..notes() };
        assert!(!s.in_front_mode(&other));
    }

    #[test]
    fn risky_asks_every_time_unsure_asks_until_unnamed_clicks_are_allowed() {
        let mut s = session();
        assert_eq!(go(&s, &notes(), Risk::Risky("r", SEND), &ok_now()), Verdict::AskAct("r"));
        assert_eq!(go(&s, &notes(), Risk::Risky("r", SEND), &ok_now()), Verdict::AskAct("r"));
        assert_eq!(go(&s, &notes(), Risk::Unsure("u"), &ok_now()), Verdict::AskAct("u"));
        s.allow_unnamed(&notes());
        assert_eq!(go(&s, &notes(), Risk::Unsure("u"), &ok_now()), Verdict::Go);
        assert_eq!(go(&s, &notes(), Risk::Risky("r", SEND), &ok_now()), Verdict::AskAct("r"));
    }

    #[test]
    fn allow_once_skips_only_the_question_about_risk() {
        let s = session();
        let once = Now { approved: true, ..ok_now() };
        assert_eq!(go(&s, &notes(), Risk::Risky("r", SEND), &once), Verdict::Go);
        assert_eq!(go(&s, &notes(), Risk::Unsure("u"), &once), Verdict::Go);
        for (n, what) in [
            (Now { stopped: true, ..once.clone() }, "Stop"),
            (Now { on: false, ..once.clone() }, "off"),
            (Now { trusted: false, ..once.clone() }, "not trusted"),
            (Now { read_only: true, ..once.clone() }, "read-only"),
            (Now { locked: true, ..once.clone() }, "locked"),
        ] {
            let text = refused(go(&s, &notes(), Risk::Risky("r", SEND), &n));
            assert!(text.contains(what), "{what}: {text}");
        }
        let t = app("Terminal", "com.apple.Terminal");
        let mut with_never = Session::new(vec!["com.apple.terminal".into()]);
        with_never.allow_app(&t);
        assert!(refused(go(&with_never, &t, Risk::Risky("r", SEND), &once)).contains("never"));
        let mut unlisted = Session::new(vec![]);
        unlisted.allow_app(&notes());
        assert!(refused(go(&unlisted, &notes(), Risk::Risky("r", SEND), &once)).contains("app list"));
        // the user typing in between still waits, and so does an app the user just left
        let typing = Now { idle: Some(Duration::from_secs(2)), ..once.clone() };
        assert_eq!(go(&s, &notes(), Risk::Risky("r", SEND), &typing), Verdict::Wait);
        let left = Now { left: Some(Duration::from_secs(2)), ..once.clone() };
        assert_eq!(go(&s, &notes(), Risk::Risky("r", SEND), &left), Verdict::Wait);
        // and the first yes of an app is not skipped
        assert_eq!(go(&Session::new(vec!["com.apple.notes".into()]), &notes(), Risk::Plain, &once), Verdict::AskApp);
    }

    #[test]
    fn the_user_in_the_app_makes_the_agent_wait() {
        let s = session();
        let at = |idle: Option<u64>, left: Option<u64>| Now {
            idle: idle.map(Duration::from_secs),
            left: left.map(Duration::from_secs),
            ..ok_now()
        };
        assert_eq!(go(&s, &notes(), Risk::Plain, &at(Some(9), None)), Verdict::Wait);
        assert_eq!(go(&s, &notes(), Risk::Plain, &at(Some(11), None)), Verdict::Go);
        assert_eq!(go(&s, &notes(), Risk::Plain, &Now { idle: Some(S10), ..ok_now() }), Verdict::Go);
        assert_eq!(go(&s, &notes(), Risk::Plain, &at(None, Some(2))), Verdict::Wait);
        assert_eq!(go(&s, &notes(), Risk::Plain, &at(None, Some(3))), Verdict::Go);
        assert_eq!(go(&s, &notes(), Risk::Plain, &at(None, Some(4))), Verdict::Go);
        assert_eq!(go(&s, &notes(), Risk::Plain, &at(None, None)), Verdict::Go);
        // the risk question comes before the wait
        assert_eq!(go(&s, &notes(), Risk::Risky("r", SEND), &at(Some(1), None)), Verdict::AskAct("r"));
    }

    #[test]
    fn in_front_mode_there_is_no_wait() {
        let mut s = session();
        s.use_front_mode(&notes());
        let n = Now { idle: Some(Duration::from_secs(1)), left: Some(Duration::from_secs(1)), ..ok_now() };
        assert_eq!(go(&s, &notes(), Risk::Plain, &n), Verdict::Go);
    }

    #[test]
    fn an_app_with_no_id_is_refused() {
        let mut s = Session::new(vec!["".into()]);
        let a = app("Mystery", "");
        s.allow_app(&a);
        assert!(matches!(go(&s, &a, Risk::Plain, &ok_now()), Verdict::Refuse(_)));
    }
}
