// Background mode: which apps an agent may use, and what happens when nobody is there. All of it is in one file of the app,
// `<state>/desk-rules.json`, read once at the start: what something writes into it later counts for nothing. Only a command
// of the app changes it, and a change that gives agents more waits for the user's yes in a dialog of the system.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::AppHandle;

use super::session::{label, whole, Known, World as _};
use super::system::{never, System};
use super::{is_on, lock, read_plain, META_MAX};
use crate::computer::{app_name, MAX_APPS};

#[cfg(test)]
mod tests;

/// A higher one was written by a newer app.
const VERSION: u64 = 1;
const EDITOR: &str = "A code editor has a terminal inside: an agent that may use it can run commands there, outside its sandbox.";
const TRICK: &str = "Text inside an app can trick an agent into doing this.";

/// The name as the user typed it, and the id.
pub type App = (String, String);

/// Who shares a list of apps. A later one is wider.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lists {
    /// Each chat and automation has its own; runs use the one of their project.
    #[default]
    Own,
    /// The chats, automations and runs of a project use the project's.
    Project,
    All,
}

/// What the user may allow for when nobody is there. Nothing else can be allowed, so nothing else is here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Send,
    Delete,
    Pay,
}

/// What happens to an act that needs a yes when nobody is there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Nobody {
    #[default]
    Skip,
    Wait,
    Allow(Vec<Kind>),
}

/// What an agent may do by voice. A later one is wider. Nothing reads it yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Voice {
    /// Practorum, no other app.
    Practorum,
    /// The listed apps too; a risky act needs a click.
    #[default]
    Click,
    /// A spoken yes is enough.
    Spoken,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Project {
    pub apps: Vec<App>,
    /// Testers of its runs may use apps on this computer.
    pub testers: bool,
    /// Windows programs that its runs built may run outside the sandbox. Never true on another system.
    pub windows_programs: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Auto {
    pub apps: Vec<App>,
    /// None: as in Settings.
    pub nobody: Option<Nobody>,
    /// An app task: what the user saved in the app (`save_task`). It may begin only while it is still that (desk/jobs.rs).
    pub tied: Option<Tied>,
}

/// What an app task is: an agent could change its text or its trigger in a file, and the next session would do that with the
/// apps the user gave to another one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tied {
    /// Of the text the engine sends (practorum/app_task.py `sha`).
    pub brief_sha: String,
    pub repo: PathBuf,
    pub engine: String,
    /// Of the rest of its entry: the trigger, what it does, its settings.
    pub trigger_sha: String,
}

impl Tied {
    /// The automation as its entry in the engine's automations.json says now. Left out is what changes by itself.
    pub fn of(entry: &Value, brief_sha: &str) -> Tied {
        let mut rest = entry.as_object().cloned().unwrap_or_default();
        for k in ["paused", "health", "artifact", "repo", "engine", "brief_file"] {
            rest.remove(k);
        }
        let s = |k: &str| entry[k].as_str().unwrap_or("").to_string();
        Tied { brief_sha: brief_sha.into(), repo: s("repo").into(), engine: s("engine"), trigger_sha: sha(&Value::Object(rest).to_string()) }
    }
}

/// Hex of SHA-256. serde_json keeps the keys of an object in order, so the same entry gives the same text.
pub fn sha(text: &str) -> String {
    use sha2::{Digest as _, Sha256};
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    pub lists: Lists,
    pub all: Vec<App>,
    pub nobody: Nobody,
    pub voice: Voice,
    /// By the folder `project_of` gives.
    pub projects: BTreeMap<PathBuf, Project>,
    pub automations: BTreeMap<String, Auto>,
    /// The app's own name by its id, as it was found when the user added it.
    pub found: BTreeMap<String, String>,
    /// The file does not count, so nothing is allowed: when that file was written. The user opens it again: all with a change on
    /// the page, one chat by confirming it.
    #[serde(skip)]
    pub closed: Option<u64>,
}

/// Who asks for a list. A project is the folder `project_of` gives.
pub enum Scope<'a> {
    /// `project` None: a chat in no project, which always has its own list.
    Chat { own: &'a [App], project: Option<&'a Path> },
    Run { project: &'a Path },
    Automation { name: &'a str, project: &'a Path },
}

impl Rules {
    pub fn apps_for(&self, o: &Scope) -> Vec<App> {
        let of = |p: &Path| self.projects.get(p).map(|p| p.apps.clone()).unwrap_or_default();
        match (self.lists, o) {
            // one the user set nothing for was in no dialog, so no mode gives it a list
            (_, Scope::Automation { name, .. }) if !self.automations.contains_key(*name) => vec![],
            (Lists::All, _) => self.all.clone(),
            (Lists::Own, Scope::Chat { own, .. }) | (_, Scope::Chat { own, project: None }) => own.to_vec(),
            (Lists::Own, Scope::Automation { name, .. }) => self.automations.get(*name).map(|a| a.apps.clone()).unwrap_or_default(),
            (_, Scope::Run { project } | Scope::Automation { project, .. } | Scope::Chat { project: Some(project), .. }) => of(project),
        }
    }

    /// The switches of a project; all off when the user set none.
    pub fn project(&self, p: &Path) -> Project {
        self.projects.get(p).cloned().unwrap_or_default()
    }

    /// `automation` None: a run.
    pub fn nobody_for(&self, automation: Option<&str>) -> Nobody {
        automation.and_then(|a| self.automations.get(a)?.nobody.clone()).unwrap_or_else(|| self.nobody.clone())
    }

    /// Whether a run, a QA pass or an automation gets an app: one of a list, or the one that a run built, which needs none.
    fn beyond_chats(&self, sys: System) -> bool {
        let some = |o: Scope| !self.apps_for(&o).is_empty();
        let places = || self.projects.keys().map(PathBuf::as_path).chain([Path::new("")]);
        self.projects.iter().any(|(project, p)| p.testers && (super::built::offered(sys, "run", p.windows_programs).is_ok() || some(Scope::Run { project })))
            || self.automations.keys().any(|name| places().any(|project| some(Scope::Automation { name, project })))
    }

    /// What a chat may use. `k`: by its own switch and list. `copy`: the app's own copy of them, with what `beside` gave when the
    /// user saved it. `here`: the project the chat works in now; when the user confirmed another one, it only shows what a yes would give.
    pub fn chat(&self, copy: &Value, here: &Value, k: Known) -> Known {
        let off = |k: Known| Known { on: false, claims_on: k.on || k.claims_on, ..k };
        if self.closed.is_some_and(|c| copy["closed"] != c) {
            let claims = k.apps.iter().map(|a| a.0.clone()).chain(k.claims.iter().cloned()).collect();   // to confirm again
            return off(Known { apps: vec![], claims, ..k });
        }
        match self.lists {
            Lists::Own => k,
            Lists::All => Known { apps: self.all.clone(), claims: vec![], ..k },
            Lists::Project => {
                // a copy of an older version names none: the user confirms it once more
                let k = if copy.get("project") == Some(here) { k } else { off(k) };
                match here.as_str().map(Path::new) {
                    Some(p) => Known { apps: self.apps_for(&Scope::Chat { own: &k.apps, project: Some(p) }), claims: vec![], ..k },
                    None => k,
                }
            }
        }
    }

    /// What the app's own copy of a chat that works `here` holds beside the switch and the list, when the user saves these.
    pub(super) fn beside(&self, here: &Value) -> Value {
        json!({ "project": here, "closed": self.closed })
    }

    /// Whose list a chat that works `here` uses, when not its own: `{project}`, null for the list for everything, and the `ids` on
    /// it, so a yes counts for these apps only.
    pub(super) fn shared(&self, here: &Value) -> Option<Value> {
        let (project, apps) = match self.lists {
            Lists::Own => return None,
            Lists::All => (Value::Null, self.all.clone()),
            Lists::Project => (here.clone(), self.project(Path::new(here.as_str()?)).apps),
        };
        Some(json!({ "project": project, "ids": apps.iter().map(|a| &a.1).collect::<Vec<_>>() }))
    }

    /// The app's own name, when the user knows it by another one.
    fn real(&self, a: &App) -> Option<String> {
        self.found.get(&a.1).map(|n| label(n)).filter(|n| n.to_lowercase() != label(&a.0).to_lowercase())
    }

    /// Apps for the dialog: the id says which app it is, whatever it calls itself.
    fn names(&self, apps: &[App]) -> String {
        apps.iter().map(|a| match self.real(a) {
            Some(real) => format!("“{}” (“{real}”, {})", label(&a.0), label(&a.1)),
            None => format!("“{}” ({})", label(&a.0), label(&a.1)),
        }).collect::<Vec<_>>().join(", ")
    }

    /// Who gets which apps, for the dialog: those who get the same in one paragraph. `all`: a list the dialog has named already.
    fn together(&self, one: &str, many: &str, all: &[App], owners: Vec<(String, Vec<App>)>) -> Vec<String> {
        let whole = |apps: &[App]| !all.is_empty() && gains(apps, all).is_empty();
        let mut groups: Vec<(Vec<App>, Vec<String>)> = vec![];
        for (who, mut apps) in owners.into_iter().filter(|o| !o.1.is_empty()) {
            apps.sort_by(|a, b| a.1.cmp(&b.1));
            apps.dedup_by(|a, b| same(a, b));
            match groups.iter_mut().find(|g| g.0 == apps) {
                Some(g) => g.1.push(who),
                None => groups.push((apps, vec![who])),
            }
        }
        groups.iter().map(|(apps, who)| format!("{} {} may also use: {}.", if who.len() == 1 { one } else { many }, who.join(", "), if whole(apps) { "all of these".into() } else { self.names(apps) })).collect()
    }

    /// The own names of apps that are on no list any more go.
    fn keep_found(&mut self) {
        let lists = [&self.all].into_iter().chain(self.projects.values().map(|p| &p.apps)).chain(self.automations.values().map(|a| &a.apps));
        let used: Vec<String> = lists.flatten().map(|a| a.1.clone()).collect();
        self.found.retain(|id, _| used.contains(id));
    }

    fn list(&mut self, project: Option<PathBuf>) -> &mut Vec<App> {
        match project {
            Some(p) => &mut self.projects.entry(p).or_default().apps,
            None => &mut self.all,
        }
    }
}

// ---------- what is wider ----------

/// A chat with computer use on: its title, and the app's own copy of its switch and list.
#[derive(Clone)]
pub struct Chat {
    pub id: String,
    pub title: String,
    pub copy: Value,
}

impl Chat {
    /// What it gets by another mode, or when a damaged file does not close it any more.
    fn gains(&self, old: &Rules, new: &Rules) -> Vec<App> {
        if new.lists == old.lists && new.closed == old.closed { return vec![] }
        let apps = |r: &Rules| {
            let k = r.chat(&self.copy, &self.copy["project"], Known { on: true, apps: own_of(&self.copy), ..Default::default() });
            if k.on { k.apps } else { vec![] }
        };
        gains(&apps(old), &apps(new))
    }
}

pub(super) fn own_of(copy: &Value) -> Vec<App> {
    let field = |a: &Value, key: &str| a[key].as_str().unwrap_or("").to_string();
    copy["apps"].as_array().into_iter().flatten().map(|a| (field(a, "name"), field(a, "id"))).collect()
}

fn same(a: &App, b: &App) -> bool {
    a.1.eq_ignore_ascii_case(&b.1)
}

fn gains(old: &[App], new: &[App]) -> Vec<App> {
    new.iter().filter(|a| !a.1.is_empty() && !old.iter().any(|o| same(a, o))).cloned().collect()
}

/// The app a name stands for: its own name, and the id. A name the user confirmed before (`had`) stays that app as long as it is
/// there, whatever else has the name now.
pub(super) fn app_by(name: &str, had: &[App], find: impl Fn(&str) -> Option<App>) -> Option<App> {
    let before = had.iter().find(|a| !a.1.is_empty() && a.0.to_lowercase() == name.to_lowercase());
    before.and_then(|a| find(&a.1).filter(|f| same(f, a))).or_else(|| find(name)).filter(|f| !f.1.is_empty())
}

/// A project for the dialog: nothing in its path is hidden, and a long one is cut in the middle.
fn named(p: &Path) -> String {
    let mut path: Vec<char> = whole(&p.to_string_lossy()).chars().collect();
    if path.len() > 80 { path.splice(30..path.len() - 49, ['…']); }
    format!("“{}” ({})", label(&p.file_name().unwrap_or(p.as_os_str()).to_string_lossy()), path.iter().collect::<String>())
}

/// Also on the page, beside the box.
const SEND_PAYS: &str = "In an app that pays, sending can also send money: tick Send only if every app of the job may do that.";

fn wider_nobody(old: &Nobody, new: &Nobody) -> Vec<String> {
    let had = match old {
        Nobody::Allow(had) => Some(had),
        _ => None,
    };
    match new {
        Nobody::Wait if old != new => vec!["When nobody is there, a question waits for you up to 12 hours. A yes still counts then.".into()],
        Nobody::Skip | Nobody::Wait => vec![],
        Nobody::Allow(ticks) => {
            let more: Vec<&str> = ticks.iter().filter(|k| had.is_none_or(|had| !had.contains(k)))
                .map(|k| match k { Kind::Send => "send", Kind::Delete => "delete", Kind::Pay => "pay" }).collect();
            if more.is_empty() { return vec![] }
            let money = if more.contains(&"send") { format!(" {SEND_PAYS}") } else { String::new() };
            vec![format!("When nobody is there, an agent may do this without asking you: {}. {TRICK}{money}", more.join(", "))]
        }
    }
}

/// What agents get with `new` that they do not have with `old`, in words for the dialog. Empty: nothing, so nobody is asked.
pub fn wider(sys: System, old: &Rules, new: &Rules, chats: &[Chat]) -> Vec<String> {
    let mut out = vec![];
    let mut added = |who: String, had: &[App], now: &[App]| {
        let more = gains(had, now);
        if !more.is_empty() { out.push(format!("{who}: {}.", new.names(&more))) }
    };
    let project = |r: &Rules, p: &Path| r.projects.get(p).cloned().unwrap_or_default();
    added("New on the list for everything".into(), &old.all, &new.all);
    for (p, now) in &new.projects {
        added(format!("New on the list of the project {}", named(p)), &project(old, p).apps, &now.apps);
    }
    for (n, now) in &new.automations {
        added(format!("New on the list of the automation “{}”", label(n)), &old.automations.get(n).cloned().unwrap_or_default().apps, &now.apps);
    }
    let all: &[App] = if new.lists == Lists::All && old.lists != Lists::All { &new.all } else { &[] };   // named at the top then
    // the project of an automation is not known here: what it would get in any of them, or in one without a rule, counts
    let places: Vec<&Path> = new.projects.keys().map(PathBuf::as_path).chain([Path::new("")]).collect();
    let automations = |names: Vec<&String>| names.into_iter().map(|n| {
        let more = places.iter().flat_map(|p| {
            let it = Scope::Automation { name: n, project: p };
            gains(&old.apps_for(&it), &new.apps_for(&it))
        });
        (format!("“{}”", label(n)), more.collect())
    }).collect::<Vec<_>>();
    if new.lists != old.lists {
        let runs = new.projects.iter().filter(|p| p.1.testers).map(|(p, _)| {
            let run = Scope::Run { project: p };
            (named(p), gains(&old.apps_for(&run), &new.apps_for(&run)))
        });
        out.extend(new.together("Runs of the project", "Runs of the projects", all, runs.collect()));
        out.extend(new.together("The automation", "The automations", all, automations(new.automations.keys().collect())));
    } else if new.lists != Lists::Own {
        // one that is new uses the shared list from now on; its own list is named above
        out.extend(new.together("The automation", "The automations", all, automations(new.automations.keys().filter(|n| !old.automations.contains_key(*n)).collect())));
    }
    out.extend(new.together("The chat", "The chats", all, chats.iter().map(|c| (format!("“{}”", label(&c.title)), c.gains(old, new))).collect()));
    let any = !out.is_empty();
    if any { out.push(EDITOR.into()) }
    if any && new.lists > old.lists {
        out.insert(0, match new.lists {
            Lists::All => format!("Every chat, automation and run uses one list. On it now: {}.", new.names(&new.all)),
            _ => "The chats and automations of a project use the list of the project.".into(),
        });
    }
    out.extend(wider_nobody(&old.nobody, &new.nobody));
    for (n, a) in &new.automations {
        if a.nobody != old.automations.get(n).and_then(|a| a.nobody.clone()) {
            out.extend(wider_nobody(&old.nobody_for(Some(n)), &new.nobody_for(Some(n))).into_iter().map(|l| format!("The automation “{}”: {l}", label(n))));
        }
    }
    for (p, now) in &new.projects {
        let was = project(old, p);
        if now.testers && !was.testers {
            let apps = new.apps_for(&Scope::Run { project: p });
            let list = if apps.is_empty() { "The list is empty now".into() } else { format!("On the list now: {}", new.names(&apps)) };
            // on Windows that has a switch of its own, below
            let built = if sys == System::Mac { " They may also start and use the app that a run built, in the sandbox and without a list; so may the check of a pull request." } else { "" };
            out.push(format!("Testers of the project {} may use apps on this {}. {list}.{built}", named(p), sys.computer()));
        }
        if now.windows_programs && !was.windows_programs {
            out.push(format!("Windows programs that runs of the project {} build may run outside the sandbox. Unchecked code from this project then runs with all your rights.", named(p)));
        }
    }
    if new.voice > old.voice {
        out.push(match new.voice {
            Voice::Spoken => "By voice, an agent may do everything, and a spoken yes is enough.".into(),
            _ => "By voice, an agent may use the listed apps. A risky act needs a click.".into(),
        });
    }
    out
}

/// What the dialog says, and the chats it has no room for: nobody says yes to what is not shown, so these must be closed.
fn fitting(sys: System, old: &Rules, new: &Rules, chats: &[Chat]) -> Result<(Vec<String>, Vec<Chat>), String> {
    const LINES: usize = 40;   // what fits on a small screen, with lines of about 50 characters and one between two paragraphs
    let more: Vec<Chat> = chats.iter().filter(|c| !c.gains(old, new).is_empty()).cloned().collect();
    let says = |n: usize| {
        let mut text = wider(sys, old, new, &more[..n]);
        if n < more.len() { text.push(format!("Chats that do not fit here: {}. Computer use is off in them until you confirm it there.", more.len() - n)) }
        text
    };
    let fits = |n: &usize| says(*n).iter().map(|p| p.chars().count().div_ceil(50) + 1).sum::<usize>() <= LINES;
    if fits(&more.len()) { return Ok((says(more.len()), vec![])) }
    let sizes: Vec<usize> = (0..more.len()).collect();   // with the sentence about the others
    let n = sizes.partition_point(fits).checked_sub(1).ok_or("this gives agents more than one dialog can show, so nothing changed: first take apps off a list, or turn testers off in some projects")?;
    Ok((says(n), more[n..].to_vec()))
}

// ---------- projects ----------

/// The project a folder belongs to: the main folder of its git repo, as a real path. A folder is a worktree of another repo only
/// when that repo lists it: a file in the folder could name any repo. None: in no repo.
pub fn project_of(dir: &Path) -> Option<PathBuf> {
    let real = dir.canonicalize().ok()?;
    let top = real.ancestors().find(|p| p.join(".git").symlink_metadata().is_ok())?;
    let git = top.join(".git");
    // the path a small file of git names; it may be relative to the file
    let names = |f: &Path| {
        let small = f.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() < 8192);
        let text = small.then(|| fs::read_to_string(f).ok())??;
        let path = crate::wsl::from_wsl(text.strip_prefix("gitdir:").unwrap_or(&text).trim());
        f.parent()?.join(path).canonicalize().ok()
    };
    let main = || {
        let entry = names(&git)?;   // <repo>/.git/worktrees/<name>
        let (trees, dot_git) = (entry.parent()?, entry.ancestors().nth(2)?);
        let listed = trees.ends_with(".git/worktrees") && names(&entry.join("gitdir")) == Some(git.clone());
        listed.then(|| dot_git.parent().map(PathBuf::from))?
    };
    Some(main().unwrap_or_else(|| top.into()))
}

/// The project of a chat's folder, as the app's own copy of its switch names it; null: none.
pub(super) fn project_at(cwd: &str) -> Value {
    json!(project_of(Path::new(cwd)).and_then(|p| p.to_str().map(String::from)))
}

// ---------- the file ----------

/// One change the user makes on the page. `project` None: the list for everything.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Lists(Lists),
    Nobody(Nobody),
    Voice(Voice),
    Add { project: Option<String>, app: String },
    Remove { project: Option<String>, app: String },
    Testers { project: String, on: bool },
    WindowsPrograms { project: String, on: bool },
    /// All that is set for a project.
    Forget { project: String },
}

pub(super) struct Loaded {
    pub(super) rules: Rules,
    /// Why the file does not count: "broken" or "new". It stays as it is until the user changes something.
    problem: Option<&'static str>,
}

pub(super) struct Store {
    sys: System,
    file: PathBuf,
    now: Mutex<Option<Loaded>>,
}

impl Store {
    pub(super) fn new(sys: System, state: &Path) -> Store {
        Store { sys, file: state.join("desk-rules.json"), now: Mutex::default() }
    }

    fn read(&self) -> Loaded {
        // a damaged file may have been stricter than the start, so it closes everything
        let written = || self.file.symlink_metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        let start = |problem: Option<_>| match problem {
            Some(_) => Loaded { rules: Rules { closed: Some(written().map_or(0, |t| t.as_nanos() as u64)), voice: Voice::Practorum, ..Default::default() }, problem },
            None => Loaded { rules: Rules::default(), problem },
        };
        if self.file.symlink_metadata().is_err_and(|e| e.kind() == ErrorKind::NotFound) {
            // a save that moved the damaged one away did not end
            return start(self.bad().exists().then_some("broken"));
        }
        let Some(mut v) = read_plain(&self.file, META_MAX) else { return start(Some("broken")) };
        let version = match v.as_object_mut().and_then(|o| o.remove("version")).and_then(|n| n.as_u64()) {
            Some(n @ (VERSION | 2)) => n,
            Some(n) if n > VERSION => return start(Some("new")),
            _ => return start(Some("broken")),
        };
        let Ok(mut rules) = serde_json::from_value::<Rules>(v) else { return start(Some(if version > VERSION { "new" } else { "broken" })) };
        rules.projects.values_mut().for_each(|p| p.windows_programs &= self.sys == System::Windows);
        Loaded { rules, problem: None }
    }

    pub(super) fn with<T>(&self, f: impl FnOnce(&mut Loaded) -> T) -> T {
        f(lock(&self.now).get_or_insert_with(|| self.read()))
    }

    pub(super) fn rules(&self) -> Rules {
        self.with(|l| l.rules.clone())
    }

    /// Before any agent runs: from then on the file counts for nothing.
    fn start(&self) {
        let _ = self.mark(&self.rules());   // a start that cannot write it opens no job
    }

    fn jobs_file(&self) -> PathBuf {
        self.file.with_file_name("desk-jobs-on")
    }

    /// Whether `mark` was ever needed here, and could be written.
    pub(super) fn marked(&self) -> bool {
        self.jobs_file().exists()
    }

    /// The engine closes the folder of the jobs to every agent from when this file is there (practorum/desk_job.py `wanted`), and
    /// opens no job before. It costs the agents something, so it is made when jobs get their first app. It is never removed: a
    /// job may still run when the last app goes.
    fn mark(&self, rules: &Rules) -> Result<(), String> {
        let file = self.jobs_file();
        if !rules.beyond_chats(self.sys) || self.marked() { return Ok(()) }
        fs::write(&file, "").map_err(|e| format!("{}: {e}", file.display()))
    }

    fn bad(&self) -> PathBuf {
        self.file.with_extension("json.bad")
    }

    fn write(&self, rules: &Rules, problem: bool) -> Result<(), String> {
        if problem {
            let kept = fs::rename(&self.file, self.bad());
            kept.or_else(|e| if e.kind() == ErrorKind::NotFound { Ok(()) } else { Err(e.to_string()) })?;   // gone, or moved by a save that failed later
        }
        let mut v = json!(rules);
        v["version"] = json!(VERSION);
        crate::permissions::write_json(&self.file, &v)?;
        #[cfg(unix)]
        let _ = fs::set_permissions(&self.file, std::os::unix::fs::PermissionsExt::from_mode(0o600));
        Ok(())
    }

    /// The app a name the user typed stands for, as it goes on a list that has `had`, and its own name.
    fn listed(&self, typed: &str, had: &[App], find: impl Fn(&str) -> Option<App>) -> Result<(App, String), String> {
        let name = app_name(typed)?;
        if name.is_empty() { return Err("type the name of an app".into()) }
        let found = app_by(&name, had, find);
        if never(self.sys, &name, &name) || found.as_ref().is_some_and(|f| never(self.sys, &name, &f.1) || never(self.sys, &f.0, &f.1)) {
            return Err(format!("{name} is on the deny list: the agent never operates it"));
        }
        let Some((real, id)) = found else { return Err(format!("“{name}” was not found on this {}", self.sys.computer())) };
        Ok(((name, id), real))
    }

    /// `find`: the app a name stands for, its own name and the id.
    fn changed(&self, old: &Rules, change: Change, find: impl Fn(&str) -> Option<App>) -> Result<Rules, String> {
        // a project whose folder is gone can still be changed
        let key = |p: String| {
            if old.projects.contains_key(Path::new(&p)) { return Ok(PathBuf::from(p)) }
            crate::permissions::known(&p)?;
            project_of(Path::new(&p)).ok_or(format!("{p} is not a git repository"))
        };
        let mut new = Rules { closed: None, ..old.clone() };
        match change {
            Change::Lists(l) => new.lists = l,
            Change::Voice(v) => new.voice = v,
            Change::Nobody(mut n) => {
                if let Nobody::Allow(ticks) = &mut n {
                    ticks.sort();
                    ticks.dedup();
                }
                new.nobody = n;
            }
            Change::Add { project, app } => {
                let project = project.map(key).transpose()?;
                let (app, real) = self.listed(&app, new.list(project.clone()), find)?;
                let name = app.0.clone();
                new.found.insert(app.1.clone(), real);
                let list = new.list(project);
                if !list.iter().any(|a| same(a, &app)) {
                    list.retain(|a| a.0.to_lowercase() != name.to_lowercase());   // the name means another app now
                    list.push(app);
                }
                if list.len() > MAX_APPS { return Err(format!("at most {MAX_APPS} apps")) }
            }
            Change::Remove { project, app } => new.list(project.map(key).transpose()?).retain(|a| label(&a.0) != app),   // the page knows it as it is shown
            Change::Testers { project, on } => new.projects.entry(key(project)?).or_default().testers = on,
            Change::WindowsPrograms { project, on } => {
                if on && self.sys != System::Windows { return Err("this switch is there on Windows only".into()) }
                new.projects.entry(key(project)?).or_default().windows_programs = on;
            }
            Change::Forget { project } => _ = new.projects.remove(Path::new(&project)),
        }
        new.projects.retain(|_, p| *p != Project::default());
        new.keep_found();
        Ok(new)
    }

    /// `ask`: the user's yes to what gets wider, which no page can give. Nothing is locked while it is open. `chats`: those with
    /// computer use on now, with their titles when asked for. `close`: turns it off in one that the dialog had no room for.
    fn set(&self, change: Change, chats: impl Fn(bool) -> Vec<Chat>, find: impl Fn(&str) -> Option<App>, close: impl Fn(&str) -> Result<(), String>, ask: impl FnOnce(&[String]) -> bool) -> Result<(), String> {
        let old = self.rules();
        let new = self.changed(&old, change, find)?;
        if new == old { return Ok(()) }
        let before = chats(true);
        let (more, left) = fitting(self.sys, &old, &new, &before)?;
        if !more.is_empty() {
            if !ask(&more) { return Err("nothing changed: the user did not agree".into()) }
        }
        // a title needs the rules, whose lock is held the second time
        let same = |before: Vec<&Chat>| {
            let now = chats(false);
            let same = if more.is_empty() {
                fitting(self.sys, &old, &new, &now)?.0.is_empty()   // nobody was asked, so nobody may gain
            } else {
                now.iter().map(|c| (&c.id, &c.copy)).eq(before.iter().map(|c| (&c.id, &c.copy)))
            };
            if same { Ok(()) } else { Err("the chats changed in the meantime, so nothing was saved: try again".to_string()) }
        };
        same(before.iter().collect())?;
        left.iter().try_for_each(|c| close(&c.id))?;   // before anything gets wider
        self.with(|l| {
            if l.rules != old { return Err("the rules changed in the meantime, so nothing was saved: try again".into()) }
            // a chat that the user confirms from here on waits for the new rules (`App::allow`)
            same(before.iter().filter(|c| !left.iter().any(|l| l.id == c.id)).collect())?;
            let marked = self.mark(&new);   // before they count
            if more.is_empty() && (marked.is_ok() || old.beyond_chats(self.sys)) { l.rules = Rules { closed: old.closed, ..new.clone() } }   // less counts also when the file cannot be written
            marked?;
            self.write(&new, l.problem.is_some())?;
            *l = Loaded { rules: new.clone(), problem: None };
            Ok(())
        })
    }
}

impl Store {
    /// An app task with its apps and its answer for nobody there: `save` has the engine save the automation and gives what it is
    /// now. Both are saved, or neither: the dialog first, then the engine, then the rules. `project`: the one of its repo.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn save_task(&self, name: &str, project: &Path, apps: &[String], nobody: Option<Nobody>, find: impl Fn(&str) -> Option<App>,
                            ask: impl FnOnce(&[String]) -> bool, save: impl FnOnce() -> Result<Tied, String>) -> Result<(), String> {
        let old = self.rules();
        let mut new = Rules { closed: None, ..old.clone() };
        let had = old.automations.get(name).map(|a| a.apps.clone()).unwrap_or_default();
        let mut list: Vec<App> = vec![];
        for typed in apps {
            let (app, real) = self.listed(typed, &had, &find)?;
            new.found.insert(app.1.clone(), real);
            if !list.iter().any(|a| same(a, &app)) { list.push(app) }
        }
        if list.len() > MAX_APPS { return Err(format!("at most {MAX_APPS} apps")) }
        let tied = old.automations.get(name).and_then(|a| a.tied.clone());
        new.automations.insert(name.into(), Auto { apps: list, nobody, tied });
        if new.apps_for(&Scope::Automation { name, project }).is_empty() { return Err("an app task needs at least one app on its list".into()) }
        new.keep_found();
        let (more, _) = fitting(self.sys, &old, &new, &[])?;   // no chat gains by it
        if !more.is_empty() && !ask(&more) { return Err("nothing changed: the user did not agree".into()) }
        let tied = save()?;
        if let Some(a) = new.automations.get_mut(name) { a.tied = Some(tied) }
        self.with(|l| {
            // shortcut: the engine has saved it by now; it stays tied to what was saved before, so it cannot use apps until it is saved again
            if l.rules != old { return Err("the rules changed in the meantime, so its apps were not saved: save it again".into()) }
            self.mark(&new)?;
            self.write(&new, l.problem.is_some())?;
            *l = Loaded { rules: new, problem: None };
            Ok(())
        })
    }

    /// An automation is gone: its apps and what it was tied to go too. Less needs no dialog, and counts also when the file cannot
    /// be written.
    pub(super) fn forget_automation(&self, name: &str) {
        self.with(|l| {
            if !l.rules.automations.contains_key(name) { return }
            let mut new = l.rules.clone();
            new.automations.remove(name);
            new.keep_found();
            if l.problem.is_none() { let _ = self.write(&new, false); }   // a file that does not count stays as it is
            l.rules = new;
        })
    }

    /// Remove an automation: its rules first, then the engine's entry with `remove`. Less needs no yes, a new one of this name
    /// starts with none, and its rules stay gone when `remove` fails.
    pub(super) fn remove_automation<T>(&self, name: &str, remove: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        self.forget_automation(name);
        remove()
    }

    /// The rules of each automation `known` does not name go: one removed outside the app (`practorum automation remove`).
    pub(super) fn keep_automations(&self, known: impl Fn(&str) -> bool) {
        for name in self.rules().automations.keys().filter(|n| !known(n)) {
            self.forget_automation(name);
        }
    }
}

/// Called when the app starts.
pub fn load() {
    super::APP.rules.start();
}

/// Remove an automation (lib.rs `delete_automation`): its rules go first, then `remove` removes the engine's entry.
pub fn remove_automation<T>(name: &str, remove: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    super::APP.rules.remove_automation(name, remove)
}

/// At the start: the rules of automations the engine no longer lists go. That narrows, so no dialog.
pub fn keep_automations(known: impl Fn(&str) -> bool) {
    super::APP.rules.keep_automations(known);
}

/// Save an app task and its rules (lib.rs `save_app_task`), with the dialog of the system where it gives more.
pub fn save_task(app: &AppHandle, name: &str, repo: &str, apps: &[String], nobody: Option<Nobody>, save: impl FnOnce() -> Result<Tied, String>) -> Result<(), String> {
    let project = project_of(Path::new(repo)).ok_or(format!("{repo} is not a git repository"))?;
    let find = |name: &str| super::DESK.as_ref()?.app_of(name);
    let saved = super::APP.rules.save_task(name, &project, apps, nobody, find, |more| {
        crate::permissions::ask_native(app, "Give agents more access?", &more.join("\n\n"), "Allow", None) == Some(true)
    }, save);
    if let Some(desk) = super::DESK.as_ref() { desk.lists_changed() }
    super::APP.changed();
    saved
}

/// The names of a chat's own list, when the window showed another one or the chat uses another one now: that must not become
/// the chat's own.
pub(crate) fn own_list(chat: &str, shown: Option<&Value>) -> Option<Vec<String>> {
    if shown.is_none() { super::APP.chat_now(chat).1?; }
    let own = super::APP.confirmed().get(chat).map(own_of).unwrap_or_default();
    Some(own.into_iter().map(|a| a.0).filter(|a| !crate::computer::denied(a)).collect())
}

// ---------- commands ----------

fn view(rules: &Rules, problem: Option<&str>, saved: &[Value]) -> Value {
    let names = |apps: &[App]| apps.iter().map(|a| json!({ "name": label(&a.0), "id": label(&a.1), "real": rules.real(a) })).collect::<Vec<_>>();
    let mut projects: BTreeMap<PathBuf, (String, Project)> = rules.projects.iter()
        .map(|(p, set)| (p.clone(), (p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned(), set.clone()))).collect();
    for s in saved {
        let Some(p) = s["repo"].as_str().and_then(|r| project_of(Path::new(r))) else { continue };
        let name = s["name"].as_str().unwrap_or("").to_string();
        match projects.get_mut(&p) {
            Some(known) => known.0 = name,
            None if s["archived"] != true => _ = projects.insert(p, (name, Project::default())),
            None => {}
        }
    }
    let mut projects: Vec<_> = projects.into_iter().collect();
    projects.sort_by_key(|p| p.1.0.to_lowercase());
    json!({
        "lists": rules.lists, "all": names(&rules.all), "nobody": rules.nobody, "problem": problem,
        // an app task's own list and answer, for its form; null: as in Settings
        "automations": rules.automations.iter().map(|(n, a)| (n.clone(), json!({ "apps": names(&a.apps), "nobody": a.nobody }))).collect::<serde_json::Map<_, _>>(),
        "projects": projects.iter().map(|(repo, (name, p))| json!({
            "name": label(name), "repo": repo, "apps": names(&p.apps), "testers": p.testers, "windows_programs": p.windows_programs,
            "gone": project_of(repo).as_ref() != Some(repo),
        })).collect::<Vec<_>>(),
    })
}

/// The page's rules, and what works on this system.
#[tauri::command(async)]
pub fn desk_rules() -> Value {
    let (rules, problem) = super::APP.rules.with(|l| (l.rules.clone(), l.problem));
    let mut v = view(&rules, problem, &crate::projects::load_or_empty(&crate::state_dir()));
    let sys = System::here();
    v["system"] = json!({ "name": sys.name(), "windows": sys == System::Windows, "linux": matches!(sys, System::X11 | System::Wayland) });
    if let Some(a) = super::about() {
        v["works"] = json!({ "look": a.look, "act": a.act, "mouse": a.mouse, "missing": a.missing });
    }
    v
}

#[tauri::command(async)]
pub fn set_desk_rules(app: AppHandle, change: Change) -> Result<Value, String> {
    let title = |id: &str, titled: bool| if titled { super::chat_title(id) } else { String::new() };
    let chats = |titled| super::APP.confirmed().into_iter().filter(|c| is_on(&c.1)).map(|(id, copy)| Chat { title: title(&id, titled), id, copy }).collect();
    let find = |name: &str| super::DESK.as_ref()?.app_of(name);
    let saved = super::APP.rules.set(change, chats, find, |chat| super::switched_off(chat, false), |more| {
        crate::permissions::ask_native(&app, "Give agents more access?", &more.join("\n\n"), "Allow", None) == Some(true)
    });
    // also when it failed: less counts already, and a chat may be off
    if let Some(desk) = super::DESK.as_ref() { desk.lists_changed() }
    super::APP.changed();
    saved.map(|()| desk_rules())
}
