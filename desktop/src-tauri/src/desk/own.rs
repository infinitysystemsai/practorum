// Which programs are the job's own: the app that the run built, and that this app started for the tester (built.rs). A tester may
// use those without the user's list. A process is own, never a name. What the never list says of a name or an id
// (system::never_named) holds for own apps too, and is asked before this.

use std::path::{Path, PathBuf};

use super::built::takes_a_script;
use super::system::interpreters_id;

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Own {
    No,
    /// No list, no first yes, no question for a risky act.
    Yes,
    /// No list, no first yes; a risky act asks: nobody knows what else it is. No id, or that of a program that runs others.
    IdNotKnown,
    /// The same: it may open the data and accounts of the app the user has.
    SameIdInstalled,
}

/// `worktree`: its real path. `id`: the app's id, as the driver gives it. `installed`: whether the user has an app with that id.
pub fn own(p: &Proc, worktree: &Path, id: &str, installed: &dyn Fn(&str) -> bool) -> Own {
    let Some(program) = p.program.as_deref().filter(|_| p.mine) else { return Own::No };
    let built = program != worktree && program.starts_with(worktree);
    if !built && !(takes_a_script(program) && p.script.as_deref().is_some_and(|s| s.starts_with(worktree))) {
        return Own::No;
    }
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

    fn proc(program: &str, script: Option<&str>) -> Proc {
        Proc { pid: 7, started: 1, program: Some(program.into()), script: script.map(Into::into), mine: true }
    }
    fn says(p: &Proc, id: &str) -> Own {
        own(p, Path::new(WT), id, &|id| id.eq_ignore_ascii_case("com.example.used"))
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
