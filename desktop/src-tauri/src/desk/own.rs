// Which programs are the job's own: the app that the run built, and that this app started for the tester (built.rs). A tester may
// use those without the user's list. A process is own, never a name. What the never list says of a name or an id
// (`Ids::never`) holds for own apps too, and is asked before this.

use std::path::{Path, PathBuf};

use super::built::takes_a_script;
use super::system::{interpreters_id, never_named, System};

/// A process as it runs now (mac/built.rs `proc_of`). Its arguments are not kept: they may hold anything.
#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub pid: i32,
    pub started: u64,
    /// The real path of its program; None when that is not the file that runs any more: it was replaced or deleted.
    pub program: Option<PathBuf>,
    /// The real path of what an interpreter runs, from its arguments.
    pub script: Option<PathBuf>,
    /// What `Started` says: this app started it for this job, or what it started did.
    pub mine: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Own {
    #[default]
    No,
    /// No list, no first yes, no question for a risky act.
    Yes,
    /// No list, no first yes; a risky act asks: nobody knows what else it is. No id, or that of a program that runs others.
    IdNotKnown,
    /// The same: it may open the data and accounts of the app the user has.
    SameIdInstalled,
}

impl Own {
    /// Whether its window may show data of the user. A built program on Windows runs with the user's own folders.
    pub fn private(self, sys: System) -> bool {
        matches!(self, Own::No | Own::SameIdInstalled) || sys == System::Windows
    }
}

/// The ids of a process: the one that counts and all that were seen. An id is the agent's own word in any case, as it wrote the app:
/// what holds the app is its sandbox. The id only decides whether a risky act asks, so one that is not the same everywhere is none.
#[derive(Clone, Debug, PartialEq)]
pub struct Ids {
    id: String,
    all: Vec<String>,
}

impl Ids {
    /// `kept`: what its folder said before it started and when it ran; None for a process that this app did not start itself.
    /// `told`: what the system says, "" for nothing.
    /// Known limit: an id changed and changed back between the two reads is not seen. It gains nothing but skipping the risk
    /// prompt for the run's own sandboxed app (no real accounts, keychain or data); the never list, SameIdInstalled and Stop still hold.
    pub fn new(kept: Option<&[Option<String>; 2]>, told: &str) -> Ids {
        let id = match kept {
            None => told,
            Some([Some(a), Some(b)]) if a == b && (told.is_empty() || told.eq_ignore_ascii_case(a)) => a,
            Some(_) => "",
        };
        Ids { id: id.into(), all: kept.into_iter().flatten().flatten().cloned().chain([told.into()]).collect() }
    }

    /// Whether the never list has the app's name or any id that was seen. To be asked before `own`.
    pub fn never(&self, sys: System, name: &str) -> bool {
        self.all.iter().any(|id| never_named(sys, name, id))
    }
}

/// `worktree`: its real path. `copies`: the real path of the folder of the copies that this job's programs start from (mac/built.rs
/// `copies`). `ids`: what `Runs::ids` says of it. `installed`: whether the user has an app with that id.
pub fn own(p: &Proc, worktree: &Path, copies: &Path, ids: &Ids, installed: &dyn Fn(&str) -> bool) -> Own {
    let Some(program) = p.program.as_deref().filter(|_| p.mine) else { return Own::No };
    let built = [worktree, copies].iter().any(|d| program != *d && program.starts_with(d));
    if !built && !(takes_a_script(program) && p.script.as_deref().is_some_and(|s| s.starts_with(worktree))) {
        return Own::No;
    }
    let id = ids.id.as_str();
    if !built || id.trim().is_empty() || interpreters_id(id) {
        Own::IdNotKnown
    } else if installed(id) {
        Own::SameIdInstalled
    } else {
        Own::Yes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WT: &str = "/r/.practorum/run-1/wt";
    const COPIES: &str = "/s/desk-built/job-1";

    #[test]
    fn what_may_show_the_users_data_is_private() {
        // on Windows a built program runs with the user's own folders
        for (own, mac, windows) in [(Own::No, true, true), (Own::SameIdInstalled, true, true), (Own::Yes, false, true), (Own::IdNotKnown, false, true)] {
            assert_eq!((own.private(System::Mac), own.private(System::Windows)), (mac, windows), "{own:?}");
        }
        assert!(Own::default().private(System::Mac), "not known");
    }

    fn proc(program: &str, script: Option<&str>) -> Proc {
        Proc { pid: 7, started: 1, program: Some(program.into()), script: script.map(Into::into), mine: true }
    }
    fn says(p: &Proc, id: &str) -> Own {
        own(p, Path::new(WT), Path::new(COPIES), &Ids::new(None, id), &|id| id.eq_ignore_ascii_case("com.example.used"))
    }

    #[test]
    fn what_this_app_started_from_the_worktree_is_own() {
        let p = proc("/r/.practorum/run-1/wt/build/My.app/Contents/MacOS/my", None);
        assert_eq!(says(&p, "com.example.my"), Own::Yes);
        assert_eq!(says(&p, "com.example.Used"), Own::SameIdInstalled);
        for id in ["", " ", "com.github.Electron", "org.python.python"] {
            assert_eq!(says(&p, id), Own::IdNotKnown, "{id}");
        }
    }

    #[test]
    fn an_id_that_is_not_the_same_everywhere_is_none_and_the_never_list_is_asked_for_each() {
        let p = proc("/r/.practorum/run-1/wt/build/My.app/Contents/MacOS/my", None);
        let (my, used, none) = (Some("com.example.my"), Some("com.example.used"), None);
        for (kept, told, is) in [
            ([my, my], "", Own::Yes), ([my, my], "com.example.My", Own::Yes), ([used, used], "", Own::SameIdInstalled),
            ([used, my], "", Own::IdNotKnown), ([my, used], "", Own::IdNotKnown), ([none, my], "", Own::IdNotKnown), ([my, none], "", Own::IdNotKnown),
            ([none, none], "", Own::IdNotKnown), ([none, none], "com.example.my", Own::IdNotKnown), ([used, used], "com.example.my", Own::IdNotKnown),
        ] {
            let ids = Ids::new(Some(&kept.map(|k| k.map(Into::into))), told);
            assert_eq!(own(&p, Path::new(WT), Path::new(COPIES), &ids, &|id| id == "com.example.used"), is, "{kept:?} {told}");
            assert!(!ids.never(System::Mac, "My"));
        }
        let bad = "com.apple.systempreferences";
        for (kept, told) in [([Some(bad), my], ""), ([my, Some(bad)], ""), ([Some(bad), Some(bad)], "com.example.my"), ([my, my], bad)] {
            assert!(Ids::new(Some(&kept.map(|k| k.map(Into::into))), told).never(System::Mac, "My"), "{kept:?} {told}");
        }
        assert!(Ids::new(None, bad).never(System::Mac, "My") && Ids::new(None, "").never(System::Mac, "System Settings"));
    }

    #[test]
    fn what_runs_from_a_copy_of_this_job_is_own_and_from_another_jobs_is_not() {
        assert_eq!(says(&proc("/s/desk-built/job-1/job-1-aabbccddeeff/My.app/Contents/MacOS/my", None), "com.example.my"), Own::Yes);
        for p in ["/s/desk-built/job-2/job-2-aabbccddeeff/My.app/Contents/MacOS/my", COPIES] {
            assert_eq!(says(&proc(p, None), "com.example.my"), Own::No, "{p}");
        }
    }

    #[test]
    fn what_somebody_else_started_is_not_own_wherever_it_is() {
        let p = Proc { mine: false, ..proc("/r/.practorum/run-1/wt/my", None) };
        assert_eq!(says(&p, "com.example.my"), Own::No);
        assert_eq!(says(&Proc { mine: false, ..proc("/usr/bin/python3", Some("/r/.practorum/run-1/wt/a.py")) }, ""), Own::No);
    }

    #[test]
    fn a_program_from_elsewhere_is_not_own_but_an_interpreter_with_a_script_of_the_worktree_is() {
        for p in ["/Applications/Notes.app/Contents/MacOS/Notes", "/r/.practorum/run-1/wt-2/my", "/r/.practorum/run-1/wt", "/bin/sh"] {
            assert_eq!(says(&proc(p, None), "com.example.my"), Own::No, "{p}");
            assert_eq!(says(&proc(p, Some("/r/.practorum/run-1/wt/a")), "com.example.my"), Own::No, "{p}");
        }
        let python = "/opt/Python.framework/Versions/3.13/Resources/Python.app/Contents/MacOS/Python";
        assert_eq!(says(&proc(python, Some("/r/.practorum/run-1/wt/a.py")), "com.example.my"), Own::IdNotKnown);
        for s in [None, Some("/r/a.py"), Some("/r/.practorum/run-1/wt-2/a.py")] {
            assert_eq!(says(&proc(python, s), ""), Own::No, "{s:?}");
        }
    }

    #[test]
    fn a_program_that_was_replaced_or_deleted_is_not_own() {
        assert_eq!(says(&Proc { program: None, ..proc("", Some("/r/.practorum/run-1/wt/a.py")) }, "com.example.my"), Own::No);
    }
}
