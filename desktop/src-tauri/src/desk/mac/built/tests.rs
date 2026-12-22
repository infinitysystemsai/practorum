// The programs here have no window and may run anywhere. Those with one are live: PRACTORUM_LIVE_DESK=1 with PRACTORUM_BUILT, the
// folder that tests-live/built_mac.sh made, and only on a machine made for it.

use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::thread::sleep;
use std::time::Instant;

use super::*;
use crate::desk::built::{plan, Ask, Runs};
use crate::desk::own::{own, Ids, Own};
use crate::desk::system::System;

// ---------- pure ----------

#[test]
fn only_the_jobs_name_refused_and_the_other_one_allowed_is_the_mark() {
    assert!(means([1, 0]));
    for said in [[1, 1], [0, 0], [0, 1], [-1, 0], [1, -1], [-1, -1]] {
        assert!(!means(said), "{said:?}");
    }
}

#[test]
fn the_engine_has_the_same_names() {
    let py = include_str!("../../../../../../practorum/sandbox.py");
    let [job, other] = names("{mark}");
    assert!(py.contains(&format!("return f\"{job}\", f\"{other}\"")));
}

#[test]
fn each_start_has_a_mark_of_its_own() {
    let (a, b) = (new_mark("0a1b").unwrap(), new_mark("0a1b").unwrap());
    assert!(a != b && a.starts_with("0a1b-") && is_mark(&a));
    for job in ["A", "a b", "a\"", "a/../b", &"x".repeat(60)] {
        assert!(new_mark(job).is_err(), "{job}");
    }
    assert!(!is_mark("") && !is_mark(".DS_Store"));
}

#[test]
fn only_a_plain_empty_list_says_that_all_is_gone() {
    let said = |t: &str| end_in(&serde_json::from_str(t).unwrap(), "a-1");
    assert_eq!(said(r#"{"left": {"a-1": []}}"#), End::Gone);
    assert_eq!(said(r#"{"left": {"a-1": [7, 8]}}"#), End::Left(vec![7, 8]));
    for t in [r#"{"left": {"a-1": null}}"#, r#"{"left": {}}"#, r#"{"left": {"a-2": []}}"#, r#"{"left": {"a-1": ["7"]}}"#, r#"{"left": {"a-1": {}}}"#, r#"{"left": []}"#, "null", "{}"] {
        assert_eq!(said(t), End::NotSure, "{t}");
    }
}

#[test]
fn the_arguments_of_a_process_are_read_without_its_name() {
    let b = [&3i32.to_ne_bytes()[..], b"/usr/bin/python3\0\0\0\0python3\0/w/a.py\0-x y\0HOME=/h\0"].concat();
    assert_eq!(args_in(&b).unwrap(), ["/w/a.py", "-x y"]);
    for b in [&b""[..], b"\x01", &[&1i32.to_ne_bytes()[..], b"/x"].concat(), &(-1i32).to_ne_bytes()] {
        assert_eq!(args_in(b).unwrap_or_default(), [""; 0]);
    }
}

#[test]
fn an_app_of_this_run_or_of_another_one_is_not_an_installed_one() {
    let wt = Path::new("/r/.practorum/run-1/wt");
    for (p, is) in [("/Applications/My.app", true), ("/r/build/My.app", true), ("/r/.practorum/run-1/wt/My.app", false), ("/r/.practorum/run-2/wt/My.app", false), ("/r/wt/My.app", true),
                    ("/s/desk-built/0a1b/0a1b-aabbccddeeff/My.app", false), ("/s/desk-built-home/My.app", true)] {
        assert_eq!(elsewhere(Path::new(p), wt, Path::new("/s")), is, "{p}");
    }
}

#[test]
fn a_jobs_data_is_cleared_only_by_its_own_mark_not_a_longer_ones() {
    assert!(mark_of_job("run-1-aabbccddeeff", "run-1") && mark_of_job("0a1b-0123456789ab", "0a1b"));
    // the whole id: one job's id being the start of another's does not match
    for (mark, job) in [("run-1-aabbccddeeff", "run"), ("run-aabbccddeeff", "run-1"), ("0a1b", "0a1b"), ("0a1b-xyz0123456yz", "0a1b"), ("0a1b-aabb", "0a1b")] {
        assert!(!mark_of_job(mark, job), "{mark} {job}");
    }
}

// ---------- real, without a window ----------

struct Work {
    dir: PathBuf,
    wt: PathBuf,
    state: PathBuf,
}

impl Work {
    fn new() -> Work {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("built-{}-{}", std::process::id(), N.fetch_add(1, SeqCst)));
        Work::at(dir)
    }
    fn at(dir: PathBuf) -> Work {
        let w = Work { wt: dir.join("wt"), state: dir.join("state"), dir };
        fs::create_dir_all(&w.wt).unwrap();
        w
    }
    /// A program that waits, at this place in the worktree.
    fn waits(&self, name: &str) -> PathBuf {
        let (c, out) = (self.dir.join("waits.c"), self.wt.join(name));
        fs::write(&c, "#include <unistd.h>\nint main() { sleep(60); }\n").unwrap();
        assert!(Command::new("/usr/bin/cc").arg("-o").arg(&out).arg(&c).status().unwrap().success());
        out
    }
    fn plan(&self, program: &str, args: &[&str]) -> Result<Plan, String> {
        plan(System::Mac, &Ask { program: program.into(), folder: "".into(), args: args.iter().map(|a| a.to_string()).collect() }, &self.wt, &Disk)
    }
    fn job<'a>(&'a self, job: &'a str) -> For<'a> {
        let log = fs::OpenOptions::new().append(true).create(true).open(self.dir.join("log")).unwrap();
        For { state: &self.state, job, worktree: &self.wt, hides: Some(false), ports: &[], log }
    }
    fn start(&self, runs: &Runs, job: &str, program: &str, args: &[&str]) -> i32 {
        let p = self.plan(program, args).unwrap_or_else(|e| panic!("{program}: {e}"));
        runs.start(job, p, &Disk, |p| start(self.job(job), p)).unwrap_or_else(|e| panic!("{program}: {e}; it said: {}", self.log())).0
    }
    fn log(&self) -> String {
        fs::read_to_string(self.dir.join("log")).unwrap_or_default()
    }
    /// The notes on marks in use: files, beside the folders of the copies.
    fn notes(&self) -> usize {
        fs::read_dir(notes(&self.state)).map_or(0, |d| d.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).count())
    }
    /// The copies of a job's app bundles.
    fn copies(&self, job: &str) -> Vec<PathBuf> {
        fs::read_dir(self.state.join("desk-built").join(job)).into_iter().flatten().flatten().map(|e| e.path()).collect()
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        sweep(&self.state);
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn until(limit: f64, what: &str, mut done: impl FnMut() -> bool) {
    let t = Instant::now();
    while !done() {
        assert!(t.elapsed().as_secs_f64() < limit, "{what}");
        sleep(Duration::from_millis(20));
    }
}

fn runs_now(pid: i32) -> bool {
    ax::started(pid).is_some()
}

#[test]
fn what_the_app_started_is_own_and_the_same_program_started_by_somebody_else_is_not() {
    let w = Work::new();
    let file = w.waits("waits");
    let (runs, none) = (Runs::default(), |_: &str| false);
    let pid = w.start(&runs, "0a1b", "waits", &[]);
    let other = w.start(&runs, "0a1c", "waits", &[]);   // another job's, from the same worktree
    let mut outside = Command::new(&file).spawn().unwrap();
    let says = |job: &str, pid: i32| own(&proc_of(pid, &|p| runs.mine(job, p)).unwrap(), &w.wt, &copies(&w.state, job), &Ids::new(None, "com.example.my"), &none);
    assert_eq!((says("0a1b", pid), says("0a1b", other), says("0a1c", other)), (Own::Yes, Own::No, Own::Yes));
    assert_eq!(says("0a1b", outside.id() as i32), Own::No);
    // it runs from its copy; replaced while it runs (only this app could, as no sandbox may write there): another file is at its path
    let copy = w.copies("0a1b")[0].join("waits");
    assert_eq!(proc_of(pid, &|_| true).unwrap().program.as_deref(), Some(copy.as_path()));
    w.waits("new");
    fs::rename(w.wt.join("new"), &copy).unwrap();
    assert_eq!(says("0a1b", pid), Own::No);
    fs::remove_file(&copy).unwrap();
    assert_eq!(says("0a1b", pid), Own::No);
    assert_eq!(w.notes(), 2);
    assert_eq!(runs.end("0a1b"), End::Gone);
    assert!(!runs_now(pid) && runs_now(other) && proc_of(pid, &|_| true).is_none(), "only this job's end");
    assert!(outside.try_wait().unwrap().is_none(), "it was not ours to end");
    outside.kill().unwrap();
    outside.wait().unwrap();
    assert_eq!(runs.end_every(), End::Gone);
    assert!(!runs_now(other));
    assert_eq!(w.notes(), 0);
}

#[test]
fn an_id_changed_after_the_start_changes_nothing() {
    for (first, then, is) in [(Some("com.example.used"), Some("com.example.my"), Own::SameIdInstalled), (None, Some("com.example.my"), Own::IdNotKnown), (Some("com.example.my"), Some("com.example.my"), Own::Yes), (Some("com.example.my"), None, Own::Yes)] {
        let w = Work::new();
        let app = w.wt.join("My.app/Contents");
        fs::create_dir_all(app.join("MacOS")).unwrap();
        w.waits("My.app/Contents/MacOS/my");
        let say = |id: Option<&str>| {
            let id = id.map(|id| format!("<key>CFBundleIdentifier</key><string>{id}</string>")).unwrap_or_default();
            fs::write(app.join("Info.plist"), format!("<plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>my</string>{id}</dict></plist>")).unwrap();
        };
        let runs = Runs::default();
        say(first);
        let pid = w.start(&runs, "0a1b", "My.app", &[]);
        let says = || {
            let p = proc_of(pid, &|p| runs.mine("0a1b", p)).unwrap();
            own(&p, &w.wt, &copies(&w.state, "0a1b"), &runs.ids("0a1b", &p, &told_id(pid)), &|id| id == "com.example.used")
        };
        assert_eq!(says(), is, "{first:?}");
        say(then);
        assert_eq!(says(), is, "{first:?}, then {then:?}");
        assert_eq!(runs.end("0a1b"), End::Gone);
    }
}

#[test]
fn a_program_started_again_finds_its_data_and_the_next_start_of_the_app_clears_it() {
    let w = Work::new();
    fs::write(w.wt.join("a.py"), "import os, time\nd = os.environ['CFFIXED_USER_HOME'] + '/Library/Application Support/n'\nn = len(os.listdir(d)) if os.path.exists(d) else 0\nos.makedirs(f'{d}/{n}')\nprint('seen', n, flush=True)\ntime.sleep(60)\n").unwrap();
    let runs = Runs::default();
    for n in 0..2 {
        w.start(&runs, "0a1b", "python3", &["a.py"]);
        until(10.0, "it looks", || w.log().contains(&format!("seen {n}")));
    }
    assert!(homes(&w.state).join("0a1b").exists());
    assert_eq!(runs.end("0a1b"), End::Gone);
    fs::create_dir_all(notes(&w.state)).unwrap();
    fs::create_dir(homes(&w.state).join("0a1c")).unwrap();
    let note = notes(&w.state).join("0a1c-000000000000");
    fs::write(&note, format!("1 {}", ax::started(1).unwrap_or(0))).unwrap();   // of another app that runs, if this one may ask for it
    let other = ax::started(1).is_some();
    sweep(&w.state);
    assert_eq!((homes(&w.state).join("0a1b").exists(), homes(&w.state).join("0a1c").exists()), (false, other));
    let _ = fs::remove_file(note);
}

#[test]
fn a_jobs_data_folder_that_is_a_link_is_refused() {
    let w = Work::new();
    fs::create_dir_all(homes(&w.state)).unwrap();
    std::os::unix::fs::symlink(&w.wt, homes(&w.state).join("0a1b")).unwrap();
    assert!(home(&w.state, "0a1b").is_err(), "a link there would lead the program's data anywhere");
    fs::create_dir(homes(&w.state).join("0a1c")).unwrap();
    assert_eq!(home(&w.state, "0a1c").unwrap(), homes(&w.state).join("0a1c"));   // a folder made before is used again
}

/// An app bundle `B.app` in the worktree, whose program waits, with an Info.plist that holds `extra` (plist text). `contents`: how
/// its Contents folder is spelled. Its path.
fn bundle(w: &Work, contents: &str, extra: &str) -> PathBuf {
    let app = w.wt.join("B.app");
    let _ = fs::remove_dir_all(&app);
    fs::create_dir_all(app.join(contents).join("MacOS")).unwrap();
    let waits = w.dir.join("waits");   // made once for all the bundles of a test
    if !waits.exists() {
        fs::rename(w.waits("waits"), &waits).unwrap();
    }
    fs::copy(&waits, app.join(contents).join("MacOS/b")).unwrap();
    fs::write(app.join(contents).join("Info.plist"), plist("b", extra)).unwrap();
    app
}

fn plist(program: &str, extra: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>{program}</string>\
             <key>CFBundleIdentifier</key><string>test.kept.{program}</string>{extra}</dict></plist>")
}

#[track_caller]
fn kept_refused(w: &Work, what: &str) {
    let e = w.plan("B.app", &[]).expect_err(what);
    assert!(e.contains(what) && e.contains("which the system would keep"), "{what}: {e}");
}

#[test]
fn a_part_the_system_keeps_is_found_however_its_folders_are_spelled() {
    let w = Work::new();
    for (contents, part) in [("Contents", "PlugIns"), ("Contents", "plugins"), ("contents", "PlugIns"), ("CONTENTS", "Library/loginitems")] {
        let app = bundle(&w, contents, "");
        assert!(w.plan("B.app", &[]).is_ok(), "{contents}: a plain app plans");
        fs::create_dir_all(app.join(contents).join(part)).unwrap();
        fs::write(app.join(contents).join(part).join("readme"), "").unwrap();   // a plug-in folder may hold plain libraries only
        kept_refused(&w, &format!("Contents/{}", if part.ends_with("PlugIns") || part == "plugins" { "PlugIns" } else { "Library/LoginItems" }));
    }
}

#[test]
fn a_plug_in_folder_of_plain_libraries_as_qt_has_is_no_such_part() {
    let w = Work::new();
    // macdeployqt: Contents/PlugIns/<kind>/<lib>.dylib, which only the app itself loads
    let qt = |extra: &str| {
        let app = bundle(&w, "Contents", "");
        let platforms = app.join("Contents/PlugIns/platforms");
        fs::create_dir_all(&platforms).unwrap();
        fs::copy(w.dir.join("waits"), platforms.join("libqcocoa.dylib")).unwrap();   // a Mach-O file
        fs::copy(w.dir.join("waits"), app.join("Contents/PlugIns/libpy.so")).unwrap();
        if !extra.is_empty() {
            let at = app.join("Contents/PlugIns").join(extra);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            if extra.ends_with(".dylib") { fs::write(&at, "not a library").unwrap() } else { fs::create_dir_all(&at).unwrap() }
        }
    };
    qt("");
    assert!(w.plan("B.app", &[]).is_ok(), "{:?}", w.plan("B.app", &[]));
    // the same with a bundle in it, of any kind, or a file that is no library
    for extra in ["X.appex", "platforms/x.bundle", "styles/s.plugin", "H.app", "H.xpc", "platforms/fake.dylib", "styles/odd/Contents"] {
        qt(extra);
        kept_refused(&w, "Contents/PlugIns");
    }
    let app = bundle(&w, "Contents", "");
    fs::create_dir_all(app.join("Contents/Extensions")).unwrap();
    fs::write(app.join("Contents/Extensions/readme.txt"), "").unwrap();
    kept_refused(&w, "Contents/Extensions");
}

#[test]
fn a_part_the_system_keeps_is_found_at_any_depth_and_in_what_each_info_plist_declares() {
    let w = Work::new();
    // a folder of that kind in a bundle inside, an extension anywhere, a link that leads out of the bundle
    for part in ["Contents/Frameworks/H.app/Contents/Library/LoginItems", "Contents/Frameworks/K.framework/Versions/A/Contents/PlugIns/x.bundle",
                 "Contents/Resources/X.appex", "Contents/Resources/q.qlgenerator", "Contents/Library/Spotlight", "Contents/Extensions/E.plugin"] {
        let app = bundle(&w, "Contents", "");
        fs::create_dir_all(app.join(part)).unwrap();
        kept_refused(&w, part.rsplit('/').next().unwrap());
    }
    let app = bundle(&w, "Contents", "");
    std::os::unix::fs::symlink(&w.dir, app.join("Contents/Resources")).unwrap();
    kept_refused(&w, "Contents/Resources");
    // what lets the system open the app later, outside the job: in its own Info.plist, or in a helper's inside it
    for key in ["CFBundleURLTypes", "CFBundleDocumentTypes", "UTExportedTypeDeclarations", "NSServices", "SMPrivilegedExecutables",
                "SMAuthorizedClients", "NSExtension", "EXAppExtensionAttributes"] {
        bundle(&w, "Contents", &format!("<key>{key}</key><array/>"));
        kept_refused(&w, key);
        let app = bundle(&w, "Contents", "");
        let helper = app.join("Contents/Frameworks/H.xpc/Contents");
        fs::create_dir_all(&helper).unwrap();
        fs::write(helper.join("Info.plist"), plist("h", &format!("<key>{key}</key><dict/>"))).unwrap();
        kept_refused(&w, key);
    }
    let helper = bundle(&w, "Contents", "").join("Contents/Frameworks/H.app/Contents");
    fs::create_dir_all(&helper).unwrap();
    fs::write(helper.join("Info.plist"), plist("h", "<key>LSUIElement</key><true/>")).unwrap();
    assert!(w.plan("B.app", &[]).is_ok(), "a helper without a Dock icon, as Electron has, is no such part");
    fs::write(helper.join("Info.plist"), plist("h", "<key>LSBackgroundOnly</key><true/>")).unwrap();
    kept_refused(&w, "LSBackgroundOnly");
    fs::write(helper.join("Info.plist"), "not a plist").unwrap();
    kept_refused(&w, "an Info.plist that could not be read");
    // a framework's own links stay in it
    let app = bundle(&w, "Contents", "");
    let fw = app.join("Contents/Frameworks/K.framework");
    fs::create_dir_all(fw.join("Versions/A/Resources")).unwrap();
    std::os::unix::fs::symlink("A", fw.join("Versions/Current")).unwrap();
    std::os::unix::fs::symlink("Versions/Current/Resources", fw.join("Resources")).unwrap();
    fs::write(fw.join("Versions/A/Resources/Info.plist"), plist("k", "")).unwrap();
    assert!(w.plan("B.app", &[]).is_ok(), "{:?}", w.plan("B.app", &[]));
    assert!(w.plan("B.app/Contents/MacOS/b", &[]).is_ok());
}

#[test]
fn a_link_in_a_bundle_is_refused_but_for_a_frameworks_own() {
    let w = Work::new();
    // an Info.plist that is a link, to a file in the bundle that declares a URL scheme
    let app = bundle(&w, "Contents", "");
    let helper = app.join("Contents/Frameworks/H.xpc/Contents");
    fs::create_dir_all(&helper).unwrap();
    fs::create_dir_all(app.join("Contents/Resources")).unwrap();
    fs::write(app.join("Contents/Resources/decl.plist"), plist("h", "<key>CFBundleURLTypes</key><array/>")).unwrap();
    std::os::unix::fs::symlink("../../../Resources/decl.plist", helper.join("Info.plist")).unwrap();
    kept_refused(&w, "H.xpc/Contents/Info.plist");
    // a link on the way to a kept folder: Contents/Library leads to a folder in the bundle that holds LoginItems
    let app = bundle(&w, "Contents", "");
    fs::create_dir_all(app.join("Contents/Resources/lib/LoginItems")).unwrap();
    std::os::unix::fs::symlink("Resources/lib", app.join("Contents/Library")).unwrap();
    kept_refused(&w, "Contents/Library");
    // a framework's own links stay in it and are no such part
    let app = bundle(&w, "Contents", "");
    let fw = app.join("Contents/Frameworks/K.framework");
    fs::create_dir_all(fw.join("Versions/A/Resources")).unwrap();
    fs::write(fw.join("Versions/A/K"), "").unwrap();
    std::os::unix::fs::symlink("A", fw.join("Versions/Current")).unwrap();
    std::os::unix::fs::symlink("Versions/Current/Resources", fw.join("Resources")).unwrap();
    std::os::unix::fs::symlink("Versions/Current/K", fw.join("K")).unwrap();
    assert!(w.plan("B.app", &[]).is_ok(), "{:?}", w.plan("B.app", &[]));
    std::os::unix::fs::symlink("Versions/Current/../../../..", fw.join("Up")).unwrap();
    kept_refused(&w, "K.framework/Up");
}

#[test]
fn a_name_the_disk_folds_to_another_is_no_way_around() {
    let w = Work::new();
    // APFS folds case by Unicode: ſ (U+017F) is s, K (U+212A) is k
    for (part, said) in [("Contents/Exten\u{17f}ions/E.xpc", "Contents/Extensions"), ("Contents/Library/LoginItem\u{17f}", "Contents/Library/LoginItems"),
                         ("Contents/Resources/X.\u{212a}ext", "X.\u{212a}ext")] {
        let app = bundle(&w, "Contents", "");
        fs::create_dir_all(app.join(part)).unwrap();
        kept_refused(&w, said);
    }
    let app = bundle(&w, "Contents", "");
    fs::create_dir_all(app.join("Contents/Resources/caf\u{e9}.lproj")).unwrap();
    assert!(w.plan("B.app", &[]).is_ok(), "a letter that folds to no plain one is fine");
}

#[test]
fn an_app_bundle_runs_from_a_checked_copy_that_goes_with_its_end() {
    let w = Work::new();
    let app = bundle(&w, "Contents", "");
    let runs = Runs::default();
    let pid = w.start(&runs, "0a1b", "B.app", &[]);
    let copies = w.copies("0a1b");
    assert_eq!(copies.len(), 1, "one copy, named by the start's mark: {copies:?}");
    let ran = proc_of(pid, &|p| runs.mine("0a1b", p)).unwrap().program.unwrap();
    assert_eq!(ran, copies[0].join("B.app/Contents/MacOS/b"), "the copy runs, not the worktree's bundle");
    // what the agent adds to the worktree now is not in what runs
    fs::create_dir_all(app.join("Contents/PlugIns/X.appex")).unwrap();
    assert!(!copies[0].join("B.app/Contents/PlugIns").exists());
    assert_eq!(runs.end("0a1b"), End::Gone);
    assert!(w.copies("0a1b").is_empty() && w.notes() == 0, "{:?}", w.copies("0a1b"));

}

#[test]
fn a_program_planned_in_a_bundle_never_runs_from_the_worktree() {
    let w = Work::new();
    let app = bundle(&w, "Contents", "");
    let p = w.plan("B.app", &[]).unwrap();
    // after the check the agent makes Contents a link to a folder of the same shape: the disk finds no bundle there any more
    fs::rename(app.join("Contents"), w.wt.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(w.wt.join("elsewhere"), app.join("Contents")).unwrap();
    let runs = Runs::default();
    let e = runs.start("0a1b", p, &Disk, |p| start(w.job("0a1b"), p)).err().expect("it ran from the worktree");
    assert!(e.contains("changed since it was checked"), "{e}");
    assert!(w.copies("0a1b").is_empty() && w.notes() == 0);
}

#[test]
fn a_start_runs_what_plan_saw_or_nothing() {
    let w = Work::new();
    bundle(&w, "Contents", "");
    let runs = Runs::default();
    let p = w.plan("B.app", &[]).unwrap();
    assert_eq!(p.bundle, Some(w.wt.join("B.app")));
    // a plan that names another bundle, or none where there is one
    for p in [Plan { bundle: Some(w.wt.clone()), ..p.clone() }, Plan { bundle: Some(w.dir.join("B.app")), ..p.clone() }, Plan { bundle: None, ..p }] {
        let e = runs.start("0a1b", p, &Disk, |p| start(w.job("0a1b"), p)).err().expect("it started");
        assert!(e.contains("changed since it was checked"), "{e}");
    }
    assert!(w.copies("0a1b").is_empty() && w.notes() == 0);
}

#[test]
fn a_copy_counts_only_when_the_disk_finds_the_same_bundle_in_it_with_no_link_on_the_way() {
    let w = Work::new();
    let copy = w.dir.join("copy");
    let fresh = |f: &dyn Fn(&Path)| {
        let _ = fs::remove_dir_all(&copy);
        fs::create_dir(&copy).unwrap();
        assert!(Command::new("/bin/cp").arg("-R").arg(bundle(&w, "Contents", "")).arg(&copy).status().unwrap().success());
        f(&copy.join("B.app"));
        checked_copy(&copy.join("B.app"), Path::new("Contents/MacOS/b"), &copy)
    };
    assert_eq!(fresh(&|_| ()), Ok(copy.join("B.app/Contents/MacOS/b")));
    // a link on the way to the program: Contents, or MacOS, is a link to a folder in the copy
    for step in ["Contents", "Contents/MacOS"] {
        assert_eq!(fresh(&|app| {
            fs::rename(app.join(step), copy.join("moved")).unwrap();
            std::os::unix::fs::symlink(copy.join("moved"), app.join(step)).unwrap();
        }), Err(None), "{step}");
        let _ = fs::remove_dir_all(copy.join("moved"));
    }
    assert_eq!(fresh(&|app| fs::rename(app.join("Contents"), app.join("Other")).unwrap()), Err(None), "no bundle in the copy");
    assert_eq!(fresh(&|app| fs::create_dir_all(app.join("Contents/Library/LoginItems")).unwrap()), Err(Some("B.app/Contents/Library/LoginItems".into())));
    assert_eq!(checked_copy(&copy.join("B.app"), Path::new("../../waits"), &copy), Err(None), "a path out of the copy");
}

#[test]
fn a_program_or_script_swapped_for_a_way_into_a_bundle_after_plan_does_not_start() {
    let w = Work::new();
    let app = bundle(&w, "Contents", "");
    fs::create_dir_all(app.join("Contents/Resources")).unwrap();
    fs::write(app.join("Contents/Resources/a.py"), "import time\ntime.sleep(60)\n").unwrap();
    fs::create_dir(w.wt.join("bin")).unwrap();
    fs::copy(w.dir.join("waits"), w.wt.join("bin/b")).unwrap();
    fs::write(w.wt.join("run.sh"), "#!/bin/sh\nsleep 60\n").unwrap();
    fs::set_permissions(w.wt.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(w.wt.join("a.py"), "import time\ntime.sleep(60)\n").unwrap();
    let runs = Runs::default();
    let swapped = |program: &str, args: &[&str], at: &str, to: PathBuf| {
        let p = w.plan(program, args).unwrap();
        let at = w.wt.join(at);
        if at.is_dir() { fs::remove_dir_all(&at).unwrap() } else { fs::remove_file(&at).unwrap() }
        std::os::unix::fs::symlink(to, &at).unwrap();
        let e = runs.start("0a1b", p, &Disk, |p| start(w.job("0a1b"), p)).err().unwrap_or_else(|| panic!("{program}: it started"));
        assert!(e.contains("changed since it was checked"), "{program}: {e}");
        fs::remove_file(&at).unwrap();
    };
    // the program file, and a folder on its way, now lead into the bundle's Contents/MacOS
    swapped("bin/b", &[], "bin/b", app.join("Contents/MacOS/b"));
    fs::copy(w.dir.join("waits"), w.wt.join("bin/b")).unwrap();
    swapped("bin/b", &[], "bin", app.join("Contents/MacOS"));
    // a script that runs by its #! line
    swapped("run.sh", &[], "run.sh", app.join("Contents/MacOS/b"));
    // what an interpreter runs now lies in the bundle
    swapped("python3", &["a.py"], "a.py", app.join("Contents/Resources/a.py"));
    assert!(w.copies("0a1b").is_empty() && w.notes() == 0);
}

#[test]
fn a_native_program_runs_from_a_copy_and_a_script_by_its_interpreter() {
    let w = Work::new();
    fs::write(w.wt.join("run.sh"), "#!/bin/sh\nsleep 60\n").unwrap();
    fs::set_permissions(w.wt.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    w.waits("bare");
    let runs = Runs::default();
    let pid = w.start(&runs, "0a1b", "bare", &[]);
    let copies = w.copies("0a1b");
    assert_eq!(proc_of(pid, &|_| true).unwrap().program, Some(copies[0].join("bare")));
    let pid = w.start(&runs, "0a1c", "run.sh", &[]);
    let shell = proc_of(pid, &|_| true).unwrap().program.unwrap();
    assert!(!shell.starts_with(&w.wt) && !shell.starts_with(&w.state), "its interpreter runs, from where it is: {shell:?}");
    assert!(w.copies("0a1c").is_empty(), "a script is read where it is");
    fs::write(w.wt.join("text"), "plain text\n").unwrap();
    fs::set_permissions(w.wt.join("text"), fs::Permissions::from_mode(0o755)).unwrap();
    let e = runs.start("0a1d", w.plan("text", &[]).unwrap(), &Disk, |p| start(w.job("0a1d"), p)).err().expect("it started");
    assert!(e.contains("names its interpreter"), "{e}");
    fs::write(w.wt.join("text"), format!("#!{}\n", w.wt.join("bare").display())).unwrap();
    let e = runs.start("0a1d", w.plan("text", &[]).unwrap(), &Disk, |p| start(w.job("0a1d"), p)).err().expect("it started");
    assert!(e.contains("may write"), "an interpreter of the worktree: {e}");
    assert_eq!(runs.end_every(), End::Gone);
    assert!(w.copies("0a1b").is_empty());
}

#[test]
fn a_script_starts_only_by_a_checked_interpreter_with_no_more_than_its_plain_options() {
    let w = Work::new();
    let tmp = Path::new("/private/tmp").join(format!("practorum-test-{}", std::process::id()));
    fs::create_dir_all(&tmp).unwrap();
    fs::copy("/bin/sh", tmp.join("sh")).unwrap();
    struct Gone(PathBuf);
    impl Drop for Gone { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
    let _gone = Gone(tmp.clone());
    fs::copy("/bin/sh", w.state.join("sh")).unwrap_or_else(|_| { fs::create_dir_all(&w.state).unwrap(); fs::copy("/bin/sh", w.state.join("sh")).unwrap() });
    let script = |line: &str| -> Result<(), String> {
        let runs = Runs::default();
        fs::write(w.wt.join("s"), format!("#!{line}\nsleep 60\n")).unwrap();
        fs::set_permissions(w.wt.join("s"), fs::Permissions::from_mode(0o755)).unwrap();
        let r = runs.start("0a1b", w.plan("s", &[]).unwrap(), &Disk, |p| start(w.job("0a1b"), p)).map(|_| ());
        runs.end("0a1b");
        r
    };
    // what the arguments of an interpreter could start
    for line in ["/usr/bin/env /bin/sh", "/usr/bin/env -S sh -c id", "/usr/bin/env FOO=1 sh", "/usr/bin/env sh x", "/bin/sh -c id",
                 "/usr/bin/python3 -c print(1)", "/usr/bin/env"] {
        let e = script(line).expect_err(line);
        assert!(e.contains("#!"), "{line}: {e}");
    }
    // an interpreter where a sandboxed command may write: a temp folder, the app's state
    for at in [tmp.join("sh"), w.state.join("sh")] {
        let e = script(&at.display().to_string()).expect_err(&at.display().to_string());
        assert!(e.contains("may write"), "{at:?}: {e}");
    }
    // and one in a folder that the user's sandbox settings let commands write; settings not valid refuse all
    let theirs = w.dir.join("theirs");
    fs::create_dir_all(&theirs).unwrap();
    fs::copy("/bin/sh", theirs.join("sh")).unwrap();
    let line = theirs.join("sh").display().to_string();
    fs::write(w.state.join("sandbox.json"), serde_json::json!({"writable": [theirs]}).to_string()).unwrap();
    assert!(script(&line).unwrap_err().contains("may write"));
    fs::write(w.state.join("sandbox.json"), "{").unwrap();
    assert!(script("/bin/sh").unwrap_err().contains("not valid"));
    fs::remove_file(w.state.join("sandbox.json")).unwrap();
    for line in ["/bin/sh", "/usr/bin/env sh", "/bin/sh"] {
        script(line).unwrap_or_else(|e| panic!("{line}: {e}"));
    }
    // python ends at once on this script; what counts is that the line was taken
    if let Err(e) = script("/usr/bin/python3 -I -u") {
        assert!(!e.contains("#!") && !e.contains("may write"), "{e}");
    }
}

#[test]
fn what_runs_a_script_by_an_interpreters_link_is_the_file_checked_not_the_link() {
    let w = Work::new();
    fs::create_dir_all(w.wt.join("venv/bin")).unwrap();
    std::os::unix::fs::symlink("/usr/bin/python3", w.wt.join("venv/bin/python")).unwrap();
    fs::write(w.wt.join("app.py"), "").unwrap();
    let plan = w.plan("venv/bin/python", &["app.py"]).unwrap();
    let head = what_runs(&plan, &w.wt.canonicalize().unwrap(), &w.dir.join("copy"), &w.state).unwrap();
    // the agent swaps the link between the check and the start: what starts is still the file that was checked
    fs::remove_file(w.wt.join("venv/bin/python")).unwrap();
    std::os::unix::fs::symlink("/bin/sh", w.wt.join("venv/bin/python")).unwrap();
    assert_eq!(head, [PathBuf::from("/usr/bin/python3")]);
    // a venv's packages are found by the path it was started by: a Python that cannot be told that path is refused
    fs::remove_file(w.wt.join("venv/bin/python")).unwrap();
    std::os::unix::fs::symlink("/usr/bin/python3", w.wt.join("venv/bin/python")).unwrap();
    fs::write(w.wt.join("venv/pyvenv.cfg"), "home = /usr/bin\nversion = 3.9.6\n").unwrap();
    let e = what_runs(&w.plan("venv/bin/python", &["app.py"]).unwrap(), &w.wt.canonicalize().unwrap(), &w.dir.join("copy"), &w.state).unwrap_err();
    assert!(e.contains("3.10"), "{e}");
}

#[test]
fn a_venv_in_the_worktree_still_finds_its_packages() {
    let w = Work::new();
    let py = Command::new("python3").args(["-c", "import sys; print(sys.executable)"]).output().unwrap();
    let py = PathBuf::from(String::from_utf8(py.stdout).unwrap().trim()).canonicalize().unwrap();
    if interpreter_refused(&py, &writable(&w.state, &w.wt).unwrap()).is_some() {
        return println!("skipped: {py:?} may not run a script");
    }
    assert!(Command::new(&py).args(["-m", "venv", "--without-pip"]).arg(w.wt.join("venv")).status().unwrap().success());
    let site = Command::new(w.wt.join("venv/bin/python")).args(["-c", "import site; print(site.getsitepackages()[0])"]).output().unwrap();
    fs::write(Path::new(String::from_utf8(site.stdout).unwrap().trim()).join("mine_mod.py"), "").unwrap();
    // it ends at once, and so fails to start, unless it finds its package
    fs::write(w.wt.join("app.py"), "import mine_mod, time\ntime.sleep(60)\n").unwrap();
    let runs = Runs::default();
    runs.start("0a1b", w.plan("venv/bin/python", &["app.py"]).unwrap(), &Disk, |p| start(w.job("0a1b"), p))
        .unwrap_or_else(|e| panic!("{e}: {}", w.log()));
    assert_eq!(runs.end("0a1b"), End::Gone);
}

#[test]
fn an_interpreter_counts_only_from_where_no_sandboxed_command_writes_and_not_from_a_bundle() {
    let w = Work::new();
    let app = w.dir.join("I.app/Contents/MacOS");
    fs::create_dir_all(&app).unwrap();
    fs::copy("/bin/sh", app.join("sh")).unwrap();
    let run = w.dir.join("repo/.practorum/run-1");
    fs::create_dir_all(&run).unwrap();
    fs::copy("/bin/sh", run.join("sh")).unwrap();
    let roots = writable(&w.state, &w.wt).unwrap();
    // the bundle and the other run's folder are where no root is: refused for what they are
    assert!(interpreter_refused(&app.join("sh").canonicalize().unwrap(), &[]).unwrap().contains("bundle"));
    assert!(interpreter_refused(&run.join("sh").canonicalize().unwrap(), &[]).unwrap().contains("may write"));
    // each root of the sandbox, also by another spelling of it
    for p in [w.wt.join("x"), w.state.join("x"), "/private/var/folders/x".into(), "/tmp/x".into(), "/PRIVATE/TMP/x".into()] {
        assert!(interpreter_refused(&p, &roots).is_some_and(|why| why.contains("may write")), "{p:?}");
    }
    let mut fine = vec![PathBuf::from("/usr/bin/python3"), "/bin/sh".into()];
    fine.extend(fs::read_dir("/opt/homebrew/bin").into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.ends_with("python3") || p.ends_with("node")));
    for p in fine {
        let p = p.canonicalize().unwrap();
        assert_eq!(interpreter_refused(&p, &roots), None, "{p:?}");
    }
}

#[test]
fn the_folders_an_interpreter_may_not_be_in_are_those_the_sandbox_lets_commands_write() {
    let py = include_str!("../../../../../../practorum/sandbox.py");
    assert!(py.contains(r#"folders = ["/tmp", "/private/tmp", "/dev"]"#));
    // each worktree's own caches in the state folder, its own temp and cache folders in /private/var/folders
    assert!(py.contains(r#"return state_dir() / "caches""#) && py.contains(r#"folders += [cache, *users]"#));
    assert!(py.contains(r#"for w in ("DARWIN_USER_TEMP_DIR", "DARWIN_USER_CACHE_DIR")"#));
    assert!(py.contains(r#"p = state_dir() / "sandbox.json""#) && py.contains(r#""writable": [f for f in map(_as_saved, data.get("writable") or []) if f]"#));
}

#[test]
fn copies_that_no_start_holds_any_more_go_at_the_next_start() {
    let w = Work::new();
    bundle(&w, "Contents", "");
    let left = w.state.join("desk-built/0a1z/0a1z-aabbccddeeff/X.app");   // its app was killed: no note
    fs::create_dir_all(&left).unwrap();
    let runs = Runs::default();
    w.start(&runs, "0a1b", "B.app", &[]);
    assert!(!left.exists() && !w.state.join("desk-built/0a1z").exists());
    let held = w.copies("0a1b");
    assert_eq!(held.len(), 1);
    w.start(&runs, "0a1c", "B.app", &[]);
    assert!(held[0].exists(), "one that a start holds stays");
    assert_eq!(runs.end_every(), End::Gone);
    assert!(w.copies("0a1b").is_empty() && w.copies("0a1c").is_empty());
}

#[test]
fn a_part_added_after_plan_is_refused_at_the_start() {
    let w = Work::new();
    let app = bundle(&w, "Contents", "");
    let p = w.plan("B.app", &[]).unwrap();
    fs::create_dir_all(app.join("Contents/PlugIns/X.appex")).unwrap();   // the agent, between the check and the start
    let runs = Runs::default();
    let e = runs.start("0a1b", p, &Disk, |p| start(w.job("0a1b"), p)).err().expect("it started");
    assert!(e.contains("Contents/PlugIns") && e.contains("which the system would keep"), "{e}");
    assert!(w.copies("0a1b").is_empty() && w.notes() == 0, "a refused copy leaves nothing: {:?}", w.copies("0a1b"));
}

#[test]
fn the_library_that_plan_keeps_out_is_the_one_of_the_account() {
    // the account record, read from outside the code: a $HOME-based library() would not be held to it
    let id = Command::new("/usr/bin/id").arg("-P").output().unwrap();
    let home = PathBuf::from(String::from_utf8(id.stdout).unwrap().trim_end().split(':').nth(8).unwrap());
    assert_eq!(Disk.library(), home.join("Library").canonicalize().ok());
}

#[test]
fn an_interpreter_is_own_by_the_script_it_runs() {
    let w = Work::new();
    fs::write(w.wt.join("a.py"), "import time\ntime.sleep(60)\n").unwrap();
    let runs = Runs::default();
    let pid = w.start(&runs, "0a1b", "python3", &["a.py"]);
    let is = || proc_of(pid, &|p| runs.mine("0a1b", p)).unwrap();
    until(5.0, "the interpreter runs", || is().script.is_some());   // it may become another program first
    assert_eq!(is().script, Some(w.wt.join("a.py")));
    assert_eq!(own(&is(), &w.wt, &copies(&w.state, "0a1b"), &Ids::new(None, "org.python.python"), &|_| false), Own::IdNotKnown);
    assert_eq!(runs.end("0a1b"), End::Gone);
}

#[test]
fn after_a_killed_helper_all_still_ends_by_the_job_or_at_the_next_start_of_the_app() {
    let w = Work::new();
    w.waits("waits");
    let kill = |p: &Plan| {
        let helper = Command::new("/usr/bin/pgrep").arg("-f").arg(format!("desk_start.py --worktree {} ", w.wt.display())).output().unwrap().stdout;
        for pid in String::from_utf8(helper).unwrap().lines() {
            unsafe { libc::kill(pid.parse().unwrap(), libc::SIGKILL) };
        }
        assert!(p.program.starts_with(&w.wt));
    };
    let runs = Runs::default();
    let pid = w.start(&runs, "0a1b", "waits", &[]);
    kill(&w.plan("waits", &[]).unwrap());
    assert_eq!(runs.end("0a1b"), End::Gone);
    assert!(!runs_now(pid) && w.notes() == 0);
    // the note of an app that is gone: pid 1 never began then
    let p = start(w.job("0a1c"), &w.plan("waits", &[]).unwrap()).unwrap_or_else(|e| panic!("{e}"));
    let pid = p.pid();
    std::mem::forget(p);
    kill(&w.plan("waits", &[]).unwrap());
    assert!(runs_now(pid));
    let note = fs::read_dir(notes(&w.state)).unwrap().flatten().find(|e| e.file_type().is_ok_and(|t| t.is_file())).unwrap().path();
    let me = fs::read_to_string(&note).unwrap();
    fs::write(&note, format!("{} {}", 1, ax::started(1).unwrap_or(0))).unwrap();   // another app that runs: not touched
    sweep(&w.state);
    assert_eq!((runs_now(pid), w.notes()), (ax::started(1).is_some(), usize::from(ax::started(1).is_some())));
    fs::write(&note, me).unwrap();
    sweep(&w.state);
    assert!(!runs_now(pid) && w.notes() == 0);
}

#[test]
fn what_does_not_start_says_why_and_leaves_no_note() {
    let w = Work::new();
    let file = w.waits("waits");
    let say = |f: For| start(f, &w.plan("waits", &[]).unwrap()).err().unwrap();
    for (hides, why) in [(Some(true), "hides a secret"), (None, "not known whether")] {
        let e = say(For { hides, ..w.job("0a1b") });
        assert!(e.contains(why), "{e}");
    }
    assert!(say(w.job("A B")).contains("no plain id"));
    fs::write(&file, "#!/usr/bin/false\n").unwrap();
    let e = say(w.job("0a1b"));
    assert!(e.contains("ended at once, with code 1"), "{e}");
    assert_eq!(w.notes(), 0);
}

#[test]
fn a_worktree_that_was_replaced_by_a_link_starts_nothing() {
    let w = Work::new();
    let run = w.dir.join("p/.practorum/run-1");
    fs::create_dir_all(&run).unwrap();
    std::os::unix::fs::symlink(&w.wt, run.join("wt")).unwrap();
    w.waits("waits");
    let wt = run.join("wt");
    let e = start(For { worktree: &wt, ..w.job("0a1b") }, &w.plan("waits", &[]).unwrap()).err().unwrap();
    assert!(e.contains("moved or replaced by a link"), "{e}");
    assert_eq!(w.notes(), 0);
}

#[test]
fn the_disk_reads_an_app_folder_in_both_forms_and_waits_for_nobody() {
    let w = Work::new();
    let app = w.wt.join("My.app/Contents");
    fs::create_dir_all(app.join("MacOS")).unwrap();
    w.waits("My.app/Contents/MacOS/my");
    let plist = app.join("Info.plist");
    fs::write(&plist, "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>my</string></dict></plist>").unwrap();
    let real = || w.plan("My.app", &[]).map(|p| p.program);
    assert_eq!(real(), Ok(app.join("MacOS/my")));
    assert!(Command::new("/usr/bin/plutil").args(["-convert", "binary1"]).arg(&plist).status().unwrap().success());
    assert_eq!(real(), Ok(app.join("MacOS/my")));
    let id = || Disk.id_of(&w.wt.join("My.app"));
    assert_eq!(id(), None);
    fs::write(&plist, "<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>com.example.my</string></dict></plist>").unwrap();
    assert_eq!(id().as_deref(), Some("com.example.my"));
    for bad in ["", "not a plist", "<plist version=\"1.0\"><array/></plist>", "<plist version=\"1.0\"><dict><key>CFBundleExecutable</key><array/></dict></plist>"] {
        fs::write(&plist, bad).unwrap();
        assert!(real().unwrap_err().contains("names no program file"), "{bad}");
    }
    fs::remove_file(&plist).unwrap();
    assert!(Command::new("/usr/bin/mkfifo").arg(&plist).status().unwrap().success());
    assert!(real().is_err());
    fs::remove_file(&plist).unwrap();
    fs::write(&plist, "<plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>my</string></dict></plist>").unwrap();
    // a link on the way, and the same folder by it
    std::os::unix::fs::symlink(&w.dir, w.wt.join("out")).unwrap();
    assert!(w.plan("out/wt/My.app/Contents/MacOS/my", &[]).is_ok(), "it leads back into the worktree");
    fs::write(w.dir.join("outside"), "").unwrap();
    assert!(w.plan("out/outside", &[]).unwrap_err().contains("is not in the worktree"));
}

/// Not a test of its own: the app of the next one, which is killed.
#[test]
fn plays_the_app_that_is_killed() {
    let Some(dir) = std::env::var_os("PRACTORUM_TEST_APP") else { return };
    let w = std::mem::ManuallyDrop::new(Work::at(dir.into()));
    let runs = Runs::default();
    let pid = w.start(&runs, "0a1b", "waits", &[]);
    fs::write(w.dir.join("pid.tmp"), pid.to_string()).unwrap();
    fs::rename(w.dir.join("pid.tmp"), w.dir.join("pid")).unwrap();
    sleep(Duration::from_secs(60));
}

#[test]
fn when_the_app_is_killed_all_ends_within_two_seconds() {
    let w = Work::new();
    w.waits("waits");
    let mut app = Command::new(std::env::current_exe().unwrap()).args(["--exact", "desk::mac::built::tests::plays_the_app_that_is_killed"])
        .env("PRACTORUM_TEST_APP", &w.dir).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    until(20.0, "it starts", || w.dir.join("pid").exists());
    let pid: i32 = fs::read_to_string(w.dir.join("pid")).unwrap().parse().unwrap();
    assert!(runs_now(pid));
    app.kill().unwrap();
    app.wait().unwrap();
    until(2.0, "it lives on", || !runs_now(pid));
    assert_eq!(w.notes(), 1, "the note goes at the next start");
    sweep(&w.state);
    assert_eq!(w.notes(), 0);
}

// ---------- live ----------

/// A worktree with the programs of tests-live; None: not asked for here. One at a time: they look at the same screen.
fn live() -> Option<(Work, std::sync::MutexGuard<'static, ()>)> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if !std::env::var("PRACTORUM_LIVE_DESK").is_ok_and(|v| v == "1") {
        return None;
    }
    let alone = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let w = Work::new();
    fs::remove_dir(&w.wt).unwrap();
    assert!(Command::new("/bin/cp").arg("-R").arg(std::env::var_os("PRACTORUM_BUILT").unwrap()).arg(&w.wt).status().unwrap().success());
    // an id of its own: the system may know the app in the folder it was copied from, and that one is an installed app
    let app = w.wt.join("Desk Test.app");
    let id = format!("test.desk.copy{}", w.dir.file_name().unwrap().to_string_lossy());
    assert!(Command::new("/usr/bin/plutil").args(["-replace", "CFBundleIdentifier", "-string", &id]).arg(app.join("Contents/Info.plist")).status().unwrap().success());
    assert!(Command::new("/usr/bin/codesign").args(["-s", "-", "-f"]).arg(&app).status().unwrap().success());
    Some((w, alone))
}

fn python() -> String {
    std::env::var("PRACTORUM_PYTHON").unwrap()
}

/// The process of a window that `is` accepts.
fn window_of(limit: f64, is: impl Fn(i32) -> bool) -> Option<i32> {
    let t = Instant::now();
    loop {
        let found = ax::windows().iter().find(|w| w.layer == 0 && is(w.pid)).map(|w| w.pid);
        if found.is_some() || t.elapsed().as_secs_f64() > limit {
            return found;
        }
        sleep(Duration::from_millis(100));
    }
}

fn ours(runs: &Runs, job: &str) -> Vec<i32> {
    ax::pids().into_iter().filter(|p| runs.mine(job, *p)).collect()
}

#[track_caller]
fn all_end(runs: &Runs, job: &str, name: &str) {
    let (were, t) = (ours(runs, job), Instant::now());
    assert_eq!(runs.end(job), End::Gone, "{name}");
    let took = t.elapsed();
    let left: Vec<_> = were.iter().filter(|p| runs_now(**p)).collect();
    println!("{name}: {} processes ended in {took:?}", were.len());
    assert!(left.is_empty() && took < Duration::from_secs(2), "{name}: {left:?} after {took:?}");
    assert!(!ax::windows().iter().any(|w| were.contains(&w.pid)), "{name}");
}

#[test]
fn live_each_kind_of_program_shows_a_window_of_its_own_behind_the_app_in_front() {
    let Some((w, _alone)) = live() else { return };
    let python = python();
    for (name, program, args, is) in [
        ("app bundle", "Desk Test.app", &[][..], Own::Yes),
        ("bare program", "bare", &[], Own::IdNotKnown),
        ("Electron", "node_modules/electron/dist/Electron.app", &["."], Own::IdNotKnown),
        ("Electron by its command", "node_modules/.bin/electron", &["."], Own::IdNotKnown),
        ("Python window", python.as_str(), &["window.py"], Own::IdNotKnown),
    ] {
        let (runs, front) = (Runs::default(), ax::front_pid());
        w.start(&runs, "0a1b", program, args);
        let pid = window_of(20.0, |p| runs.mine("0a1b", p)).unwrap_or_else(|| panic!("{name}: no window; it said {}", w.log()));
        sleep(Duration::from_secs(1));
        let p = proc_of(pid, &|p| runs.mine("0a1b", p)).unwrap();
        let ids = runs.ids("0a1b", &p, &told_id(pid));
        println!("{name}: {ids:?}, {:?}, {} processes", p.program.as_ref().and_then(|p| p.file_name()), ours(&runs, "0a1b").len());
        assert_eq!(own(&p, &w.wt, &copies(&w.state, "0a1b"), &ids, &|id| installed(id, &w.wt, &w.state)), is, "{name}: {p:?}");
        assert_eq!(ax::front_pid(), front, "{name}: the app in front stays");
        all_end(&runs, "0a1b", name);
    }
}

/// The whole way of a QA pass, with the real driver: its record, the tools, the log and the end.
#[test]
fn live_the_tools_of_a_pass_start_look_press_and_keep_a_picture() {
    use crate::desk::{jobs::{Facts, JobFile, Own as Whose}, programs::Programs, rules, session::Desk, *};
    struct Yes(PathBuf);
    impl Facts for Yes {
        fn alive(&self, _: i32, _: u64) -> bool { true }
        fn own(&self, _: &JobFile) -> Option<Whose> { Some(Whose { repo: self.0.clone(), sandbox: true, outside: false, stopped: false }) }
        fn run_state(&self, _: &str) -> &'static str { "running" }
        fn trusted(&self, _: &Path) -> bool { true }
        fn locked(&self) -> bool { false }
        fn about(&self) -> Option<driver::About> { Some(driver::About { look: true, act: true, mouse: true, missing: vec![] }) }
    }
    let Some((w, _alone)) = live() else { return };
    let repo = w.dir.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let repo = repo.canonicalize().unwrap();
    crate::permissions::set_trust_in(&w.state, repo.to_str().unwrap(), Some(true)).unwrap();
    let mut app = App::new(System::Mac, w.dir.join("chats"), w.state.clone());
    app.programs = Arc::new(Programs::with(System::Mac, &w.state, Some(Box::new(Disk))));
    app.rules.with(|l| l.rules.projects = [(repo.clone(), rules::Project { testers: true, ..Default::default() })].into());
    let app = Arc::new(app);
    let desk = Arc::new(Desk::new(System::Mac, Arc::new(mac::MacDriver::new()), app.clone()));
    app.pass_starts("t", &repo, &w.wt.canonicalize().unwrap(), false);
    let (id, jobs) = ("00000000000a", w.state.join("desk-jobs"));
    fs::create_dir_all(jobs.join(id).join("desk/requests")).unwrap();
    fs::create_dir_all(jobs.join(id).join("desk/responses")).unwrap();
    fs::write(w.state.join("desk-jobs-on"), "").unwrap();
    let record = json!({ "id": id, "kind": "qa", "space": "", "repo": repo, "worktree": w.wt, "automation": null, "outside": false, "sandbox": true, "brief_sha": "",
                         "token": "t", "engine_pid": 1, "engine_started": 1, "tester": null, "hides": false });
    fs::write(jobs.join(format!("{id}.json")), record.to_string()).unwrap();
    app.jobs_round(&Yes(repo));
    println!("the engine reads {}", fs::read_to_string(jobs.join(format!("{id}.app.json"))).unwrap());
    let mut n = 0;
    let mut call = |tool: &str, args: Value| {
        n += 1;
        let r = json!({ "tool": tool, "args": args, "at": seconds() });
        fs::write(jobs.join(id).join(format!("desk/requests/d-{n:012x}.json")), r.to_string()).unwrap();
        let (mut open, t) = (app.take(), Instant::now());
        loop {
            work(&desk, &app, &mut open);
            if open.is_empty() { break }
            assert!(t.elapsed() < Duration::from_secs(90), "{tool}: no answer");
            sleep(Duration::from_millis(200));
        }
        let a = read_plain(&jobs.join(id).join(format!("desk/responses/d-{n:012x}.json")), 4 << 20).unwrap();
        println!("{tool}: {}", a["text"].as_str().unwrap());
        assert_eq!(a["ok"], true, "{tool}");
        a
    };
    let front = ax::front_pid();
    call("start_built_app", json!({"program": "Desk Test.app", "folder": "", "args": []}));
    let look = call("see", json!({"app": "Desk Test"}));
    let count = look["text"].as_str().unwrap().lines().find(|l| l.contains("Count")).and_then(|l| l.split([',', ' ']).next()).unwrap().to_string();
    call("press", json!({"id": count}));
    call("see", json!({"app": "Desk Test"}));
    call("keep_picture", json!({"scenario": 1, "note": "it counts"}));
    assert_eq!(ax::front_pid(), front, "the app in front stays");
    let picture = fs::read(jobs.join(format!("{id}.pictures/1.jpg"))).unwrap();
    assert!(picture.starts_with(&[0xff, 0xd8]), "a JPEG");
    println!("{}", fs::read_to_string(jobs.join(format!("{id}.log.jsonl"))).unwrap());
    let ids = ours(&app.programs.runs, id);
    // by its id the system could start the copy again, outside the sandbox
    let runs = mac::app_of(window_of(1.0, |p| ids.contains(&p)).unwrap()).unwrap();
    let closed = driver::AppId { pid: 0, started: 0, ..runs.clone() };
    let refused = |a: &driver::AppId| matches!(mac::folder_of(a), Err(driver::Fail::Other(why)) if why.contains("in an Applications folder"));
    assert!(refused(&runs) && refused(&closed), "{runs:?}");
    let (d, were) = (mac::MacDriver::new(), ax::pids());
    for a in [&runs, &closed] {
        let t = d.target(a, &driver::Act::Open).unwrap();
        assert_eq!(d.act(a, &driver::Act::Open, &t, false), Ok(driver::Outcome::AlreadyOpen), "{a:?}");
    }
    sleep(Duration::from_secs(1));
    let new = |p: &i32| !were.contains(p) && mac::app_of(*p).is_some_and(|a| a.id == runs.id);
    assert!(!ax::pids().iter().any(new), "no other one was started");
    assert!(!ids.is_empty() && app.job_stop(id));
    until(10.0, "Stop ends it", || !ids.iter().any(|p| runs_now(*p)));
}

#[test]
fn live_the_same_program_started_outside_is_not_own() {
    let Some((w, _alone)) = live() else { return };
    let runs = Runs::default();
    w.start(&runs, "0a1b", "bare", &[]);
    let mut other = Command::new(w.wt.join("bare")).spawn().unwrap();
    let pid = window_of(15.0, |p| p == other.id() as i32).expect("a window");
    let p = proc_of(pid, &|p| runs.mine("0a1b", p)).unwrap();
    let is = own(&p, &w.wt, &copies(&w.state, "0a1b"), &Ids::new(None, ""), &|_| false);
    all_end(&runs, "0a1b", "beside one from outside");
    let lives = runs_now(pid);
    other.kill().unwrap();
    other.wait().unwrap();
    assert_eq!((p.program, is, lives), (Some(w.wt.join("bare")), Own::No, true));
}

#[test]
fn live_all_that_a_program_starts_is_own_and_ends_with_it() {
    let Some((w, _alone)) = live() else { return };
    let runs = Runs::default();
    w.start(&runs, "0a1b", "Kids.app", &[&python()]);
    let names = || ours(&runs, "0a1b").into_iter().filter_map(|p| Some(program_of(p)?.file_name()?.to_string_lossy().into_owned())).collect::<std::collections::BTreeSet<_>>();
    until(20.0, "its programs start", || ["k-child", "k-session", "k-orphan", "k-own"].iter().all(|k| names().contains(*k)));
    println!("they are {:?}", names());
    all_end(&runs, "0a1b", "one with children");
    let here = ax::pids().into_iter().filter_map(program_of).filter(|p| p.starts_with(&w.wt) || p.starts_with(&w.state)).collect::<Vec<_>>();
    assert!(here.is_empty() && w.copies("0a1b").is_empty(), "{here:?} {:?}", w.copies("0a1b"));
}

#[test]
fn live_an_app_with_a_sandbox_of_its_own_is_still_ours_and_ends() {
    let Some((w, _alone)) = live() else { return };
    let rights = w.dir.join("rights.plist");
    fs::write(&rights, "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>com.apple.security.app-sandbox</key><true/></dict></plist>").unwrap();
    assert!(Command::new("/usr/bin/codesign").args(["-s", "-", "-f", "--entitlements"]).arg(&rights).arg(w.wt.join("Desk Test.app")).status().unwrap().success());
    let runs = Runs::default();
    let r = runs.start("0a1b", w.plan("Desk Test.app", &[]).unwrap(), &Disk, |p| start(w.job("0a1b"), p));
    println!("it says {r:?}; {}", w.log());
    if let Ok((pid, _)) = r {
        let window = window_of(8.0, |p| p == pid);
        println!("window {window:?}, runs {}, ours {}", runs_now(pid), runs.mine("0a1b", pid));
        assert!(!runs_now(pid) || runs.mine("0a1b", pid));
        all_end(&runs, "0a1b", "with a sandbox of its own");
    }
}

#[test]
fn live_a_program_gives_the_system_no_job() {
    let Some((w, _alone)) = live() else { return };
    let label = format!("test.desk.job{}", std::process::id());
    let there = || Command::new("/bin/launchctl").args(["list", &label]).output().unwrap().status.success();
    let script = w.wt.join("job.sh");
    fs::write(&script, format!("#!/bin/sh\n/bin/launchctl submit -l {label} -- /bin/sleep 60\necho \"asked: $?\"\nsleep 60\n")).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let runs = Runs::default();
    w.start(&runs, "0a1b", "job.sh", &[]);
    until(10.0, "it asks", || w.log().contains("asked:"));
    sleep(Duration::from_secs(1));
    let marked = there();
    all_end(&runs, "0a1b", "one that asks for a job");
    let mut free = Command::new(&script).stdout(Stdio::null()).process_group(0).spawn().unwrap();
    sleep(Duration::from_secs(2));
    let outside = there();
    let _ = Command::new("/bin/launchctl").args(["remove", &label]).status();
    unsafe { libc::killpg(free.id() as i32, libc::SIGKILL) };
    free.wait().unwrap();
    println!("in the sandbox: {}", w.log());
    assert_eq!((marked, outside), (false, true), "without the sandbox it does start: so the test asks something");
}

/// A built program must not leave a login or background item that outlives the job: not a Service-Management agent
/// (SMAppService), nor the app itself as a login item (SMAppService.mainApp), nor a login item of the older call
/// (SMLoginItemSetEnabled). In the marked sandbox each is refused and nothing
/// is in launchd, during the job or after it. The same program without the sandbox does register each, so the test asks something;
/// then all it made is taken away again, and seen to be gone.
/// `plan` refuses such an app (its Contents/Library holds LaunchAgents and LoginItems), so this starts its program past `plan` and
/// past the check of the copy, from the worktree: the sandbox is the second wall. The smd deny alone likely refuses both calls; that each deny line holds on its own (loginitemregisterd,
/// Background Task Management) is shown by the lookup test in tests/test_sandbox.py, not here.
#[test]
fn live_a_program_cannot_leave_a_background_item_behind() {
    let Some((w, _alone)) = live() else { return };
    let label = format!("com.practorum.smtest{}", std::process::id());
    let (app, helper) = (w.wt.join("SM.app/Contents"), w.wt.join("SM.app/Contents/Library/LoginItems/Helper.app/Contents"));
    for d in [app.join("MacOS"), app.join("Library/LaunchAgents"), helper.join("MacOS")] {
        fs::create_dir_all(d).unwrap();
    }
    assert!(Command::new("/usr/bin/swiftc").arg("-o").arg(app.join("MacOS/sm"))
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests-live/sm-register.swift")).status().unwrap().success());
    fs::copy(app.join("MacOS/sm"), helper.join("MacOS/sm")).unwrap();
    let info = |id: &str| format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string><key>CFBundleExecutable</key><string>sm</string><key>CFBundlePackageType</key><string>APPL</string><key>LSBackgroundOnly</key><true/></dict></plist>");
    fs::write(app.join("Info.plist"), info(&format!("{label}.app"))).unwrap();
    fs::write(helper.join("Info.plist"), info(&format!("{label}.login"))).unwrap();
    fs::write(app.join(format!("Library/LaunchAgents/{label}.plist")),
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>Label</key><string>{label}</string><key>BundleProgram</key><string>Contents/MacOS/sm</string></dict></plist>")).unwrap();
    for bundle in [helper.parent().unwrap(), app.parent().unwrap()] {   // the one inside first
        assert!(Command::new("/usr/bin/codesign").args(["-s", "-", "-f"]).arg(bundle).status().unwrap().success());
    }

    let uid = unsafe { libc::getuid() };
    let sm = app.join("MacOS/sm");
    let said = w.wt.join("sm-said");
    let said_s = said.to_string_lossy().into_owned();
    // how it asks, what it names, the label of the launchd job it would leave, our job (an ended one does not start again)
    // "main": the app itself as a login item (SMAppService.mainApp), which launchd learns of only at the next login: the system
    // is asked for its status instead
    let cases = [("agent", format!("{label}.plist"), label.clone(), "0a1b"), ("login", format!("{label}.login"), format!("{label}.login"), "0a1c"),
        ("main", "-".into(), "main".into(), "0a1d")];
    let status = w.wt.join("sm-status");
    let registered = |job: &str| if job == "main" {
        let _ = fs::remove_file(&status);
        Command::new(&sm).args(["main", "-"]).arg(&status).arg("status").status().unwrap();
        fs::read_to_string(&status).is_ok_and(|s| s.trim() != "0" && s.trim() != "3")   // 0: not registered, 3: not found
    } else {
        Command::new("/bin/launchctl").arg("print").arg(format!("gui/{uid}/{job}")).output().unwrap().status.success()
    };
    let undo = |how: &str, name: &str, job: &str| {   // leave nothing behind, whatever came of it
        let _ = Command::new(&sm).args([how, name, "/dev/null", "unregister"]).status();
        let _ = Command::new("/bin/launchctl").arg("bootout").arg(format!("gui/{uid}/{job}")).status();
    };
    struct Undo<F: Fn()>(F);
    impl<F: Fn()> Drop for Undo<F> { fn drop(&mut self) { (self.0)() } }
    let _undo = Undo(|| cases.iter().for_each(|(how, name, job, _)| undo(how, name, job)));

    let runs = Runs::default();
    for (how, name, job, ours) in &cases {
        let _ = fs::remove_file(&said);
        assert!(w.plan("SM.app", &[]).unwrap_err().contains("which the system would keep"));
        let p = Plan { program: sm.clone(), script: None, folder: w.wt.clone(), args: vec![how.to_string(), name.clone(), said_s.clone()], bundle: None };
        runs.start(ours, p, &Disk, |p| from(w.job(ours), p, false)).unwrap_or_else(|e| panic!("{how}: {e}; it said: {}", w.log()));
        until(15.0, "it tries to register", || said.exists());
        let marked = fs::read_to_string(&said).unwrap_or_default();
        let while_job = registered(job);
        all_end(&runs, ours, "one that registers an item that outlives it");
        let after = registered(job);
        // the same program, no sandbox: it does register, so the marked case asks something
        let _ = fs::remove_file(&said);
        let mut free = Command::new(&sm).args([how, name.as_str(), said_s.as_str()]).current_dir(&w.wt).spawn().unwrap();
        until(15.0, "the free one tries too", || said.exists());
        let free_said = fs::read_to_string(&said).unwrap_or_default();
        let free_reg = registered(job);
        undo(how, name, job);
        unsafe { libc::kill(free.id() as i32, libc::SIGKILL) };
        free.wait().unwrap();
        let t = Instant::now();
        while registered(job) && t.elapsed() < Duration::from_secs(10) {
            sleep(Duration::from_millis(200));
        }
        let gone = !registered(job);
        println!("{how}: marked {marked:?} (launchd while the job {while_job}, after {after}); free {free_said:?} (launchd {free_reg}); gone after: {gone}");
        assert!(!marked.starts_with("registered") && !while_job && !after, "{how}: the marked sandbox let an item persist: {marked:?}");
        assert!(free_said.starts_with("registered") && free_reg, "{how}: without the sandbox it did not register either ({free_said:?}), so the test asks nothing");
        assert!(gone, "{how}: the test left its item in launchd");
    }
}

/// Its window shows and it ends; the page in it stays empty in this sandbox (macOS 15 and 26), which is said and not asked for.
#[test]
fn live_an_app_with_a_web_page() {
    let Some((w, _alone)) = live() else { return };
    assert!(Command::new("/usr/bin/swiftc").arg("-o").arg(w.wt.join("web")).arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests-live/web-app.swift")).status().unwrap().success());
    let runs = Runs::default();
    w.start(&runs, "0a1b", "web", &[]);
    let window = window_of(15.0, |p| runs.mine("0a1b", p));
    let t = Instant::now();
    while !w.wt.join("web-said").exists() && t.elapsed() < Duration::from_secs(15) {
        sleep(Duration::from_millis(100));
    }
    println!("window {window:?}, the page said {:?}", fs::read_to_string(w.wt.join("web-said")));
    all_end(&runs, "0a1b", "with a web page");
    assert!(window.is_some());
}
