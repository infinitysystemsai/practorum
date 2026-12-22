use std::cell::RefCell;
use std::process::Command;

use super::*;

const MAC: System = System::Mac;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("practorum-rules-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@example.test", "-c", "commit.gpgsign=false"]).args(args)
        .current_dir(dir).output().unwrap();
    assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
}

fn repo(name: &str) -> PathBuf {
    let d = tmp(name);
    git(&d, &["init", "-q"]);
    git(&d, &["commit", "-q", "--allow-empty", "-m", "a"]);
    d
}

/// Where the fake driver finds an app: an id for each name it knows.
fn id(name: &str) -> String {
    match name.to_lowercase().as_str() {
        "notes" => "com.apple.Notes",
        "mail" => "com.apple.mail",
        "safari" => "com.apple.Safari",
        "code" => "com.microsoft.VSCode",
        "terminal" => "com.apple.Terminal",
        "secrets" => "com.1password.1password",
        "practorum" => "dev.practorum.desktop",
        n if n.starts_with("app ") => return n.replace(' ', "."),
        _ => "",
    }.into()
}

/// The app's own name and its id.
fn find(name: &str) -> Option<App> {
    let real = if name.eq_ignore_ascii_case("code") { "Visual Studio Code" } else { name };
    Some((real.into(), id(name)))
}

fn app(name: &str) -> App {
    (name.into(), id(name))
}

fn add(project: Option<&Path>, app: &str) -> Change {
    Change::Add { project: project.map(text), app: app.into() }
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// No chat is closed.
fn keep(chat: &str) -> Result<(), String> {
    panic!("closed {chat}")
}

/// Saves, and gives what the user was asked (they say yes).
fn asked(s: &Store, c: Change) -> Vec<String> {
    let seen = RefCell::new(vec![]);
    s.set(c, |_| vec![], find, keep, |more| { *seen.borrow_mut() = more.to_vec(); true }).unwrap();
    seen.into_inner()
}

fn quiet(s: &Store, c: Change) {
    s.set(c, |_| vec![], find, keep, |more| panic!("asked: {more:?}")).unwrap();
}

fn on_disk(s: &Store) -> Value {
    read_plain(&s.file, META_MAX).unwrap()
}

#[test]
fn nothing_is_allowed_at_the_start() {
    let s = Store::new(MAC, &tmp("start"));
    assert_eq!(s.rules(), Rules::default());
    let r = s.rules();
    assert_eq!((r.lists, r.nobody.clone(), r.voice), (Lists::Own, Nobody::Skip, Voice::Click));
    let p = r.project(Path::new("/x"));
    assert!(p.apps.is_empty() && !p.testers && !p.windows_programs);
    assert!(s.with(|l| l.problem).is_none() && !s.file.exists());
}

#[test]
fn a_broken_or_too_new_file_counts_for_nothing_and_stays_until_a_change_is_saved() {
    let mut good = json!({"version": 1, "lists": "all", "all": [["Notes", "com.apple.Notes"]], "nobody": {"allow": ["pay"]}});
    let cases = [
        ("{", "broken"), ("[]", "broken"), ("{}", "broken"), (r#"{"version": 1, "lists": "everyone"}"#, "broken"),
        (r#"{"version": 1, "nobody": {"allow": ["secret"]}}"#, "broken"), (r#"{"version": 1, "lists": "all", "more": 1}"#, "broken"),
        (r#"{"version": "1"}"#, "broken"), (r#"{"version": 2, "automations": {"n": {"tied": "x"}}}"#, "new"), (r#"{"version": 3, "lists": "all", "all": [["Notes", "com.apple.Notes"]]}"#, "new"),
    ];
    for (body, why) in cases {
        let state = tmp("broken");
        let s = Store::new(MAC, &state);
        fs::write(&s.file, body).unwrap();
        let r = s.rules();
        assert_eq!((s.with(|l| l.problem), r.voice), (Some(why), Voice::Practorum), "{body}");
        assert_eq!(Rules { closed: None, voice: Voice::Click, ..r.clone() }, Rules::default(), "{body}");
        assert!(r.closed.is_some());
        assert!(s.set(Change::Nobody(Nobody::Wait), |_| vec![], find, keep, |_| false).is_err());
        assert_eq!(fs::read_to_string(&s.file).unwrap(), body, "not overwritten");
        asked(&s, Change::Nobody(Nobody::Wait));
        assert_eq!(on_disk(&s)["nobody"], "wait");
        assert!(s.with(|l| l.problem).is_none() && s.rules().closed.is_none());
        assert_eq!(fs::read_to_string(state.join("desk-rules.json.bad")).unwrap(), body, "kept beside it");
    }
    let s = Store::new(MAC, &tmp("good"));
    for version in [1, 2] {
        good["version"] = json!(version);
        fs::write(&s.file, good.to_string()).unwrap();
        let r = s.read().rules;
        assert_eq!((r.lists, r.all, r.nobody, r.closed), (Lists::All, vec![app("Notes")], Nobody::Allow(vec![Kind::Pay]), None));
    }
    // never through a link
    #[cfg(unix)]
    {
        let l = Store::new(MAC, &tmp("link"));
        std::os::unix::fs::symlink(&s.file, &l.file).unwrap();
        assert!(l.rules().closed.is_some() && l.with(|l| l.problem) == Some("broken"));
    }
}

#[test]
fn a_damaged_file_closes_each_chat_until_it_is_confirmed_again_or_the_page_is_saved() {
    let s = Store::new(MAC, &tmp("closed"));
    fs::write(&s.file, "{").unwrap();
    let mut copy = json!({"on": true, "apps": [{"name": "Notes", "id": "com.apple.Notes"}], "project": null});
    let k = || Known { on: true, apps: vec![app("Notes")], claims: vec!["Mail".into()], ..Default::default() };
    let got = s.rules().chat(&copy, &Value::Null, k());
    assert!(!got.on && got.claims_on && got.apps.is_empty() && got.claims == ["Notes", "Mail"], "the window shows what a yes would confirm");
    assert!(!s.rules().chat(&copy, &Value::Null, Known { on: false, ..k() }).claims_on);
    // the user confirms it again: this chat only, and also after the next start
    let beside = s.rules().beside(&Value::Null);
    copy["closed"] = beside["closed"].clone();
    let next = Store::new(MAC, s.file.parent().unwrap());
    for r in [s.rules(), next.rules()] {
        let got = r.chat(&copy, &Value::Null, k());
        assert!(got.on && got.apps == [app("Notes")]);
        assert!(!r.chat(&json!({"on": true, "apps": []}), &Value::Null, k()).on, "another chat");
    }
    // a file damaged another time
    assert!(!Rules { closed: Some(7), ..Default::default() }.chat(&copy, &Value::Null, k()).on);
    // the page is saved, also with the same choice: what the chats get back is asked
    let chats = [Chat { id: "ab12".into(), title: "One".into(), copy: json!({"on": true, "apps": [{"name": "Notes", "id": "com.apple.Notes"}]}) }];
    let seen = RefCell::new(vec![]);
    s.set(Change::Lists(Lists::Own), |_| chats.to_vec(), find, keep, |more| { *seen.borrow_mut() = more.to_vec(); true }).unwrap();
    assert_eq!(seen.borrow()[0], "The chat “One” may also use: “Notes” (com.apple.Notes).");
    assert!(s.rules().chat(&chats[0].copy, &Value::Null, k()).on);
    assert_eq!(s.rules().voice, Voice::Practorum, "more needs a choice of the user");
}

#[test]
fn the_first_app_beyond_the_chats_is_marked_before_it_counts_and_the_mark_stays() {
    let marked = |s: &Store| s.file.with_file_name("desk-jobs-on").exists();
    let (a, b) = (repo("mark-a"), repo("mark-b"));
    // Linux: there no run starts what it built, so only a list gives a job an app
    let sys = System::X11;
    let s = Store::new(sys, &tmp("mark"));
    // the list for everything counts for chats only, or for nobody; so does the one of a project without testers
    asked(&s, add(None, "Notes"));
    asked(&s, add(Some(&a), "Notes"));
    asked(&s, Change::Testers { project: text(&b), on: true });
    asked(&s, Change::Nobody(Nobody::Wait));
    assert!(!marked(&s));
    let before = s.rules();
    let saved = Store::new(sys, &tmp("mark-less"));
    let auto = |apps| Rules { automations: [("n".to_string(), Auto { apps, nobody: None, tied: None })].into(), ..Default::default() };
    let with_auto = Rules { automations: auto(vec![]).automations, ..before.clone() };
    assert!(!with_auto.beyond_chats(sys));
    for (n, (before, c)) in [(&before, Change::Testers { project: text(&a), on: true }), (&before, add(Some(&b), "Mail")), (&before, Change::Lists(Lists::All)),
                             (&with_auto, Change::Lists(Lists::Project)), (&with_auto, Change::Lists(Lists::All))].into_iter().enumerate() {
        let s = Store::new(sys, &tmp(&format!("mark-{n}")));
        s.with(|l| l.rules = before.clone());
        // it cannot be written: nothing is saved, and nothing counts
        let file = s.file.with_file_name("desk-jobs-on");
        let dir = s.file.parent().unwrap().to_path_buf();
        fs::remove_dir(&dir).unwrap();
        assert!(s.set(c.clone(), |_| vec![], find, keep, |_| true).is_err(), "{n}");
        assert!(s.rules() == *before && !s.file.exists() && !file.exists(), "{n}");
        fs::create_dir_all(&dir).unwrap();
        // it is there before the rules are written
        fs::create_dir(&s.file).unwrap();
        assert!(s.set(c.clone(), |_| vec![], find, keep, |_| true).is_err() && marked(&s), "{n}");
        s.with(|l| l.rules = before.clone());
        fs::remove_dir(&s.file).unwrap();
        fs::remove_file(&file).unwrap();
        s.set(c, |_| vec![], find, keep, |_| true).unwrap();
        assert!(marked(&s), "{n}");
        for p in [&a, &b] {
            quiet(&s, Change::Forget { project: text(p) });
        }
        quiet(&s, Change::Remove { project: None, app: "Notes".into() });
        assert!(marked(&s) && !s.rules().beyond_chats(sys), "{n}: it is never removed");
    }
    // an automation with a list of its own
    let auto = auto(vec![app("Notes")]);
    assert!(auto.beyond_chats(sys));
    // less counts also where it is missing and cannot be written
    saved.with(|l| l.rules = auto);
    saved.with(|l| l.rules.all = vec![app("Notes")]);
    fs::remove_dir(saved.file.parent().unwrap()).unwrap();
    assert!(saved.set(Change::Remove { project: None, app: "Notes".into() }, |_| vec![], find, keep, |_| panic!()).is_err());
    assert!(saved.rules().all.is_empty());
    // a start with rules of before there was a mark
    fs::create_dir_all(saved.file.parent().unwrap()).unwrap();
    let none = Store::new(sys, &tmp("mark-none"));
    none.start();
    saved.start();
    assert!(!none.marked() && saved.marked());
}

#[test]
fn testers_without_a_list_get_the_app_a_run_built_so_they_are_marked_too() {
    let a = repo("mark-built");
    let testers = || Change::Testers { project: text(&a), on: true };
    let mac = Store::new(MAC, &tmp("mark-mac"));
    let said = asked(&mac, testers());
    assert!(mac.marked() && said.iter().any(|l| l.contains("the app that a run built")), "{said:?}");
    // on Windows only with the switch that lets it run
    let win = Store::new(System::Windows, &tmp("mark-win"));
    let said = asked(&win, testers());
    assert!(!win.marked() && !said.iter().any(|l| l.contains("a run built")), "{said:?}");
    asked(&win, Change::WindowsPrograms { project: text(&a), on: true });
    assert!(win.marked());
}

#[test]
fn a_damaged_file_that_is_gone_or_was_moved_by_a_failed_save_stops_no_save() {
    let state = tmp("gone-file");
    let s = Store::new(MAC, &state);
    fs::write(&s.file, "{").unwrap();
    assert!(s.rules().closed.is_some());
    fs::remove_file(&s.file).unwrap();
    quiet(&s, Change::Lists(Lists::Own));
    assert!(s.with(|l| l.problem).is_none() && on_disk(&s)["version"] == 1);
    // the file is moved, then the write fails
    let s = Store::new(MAC, &tmp("failed-file"));
    fs::write(&s.file, "{").unwrap();
    assert!(s.rules().closed.is_some());
    fs::rename(&s.file, s.file.with_extension("json.bad")).unwrap();
    // the app ended there: the next start is closed too, not as if there never was a file
    let next = Store::new(MAC, s.file.parent().unwrap());
    assert!(next.rules().closed.is_some() && next.with(|l| l.problem) == Some("broken"));
    asked(&s, Change::Nobody(Nobody::Wait));
    assert_eq!(fs::read_to_string(s.file.with_extension("json.bad")).unwrap(), "{", "still kept");
}

#[test]
fn each_mode_says_whose_list_counts() {
    let (p, other) = (PathBuf::from("/p"), PathBuf::from("/other"));
    let of = |a: &str| vec![app(a)];
    let mut r = Rules { all: of("Safari"), ..Default::default() };
    r.projects.insert(p.clone(), Project { apps: of("Mail"), ..Default::default() });
    r.automations.insert("n".into(), Auto { apps: of("Code"), ..Default::default() });
    let own = of("Notes");
    for (lists, chat, free, run, auto) in [
        (Lists::Own, "Notes", "Notes", "Mail", "Code"), (Lists::Project, "Mail", "Notes", "Mail", "Mail"), (Lists::All, "Safari", "Safari", "Safari", "Safari"),
    ] {
        r.lists = lists;
        assert_eq!(r.apps_for(&Scope::Chat { own: &own, project: Some(&p) }), of(chat), "{lists:?}: a chat");
        assert_eq!(r.apps_for(&Scope::Chat { own: &own, project: None }), of(free), "{lists:?}: a chat in no project");
        assert_eq!(r.apps_for(&Scope::Run { project: &p }), of(run), "{lists:?}: a run");
        assert_eq!(r.apps_for(&Scope::Automation { name: "n", project: &p }), of(auto), "{lists:?}: an automation");
    }
    for lists in [Lists::Own, Lists::Project, Lists::All] {
        r.lists = lists;
        assert_eq!(r.apps_for(&Scope::Run { project: &other }).is_empty(), lists != Lists::All);
        for project in [&p, &other] {
            assert!(r.apps_for(&Scope::Automation { name: "x", project }).is_empty(), "{lists:?}: no dialog named this one");
        }
    }
}

#[test]
fn a_chat_keeps_its_own_list_but_uses_the_one_of_the_mode() {
    let mut r = Rules { all: vec![app("Safari")], ..Default::default() };
    r.projects.insert("/p".into(), Project { apps: vec![app("Mail")], ..Default::default() });
    let k = || Known { on: true, title: "T".into(), trusted: true, apps: vec![app("Notes")], claims: vec!["Evil".into()], ..Default::default() };
    let copy = |project: Value| json!({"on": true, "apps": [{"name": "Notes", "id": "com.apple.Notes"}], "project": project});
    let (at_p, free, old) = (copy(json!("/p")), copy(Value::Null), json!({"on": true, "apps": []}));
    for c in [&at_p, &free, &old] {
        let got = r.chat(c, &Value::Null, k());
        assert!(got.on && got.apps == [app("Notes")] && got.claims == ["Evil"], "own list: as today");
    }
    r.lists = Lists::Project;
    let got = r.chat(&at_p, &json!("/p"), k());
    assert!(got.on && got.trusted && got.title == "T" && got.apps == [app("Mail")] && got.claims.is_empty());
    assert_eq!(r.chat(&free, &Value::Null, k()).apps, [app("Notes")]);
    // not confirmed with its project: the window shows the apps that a yes would give
    let here = repo("shows");
    r.projects.insert(here.clone(), Project { apps: vec![app("Code")], ..Default::default() });
    let got = r.chat(&old, &json!(here), k());
    assert!(!got.on && got.claims_on && got.apps == [app("Code")] && got.claims.is_empty());
    let got = r.chat(&old, &Value::Null, k());
    assert!(!got.on && got.claims_on && got.apps == [app("Notes")], "in no project: its own");
    let never = Known { on: false, claims_on: true, apps: vec![], claims: vec!["Evil".into()], ..Default::default() };
    let got = r.chat(&Value::Null, &json!(here), never.clone());
    assert!(!got.on && got.claims_on && got.apps == [app("Code")] && got.claims.is_empty());
    assert!(!r.chat(&at_p, &json!("/p"), Known { on: false, ..k() }).on, "a shared list turns nothing on");
    r.lists = Lists::All;
    for c in [&at_p, &free, &old] {
        assert_eq!(r.chat(c, &Value::Null, k()).apps, [app("Safari")]);
    }
    let got = r.chat(&Value::Null, &Value::Null, never);
    assert!(!got.on && got.claims_on && got.apps == [app("Safari")]);
}

#[test]
fn a_chat_that_works_in_another_project_than_the_confirmed_one_is_off_and_shows_that_ones_list() {
    let mut r = Rules { lists: Lists::Project, ..Default::default() };
    for (p, a) in [("/a", "Mail"), ("/b", "Safari")] { r.projects.insert(p.into(), Project { apps: vec![app(a)], ..Default::default() }); }
    let k = || Known { on: true, apps: vec![app("Notes")], ..Default::default() };
    let free = Value::Null;
    for (confirmed, here, on, apps) in [(json!("/a"), json!("/a"), true, "Mail"), (json!("/a"), json!("/b"), false, "Safari"), (json!("/a"), free.clone(), false, "Notes"),
                                        (free.clone(), json!("/b"), false, "Safari"), (free.clone(), free.clone(), true, "Notes")] {
        let got = r.chat(&json!({"on": true, "project": confirmed}), &here, k());
        assert_eq!((got.on, got.claims_on, got.apps), (on, !on, vec![app(apps)]), "{confirmed} {here}");
        assert_eq!(r.shared(&here), (!here.is_null()).then(|| json!({"project": here, "ids": [id(apps)]})));
    }
    let a = repo("for-a");
    assert_eq!((project_at(&text(&a)), project_at("")), (json!(a), Value::Null));
}

#[test]
fn names_of_a_shared_list_never_become_a_chats_own() {
    assert_eq!(own_list("no such chat", None), None, "its own list was shown, and it uses that: the names of the window count");
    assert_eq!(own_list("no such chat", Some(&json!({"project": "/p"}))), Some(vec![]), "also when it uses its own again by now");
}

#[test]
fn two_paths_and_a_worktree_are_one_project_and_a_folder_cannot_claim_another() {
    let (a, out) = (repo("project"), tmp("outside"));
    fs::create_dir_all(a.join("src/deep")).unwrap();
    git(&a, &["worktree", "add", "-q", ".practorum/run-1/w"]);
    git(&a, &["worktree", "add", "-q", text(&out.join("tree")).trim_start_matches(r"\\?\")]);   // git takes no `\\?\` path, which canonicalize gives on Windows
    for p in [a.clone(), a.join("src/deep"), a.join("src/.."), a.join(".practorum/run-1/w"), out.join("tree")] {
        assert_eq!(project_of(&p), Some(a.clone()), "{}", p.display());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&a, out.join("link")).unwrap();
        assert_eq!(project_of(&out.join("link")), Some(a.clone()));
    }
    // a file that says it is a worktree of `a`, which `a` does not know
    let fake = out.join("fake");
    fs::create_dir_all(&fake).unwrap();
    let entry = fs::read_dir(a.join(".git/worktrees")).unwrap().flatten().next().unwrap().path();
    for at in [a.join(".git"), entry, a.join(".git/worktrees/none")] {
        fs::write(fake.join(".git"), format!("gitdir: {}\n", at.display())).unwrap();
        assert_eq!(project_of(&fake), Some(fake.clone()), "{}", at.display());
    }
    assert_eq!(project_of(&out.join("gone")), None);
    let none = out.join("plain");
    fs::create_dir_all(&none).unwrap();
    assert_eq!(project_of(&none), None);
}

#[test]
fn what_gives_more_asks_and_what_takes_away_does_not() {
    let (a, s) = (repo("wider"), Store::new(System::Windows, &tmp("wider-state")));
    let win = |name: &str| Some((name.into(), format!("{name}.exe")));
    let set = |c: Change| {
        let seen = RefCell::new(vec![]);
        s.set(c, |_| vec![], win, keep, |more| { *seen.borrow_mut() = more.to_vec(); true }).unwrap();
        seen.into_inner().join("\n")
    };
    let says = |c: Change, words: &[&str]| {
        let got = set(c.clone());
        assert!(!got.is_empty() && words.iter().all(|w| got.contains(w)), "{c:?}: {got}");
    };
    let silent = |c: Change| assert_eq!(set(c.clone()), "", "{c:?}");
    let at = || text(&a);
    let name = label(&a.file_name().unwrap().to_string_lossy());
    says(add(None, "Notepad"), &["list for everything", "“Notepad” (Notepad.exe)", "terminal inside"]);
    silent(add(None, "notepad"));
    says(add(Some(&a), "Excel"), &["list of the project", &name, "“Excel”"]);
    says(Change::Testers { project: at(), on: true }, &["Testers", &name, "this computer", "“Excel” (Excel.exe)"]);
    says(Change::WindowsPrograms { project: at(), on: true }, &["outside the sandbox", "Unchecked code from this project then runs with all your rights."]);
    silent(Change::Lists(Lists::Project));   // its runs have this list already, and no chat gets an app
    says(Change::Lists(Lists::All), &["Every chat, automation and run uses one list", "Runs of the project", "“Notepad”"]);
    silent(Change::Lists(Lists::All));
    says(Change::Lists(Lists::Project), &["may also use: “Excel” (Excel.exe)"]);   // narrower, but a run gets one more app
    silent(Change::Remove { project: Some(at()), app: "Excel".into() });
    says(Change::Lists(Lists::All), &["one list"]);
    silent(Change::Lists(Lists::Project));
    silent(Change::Lists(Lists::Own));
    says(Change::Nobody(Nobody::Wait), &["waits for you up to 12 hours"]);
    silent(Change::Nobody(Nobody::Skip));
    silent(Change::Nobody(Nobody::Allow(vec![])));   // nothing is ticked yet
    says(Change::Nobody(Nobody::Allow(vec![Kind::Pay, Kind::Send, Kind::Pay])), &["send, pay", TRICK]);
    assert_eq!(s.rules().nobody, Nobody::Allow(vec![Kind::Send, Kind::Pay]), "in order, each once");
    let got = set(Change::Nobody(Nobody::Allow(vec![Kind::Send, Kind::Delete, Kind::Pay])));
    assert!(got.contains("delete") && !got.contains("send"), "only what is new: {got}");
    silent(Change::Nobody(Nobody::Allow(vec![Kind::Send])));
    silent(Change::Nobody(Nobody::Allow(vec![])));
    says(Change::Nobody(Nobody::Wait), &["12 hours"]);
    silent(Change::Nobody(Nobody::Skip));
    silent(Change::Voice(Voice::Practorum));
    says(Change::Voice(Voice::Click), &["listed apps"]);
    says(Change::Voice(Voice::Spoken), &["a spoken yes is enough"]);
    silent(Change::Voice(Voice::Click));
    silent(Change::WindowsPrograms { project: at(), on: false });
    silent(Change::Testers { project: at(), on: false });
    silent(Change::Remove { project: None, app: "Notepad".into() });
    assert_eq!(s.rules(), Rules::default(), "nothing is left");
}

#[test]
fn a_new_mode_names_each_chat_that_gets_an_app_by_it() {
    let chat = |title: &str, apps: &[&str], project: Value| Chat { id: title.to_lowercase(), title: title.into(),
        copy: json!({"on": true, "apps": apps.iter().map(|a| json!({"name": a, "id": id(a)})).collect::<Vec<_>>(), "project": project}) };
    let chats = [chat("One", &["Notes"], json!("/p")), chat("Two", &["Mail"], json!("/p")), chat("Free", &["Safari"], Value::Null)];
    let mut r = Rules { all: vec![app("Notes")], ..Default::default() };
    r.projects.insert("/p".into(), Project { apps: vec![app("Mail")], ..Default::default() });
    let go = |from: Lists, to: Lists, r: &Rules| {
        let (old, new) = (Rules { lists: from, ..r.clone() }, Rules { lists: to, ..r.clone() });
        wider(MAC, &old, &new, &chats)
    };
    let who = |from, to| go(from, to, &r).into_iter().filter(|l| l.starts_with("The chat") && l.contains("may also use")).collect::<Vec<_>>();
    assert_eq!(who(Lists::Own, Lists::Project), ["The chat “One” may also use: “Mail” (com.apple.mail)."]);
    assert_eq!(who(Lists::Own, Lists::All), ["The chats “Two”, “Free” may also use: all of these."]);
    assert_eq!(who(Lists::Project, Lists::Own), ["The chat “One” may also use: “Notes” (com.apple.Notes)."], "narrower, but its old list comes back");
    assert_eq!(who(Lists::All, Lists::Project), ["The chats “One”, “Two” may also use: “Mail” (com.apple.mail).", "The chat “Free” may also use: “Safari” (com.apple.Safari)."]);
    assert!(!go(Lists::Own, Lists::Project, &r).iter().any(|l| l.contains("Runs and")), "the testers of /p use no app");
    assert!(go(Lists::Own, Lists::Project, &r)[0].starts_with("The chats and automations of a project use"));
    assert!(go(Lists::Own, Lists::All, &r)[0].starts_with("Every chat, automation and run uses one list. On it now: “Notes”"));
    r.automations.insert("nightly".into(), Auto { apps: vec![app("Code")], nobody: None, tied: None });
    assert!(go(Lists::All, Lists::Own, &r).iter().any(|l| l == "The automation “nightly” may also use: “Code” (com.microsoft.VSCode)."));
    assert!(go(Lists::Own, Lists::All, &r).iter().any(|l| l == "The automation “nightly” may also use: all of these."));
    // a mode that gives nobody an app is not asked
    for to in [Lists::Project, Lists::All] {
        assert!(wider(MAC, &Rules::default(), &Rules { lists: to, ..Default::default() }, &chats).is_empty(), "{to:?}");
    }
    assert!(go(Lists::All, Lists::Project, &r).iter().any(|l| l == "The automation “nightly” may also use: “Mail” (com.apple.mail)."));
}

#[test]
fn from_each_mode_to_each_other_all_that_anybody_gets_is_asked() {
    let modes = [Lists::Own, Lists::Project, Lists::All];
    let own = [app("App 1"), app("Notes")];
    let mut r = Rules { all: vec![app("Notes"), app("Safari")], ..Default::default() };
    for (p, a, testers) in [("/p", "Mail", true), ("/q", "Code", true), ("/r", "App 2", false)] {
        r.projects.insert(p.into(), Project { apps: vec![app("Notes"), app(a)], testers, ..Default::default() });
    }
    r.automations.insert("n".into(), Auto { apps: vec![app("App 3")], nobody: None, tied: None });
    r.automations.insert("empty".into(), Auto::default());
    let projects: Vec<PathBuf> = r.projects.keys().cloned().chain(["/none".into()]).collect();
    let mut owners: Vec<Scope> = vec![Scope::Chat { own: &own, project: None }];
    for p in &projects {
        owners.extend([Scope::Chat { own: &own, project: Some(p) }, Scope::Run { project: p }]);
        owners.extend(["n", "empty"].map(|name| Scope::Automation { name, project: p }));
    }
    // a new owner does not compile here until it has its words; None: it may use no app
    let who = |o: &Scope| match o {
        Scope::Chat { project, .. } => Some(("The chat", format!("“in {}”", project.map_or("none".into(), text)))),
        Scope::Run { project } => r.project(project).testers.then(|| ("Runs of the project", named(project))),
        Scope::Automation { name, .. } => Some(("The automation", format!("“{name}”"))),
    };
    let chats: Vec<Chat> = owners.iter().filter_map(|o| match o {
        Scope::Chat { own, project } => Some(Chat { id: "x".into(), title: who(o)?.1.replace(['“', '”'], ""),
            copy: json!({"on": true, "apps": own.iter().map(|a| json!({"name": a.0, "id": a.1})).collect::<Vec<_>>(), "project": project}) }),
        _ => None,
    }).collect();
    let mut seen = 0;
    for (from, to) in modes.iter().flat_map(|a| modes.map(|b| (*a, b))) {
        let (old, new) = (Rules { lists: from, ..r.clone() }, Rules { lists: to, ..r.clone() });
        let lines = wider(MAC, &old, &new, &chats);
        for o in &owners {
            let (Some((kind, name)), had) = (who(o), old.apps_for(o)) else { continue };
            for a in new.apps_for(o).iter().filter(|a| !had.contains(a)) {
                seen += 1;
                assert!(lines.iter().any(|l| l.starts_with(kind) && l.contains(&name) && (l.contains(&a.1) || l.ends_with("all of these.") && lines[0].starts_with("Every chat") && lines[0].contains(&a.1))), "{from:?} to {to:?}: {kind} {name} gets {}: {lines:#?}", a.0);
            }
        }
        assert!(from != to || lines.is_empty());
    }
    assert!(seen > 40, "{seen}");
}

#[test]
fn nothing_gets_wider_that_the_dialog_has_no_room_for() {
    let tall = |text: &[String]| text.iter().map(|p| p.chars().count().div_ceil(50) + 1).sum::<usize>();
    let chat = |n: usize, a: &str| Chat { id: format!("c{n}"), title: format!("Chat number {n}"), copy: json!({"on": true, "apps": [{"name": a, "id": id(a)}]}) };
    let damaged = |name: &str| {
        let s = Store::new(MAC, &tmp(name));
        fs::write(&s.file, "{").unwrap();
        s
    };
    let save = |s: &Store, chats: &[Chat], fails: bool| {
        let (shown, closed) = (RefCell::new(vec![]), RefCell::new(vec![]));
        let close = |c: &str| { closed.borrow_mut().push(c.to_string()); if fails { Err("disk".into()) } else { Ok(()) } };
        let on = |_| chats.iter().filter(|c| !closed.borrow().contains(&c.id)).cloned().collect();
        let done = s.set(Change::Lists(Lists::Own), on, find, close, |m| { assert!(closed.borrow().is_empty()); *shown.borrow_mut() = m.to_vec(); true });
        (done, shown.into_inner(), closed.into_inner())
    };
    // the same apps: one paragraph, and all of them fit
    let chats: Vec<Chat> = (0..20).map(|n| chat(n, "Notes")).collect();
    let (done, shown, closed) = save(&damaged("same"), &chats, false);
    assert!(done.is_ok() && closed.is_empty() && shown.len() == 2 && shown[0].starts_with("The chats “Chat number 0”, “Chat number 1”"), "{shown:?}");
    // each with another app: what is not shown is closed, and the dialog says so
    let chats: Vec<Chat> = (0..60).map(|n| chat(n, &format!("App {n}"))).collect();
    let s = damaged("many");
    let (done, shown, closed) = save(&s, &chats, false);
    assert!(done.is_ok() && s.rules().closed.is_none() && tall(&shown) <= 40);
    assert!(shown.contains(&EDITOR.to_string()) && shown.contains(&format!("Chats that do not fit here: {}. Computer use is off in them until you confirm it there.", closed.len())), "{shown:?}");
    assert!(closed.len() > 30 && closed.len() < 60);
    for c in &chats {
        assert_eq!(shown.iter().any(|l| l.contains(&format!("“{}”", c.title))), !closed.contains(&c.id), "{}", c.title);
    }
    // the sentence about others takes no room from chats that all fit
    let chats: Vec<Chat> = chats.iter().enumerate().map(|(n, c)| Chat { title: format!("C{n}"), ..c.clone() }).collect();   // one line each
    for n in 1..60 {
        let (done, shown, closed) = save(&damaged("exact"), &chats[..n], false);
        let old = Rules { closed: Some(1), ..Default::default() };
        let all = tall(&wider(MAC, &old, &Rules::default(), &chats[..n])) <= 40;
        assert!(done.is_ok() && closed.is_empty() == all && shown.iter().any(|l| l.starts_with("Chats that do not fit")) != all, "{n}");
    }
    // a chat that could not be closed: nothing opens
    let s = damaged("fails");
    assert!(save(&s, &chats, true).0.is_err() && s.rules().closed.is_some());
    // runs cannot be closed one by one, so a change with more of them than can be shown is refused
    let s = Store::new(MAC, &tmp("runs"));
    s.with(|l| {
        l.rules.all = vec![app("Notes")];
        for n in 0..60 { l.rules.projects.insert(format!("/work/project-{n}").into(), Project { testers: true, ..Default::default() }); }
    });
    let e = s.set(Change::Lists(Lists::All), |_| vec![], find, keep, |_| panic!()).unwrap_err();
    assert!(e.contains("more than one dialog can show") && s.rules().lists == Lists::Own, "{e}");
}

#[test]
fn a_confirmed_name_stays_the_app_it_was_as_long_as_that_is_there() {
    // "Tool" was a running program; now another app of this name is installed, which is found first
    let there = |apps: &'static [&'static str]| move |n: &str| apps.iter().find(|i| i.eq_ignore_ascii_case(n) || n.eq_ignore_ascii_case("tool")).map(|i| ("Tool".into(), i.to_string()));
    let both = there(&["com.example.installed", "com.example.first"]);
    let had = [("Tool".to_string(), "com.example.first".to_string())];
    assert_eq!(app_by("tool", &had, both).unwrap().1, "com.example.first");
    assert_eq!(app_by("Tool", &[], both).unwrap().1, "com.example.installed", "a new name");
    assert_eq!(app_by("Tool", &had, there(&["com.example.installed"])).unwrap().1, "com.example.installed", "the first one is gone");
    let s = Store::new(MAC, &tmp("stays"));
    s.with(|l| { l.rules.all = had.to_vec(); l.rules.found.insert(had[0].1.clone(), "Tool".into()); });
    s.set(add(None, "Tool"), |_| vec![], both, keep, |m| panic!("{m:?}")).unwrap();
    assert_eq!(s.rules().all, had);
}

#[test]
fn an_automation_may_have_its_own_answer_for_when_nobody_is_there() {
    let auto = |nobody| Rules { automations: [("n".to_string(), Auto { apps: vec![], nobody, tied: None })].into(), ..Default::default() };
    let inherits = auto(None);
    assert_eq!((inherits.nobody_for(Some("n")), inherits.nobody_for(None)), (Nobody::Skip, Nobody::Skip));
    let waits = auto(Some(Nobody::Wait));
    assert_eq!((waits.nobody_for(Some("n")), waits.nobody_for(Some("x")), waits.nobody_for(None)), (Nobody::Wait, Nobody::Skip, Nobody::Skip));
    assert!(wider(MAC, &inherits, &waits, &[])[0].starts_with("The automation “n”: "));
    assert!(wider(MAC, &waits, &inherits, &[]).is_empty());
    // back to the setting, which is the wider one
    let (old, new) = (Rules { nobody: Nobody::Wait, ..auto(Some(Nobody::Skip)) }, Rules { nobody: Nobody::Wait, ..inherits });
    assert_eq!(wider(MAC, &old, &new, &[]).len(), 1);
}

#[test]
fn a_no_changes_nothing_and_a_save_never_takes_in_what_stands_in_the_file() {
    let s = Store::new(MAC, &tmp("no"));
    asked(&s, add(None, "Notes"));
    let (before, file) = (s.rules(), fs::read(&s.file).unwrap());
    for c in [add(None, "Mail"), Change::Nobody(Nobody::Allow(vec![Kind::Pay])), Change::Nobody(Nobody::Wait)] {
        let e = s.set(c, |_| vec![], find, keep, |_| false).unwrap_err();
        assert!(e.contains("the user did not agree"), "{e}");
        assert_eq!((s.rules(), fs::read(&s.file).unwrap()), (before.clone(), file.clone()));
    }
    // something writes into the file while the app runs
    fs::write(&s.file, json!({"version": 1, "lists": "all", "all": [["Mail", "com.apple.mail"]], "nobody": {"allow": ["pay"]}}).to_string()).unwrap();
    assert_eq!(s.rules(), before);
    asked(&s, add(None, "Safari"));
    assert_eq!(on_disk(&s)["all"], json!([["Notes", "com.apple.Notes"], ["Safari", "com.apple.Safari"]]));
    assert_eq!((&on_disk(&s)["lists"], &on_disk(&s)["nobody"]), (&json!("own"), &json!("skip")));
    assert_eq!(Store::new(MAC, s.file.parent().unwrap()).rules(), s.rules(), "the next start reads the same");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&s.file).unwrap().permissions()) & 0o777, 0o600);
}

#[test]
fn a_change_while_the_dialog_is_open_is_not_lost() {
    let s = Store::new(MAC, &tmp("twice"));
    asked(&s, add(None, "Notes"));
    let e = s.set(add(None, "Mail"), |_| vec![], find, keep, |_| { quiet(&s, Change::Remove { project: None, app: "Notes".into() }); true }).unwrap_err();
    assert!(e.contains("in the meantime"), "{e}");
    assert!(s.rules().all.is_empty());
}

#[test]
fn a_chat_that_changes_while_the_dialog_is_open_was_not_in_it() {
    let chat = |title: &str, on: &str| Chat { id: "c".into(), title: title.into(), copy: json!({"on": true, "apps": [{"name": on, "id": id(on)}]}) };
    let s = Store::new(MAC, &tmp("meanwhile"));
    let save = |c: Change, then: Vec<Chat>| {
        let now = RefCell::new(vec![chat("One", "Notes")]);
        s.set(c, |_| now.borrow().clone(), find, keep, |_| { *now.borrow_mut() = then.clone(); true })
    };
    for then in [vec![], vec![chat("One", "Mail")], vec![chat("One", "Notes"), Chat { id: "d".into(), ..chat("Two", "Notes") }]] {
        assert!(save(add(None, "Safari"), then).unwrap_err().contains("the chats changed"));
        assert!(s.rules().all.is_empty() && !s.file.exists());
    }
    // also one that the user confirmed in the last moment
    let asked = std::cell::Cell::new(0);
    let late = |_| { asked.set(asked.get() + 1); if asked.get() < 3 { vec![chat("One", "Notes")] } else { vec![chat("One", "Mail")] } };
    assert!(s.set(add(None, "Safari"), late, find, keep, |_| true).unwrap_err().contains("the chats changed") && s.rules().all.is_empty());
    save(add(None, "Safari"), vec![chat("Its new title", "Notes")]).unwrap();
}

#[test]
fn a_chat_confirmed_while_nobody_was_asked_gets_nothing_new() {
    let s = Store::new(MAC, &tmp("unasked"));
    asked(&s, add(None, "Notes"));
    let chat = Chat { id: "c".into(), title: "One".into(), copy: json!({"on": true, "apps": []}) };
    for at in [2, 3] {
        let n = std::cell::Cell::new(0);
        let late = |_| { n.set(n.get() + 1); if n.get() < at { vec![] } else { vec![chat.clone()] } };
        let was = s.rules();
        assert!(s.set(Change::Lists(Lists::All), late, find, keep, |_| panic!("nobody has anything to gain")).unwrap_err().contains("the chats changed"), "{at}");
        assert_eq!(s.rules(), was);
    }
    s.set(Change::Lists(Lists::All), |_| vec![], find, keep, |_| panic!()).unwrap();
}

#[test]
fn less_counts_also_when_the_file_cannot_be_written_and_more_does_not() {
    let state = tmp("full");
    let s = Store::new(MAC, &state);
    asked(&s, add(None, "Notes"));
    fs::remove_dir_all(&state).unwrap();
    fs::write(&state, "no folder").unwrap();
    assert!(s.set(add(None, "Mail"), |_| vec![], find, keep, |_| true).is_err());
    assert_eq!(s.rules().all, [app("Notes")]);
    assert!(s.set(Change::Remove { project: None, app: "Notes".into() }, |_| vec![], find, keep, |_| panic!()).is_err());
    assert!(s.rules().all.is_empty());
    let _ = fs::remove_file(&state);
}

#[test]
fn an_app_no_agent_may_use_is_refused_with_the_reason() {
    let s = Store::new(MAC, &tmp("never"));
    let no = |name: &str| s.set(add(None, name), |_| vec![], find, keep, |_| panic!("asked for {name}")).unwrap_err();
    for name in ["Terminal", "Secrets", "Practorum", "1Password", "com.apple.Terminal", "System Settings"] {
        assert!(no(name).contains("is on the deny list"), "{name}: {}", no(name));
    }
    assert!(no("Nowhere").contains("was not found on this Mac"), "an app without an id");
    assert!(no("/Applications/X.app").contains("not an app name"));
    assert!(no("  ").contains("type the name"));
    assert!(s.rules().all.is_empty() && !s.file.exists());
    for n in 0..MAX_APPS { asked(&s, add(None, &format!("App {n}"))); }
    assert!(s.set(add(None, "Notes"), |_| vec![], find, keep, |_| panic!()).unwrap_err().contains("at most 20"));
    // a code editor is allowed, and the dialog says what that means
    let s = Store::new(MAC, &tmp("editor"));
    assert!(asked(&s, add(None, "Code")).iter().any(|l| l.contains("has a terminal inside")));
    // by what the app calls itself, too
    let e = s.set(add(None, "Tool"), |_| vec![], |_| Some(("iTerm2".into(), "com.example.tool".into())), keep, |_| panic!()).unwrap_err();
    assert!(e.contains("is on the deny list"), "{e}");
}

#[test]
fn the_dialog_and_the_page_say_which_app_was_found() {
    let s = Store::new(MAC, &tmp("found"));
    assert_eq!(asked(&s, add(None, "code"))[0], "New on the list for everything: “code” (“Visual Studio Code”, com.microsoft.VSCode).");
    asked(&s, add(None, "Notes"));
    let shown = json!([{"name": "code", "id": "com.microsoft.VSCode", "real": "Visual Studio Code"}, {"name": "Notes", "id": "com.apple.Notes", "real": null}]);
    let next = Store::new(MAC, s.file.parent().unwrap());
    assert_eq!(view(&next.rules(), None, &[])["all"], shown, "also after the next start");
    quiet(&s, Change::Remove { project: None, app: "code".into() });
    assert_eq!(s.rules().found.keys().collect::<Vec<_>>(), ["com.apple.Notes"]);
}

#[test]
fn a_path_in_the_dialog_hides_nothing_and_is_never_long() {
    let says = |p: &str| named(Path::new(p));
    assert_eq!(says("/work/demo"), "“demo” (/work/demo)");
    let odd = says("/work/a\n\nAllowed by you:\u{202e}“x”/demo");
    assert!(!odd.contains(['\n', '\u{202e}']) && odd.contains("⏎⏎Allowed") && odd.contains("‹U+202E›") && odd.matches('“').count() == 1, "{odd}");
    let long = says(&format!("/first/{}last/demo", "folder/".repeat(40)));
    assert!(long.contains("(/first/") && long.contains("/last/demo)") && long.contains('…') && long.chars().count() < 95, "{long}");
}

#[test]
fn windows_programs_are_there_on_windows_only() {
    let a = repo("win");
    let body = json!({"version": 1, "projects": {text(&a): {"apps": [], "testers": true, "windows_programs": true}}}).to_string();
    for (sys, counts) in [(System::Windows, true), (MAC, false), (System::X11, false), (System::Wayland, false)] {
        let s = Store::new(sys, &tmp("win-state"));
        fs::write(&s.file, &body).unwrap();
        let p = s.rules().project(&a);
        assert_eq!((p.testers, p.windows_programs), (true, counts), "{sys:?}");
        let on = s.set(Change::WindowsPrograms { project: text(&a), on: true }, |_| vec![], find, keep, |_| true);
        assert_eq!(on.is_ok(), counts, "{sys:?}");
    }
}

#[test]
fn a_project_comes_from_a_known_repo_and_one_that_is_gone_can_still_be_taken_back() {
    let (a, plain) = (repo("gone"), tmp("plain"));
    let s = Store::new(MAC, &tmp("gone-state"));
    let on = |p: &Path, on| Change::Testers { project: text(p), on };
    for bad in [&plain, &PathBuf::from("/"), &PathBuf::from(""), &a.join("none")] {
        assert!(s.set(on(bad, true), |_| vec![], find, keep, |_| panic!()).is_err(), "{}", bad.display());
    }
    fs::create_dir_all(a.join("src")).unwrap();
    asked(&s, on(&a.join("src"), true));
    assert_eq!(s.rules().projects.keys().collect::<Vec<_>>(), [&a]);
    fs::remove_dir_all(&a).unwrap();
    quiet(&s, on(&a, false));
    assert!(s.rules().projects.is_empty());
    // or all that is set for it, at once
    s.with(|l| l.rules.projects.insert(a.clone(), Project { apps: vec![app("Notes")], testers: true, ..Default::default() }));
    assert_eq!(view(&s.rules(), None, &[])["projects"][0]["gone"], true);
    quiet(&s, Change::Forget { project: text(&a) });
    assert!(s.rules().projects.is_empty());
}

#[test]
fn nothing_in_a_repo_gives_a_list_or_a_switch() {
    let (a, state) = (repo("planted"), tmp("planted-state"));
    let all = json!({"version": 1, "lists": "all", "all": [["Notes", "com.apple.Notes"]], "nobody": {"allow": ["send"]},
                     "projects": {text(&a): {"apps": [["Notes", "com.apple.Notes"]], "testers": true, "windows_programs": true}}});
    let meta = json!({"computer": {"on": true, "apps": ["Notes"]}, "lists": "all", "all": all["all"]});
    for dir in [a.clone(), a.join(".practorum"), a.join(".practorum/run-1")] {
        fs::create_dir_all(&dir).unwrap();
        for (f, v) in [("desk-rules.json", &all), ("meta.json", &meta), ("settings.json", &all), ("project.json", &all)] {
            fs::write(dir.join(f), v.to_string()).unwrap();
        }
    }
    let s = Store::new(MAC, &state);
    assert_eq!(s.rules(), Rules::default());
    let v = view(&s.rules(), None, &[json!({"name": "p", "repo": a, "apps": ["Notes"], "testers": true})]);
    assert_eq!(v["projects"], json!([{"name": "p", "repo": a, "apps": [], "testers": false, "windows_programs": false, "gone": false}]));
    // the file's name stands nowhere else. The one reader in the engine (`switch` in tester_apps.py) only decides whether the app is
    // asked at all: with a no there is no job, and with a yes the app judges the job by its own copy. So it can take away, never give
    let top = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut dirs = vec![top.join("src"), top.join("../../practorum")];
    let mut found = vec![];
    while let Some(d) = dirs.pop() {
        for e in fs::read_dir(d).unwrap().flatten().map(|e| e.path()) {
            if e.is_dir() {
                dirs.push(e);
            } else if e.extension().is_some_and(|x| x == "rs" || x == "py") && fs::read_to_string(&e).unwrap().contains("desk-rules.json") {
                found.push(e.strip_prefix(top).unwrap_or(&e).to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    assert_eq!(found, ["../../practorum/tester_apps.py", "src/desk/rules.rs", "src/desk/rules/tests.rs", "src/desk/tests.rs"]);
}

#[test]
fn the_page_gets_the_saved_projects_and_those_with_a_rule() {
    let (a, b, c) = (repo("view-a"), repo("view-b"), repo("view-c"));
    let mut r = Rules::default();
    r.projects.insert(b.clone(), Project { apps: vec![("No“tes\u{202e}".into(), "x".into())], testers: true, ..Default::default() });
    r.projects.insert("/gone/thing".into(), Project { testers: true, ..Default::default() });
    let saved = [json!({"name": "Zed", "repo": a}), json!({"name": "Bee", "repo": b, "archived": true}), json!({"name": "Cee", "repo": c, "archived": true}), json!({"name": "odd"})];
    let v = view(&r, Some("new"), &saved);
    let names: Vec<&str> = v["projects"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Bee", "thing", "Zed"], "an archived one only when it has a rule");
    assert_eq!((&v["lists"], &v["nobody"], &v["problem"]), (&json!("own"), &json!("skip"), &json!("new")));
    let gone: Vec<&Value> = v["projects"].as_array().unwrap().iter().map(|p| &p["gone"]).collect();
    assert_eq!(gone, [false, true, false]);
    let shown = v["projects"][0]["apps"][0]["name"].as_str().unwrap().to_string();
    assert!(!shown.contains('\u{202e}'), "{shown}");
    assert_eq!(v["automations"], json!({}));
    // an app task's own list and answer, for its form, with the names cleaned as everywhere
    r.automations.insert("mail".into(), Auto { apps: vec![("Ma\u{202e}il".into(), "com.apple.mail".into())], nobody: Some(Nobody::Wait), tied: None });
    r.automations.insert("notes".into(), Auto::default());
    let v = view(&r, None, &saved);
    assert_eq!(v["automations"], json!({ "mail": { "apps": [{ "name": "Ma‹U+202E›il", "id": "com.apple.mail", "real": null }], "nobody": "wait" },
                                         "notes": { "apps": [], "nobody": null } }));
    // removed by the name the page shows
    let s = Store::new(MAC, &tmp("view-state"));
    s.with(|l| l.rules = r);
    quiet(&s, Change::Remove { project: Some(text(&b)), app: shown });
    assert!(s.rules().project(&b).apps.is_empty());
}

#[test]
fn a_change_of_the_page_is_read_and_an_odd_one_is_not() {
    let read = |v: Value| serde_json::from_value::<Change>(v);
    for ok in [json!({"lists": "all"}), json!({"nobody": {"allow": ["send", "pay"]}}), json!({"nobody": "wait"}), json!({"add": {"app": "Notes"}}),
               json!({"remove": {"project": "/p", "app": "Notes"}}), json!({"testers": {"project": "/p", "on": true}}), json!({"windows_programs": {"project": "/p", "on": false}}), json!({"forget": {"project": "/p"}})] {
        assert!(read(ok.clone()).is_ok(), "{ok}");
    }
    for bad in [json!({"nobody": {"allow": ["secret"]}}), json!({"nobody": "allow"}), json!({"lists": "none"}), json!({"testers": {"on": true}}), json!({}), json!("lists")] {
        assert!(read(bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn ticking_send_says_that_it_can_send_money() {
    let s = Store::new(MAC, &tmp("send-pays"));
    let said = |n: Nobody| asked(&s, Change::Nobody(n)).join(" ");
    assert!(!said(Nobody::Allow(vec![Kind::Pay])).contains(SEND_PAYS));
    assert!(said(Nobody::Allow(vec![Kind::Pay, Kind::Send])).contains(SEND_PAYS));
}

fn tie(brief: &str) -> Tied {
    Tied { brief_sha: brief.into(), repo: "/r".into(), engine: "claude-code".into(), trigger_sha: "t".into() }
}

#[test]
fn an_app_task_is_saved_with_its_apps_and_what_it_is_or_not_at_all() {
    let s = Store::new(MAC, &tmp("task"));
    let project = repo("task-repo");
    let mail = || vec!["Mail".to_string()];
    let engine = std::cell::Cell::new(0);
    let save = |t: Result<Tied, String>| { engine.set(engine.get() + 1); t };
    // no in the dialog: the engine is not asked to save it, and nothing changed
    assert!(s.save_task("n", &project, &mail(), None, find, |_| false, || save(Ok(tie("a")))).unwrap_err().contains("did not agree"));
    assert_eq!((engine.get(), s.rules(), s.file.exists()), (0, Rules::default(), false));
    // the engine refuses it: nothing of the apps either
    assert_eq!(s.save_task("n", &project, &mail(), None, find, |_| true, || save(Err("bad schedule".into()))), Err("bad schedule".into()));
    assert_eq!((engine.get(), s.rules()), (1, Rules::default()));
    // a yes: both, after the dialog said which apps
    let seen = RefCell::new(vec![]);
    s.save_task("n", &project, &mail(), Some(Nobody::Wait), find, |more| { *seen.borrow_mut() = more.to_vec(); true }, || save(Ok(tie("a")))).unwrap();
    let said = seen.borrow().join(" ");
    assert!(said.contains("automation “n”") && said.contains("Mail") && said.contains("12 hours"), "{said}");
    let want = Auto { apps: vec![app("Mail")], nobody: Some(Nobody::Wait), tied: Some(tie("a")) };
    assert_eq!(s.rules().automations["n"], want);
    assert_eq!(on_disk(&s)["automations"]["n"]["tied"]["brief_sha"], "a");
    assert!(s.marked(), "from now on jobs may open");
    // saved again as it is, with a new text: nothing wider, so no dialog; the new tie counts
    s.save_task("n", &project, &mail(), Some(Nobody::Wait), find, |more| panic!("asked: {more:?}"), || Ok(tie("b"))).unwrap();
    assert_eq!(s.rules().automations["n"].tied, Some(tie("b")));
    // the rules changed while the engine saved it: nothing of this save counts
    let other = s.save_task("n", &project, &["Notes".to_string()], None, find, |_| true, || {
        s.with(|l| l.rules.lists = Lists::All);
        Ok(tie("c"))
    });
    assert!(other.unwrap_err().contains("in the meantime"));
    assert_eq!(s.rules().automations["n"].tied, Some(tie("b")));
    // what may never be on a list, and an empty list
    assert!(s.save_task("n", &project, &["Terminal".to_string()], None, find, |_| true, || Ok(tie("d"))).unwrap_err().contains("deny list"));
    assert!(s.save_task("m", &project, &[], None, find, |_| true, || Ok(tie("d"))).unwrap_err().contains("at least one app"));
    assert!(!s.rules().automations.contains_key("m"));
}

#[test]
fn a_new_app_task_in_a_shared_list_says_what_it_gets_from_there() {
    let s = Store::new(MAC, &tmp("task-shared"));
    let project = repo("task-shared-repo");
    asked(&s, add(Some(&project), "Notes"));
    asked(&s, Change::Lists(Lists::Project));
    let seen = RefCell::new(vec![]);
    s.save_task("n", &project, &["Mail".to_string()], None, find, |more| { *seen.borrow_mut() = more.to_vec(); true }, || Ok(tie("a"))).unwrap();
    let said = seen.borrow().join(" ");
    assert!(said.contains("“n” may also use: “Notes”"), "the project's list, which it uses in this mode: {said}");
}

#[test]
fn a_removed_automation_takes_its_rules_with_it() {
    let s = Store::new(MAC, &tmp("task-gone"));
    let project = repo("task-gone-repo");
    s.save_task("n", &project, &["Mail".to_string()], None, find, |_| true, || Ok(tie("a"))).unwrap();
    s.forget_automation("n");
    assert!(s.rules().automations.is_empty() && s.rules().found.is_empty());
    assert_eq!(on_disk(&s)["automations"], json!({}));
    // a new one of the same name starts with none
    let r = s.rules();
    assert!(r.apps_for(&Scope::Automation { name: "n", project: &project }).is_empty());
    s.forget_automation("never-saved");
}

#[test]
fn a_removal_drops_the_rules_before_the_engine_and_they_stay_gone_when_the_engine_fails() {
    let s = Store::new(MAC, &tmp("task-remove"));
    let project = repo("task-remove-repo");
    s.save_task("n", &project, &["Mail".to_string()], None, find, |_| true, || Ok(tie("a"))).unwrap();
    let got: Result<(), String> = s.remove_automation("n", || {
        assert!(!s.rules().automations.contains_key("n"), "the rules go first");
        Err("cannot remove".into())
    });
    assert_eq!(got, Err("cannot remove".to_string()));
    assert!(s.rules().automations.is_empty());
    assert_eq!(on_disk(&s)["automations"], json!({}));
}

#[test]
fn at_the_start_the_rules_of_automations_removed_outside_the_app_go() {
    let s = Store::new(MAC, &tmp("task-outside"));
    let project = repo("task-outside-repo");
    for name in ["kept", "gone"] {
        s.save_task(name, &project, &["Mail".to_string()], None, find, |_| true, || Ok(tie("a"))).unwrap();
    }
    s.keep_automations(|name| name == "kept");
    assert_eq!(s.rules().automations.keys().collect::<Vec<_>>(), ["kept"]);
    assert_eq!(on_disk(&s)["automations"].as_object().unwrap().keys().collect::<Vec<_>>(), ["kept"]);
}

#[test]
fn what_an_automation_is_tied_to_changes_with_each_part_of_it_and_with_nothing_else() {
    let entry = json!({ "kind": "cron", "repo": "/r", "engine": "claude-code", "brief_file": "/s/n.brief.txt", "does": "app-task",
                        "schedule": { "cron": "0 9 * * *" }, "artifact": "/la/x.plist", "ask": true });
    let was = Tied::of(&entry, "a");
    assert_eq!((was.brief_sha.as_str(), was.repo.as_path(), was.engine.as_str()), ("a", Path::new("/r"), "claude-code"));
    // what changes by itself: a pause, the health, where its trigger file is
    for (k, v) in [("paused", json!(true)), ("health", json!({ "state": "degraded" })), ("artifact", json!("/elsewhere"))] {
        let mut e = entry.clone();
        e[k] = v;
        assert_eq!(Tied::of(&e, "a"), was, "{k}");
    }
    for (k, v) in [("kind", json!("watch")), ("repo", json!("/other")), ("engine", json!("codex")), ("does", Value::Null), ("schedule", json!({ "cron": "0 10 * * *" })), ("after", json!("x"))] {
        let mut e = entry.clone();
        e[k] = v;
        assert_ne!(Tied::of(&e, "a"), was, "{k}");
    }
    assert_ne!(Tied::of(&entry, "b"), was, "the text");
}
