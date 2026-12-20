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

fn app(name: &str) -> App {
    (name.into(), id(name))
}

fn add(project: Option<&Path>, app: &str) -> Change {
    Change::Add { project: project.map(text), app: app.into() }
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Saves, and gives what the user was asked (they say yes).
fn asked(s: &Store, c: Change) -> Vec<String> {
    let seen = RefCell::new(vec![]);
    s.set(c, &[], id, |more| { *seen.borrow_mut() = more.to_vec(); true }).unwrap();
    seen.into_inner()
}

fn quiet(s: &Store, c: Change) {
    s.set(c, &[], id, |more| panic!("asked: {more:?}")).unwrap();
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
    let good = json!({"version": 1, "lists": "all", "all": [["Notes", "com.apple.Notes"]], "nobody": {"allow": ["pay"]}});
    let cases = [
        ("{", "broken"), ("[]", "broken"), ("{}", "broken"), (r#"{"version": 1, "lists": "everyone"}"#, "broken"),
        (r#"{"version": 1, "nobody": {"allow": ["secret"]}}"#, "broken"), (r#"{"version": 1, "lists": "all", "more": 1}"#, "broken"),
        (r#"{"version": "1"}"#, "broken"), (r#"{"version": 2, "lists": "all", "all": [["Notes", "com.apple.Notes"]]}"#, "new"),
    ];
    for (body, why) in cases {
        let state = tmp("broken");
        let s = Store::new(MAC, &state);
        fs::write(&s.file, body).unwrap();
        assert_eq!((s.rules(), s.with(|l| l.problem)), (Rules::default(), Some(why)), "{body}");
        assert!(s.set(Change::Lists(Lists::All), &[], id, |_| false).is_err());
        assert_eq!(fs::read_to_string(&s.file).unwrap(), body, "not overwritten");
        asked(&s, Change::Nobody(Nobody::Wait));
        assert_eq!(on_disk(&s)["nobody"], "wait");
        assert!(s.with(|l| l.problem).is_none());
        assert_eq!(fs::read_to_string(state.join("desk-rules.json.bad")).unwrap(), body, "kept beside it");
    }
    let s = Store::new(MAC, &tmp("good"));
    fs::write(&s.file, good.to_string()).unwrap();
    assert_eq!((s.rules().lists, s.rules().all, s.rules().nobody), (Lists::All, vec![app("Notes")], Nobody::Allow(vec![Kind::Pay])));
    // never through a link
    #[cfg(unix)]
    {
        let l = Store::new(MAC, &tmp("link"));
        std::os::unix::fs::symlink(&s.file, &l.file).unwrap();
        assert_eq!((l.rules(), l.with(|l| l.problem)), (Rules::default(), Some("broken")));
    }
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
    for lists in [Lists::Own, Lists::Project] {
        r.lists = lists;
        assert!(r.apps_for(&Scope::Run { project: &other }).is_empty() && r.apps_for(&Scope::Automation { name: "x", project: &other }).is_empty());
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
        let got = r.chat(c, k());
        assert!(got.on && got.apps == [app("Notes")] && got.claims == ["Evil"], "own list: as today");
    }
    r.lists = Lists::Project;
    let got = r.chat(&at_p, k());
    assert!(got.on && got.trusted && got.title == "T" && got.apps == [app("Mail")] && got.claims.is_empty());
    assert_eq!(r.chat(&free, k()).apps, [app("Notes")]);
    let got = r.chat(&old, k());
    assert!(!got.on && got.claims_on && got.apps.is_empty(), "the user confirms it once more");
    assert!(!r.chat(&at_p, Known { on: false, ..k() }).on, "a shared list turns nothing on");
    r.lists = Lists::All;
    for c in [&at_p, &free, &old] {
        assert_eq!(r.chat(c, k()).apps, [app("Safari")]);
    }
}

#[test]
fn the_project_of_a_chat_is_the_one_it_was_confirmed_in() {
    let (a, b) = (repo("for-a"), repo("for-b"));
    assert_eq!(project_for(None, &text(&a)), json!(a));
    assert_eq!(project_for(Some(&json!({"on": true, "project": a})), &text(&b)), json!(a), "the chat's file names another folder now");
    assert_eq!(project_for(Some(&json!({"on": true, "project": null})), &text(&b)), Value::Null);
    assert_eq!(project_for(Some(&json!({"on": true})), &text(&b)), json!(b), "an older copy does not say");
    assert_eq!(project_for(None, ""), Value::Null);
}

#[test]
fn two_paths_and_a_worktree_are_one_project_and_a_folder_cannot_claim_another() {
    let (a, out) = (repo("project"), tmp("outside"));
    fs::create_dir_all(a.join("src/deep")).unwrap();
    git(&a, &["worktree", "add", "-q", ".practorum/run-1/w"]);
    git(&a, &["worktree", "add", "-q", &text(&out.join("tree"))]);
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
    let win = |name: &str| format!("{name}.exe");
    let set = |c: Change| {
        let seen = RefCell::new(vec![]);
        s.set(c, &[], win, |more| { *seen.borrow_mut() = more.to_vec(); true }).unwrap();
        seen.into_inner().join("\n")
    };
    let says = |c: Change, words: &[&str]| {
        let got = set(c.clone());
        assert!(!got.is_empty() && words.iter().all(|w| got.contains(w)), "{c:?}: {got}");
    };
    let silent = |c: Change| assert_eq!(set(c.clone()), "", "{c:?}");
    let at = || text(&a);
    let name = text(&a);
    says(add(None, "Notepad"), &["list for everything", "“Notepad”", "terminal inside"]);
    silent(add(None, "notepad"));
    says(add(Some(&a), "Excel"), &["list of the project", &name, "“Excel”"]);
    says(Change::Testers { project: at(), on: true }, &["Testers", &name, "this computer", "“Excel”"]);
    says(Change::WindowsPrograms { project: at(), on: true }, &["outside the sandbox", "Unchecked code from this project then runs with all your rights."]);
    says(Change::Lists(Lists::Project), &["The chats and automations of a project use the list of the project."]);
    says(Change::Lists(Lists::All), &["Every chat, automation and run uses one list", "Runs and automations of the project", "“Notepad”"]);
    silent(Change::Lists(Lists::All));
    says(Change::Lists(Lists::Project), &["may also use: “Excel”"]);   // narrower, but a run gets one more app
    silent(Change::Remove { project: Some(at()), app: "Excel".into() });
    says(Change::Lists(Lists::All), &["one list"]);
    silent(Change::Lists(Lists::Project));
    silent(Change::Lists(Lists::Own));
    says(Change::Nobody(Nobody::Wait), &["waits for you up to 12 hours"]);
    silent(Change::Nobody(Nobody::Skip));
    says(Change::Nobody(Nobody::Allow(vec![])), &["what you tick goes ahead"]);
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
    let chat = |title: &str, apps: &[&str], project: Value| Chat { title: title.into(),
        copy: json!({"on": true, "apps": apps.iter().map(|a| json!({"name": a, "id": id(a)})).collect::<Vec<_>>(), "project": project}) };
    let chats = [chat("One", &["Notes"], json!("/p")), chat("Two", &["Mail"], json!("/p")), chat("Free", &["Safari"], Value::Null)];
    let mut r = Rules { all: vec![app("Notes")], ..Default::default() };
    r.projects.insert("/p".into(), Project { apps: vec![app("Mail")], ..Default::default() });
    let go = |from: Lists, to: Lists, r: &Rules| {
        let (old, new) = (Rules { lists: from, ..r.clone() }, Rules { lists: to, ..r.clone() });
        wider(MAC, &old, &new, &chats)
    };
    let who = |from, to| go(from, to, &r).into_iter().filter(|l| l.starts_with("The chat “")).collect::<Vec<_>>();
    assert_eq!(who(Lists::Own, Lists::Project), ["The chat “One” may also use: “Mail”."]);
    assert_eq!(who(Lists::Own, Lists::All), ["The chat “Two” may also use: “Notes”.", "The chat “Free” may also use: “Notes”."]);
    assert_eq!(who(Lists::Project, Lists::Own), ["The chat “One” may also use: “Notes”."], "narrower, but its old list comes back");
    assert_eq!(who(Lists::All, Lists::Project), ["The chat “One” may also use: “Mail”.", "The chat “Two” may also use: “Mail”.", "The chat “Free” may also use: “Safari”."]);
    assert!(!go(Lists::Own, Lists::Project, &r).iter().any(|l| l.contains("Runs and")), "the testers of /p use no app");
    r.automations.insert("nightly".into(), Auto { apps: vec![app("Code")], nobody: None });
    assert!(go(Lists::All, Lists::Own, &r).iter().any(|l| l == "The automation “nightly” may also use: “Code”."));
    assert!(go(Lists::All, Lists::Project, &r).iter().any(|l| l.starts_with("Runs and automations of the project “p” (/p) may also use: “Mail”")));
}

#[test]
fn an_automation_may_have_its_own_answer_for_when_nobody_is_there() {
    let auto = |nobody| Rules { automations: [("n".to_string(), Auto { apps: vec![], nobody })].into(), ..Default::default() };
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
    for c in [add(None, "Mail"), Change::Lists(Lists::All), Change::Nobody(Nobody::Wait)] {
        let e = s.set(c, &[], id, |_| false).unwrap_err();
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
    let e = s.set(add(None, "Mail"), &[], id, |_| { quiet(&s, Change::Remove { project: None, app: "Notes".into() }); true }).unwrap_err();
    assert!(e.contains("in the meantime"), "{e}");
    assert!(s.rules().all.is_empty());
}

#[test]
fn less_counts_also_when_the_file_cannot_be_written_and_more_does_not() {
    let state = tmp("full");
    let s = Store::new(MAC, &state);
    asked(&s, add(None, "Notes"));
    fs::remove_dir_all(&state).unwrap();
    fs::write(&state, "no folder").unwrap();
    assert!(s.set(add(None, "Mail"), &[], id, |_| true).is_err());
    assert_eq!(s.rules().all, [app("Notes")]);
    assert!(s.set(Change::Remove { project: None, app: "Notes".into() }, &[], id, |_| panic!()).is_err());
    assert!(s.rules().all.is_empty());
    let _ = fs::remove_file(&state);
}

#[test]
fn an_app_no_agent_may_use_is_refused_with_the_reason() {
    let s = Store::new(MAC, &tmp("never"));
    let no = |name: &str| s.set(add(None, name), &[], id, |_| panic!("asked for {name}")).unwrap_err();
    for name in ["Terminal", "Secrets", "Practorum", "1Password", "com.apple.Terminal", "System Settings"] {
        assert!(no(name).contains("is on the deny list"), "{name}: {}", no(name));
    }
    assert!(no("Nowhere").contains("was not found on this Mac"), "an app without an id");
    assert!(no("/Applications/X.app").contains("not an app name"));
    assert!(no("  ").contains("type the name"));
    assert!(s.rules().all.is_empty() && !s.file.exists());
    for n in 0..MAX_APPS { asked(&s, add(None, &format!("App {n}"))); }
    assert!(s.set(add(None, "Notes"), &[], id, |_| panic!()).unwrap_err().contains("at most 20"));
    // a code editor is allowed, and the dialog says what that means
    let s = Store::new(MAC, &tmp("editor"));
    assert!(asked(&s, add(None, "Code")).iter().any(|l| l.contains("has a terminal inside")));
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
        let on = s.set(Change::WindowsPrograms { project: text(&a), on: true }, &[], id, |_| true);
        assert_eq!(on.is_ok(), counts, "{sys:?}");
    }
}

#[test]
fn a_project_comes_from_a_known_repo_and_one_that_is_gone_can_still_be_taken_back() {
    let (a, plain) = (repo("gone"), tmp("plain"));
    let s = Store::new(MAC, &tmp("gone-state"));
    let on = |p: &Path, on| Change::Testers { project: text(p), on };
    for bad in [&plain, &PathBuf::from("/"), &PathBuf::from(""), &a.join("none")] {
        assert!(s.set(on(bad, true), &[], id, |_| panic!()).is_err(), "{}", bad.display());
    }
    fs::create_dir_all(a.join("src")).unwrap();
    asked(&s, on(&a.join("src"), true));
    assert_eq!(s.rules().projects.keys().collect::<Vec<_>>(), [&a]);
    fs::remove_dir_all(&a).unwrap();
    quiet(&s, on(&a, false));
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
    assert_eq!(v["projects"], json!([{"name": "p", "repo": a, "apps": [], "testers": false, "windows_programs": false}]));
    // one reader: the file's name stands nowhere else in the app or the engine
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
    assert_eq!(found, ["src/desk/rules.rs", "src/desk/rules/tests.rs"]);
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
    let shown = v["projects"][0]["apps"][0].as_str().unwrap().to_string();
    assert!(!shown.contains('\u{202e}'), "{shown}");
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
               json!({"remove": {"project": "/p", "app": "Notes"}}), json!({"testers": {"project": "/p", "on": true}}), json!({"windows_programs": {"project": "/p", "on": false}})] {
        assert!(read(ok.clone()).is_ok(), "{ok}");
    }
    for bad in [json!({"nobody": {"allow": ["secret"]}}), json!({"nobody": "allow"}), json!({"lists": "none"}), json!({"testers": {"on": true}}), json!({}), json!("lists")] {
        assert!(read(bad.clone()).is_err(), "{bad}");
    }
}
