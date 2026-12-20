// What /proc and the desktop entries say about the apps of this user. What each answer means is in rules.rs.

use std::fs;
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::read::{Installed, Proc};
use super::rules::{self, Kit};

/// A file that a program may have put there itself: only a real one that is not too long, and nobody waits for it.
fn short_file(path: &Path) -> io::Result<String> {
    const MOST: u64 = 64 * 1024;
    let f = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    let of = f.metadata()?;
    if !of.is_file() || of.len() > MOST {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut out = String::new();
    f.take(MOST).read_to_string(&mut out)?;
    Ok(out)
}

pub fn process(pid: i32) -> Option<Proc> {
    let dir = PathBuf::from(format!("/proc/{pid}"));
    let (parent, started) = rules::stat(&String::from_utf8_lossy(&fs::read(dir.join("stat")).ok()?))?;
    let exe = fs::read_link(dir.join("exe")).map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let label = fs::read_to_string(dir.join("attr/current")).unwrap_or_default();
    let id = match short_file(&dir.join("root/.flatpak-info")) {
        // the app itself is inside its box; on the bus is the one process that speaks for it
        Ok(_) if !exe.ends_with("/xdg-dbus-proxy") => String::new(),
        Ok(info) => rules::id(&exe, Some(&info), ""),
        Err(e) if e.kind() == ErrorKind::NotFound => rules::id(&exe, None, label.trim_matches(['\0', '\n'])),
        Err(_) => String::new(),
    };
    Some(Proc { pid, parent, started, id, exe })
}

/// Every process of this user.
pub fn processes() -> Vec<Proc> {
    let me = unsafe { libc::getuid() };
    let all = fs::read_dir("/proc").into_iter().flatten().flatten();
    all.filter_map(|d| d.file_name().to_str()?.parse().ok().filter(|_| d.metadata().is_ok_and(|m| m.uid() == me))).filter_map(process).collect()
}

/// By what lies beside the program or is loaded in it.
pub fn built_with(pid: i32) -> Kit {
    let beside = fs::read_link(format!("/proc/{pid}/exe")).ok().and_then(|e| e.parent().map(|d| d.join("chrome_100_percent.pak")));
    if beside.is_some_and(|f| f.exists()) {
        return Kit::Chromium;
    }
    let maps = fs::read(format!("/proc/{pid}/maps")).unwrap_or_default();
    let maps = String::from_utf8_lossy(&maps);
    if ["libQt5Core", "libQt6Core"].iter().any(|q| maps.contains(q)) { Kit::Qt } else { Kit::Other }
}

/// Only what is installed for the whole computer: in the home folder an agent could give any program any name.
const ENTRIES: [&str; 4] = ["/usr/share/applications", "/usr/local/share/applications", "/var/lib/flatpak/exports/share/applications", "/var/lib/snapd/desktop/applications"];
const PROGRAMS: [&str; 5] = ["/usr/local/bin", "/usr/bin", "/bin", "/usr/games", "/snap/bin"];

/// Read again after a minute: each request asks for it.
pub fn installed() -> Vec<Installed> {
    static LAST: Mutex<Option<(Instant, Vec<Installed>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref().is_none_or(|l| l.0.elapsed() > Duration::from_secs(60)) {
        let lang = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())).unwrap_or_default();
        let files = ENTRIES.iter().filter_map(|d| fs::read_dir(d).ok()).flatten().flatten().map(|f| f.path());
        let all = files.filter(|f| f.extension().is_some_and(|e| e == "desktop")).filter_map(|f| one(&fs::read_to_string(f).ok()?, &lang)).collect();
        *last = Some((Instant::now(), all));
    }
    last.as_ref().map(|l| l.1.clone()).unwrap_or_default()
}

fn one(text: &str, lang: &str) -> Option<Installed> {
    let entry = rules::entry(text, lang)?;
    let file = if entry.program.contains('/') { Some(PathBuf::from(&entry.program)) } else { PROGRAMS.iter().map(|d| Path::new(d).join(&entry.program)).find(|f| f.exists()) };
    let program = file.and_then(|f| fs::canonicalize(f).ok());
    if program.is_none() && entry.id.is_none() {
        return None;
    }
    let program = program.unwrap_or_default();
    let mut head = [0; 4];
    let elf = fs::File::open(&program).and_then(|mut f| f.read_exact(&mut head)).is_ok() && head == *b"\x7fELF";
    // these start the app of somebody else
    let other = program.file_name().is_some_and(|f| f == "snap" || f == "flatpak");
    Some(Installed { entry, program: program.to_string_lossy().into_owned(), binary: elf && !other })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_an_app_is_read_only_when_it_is_a_short_real_one() {
        let dir = std::env::temp_dir().join(format!("desk-proc-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let at = |n: &str| dir.join(n);
        fs::write(at("good"), "[Application]").unwrap();
        fs::write(at("big"), vec![b'a'; 64 * 1024 + 1]).unwrap();
        std::os::unix::fs::symlink(at("good"), at("link")).unwrap();
        let pipe = std::ffi::CString::new(at("pipe").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        assert_eq!(short_file(&at("good")).unwrap(), "[Application]");
        // not "there is none", which would mean that it is no Flatpak
        for bad in ["big", "link", "pipe", "."] {
            let t = Instant::now();
            assert_ne!(short_file(&at(bad)).unwrap_err().kind(), ErrorKind::NotFound, "{bad}");
            assert!(t.elapsed() < Duration::from_secs(1));
        }
        assert_eq!(short_file(&at("none")).unwrap_err().kind(), ErrorKind::NotFound);
        fs::remove_dir_all(dir).unwrap();
    }
}
