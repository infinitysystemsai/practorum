// The folders in which an agent and the app leave files for each other (`desk` and `browser` of a chat, and others). The agent can swap a folder for a link at any moment, so on Unix each folder is opened once,
// step by step and never through a link, and everything in it is done in that open folder, not by its path.

use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub struct Folder {
    path: PathBuf,
    #[cfg(unix)]
    open: File,
}

#[cfg(unix)]
mod at {
    use super::*;
    use std::ffi::CString;
    use std::os::fd::{AsRawFd as _, FromRawFd as _};

    pub fn open(dir: &File, name: &str, flags: i32) -> io::Result<File> {
        let name = CString::new(name)?;
        let mode: libc::c_uint = 0o600;
        let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags | libc::O_NOFOLLOW | libc::O_CLOEXEC, mode) };
        if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(unsafe { File::from_raw_fd(fd) }) }
    }

    fn done(r: i32) -> io::Result<()> {
        if r == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    pub fn rename(dir: &File, from: &str, to: &str) -> io::Result<()> {
        let (from, to, d) = (CString::new(from)?, CString::new(to)?, dir.as_raw_fd());
        done(unsafe { libc::renameat(d, from.as_ptr(), d, to.as_ptr()) })
    }

    pub fn remove(dir: &File, name: &str) -> io::Result<()> {
        let name = CString::new(name)?;
        done(unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) })
    }

    pub fn make(dir: &File, name: &str) -> io::Result<()> {
        let name = CString::new(name)?;
        done(unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) })
    }
}

#[cfg(unix)]
impl Folder {
    pub fn open(path: &Path) -> Option<Folder> {
        let mut o = fs::OpenOptions::new();
        std::os::unix::fs::OpenOptionsExt::custom_flags(o.read(true), libc::O_NOFOLLOW | libc::O_DIRECTORY);
        Some(Folder { path: path.into(), open: o.open(path).ok()? })
    }
    pub fn sub(&self, name: &str) -> Option<Folder> {
        Some(Folder { path: self.path.join(name), open: at::open(&self.open, name, libc::O_RDONLY | libc::O_DIRECTORY).ok()? })
    }
    fn file(&self, name: &str) -> io::Result<File> {
        at::open(&self.open, name, libc::O_RDONLY | libc::O_NONBLOCK)
    }
    /// A new file: there is none yet, nor a link.
    pub fn create(&self, name: &str) -> io::Result<File> {
        at::open(&self.open, name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
    }
    pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        at::rename(&self.open, from, to)
    }
    pub fn remove(&self, name: &str) {
        let _ = at::remove(&self.open, name);
    }
    pub fn make(&self, name: &str) {
        let _ = at::make(&self.open, name);
    }
}

#[cfg(not(unix))]
impl Folder {
    pub fn open(path: &Path) -> Option<Folder> {
        fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()).then(|| Folder { path: path.into() })
    }
    pub fn sub(&self, name: &str) -> Option<Folder> {
        Folder::open(&self.path.join(name))
    }
    fn file(&self, name: &str) -> io::Result<File> {
        let mut o = fs::OpenOptions::new();
        crate::no_follow(o.read(true));
        o.open(self.path.join(name))
    }
    pub fn create(&self, name: &str) -> io::Result<File> {
        File::create_new(self.path.join(name))
    }
    pub fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        fs::rename(self.path.join(from), self.path.join(to))
    }
    pub fn remove(&self, name: &str) {
        let _ = fs::remove_file(self.path.join(name));
    }
    pub fn make(&self, name: &str) {
        let _ = fs::create_dir(self.path.join(name));
    }
}

/// `Folder::put` in the folder at `dir`, for the one who shows why it failed.
pub fn put(dir: &Path, sub: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
    Folder::open(dir).ok_or("no such folder")?.put(sub, name, bytes).map_err(|e| e.to_string())
}

impl Folder {
    /// The names of some files. Read by the path: names alone can do no harm, and what is done with one is done in here.
    pub fn names(&self) -> Vec<String> {
        fs::read_dir(&self.path).into_iter().flatten().flatten().take(1000).filter_map(|f| f.file_name().into_string().ok()).collect()
    }
    /// A plain file of at most `max` bytes.
    pub fn read(&self, name: &str, max: u64) -> Option<Vec<u8>> {
        let f = self.file(name).ok().filter(|f| f.metadata().is_ok_and(|m| m.is_file() && m.len() <= max))?;
        let mut b = vec![];
        f.take(max).read_to_end(&mut b).ok()?;
        Some(b)
    }
    pub fn modified(&self, name: &str) -> Option<SystemTime> {
        self.file(name).ok()?.metadata().ok()?.modified().ok()
    }
    /// In one step: nobody reads half of it.
    pub fn write(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let tmp = format!("{name}.tmp");
        self.remove(&tmp);
        self.create(&tmp)?.write_all(bytes)?;
        self.rename(&tmp, name)
    }
    /// The same in the folder `sub`, which is made when there is none.
    pub fn put(&self, sub: &str, name: &str, bytes: &[u8]) -> io::Result<()> {
        self.make(sub);
        self.sub(sub).ok_or(io::ErrorKind::NotADirectory)?.write(name, bytes)
    }
}
