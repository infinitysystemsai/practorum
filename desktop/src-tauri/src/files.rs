//! The Files panel: read one file of a folder for the preview (text, image or PDF pages), save an edited text file
//! (refused when it changed on disk since it was read), open a file in its default app or show it in Finder.
//! The webview names the folder and the path, so both are checked here.

use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, UNIX_EPOCH};
use crate::grants::NoGrants as _;

const PREVIEW_CAP: u64 = 1024 * 1024;
const IMAGE_CAP: u64 = 10 * 1024 * 1024;

/// `path` resolved inside `root`: relative, no `..`, and no symlink that leads out of `root`.
pub(crate) fn inside(root: &str, path: &str) -> Result<PathBuf, String> {
    let rel = Path::new(path);
    if path.is_empty() || rel.is_absolute() || rel.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
        return Err("path must be relative and stay inside the folder".into());
    }
    crate::still_there(Path::new(root))?;
    let root = Path::new(root).canonicalize().map_err(|_| "folder not found".to_string())?;
    let full = root.join(rel).canonicalize().map_err(|_| "file not found".to_string())?;
    if !full.starts_with(&root) {
        return Err("path leads outside the folder".into());
    }
    if !full.is_file() {
        return Err("not a file".into());
    }
    Ok(full)
}

pub(crate) fn read_capped(full: &Path) -> Result<String, String> {
    let mut bytes = Vec::new();
    fs::File::open(full)
        .and_then(|f| f.take(PREVIEW_CAP + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > PREVIEW_CAP {
        return Err("too large to preview (over 1 MB)".into());
    }
    if bytes.contains(&0) {
        return Err("binary file".into());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[tauri::command(async)]
pub fn read_file(root: String, path: String) -> Result<String, String> {
    crate::permissions::known(&root)?;
    read_capped(&inside(&root, &path)?)
}

/// What a file is on disk now: its modification time (ns) and size. The panel takes it before it reads a file
/// and hands it back on save, so an edit never silently replaces a change made meanwhile by another program.
fn stamp_of(full: &Path) -> Result<String, String> {
    let m = fs::metadata(full).map_err(|_| "file not found".to_string())?;
    let ns = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    Ok(format!("{ns}-{}", m.len()))
}

#[tauri::command(async)]
pub fn file_stamp(root: String, path: String) -> Result<String, String> {
    crate::permissions::known(&root)?;
    stamp_of(&inside(&root, &path)?)
}

/// The message a save gets when the file changed on disk since it was read; the panel offers reload or overwrite.
pub const CHANGED_ON_DISK: &str = "changed on disk since you opened it";

/// The file a write of `path` goes to: its folder resolves inside `root`, and the file is never a symlink.
/// An edit (`create` false) replaces a regular file; a new file (`create`) is not there yet, and missing folders are made.
pub(crate) fn write_target(root: &str, path: &str, create: bool) -> Result<PathBuf, String> {
    let rel = Path::new(path);
    if path.is_empty() || rel.is_absolute() || path.chars().any(char::is_control)
        || rel.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
        return Err("path must be relative and stay inside the folder".into());
    }
    let parts: Vec<_> = rel.components().filter(|c| matches!(c, Component::Normal(_))).map(|c| c.as_os_str()).collect();
    if parts.iter().any(|p| p.eq_ignore_ascii_case(".git")) {
        return Err("files under .git are not edited here".into()); // its hooks would run code
    }
    let (name, dirs) = parts.split_last().ok_or("path must name a file")?;
    crate::still_there(Path::new(root))?;
    let root = Path::new(root).canonicalize().map_err(|_| "folder not found".to_string())?;
    // the deepest folder that is there must resolve inside root; only what is missing below it is made
    let (mut have, mut probe) = (0, root.clone());
    for p in dirs {
        probe.push(p);
        if fs::symlink_metadata(&probe).is_err() {
            break;
        }
        have += 1;
    }
    let mut dir = root.join(dirs[..have].iter().collect::<PathBuf>()).canonicalize().map_err(|_| "folder not found".to_string())?;
    if !dir.starts_with(&root) {
        return Err("path leads outside the folder".into());
    }
    if !dir.is_dir() {
        return Err("not a folder".into());
    }
    // where the folder really is, not how the path spells it: a symlink into .git must not pass
    if in_git_dir(&root, &dir) {
        return Err("files under .git are not edited here".into());
    }
    if have < dirs.len() && !create {
        return Err("folder not found".into());
    }
    for p in &dirs[have..] {
        dir.push(p);
        fs::create_dir(&dir).map_err(|e| format!("could not make the folder: {e}"))?;
    }
    let full = dir.join(name);
    match fs::symlink_metadata(&full) {
        Ok(m) if m.file_type().is_symlink() => Err("will not write through a symlink".into()),
        Ok(m) if !m.is_file() => Err("not a file".into()),
        Ok(_) if create => Err("there is a file of that name already".into()),
        Ok(_) => Ok(full),
        Err(_) if create => Ok(full),
        Err(_) => Err("file not found".into()),
    }
}

/// True when the canonical folder `dir` (inside the canonical `root`) is a `.git` folder or inside one, or inside
/// the root's git dir or common git dir (a worktree's or a `.git` file's real git folder may have another name).
fn in_git_dir(root: &Path, dir: &Path) -> bool {
    if dir.strip_prefix(root).map_or(true, |rel| rel.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))) {
        return true;
    }
    ["--git-dir", "--git-common-dir"].iter().any(|flag| {
        crate::git(root, &["rev-parse", flag]).ok()
            .and_then(|g| root.join(g.trim()).canonicalize().ok())
            .is_some_and(|g| dir.starts_with(g))
    })
}

/// Replace (or make) a text file in one rename, keeping its permissions.
fn write_atomic(full: &Path, text: &str) -> Result<(), String> {
    if text.len() as u64 > PREVIEW_CAP {
        return Err("too large to save here (over 1 MB)".into());
    }
    if text.contains('\0') {
        return Err("binary content is not saved here".into());
    }
    let perms = match fs::metadata(full) {
        Ok(m) => {
            read_capped(full)?; // only a file the editor could open: text, within the cap
            Some(m.permissions())
        }
        Err(_) => None,
    };
    let name = full.file_name().unwrap_or_default().to_string_lossy();
    let tmp = full.with_file_name(format!(".{name}.practorum-{}.tmp", std::process::id()));
    let done = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)
        .and_then(|mut f| { f.write_all(text.as_bytes())?; f.sync_all() })
        .and_then(|_| perms.map_or(Ok(()), |p| fs::set_permissions(&tmp, p)))
        .and_then(|_| fs::rename(&tmp, full));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done.map_err(|e| format!("could not save: {e}"))
}

/// Save a text file of the folder: an edited one, or (with `create`) a new one, e.g. a spec saved from a chat
/// (never over an existing file). With `expect` (the stamp taken when it was read) a file that changed since is
/// not replaced. Returns the file's new stamp.
#[tauri::command(async)]
pub fn write_file(root: String, path: String, text: String, create: Option<bool>, expect: Option<String>) -> Result<String, String> {
    crate::permissions::known(&root)?;
    let full = write_target(&root, &path, create.unwrap_or(false))?;
    if expect.is_some_and(|e| stamp_of(&full).ok() != Some(e)) {
        return Err(CHANGED_ON_DISK.into());
    }
    write_atomic(&full, &text)?;
    stamp_of(&full)
}

/// The image type its first bytes show, if any (never the file name: a renamed file must not pass).
fn image_type(head: &[u8]) -> Option<&'static str> {
    match head {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    bytes.chunks(3).flat_map(|c| {
        let n = c.iter().enumerate().fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        (0..=c.len()).map(move |i| A[(n >> (18 - 6 * i) & 63) as usize] as char)
    }).collect() // no padding: a data: URL does not need it
}

/// An image of the folder as a data: URL for the preview (PNG, JPEG, GIF or WebP, up to 10 MB).
#[tauri::command(async)]
pub fn read_image(root: String, path: String) -> Result<String, String> {
    let root = crate::wsl::from_wsl(&root);   // the engine names the pictures it keeps
    crate::permissions::known(&root)?;
    let full = inside(&root, &path)?;
    let mut bytes = Vec::new();
    fs::File::open(&full).and_then(|f| f.take(IMAGE_CAP + 1).read_to_end(&mut bytes)).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > IMAGE_CAP {
        return Err("too large to preview (over 10 MB)".into());
    }
    let kind = image_type(&bytes).ok_or("not a PNG, JPEG, GIF or WebP image")?;
    Ok(format!("data:{kind};base64,{}", base64(&bytes)))
}

/// argv that opens a file: a picture or a PDF in its own app (they cannot run anything), anything else in the default
/// text editor with `open -t`, which never runs it (a list of "dangerous" extensions is never complete, so this is a
/// short list of safe ones).
fn open_argv(full: &Path) -> Vec<std::ffi::OsString> {
    let ext = full.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ["png", "jpg", "jpeg", "gif", "webp", "heic", "pdf"].contains(&ext.as_str()) {
        return vec![full.as_os_str().to_owned()];
    }
    vec!["-t".into(), full.as_os_str().to_owned()]
}

#[tauri::command]
pub fn open_file(root: String, path: String) -> Result<(), String> {
    crate::permissions::known(&root)?;
    let full = inside(&root, &path)?;
    #[cfg(target_os = "macos")]
    {
        let st = Command::new("/usr/bin/open").args(open_argv(&full)).status().map_err(|e| e.to_string())?;
        if st.success() { Ok(()) } else { Err(format!("open failed ({st})")) }
    }
    // Linux has no "open in the text editor" (`open -t`): the default app of a script or a .desktop file may run it,
    // so only pictures and PDFs open; anything else is shown in its folder
    #[cfg(not(target_os = "macos"))]
    if open_argv(&full).len() == 1 {
        tauri_plugin_opener::open_path(&full, None::<&str>).map_err(|e| e.to_string())
    } else {
        reveal(&full)
    }
}

/// argv that shows a file in Finder: `open -R` only selects it, it never opens or runs it.
fn reveal_argv(full: &Path) -> Vec<std::ffi::OsString> {
    vec!["-R".into(), full.as_os_str().to_owned()]
}

#[tauri::command]
pub fn reveal_file(root: String, path: String) -> Result<(), String> {
    reveal(&inside(&root, &path)?)
}

/// Show a file selected in its folder: Finder, or the file manager on Linux (only selects it, never opens it).
pub(crate) fn reveal(full: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let st = Command::new("/usr/bin/open").args(reveal_argv(full)).status().map_err(|e| e.to_string())?;
        if st.success() { Ok(()) } else { Err(format!("could not show it in Finder ({st})")) }
    }
    #[cfg(not(target_os = "macos"))]
    tauri_plugin_opener::reveal_item_in_dir(full).map_err(|e| format!("could not show it in its folder: {e}"))
}

/// What a preview drawn by a macOS tool (PDFKit, textutil, Quick Look) says where that tool is missing.
fn mac_tool(e: std::io::Error, what: &str) -> String {
    if cfg!(target_os = "macos") { format!("could not start the {what}: {e}") } else { "this preview works on macOS only for now: open the file in its own app".into() }
}

const DOWNLOAD_CAP: usize = 20 * 1024 * 1024;

/// Save `bytes` as a new file in `dir`: a safe form of `name`, numbered ("a 2.svg") rather than replacing a file or
/// following a link. Only pictures, web pages and Markdown.
pub(crate) fn save_download_in(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    if bytes.len() > DOWNLOAD_CAP {
        return Err("too large to save (over 20 MB)".into());
    }
    let base = name.rsplit('/').next().unwrap_or("");
    let (stem, ext) = base.rsplit_once('.').unwrap_or((base, ""));
    let ext = ext.to_ascii_lowercase();
    if !["svg", "png", "html", "md"].contains(&ext.as_str()) {
        return Err(format!("cannot save a .{ext} file"));
    }
    let clean: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || " ._-".contains(c) { c } else { '-' }).collect();
    let clean: String = clean.trim_start_matches(['.', ' ']).chars().take(80).collect();
    let stem = if clean.trim().is_empty() { "download".to_string() } else { clean };
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for n in 1..100 {
        let p = dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} {n}.{ext}") });
        match fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            Ok(mut f) => return f.write_all(bytes).map(|_| p).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("too many files with that name in Downloads".into())
}

/// The webview cannot download (no handler), so the core writes a new file into ~/Downloads and never replaces one.
#[tauri::command(async)]
pub fn save_download(name: String, bytes: Vec<u8>) -> Result<String, String> {
    let dir = Path::new(&std::env::var("HOME").map_err(|_| "no home folder")?).join("Downloads");
    save_download_in(&dir, &name, &bytes).map(|p| p.to_string_lossy().into_owned())
}

// ---------- PDF preview ----------
//
// The page's content policy allows images only from the app and data: URLs, and no frames of local files. So the
// pages are drawn here, by macOS's own PDFKit (through osascript's JavaScript bridge: no extra binary, nothing from
// the network), into PNG files in a private temp folder, read back as data: URLs like any previewed image, and the
// folder is removed whatever happens.

const PDF_CAP: u64 = 50 * 1024 * 1024;
const PDF_PAGES: usize = 20;
const PDF_WIDTH: u32 = 1000;
const PDF_TIMEOUT: Duration = Duration::from_secs(30);

/// The text of a page the find bar searches (per page), and the pages whose text it reads at most.
const PDF_TEXT: usize = 20_000;
const PDF_TEXT_PAGES: usize = 2000;

/// argv: the PDF, the output folder, the first page, how many pages, the width in pixels, the text cap per page and the
/// most pages to read text from. Prints {total, texts, cut}: the page count, each page's text (for find), and whether some
/// text was left out (find then asks find_in_pdf).
const PDF_SCRIPT: &str = r#"ObjC.import('PDFKit'); ObjC.import('AppKit')
function run(argv) {
  const [src, out, from, count, width, cap, most] = argv
  const doc = $.PDFDocument.alloc.initWithURL($.NSURL.fileURLWithPath(src))
  if (!doc || doc.isNil()) throw new Error('not a readable PDF')
  if (doc.isLocked) throw new Error('the PDF is locked with a password')
  const n = Math.min(doc.pageCount, Number(from) + Number(count))
  for (let i = Number(from); i < n; i++) {
    const page = doc.pageAtIndex(i), box = page.boundsForBox($.kPDFDisplayBoxMediaBox)
    const w = Number(width), h = Math.max(1, Math.round(w * box.size.height / Math.max(1, box.size.width)))
    const img = page.thumbnailOfSizeForBox($.NSMakeSize(w, Math.min(h, 4 * w)), $.kPDFDisplayBoxMediaBox)
    const png = $.NSBitmapImageRep.imageRepWithData(img.TIFFRepresentation).representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $())
    png.writeToFileAtomically(out + '/' + String(i).padStart(6, '0') + '.png', true)
  }
  const texts = []
  let cut = Number(most) > 0 && doc.pageCount > Number(most)
  for (let i = 0; i < Math.min(doc.pageCount, Number(most)); i++) {
    const s = String(ObjC.unwrap(doc.pageAtIndex(i).string) || '')
    cut = cut || s.length > Number(cap)
    texts.push(s.slice(0, Number(cap)))
  }
  return JSON.stringify({ total: Number(doc.pageCount), texts, cut })
}"#;

/// argv: the PDF and the words (lower case). Prints [{page, text}]: each page (at most FIND_PAGES) whose whole text has
/// them, with a short piece around the first place.
const PDF_FIND_SCRIPT: &str = r#"ObjC.import('PDFKit')
function run(argv) {
  const [src, q, most] = argv, hits = []
  const doc = $.PDFDocument.alloc.initWithURL($.NSURL.fileURLWithPath(src))
  if (!doc || doc.isNil()) throw new Error('not a readable PDF')
  if (doc.isLocked) throw new Error('the PDF is locked with a password')
  for (let i = 0; i < doc.pageCount && hits.length < Number(most); i++) {
    const s = String(ObjC.unwrap(doc.pageAtIndex(i).string) || ''), at = s.toLowerCase().indexOf(q)
    if (at >= 0) hits.push({ page: i, text: s.slice(Math.max(0, at - 30), at + q.length + 40).replace(/\s+/g, ' ') })
  }
  return JSON.stringify(hits)
}"#;
const FIND_PAGES: usize = 200;

/// osascript's JavaScript `script` with a copy of the PDF `full` (`cloned`) and `args`, its output read while it runs (a pipe
/// holds 64 KB, and the script waits on a full one) and killed after PDF_TIMEOUT: its stdout, or the error to show.
fn osa_js(script: &str, full: &Path, args: &[&std::ffi::OsStr], timeout_text: &str) -> Result<Vec<u8>, String> {
    let copy = TempDir::new()?;   // its own: the pages are drawn into another, where every .png counts
    let mut child = Command::new("/usr/bin/osascript").args(["-l", "JavaScript", "-e", script]).arg(cloned(&copy.0, full)).args(args)
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
        .no_grants().spawn().map_err(|e| mac_tool(e, "PDF renderer"))?;
    fn drain(r: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || { let mut b = Vec::new(); if let Some(mut r) = r { let _ = r.read_to_end(&mut b); } b })
    }
    let (stdout, stderr) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let end = Instant::now() + PDF_TIMEOUT;
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err(timeout_text.into());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let (stdout, stderr) = (stdout.join().unwrap_or_default(), stderr.join().unwrap_or_default());
    if !status.success() {
        let locked = String::from_utf8_lossy(&stderr).contains("locked with a password");
        return Err(if locked { "the PDF is locked with a password" } else { "could not draw the PDF" }.into());
    }
    Ok(stdout)
}

/// A temp folder only this process made (0700, a fresh name), removed when dropped.
pub(crate) struct TempDir(pub(crate) PathBuf);

impl TempDir {
    pub(crate) fn new() -> Result<Self, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("practorum-pdf-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);   // a leftover of an earlier process with the same id
        crate::private_dir(&dir).map_err(|e| format!("could not make a temp folder: {e}"))?;
        Ok(TempDir(dir))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A PDF by its first bytes (never its name), within the size cap.
fn check_pdf(full: &Path) -> Result<(), String> {
    let mut head = [0u8; 5];
    let mut f = fs::File::open(full).map_err(|e| e.to_string())?;
    if f.metadata().map_err(|e| e.to_string())?.len() > PDF_CAP {
        return Err("too large to preview (over 50 MB)".into());
    }
    if f.read_exact(&mut head).is_err() || &head != b"%PDF-" {
        return Err("not a PDF file".into());
    }
    Ok(())
}

/// Pages `from` on (at most PDF_PAGES) of the PDF `full`, drawn into `tmp`: (their PNG data: URLs, the page count, the text of
/// each page).
pub(crate) fn render_pdf_into(full: &Path, tmp: &Path, from: usize, count: usize) -> Result<(Vec<String>, usize, Vec<String>, bool), String> {
    let (from_s, count_s, width, cap) = (from.to_string(), count.min(PDF_PAGES).to_string(), PDF_WIDTH.to_string(), PDF_TEXT.to_string());
    let most = if from == 0 { PDF_TEXT_PAGES } else { 0 }.to_string();  // the text only with the first batch (the panel keeps it for find)
    let args = [tmp.as_os_str(), from_s.as_ref(), count_s.as_ref(), width.as_ref(), cap.as_ref(), most.as_ref()];
    let stdout = osa_js(PDF_SCRIPT, full, &args, "the PDF took too long to draw")?;
    let said: serde_json::Value = serde_json::from_slice(&stdout).unwrap_or_default();
    let total = said["total"].as_u64().unwrap_or(0) as usize;
    let texts = said["texts"].as_array().map(|t| t.iter().take(PDF_TEXT_PAGES)
        .map(|x| x.as_str().unwrap_or("").chars().take(PDF_TEXT).collect()).collect()).unwrap_or_default();
    let mut files: Vec<PathBuf> = fs::read_dir(tmp).map_err(|e| e.to_string())?.filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "png")).collect();
    files.sort();
    let pages = files.iter().take(PDF_PAGES).map(|p| {
        let bytes = fs::read(p).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > IMAGE_CAP || image_type(&bytes) != Some("image/png") {
            return Err("could not draw the PDF".to_string());
        }
        Ok(format!("data:image/png;base64,{}", base64(&bytes)))
    }).collect::<Result<Vec<_>, _>>()?;
    Ok((pages, total, texts, said["cut"].as_bool().unwrap_or(false)))
}

/// A PDF of the folder as page images: {pages: [data: URL], from, total, texts}: pages `from` on (by default the first),
/// at most PDF_PAGES of them, and with the first batch the text of every page (for find).
#[tauri::command(async)]
pub fn render_pdf(root: String, path: String, from: Option<usize>, count: Option<usize>) -> Result<serde_json::Value, String> {
    crate::permissions::known(&root)?;
    let full = inside(&root, &path)?;
    check_pdf(&full)?;
    let tmp = TempDir::new()?;
    let from = from.unwrap_or(0);
    let (pages, total, texts, cut) = render_pdf_into(&full, &tmp.0, from, count.unwrap_or(PDF_PAGES))?;
    Ok(serde_json::json!({ "pages": pages, "from": from, "total": total, "texts": texts, "cut": cut }))
}

/// The pages of a PDF of the folder whose whole text has `query` (any case): [{page, text}], at most FIND_PAGES; for a
/// PDF whose text the first batch carried only in part.
#[tauri::command(async)]
pub fn find_in_pdf(root: String, path: String, query: String) -> Result<serde_json::Value, String> {
    crate::permissions::known(&root)?;
    let full = inside(&root, &path)?;
    check_pdf(&full)?;
    let q: String = query.trim().to_lowercase().chars().take(200).collect();
    if q.is_empty() { return Ok(serde_json::json!([])) }
    let most = FIND_PAGES.to_string();
    let out = osa_js(PDF_FIND_SCRIPT, &full, &[q.as_ref(), most.as_ref()], "the PDF took too long to search")?;
    let hits: Vec<serde_json::Value> = serde_json::from_slice(&out).map_err(|_| "could not search the PDF")?;
    Ok(hits.into_iter().take(FIND_PAGES).map(|h| serde_json::json!({
        "page": h["page"].as_u64().unwrap_or(0), "text": h["text"].as_str().unwrap_or("").chars().take(200).collect::<String>() })).collect())
}

// ---------- Office documents and videos ----------
//
// Drawn by macOS's own tools into a private temp folder (removed whatever happens), like the PDF pages: older Word-like documents
// through textutil, .docx, spreadsheets and slides through Quick Look (qlmanage), a video as a Quick Look poster. The HTML is
// shown in a frame that runs no script.

const OFFICE_CAP: u64 = 30 * 1024 * 1024;
const OFFICE_HTML: u64 = 5 * 1024 * 1024;
const TEXTUTIL: &[&str] = &["doc", "rtf", "odt", "wordml"];
// docx too: textutil drops its pictures, Quick Look keeps them
const QUICKLOOK: &[&str] = &["docx", "xls", "xlsx", "ppt", "pptx", "key", "numbers", "pages"];
const VIDEO: &[&str] = &["mp4", "mov", "m4v", "webm", "avi", "mkv"];

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// `full` as a clone in `tmp`, for a converter: it goes without the app's permissions (grants.rs; older macOS loads the
/// user's plug-ins into Quick Look), and so would ask for the Documents folder in its own name. A file that cannot be cloned
/// (on another disk) is read where it is.
pub(crate) fn cloned(tmp: &Path, full: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    if let Some(name) = full.file_name() {
        use std::os::unix::ffi::OsStrExt as _;
        let to = tmp.join(name);
        let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
        // SAFETY: two paths that end in a zero byte and outlive the calls
        if let (Ok(a), Ok(b)) = (c(full), c(&to)) && unsafe { libc::clonefile(a.as_ptr(), b.as_ptr(), 0) } == 0 {
            // a "Locked" file's copy is locked too, and would stay behind; a compressed one is empty without its other flags
            let (flags, locks) = (fs::metadata(&to).map_or(0, |m| std::os::macos::fs::MetadataExt::st_flags(&m)), libc::UF_IMMUTABLE | libc::UF_APPEND);
            if flags & locks != 0 { unsafe { libc::chflags(b.as_ptr(), flags & !locks) }; }
            return to;
        }
    }
    let _ = tmp;
    full.into()
}

/// Run a converter with no input or output, at most PDF_TIMEOUT.
fn run_quiet(cmd: &mut Command) -> Result<(), String> {
    let mut child = cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .no_grants().spawn().map_err(|e| mac_tool(e, "converter"))?;
    let end = Instant::now() + PDF_TIMEOUT;
    loop {
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            return if st.success() { Ok(()) } else { Err("could not show this file".into()) };
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err("the file took too long to show".into());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// The first file under `dir` (one level of folders down, as qlmanage writes) whose name is `name`.
fn found(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() { return Some(direct) }
    fs::read_dir(dir).ok()?.filter_map(Result::ok).map(|e| e.path().join(name)).find(|p| p.is_file())
}

fn checked_size(full: &Path) -> Result<(), String> {
    if fs::metadata(full).map_err(|e| e.to_string())?.len() > OFFICE_CAP { return Err("too large to preview (over 30 MB)".into()) }
    Ok(())
}

/// `html` that a converter wrote into `dir` with each picture it wrote beside it as a data: URL (the frame loads no file):
/// textutil points at them as file:///NAME, Quick Look by a relative name. Only a file inside `dir` once links are
/// followed, a picture by its bytes, up to IMAGE_CAP each, 4 × OFFICE_HTML and PICTURES files in all (size and type are
/// checked before a file is read whole); any other src stays as it was.
fn inline_pictures(html: &str, dir: &Path) -> String {
    static SRC: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"(?i)(\bsrc\s*=\s*)(?:"([^"]*)"|'([^']*)')"#).unwrap());
    let Ok(base) = dir.canonicalize() else { return html.into() };
    let Ok(base_url) = url::Url::from_directory_path(&base) else { return html.into() };
    const PICTURES: usize = 300;
    let (mut left, mut tries) = (4 * OFFICE_HTML, 0);
    let mut picture = |raw: &str| -> Option<String> {
        tries += 1;
        if tries > PICTURES { return None }
        let rel = raw.strip_prefix("file://").unwrap_or(raw);
        if url::Url::parse(rel).is_ok() { return None }  // another scheme (https:, data:): not a file of this folder
        let p = base_url.join(rel.trim_start_matches('/')).ok()?.to_file_path().ok()?.canonicalize().ok()?;
        if !p.starts_with(&base) || !p.is_file() { return None }
        let mut f = fs::File::open(&p).ok()?;
        let len = f.metadata().ok()?.len();
        let mut head = [0u8; 12];
        if len > IMAGE_CAP.min(left) || f.read_exact(&mut head).is_err() { return None }
        let mime = image_type(&head)?;
        let mut bytes = head.to_vec();
        f.take(len.saturating_sub(12)).read_to_end(&mut bytes).ok()?;
        left = left.saturating_sub(bytes.len() as u64);
        Some(format!("data:{mime};base64,{}", base64(&bytes)))
    };
    SRC.replace_all(html, |c: &regex::Captures| {
        let raw = c.get(2).or(c.get(3)).map_or("", |m| m.as_str());
        picture(raw).map_or_else(|| c[0].to_string(), |u| format!("{}\"{u}\"", &c[1]))
    }).into_owned()
}

/// `html` with each bare number of a length property in its CSS given `px`: Quick Look writes `width: 720` for a page
/// in quirks mode, and the frame's srcdoc document is never in quirks mode, so such a length would be dropped. Only
/// `<style>` elements and `style` attributes change; `line-height: 1.4` (a number there) stays.
fn px_lengths(html: &str) -> String {
    static CSS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(||
        regex::Regex::new(r#"(?is)(<style\b[^>]*>)(.*?)(</style>)|(\bstyle\s*=\s*)("[^"]*"|'[^']*')"#).unwrap());
    static DECL: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"([\w-]+)(\s*:\s*)([^;{}"']*)"#).unwrap());
    static NUMBER: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^-?(\d+\.?\d*|\.\d+)$").unwrap());
    const LENGTH: &[&str] = &["width", "height", "min-width", "min-height", "max-width", "max-height", "top", "left", "right", "bottom",
        "margin", "margin-top", "margin-right", "margin-bottom", "margin-left", "padding", "padding-top", "padding-right", "padding-bottom",
        "padding-left", "font-size", "text-indent", "letter-spacing", "word-spacing", "border-width", "border-top-width",
        "border-right-width", "border-bottom-width", "border-left-width", "border-spacing"];
    let fix = |css: &str| DECL.replace_all(css, |c: &regex::Captures| {
        let words: Vec<&str> = c[3].split_whitespace().collect();
        if !LENGTH.contains(&c[1].to_ascii_lowercase().as_str()) || words.is_empty() || !words.iter().all(|w| NUMBER.is_match(w)) {
            return c[0].to_string();
        }
        let gap = &c[3][c[3].trim_end().len()..];
        format!("{}{}{}{gap}", &c[1], &c[2], words.iter().map(|w| format!("{w}px")).collect::<Vec<_>>().join(" "))
    }).into_owned();
    CSS.replace_all(html, |c: &regex::Captures| match c.get(2) {
        Some(css) => format!("{}{}{}", &c[1], fix(css.as_str()), &c[3]),
        None => format!("{}{}", &c[4], fix(&c[5])),
    }).into_owned()
}

/// `html` with each picture Quick Look sized `width:0; height:0` (a spreadsheet's, whose place on the sheet it does not
/// keep) shown at its own size below the sheet.
fn unhide_pictures(html: &str) -> String {
    static ZERO: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(||
        regex::Regex::new(r#"(?i)(<img\b[^>]*?\bstyle\s*=\s*)"[^"]*\bwidth\s*:\s*0\s*;\s*height\s*:\s*0\b[^"]*""#).unwrap());
    ZERO.replace_all(html, r#"${1}"display:block; max-width:100%; margin-top:8px""#).into_owned()
}

/// A plain file name of the converter's folder (no folder part), read whole, at most OFFICE_HTML.
fn own_file(dir: &Path, name: &str, ext: &[&str]) -> Option<String> {
    static NAME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^[\w.-]+$").unwrap());
    if !NAME.is_match(name) || name.starts_with('.') || !ext.contains(&ext_of(Path::new(name)).as_str()) { return None }
    let p = dir.join(name).canonicalize().ok()?;
    if !p.starts_with(dir.canonicalize().ok()?) { return None }
    let mut s = String::new();
    fs::File::open(p).ok()?.take(OFFICE_HTML).read_to_string(&mut s).ok()?;
    Some(s)
}

/// A workbook Quick Look drew as tabs over a frame (Preview.html, a sheet per file beside it): every sheet one after
/// another under its name, each with its own styles kept to it (`@scope`), since the preview frame loads no file and
/// runs no script. Any other page stays as it is.
fn sheets(html: &str, dir: &Path) -> String {
    static TAB: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(||
        regex::Regex::new(r#"(?is)<div class="TabHeader">(.*?)</div>\s*<a href="([^"]*)""#).unwrap());
    static LINK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(||
        regex::Regex::new(r#"(?is)<link\b[^>]*\bhref="([^"]*)"[^>]*>"#).unwrap());
    static STYLE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?is)<style\b[^>]*>(.*?)</style>").unwrap());
    static BODY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?is)<body\b[^>]*>(.*)</body>").unwrap());
    if !html.contains("SheetFrame") { return html.into() }
    let (mut out, mut left) = (String::from("<html><head><meta charset=\"utf-8\"></head><body>"), OFFICE_HTML as usize);
    for (i, t) in TAB.captures_iter(html).enumerate() {
        let Some(page) = own_file(dir, &t[2], &["html", "htm"]) else { continue };
        let css: String = LINK.captures_iter(&page).filter_map(|l| own_file(dir, &l[1], &["css"]))
            .chain(STYLE.captures_iter(&page).map(|s| s[1].to_string())).collect::<Vec<_>>().join("\n");
        let body = BODY.captures(&page).map_or("", |b| b.get(1).map_or("", |m| m.as_str()));
        let part = format!("<h2 style=\"font:600 13px -apple-system,sans-serif;margin:16px 0 6px\">{}</h2><div id=\"sheet-{n}\"><style>@scope (#sheet-{n}) {{\n{}\n}}</style>{body}</div>",
                           &t[1], css.replace("</", "<\\/"), n = i + 1);
        if part.len() > left { break }
        left -= part.len();
        out += &part;
    }
    out + "</body></html>"
}

/// A Word, Excel, PowerPoint or similar document of the folder as HTML (at most 5 MB), for a frame without scripts.
#[tauri::command(async)]
pub fn render_office(root: String, path: String) -> Result<String, String> {
    crate::permissions::known(&root)?;
    let full = inside(&root, &path)?;
    let ext = ext_of(&full);
    if !TEXTUTIL.contains(&ext.as_str()) && !QUICKLOOK.contains(&ext.as_str()) { return Err("not a document this preview shows".into()) }
    checked_size(&full)?;
    let tmp = TempDir::new()?;
    let full = cloned(&tmp.0, &full);
    let html = if TEXTUTIL.contains(&ext.as_str()) {
        let out = tmp.0.join("out.html");
        run_quiet(Command::new("/usr/bin/textutil").args(["-convert", "html", "-output"]).arg(&out).arg(&full))?;
        out
    } else {
        run_quiet(Command::new("/usr/bin/qlmanage").arg("-p").arg("-o").arg(&tmp.0).arg(&full))?;
        found(&tmp.0, "Preview.html").ok_or("could not show this file")?
    };
    let mut bytes = Vec::new();
    fs::File::open(&html).map_err(|e| e.to_string())?.take(OFFICE_HTML + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > OFFICE_HTML { return Err("too large to preview".into()) }
    let dir = html.parent().unwrap_or(&tmp.0);
    Ok(inline_pictures(&px_lengths(&unhide_pictures(&sheets(&String::from_utf8_lossy(&bytes), dir))), dir))
}

/// A poster frame of a video of the folder (Quick Look's thumbnail), as a PNG data: URL.
#[tauri::command(async)]
pub fn video_poster(root: String, path: String) -> Result<String, String> {
    crate::permissions::known(&root)?;
    let full = inside(&root, &path)?;
    if !VIDEO.contains(&ext_of(&full).as_str()) { return Err("not a video".into()) }
    let tmp = TempDir::new()?;
    run_quiet(Command::new("/usr/bin/qlmanage").args(["-t", "-s", "800", "-o"]).arg(&tmp.0).arg(cloned(&tmp.0, &full)))?;
    let name = format!("{}.png", full.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let png = fs::read(found(&tmp.0, &name).ok_or("no poster for this video")?).map_err(|e| e.to_string())?;
    if png.len() as u64 > IMAGE_CAP || image_type(&png) != Some("image/png") { return Err("no poster for this video".into()) }
    Ok(format!("data:image/png;base64,{}", base64(&png)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("practorum-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("repo/src")).unwrap();
        d
    }

    #[test]
    #[cfg(unix)]
    fn a_download_lands_in_the_folder_under_a_new_safe_name() {
        let d = tmp("dl");
        let p = save_download_in(&d, "../../etc/x.svg", b"<svg/>").unwrap();
        assert_eq!(p.parent(), Some(d.as_path()));
        assert!(!p.file_name().unwrap().to_string_lossy().contains('/'));
        assert_eq!(fs::read_to_string(&p).unwrap(), "<svg/>");
        let a = save_download_in(&d, "a.svg", b"one").unwrap();
        let a2 = save_download_in(&d, "a.svg", b"two").unwrap();
        assert_eq!((a.file_name().unwrap().to_str(), a2.file_name().unwrap().to_str()), (Some("a.svg"), Some("a 2.svg")));
        assert_eq!(fs::read_to_string(&a).unwrap(), "one", "never replaces a file");
        fs::write(d.join("outside.txt"), "keep").unwrap();
        std::os::unix::fs::symlink(d.join("outside.txt"), d.join("b.svg")).unwrap();
        assert_eq!(save_download_in(&d, "b.svg", b"x").unwrap().file_name().unwrap().to_str(), Some("b 2.svg"));
        assert_eq!(fs::read_to_string(d.join("outside.txt")).unwrap(), "keep", "never follows a link");
        assert!(save_download_in(&d, "x.exe", b"x").is_err());
        assert!(save_download_in(&d, "x.svg", &vec![0u8; DOWNLOAD_CAP + 1]).is_err());
    }

    #[test]
    fn reads_a_file_inside_the_folder() {
        let d = tmp("inside");
        let root = d.join("repo");
        fs::write(root.join("src/a.txt"), "hello\n").unwrap();
        let r = root.to_str().unwrap().to_string();
        assert_eq!(read_file(r.clone(), "src/a.txt".into()).unwrap(), "hello\n");
        assert_eq!(read_file(r.clone(), "./src/a.txt".into()).unwrap(), "hello\n");
        assert!(read_file(r.clone(), "src/missing".into()).is_err());
        assert_eq!(read_file(r, "src".into()).unwrap_err(), "not a file");
    }

    #[test]
    fn a_file_outside_every_known_folder_is_refused() {
        for (root, path) in [("/etc", "hosts"), ("/", "etc/hosts")] {
            assert!(read_file(root.into(), path.into()).unwrap_err().starts_with(crate::permissions::UNKNOWN_FOLDER), "{root}");
            assert!(write_file(root.into(), "x.txt".into(), "x".into(), Some(true), None).unwrap_err().starts_with(crate::permissions::UNKNOWN_FOLDER));
        }
    }

    #[test]
    fn refuses_dot_dot_and_absolute_paths() {
        let d = tmp("escape");
        let root = d.join("repo");
        fs::write(d.join("secret.txt"), "s").unwrap();
        let r = root.to_str().unwrap().to_string();
        assert!(read_file(r.clone(), "../secret.txt".into()).is_err());
        assert!(read_file(r.clone(), "src/../../secret.txt".into()).is_err());
        assert!(read_file(r.clone(), d.join("secret.txt").to_str().unwrap().into()).is_err());
        assert!(read_file(r.clone(), "/etc/hosts".into()).is_err());
        assert!(read_file(r, "".into()).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn refuses_a_symlink_that_leaves_the_folder_but_follows_one_that_stays() {
        let d = tmp("symlink");
        let root = d.join("repo");
        fs::write(d.join("secret.txt"), "s").unwrap();
        fs::write(root.join("src/ok.txt"), "ok").unwrap();
        symlink(d.join("secret.txt"), root.join("out.txt")).unwrap();
        symlink(&d, root.join("up")).unwrap();
        symlink(root.join("src/ok.txt"), root.join("in.txt")).unwrap();
        let r = root.to_str().unwrap().to_string();
        assert_eq!(read_file(r.clone(), "out.txt".into()).unwrap_err(), "path leads outside the folder");
        assert_eq!(read_file(r.clone(), "up/secret.txt".into()).unwrap_err(), "path leads outside the folder");
        assert_eq!(read_file(r, "in.txt".into()).unwrap(), "ok");
    }

    #[test]
    fn refuses_large_and_binary_files() {
        let d = tmp("size");
        let root = d.join("repo");
        fs::write(root.join("big.txt"), vec![b'a'; PREVIEW_CAP as usize + 1]).unwrap();
        fs::write(root.join("edge.txt"), vec![b'a'; PREVIEW_CAP as usize]).unwrap();
        fs::write(root.join("bin.dat"), [0x89, b'P', b'N', b'G', 0, 1, 2]).unwrap();
        let r = root.to_str().unwrap().to_string();
        assert!(read_file(r.clone(), "big.txt".into()).unwrap_err().contains("too large"));
        assert_eq!(read_file(r.clone(), "edge.txt".into()).unwrap().len(), PREVIEW_CAP as usize);
        assert_eq!(read_file(r, "bin.dat".into()).unwrap_err(), "binary file");
    }

    #[test]
    fn open_uses_the_text_editor_except_for_pictures_and_pdfs() {
        let d = tmp("open");
        let root = d.join("repo");
        fs::write(root.join("run.command"), "x").unwrap();
        let full = inside(root.to_str().unwrap(), "run.command").unwrap();
        assert_eq!(open_argv(&full), vec![std::ffi::OsString::from("-t"), full.into_os_string()]);
        // a picture or a document opens in its own app (Preview); anything that could run keeps opening as text
        for (name, plain) in [("shot.png", true), ("Report.PDF", true), ("a.jpeg", true), ("run.command", false), ("x.sh", false), ("App.app", false), ("x.html", false)] {
            let p = PathBuf::from("/r").join(name);
            assert_eq!(open_argv(&p)[0] != std::ffi::OsString::from("-t"), plain, "{name}");
        }
    }

    fn write(root: &Path, path: &str, text: &str, create: bool) -> Result<(), String> {
        write_file(root.to_str().unwrap().into(), path.into(), text.into(), Some(create), None).map(|_| ())
    }

    #[test]
    #[cfg(unix)]
    fn saves_an_edited_file_in_one_rename_and_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("write");
        let root = d.join("repo");
        fs::write(root.join("src/run.sh"), "old\n").unwrap();
        fs::set_permissions(root.join("src/run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        write(&root, "src/run.sh", "new\n", false).unwrap();
        assert_eq!(fs::read_to_string(root.join("src/run.sh")).unwrap(), "new\n");
        assert_eq!(fs::metadata(root.join("src/run.sh")).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(fs::read_dir(root.join("src")).unwrap().count(), 1, "no temp file left");
        // odd but plain names work; a new file needs `create`
        write(&root, "src/a b ü.md", "x", true).unwrap();
        write(&root, "./src/.hidden", "x", true).unwrap();
        assert_eq!(write(&root, "src/.hidden", "y", true).unwrap_err(), "there is a file of that name already");
        write(&root, "src/.hidden", "y", false).unwrap();
        assert_eq!(write(&root, "src/new.txt", "x", false).unwrap_err(), "file not found");
        assert_eq!(write(&root, "src", "x", true).unwrap_err(), "not a file");
    }

    #[test]
    #[cfg(unix)]
    fn makes_missing_folders_inside_the_root_only() {
        let d = tmp("mkdirs");
        let root = d.join("repo");
        write(&root, "docs/specs/plan.md", "# Plan\n", true).unwrap();
        assert_eq!(fs::read_to_string(root.join("docs/specs/plan.md")).unwrap(), "# Plan\n");
        assert_eq!(write(&root, "more/x.md", "x", false).unwrap_err(), "folder not found");
        assert!(!root.join("more").exists());
        // a symlinked folder that leaves the root: refused before anything is made out there
        fs::create_dir_all(d.join("outside")).unwrap();
        symlink(d.join("outside"), root.join("out")).unwrap();
        assert_eq!(write(&root, "out/new/x.md", "x", true).unwrap_err(), "path leads outside the folder");
        assert_eq!(write(&root, "out/x.md", "x", true).unwrap_err(), "path leads outside the folder");
        assert!(fs::read_dir(d.join("outside")).unwrap().next().is_none());
        // one that stays inside is fine
        symlink(root.join("src"), root.join("code")).unwrap();
        write(&root, "code/via-link.txt", "ok", true).unwrap();
        assert_eq!(fs::read_to_string(root.join("src/via-link.txt")).unwrap(), "ok");
    }

    #[test]
    #[cfg(unix)]
    fn refuses_traversal_symlinked_files_git_and_odd_paths() {
        let d = tmp("write-refuse");
        let root = d.join("repo");
        fs::write(d.join("secret.txt"), "s").unwrap();
        fs::write(root.join("src/ok.txt"), "ok").unwrap();
        symlink(d.join("secret.txt"), root.join("out.txt")).unwrap();
        symlink(root.join("src/ok.txt"), root.join("in.txt")).unwrap();
        for bad in ["../secret.txt", "src/../../secret.txt", "/etc/hosts", "", ".", "src/..", "a\nb.txt", "a\u{0}b"] {
            assert!(write(&root, bad, "x", true).is_err(), "{bad:?}");
        }
        assert!(write(&root, d.join("secret.txt").to_str().unwrap(), "x", true).is_err());
        // a symlink is never written through, even one that stays inside
        assert_eq!(write(&root, "out.txt", "x", true).unwrap_err(), "will not write through a symlink");
        assert_eq!(write(&root, "in.txt", "x", true).unwrap_err(), "will not write through a symlink");
        assert_eq!(fs::read_to_string(d.join("secret.txt")).unwrap(), "s");
        assert_eq!(fs::read_to_string(root.join("src/ok.txt")).unwrap(), "ok");
        fs::create_dir_all(root.join(".git/hooks")).unwrap();
        assert!(write(&root, ".git/hooks/pre-commit", "x", true).unwrap_err().contains(".git"));
        assert!(write(&root, "sub/.GIT/config", "x", true).unwrap_err().contains(".git"));
    }

    #[test]
    #[cfg(unix)]
    fn refuses_a_symlinked_folder_that_leads_into_the_git_dir() {
        let d = tmp("write-git-link");
        let root = d.join("repo");
        let g = |dir: &Path, args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap().status.success());
        g(&root, &["init", "-q"]);
        symlink(root.join(".git"), root.join("meta")).unwrap();
        symlink(root.join(".git/hooks"), root.join("src/hooks")).unwrap();
        for bad in ["meta/config", "meta/hooks/pre-commit", "src/hooks/pre-commit", "meta/new/x"] {
            assert!(write(&root, bad, "x", true).unwrap_err().contains(".git"), "{bad}");
        }
        assert!(!root.join(".git/hooks/pre-commit").exists());
        // a checkout whose `.git` is a file: its real git folder has another name, inside the root here
        let sep = d.join("sep");
        fs::create_dir_all(&sep).unwrap();
        g(&sep, &["init", "-q", "--separate-git-dir", sep.join("gitdata").to_str().unwrap()]);
        symlink(sep.join("gitdata"), sep.join("link")).unwrap();
        for bad in ["gitdata/config", "link/config", "link/hooks/x"] {
            assert!(write(&sep, bad, "x", true).unwrap_err().contains(".git"), "{bad}");
        }
        write(&sep, "notes.md", "ok", true).unwrap();
        // the plain case still works
        write(&root, "src/ok.txt", "ok", true).unwrap();
    }

    #[test]
    fn refuses_large_and_binary_content_and_binary_files() {
        let d = tmp("write-size");
        let root = d.join("repo");
        fs::write(root.join("bin.dat"), [1, 0, 2]).unwrap();
        assert!(write(&root, "a.txt", &"a".repeat(PREVIEW_CAP as usize + 1), true).unwrap_err().contains("too large"));
        assert!(write(&root, "a.txt", "a\0b", true).unwrap_err().contains("binary"));
        assert_eq!(write(&root, "bin.dat", "text", false).unwrap_err(), "binary file");
        assert_eq!(fs::read(root.join("bin.dat")).unwrap(), [1, 0, 2]);
        write(&root, "a.txt", &"a".repeat(PREVIEW_CAP as usize), true).unwrap();
    }

    #[test]
    fn previews_images_by_their_bytes_not_their_name() {
        let d = tmp("image");
        let root = d.join("repo");
        fs::write(root.join("a.png"), [0x89, b'P', b'N', b'G', 13, 10]).unwrap();
        fs::write(root.join("fake.png"), "<svg onload=x>").unwrap();
        fs::write(root.join("big.gif"), [b'G', b'I', b'F', b'8'].iter().copied().chain(std::iter::repeat_n(0, IMAGE_CAP as usize)).collect::<Vec<_>>()).unwrap();
        let r = root.to_str().unwrap().to_string();
        assert_eq!(read_image(r.clone(), "a.png".into()).unwrap(), "data:image/png;base64,iVBORw0K");
        assert!(read_image(r.clone(), "fake.png".into()).unwrap_err().contains("not a PNG"));
        assert!(read_image(r.clone(), "big.gif".into()).unwrap_err().contains("too large"));
        assert!(read_image(r, "../a.png".into()).is_err());
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE");
        assert_eq!(base64(b"\xff\xfe"), "//4");
    }

    #[test]
    fn a_save_is_refused_when_the_file_changed_on_disk_since_it_was_read() {
        let d = tmp("stamp");
        let root = d.join("repo");
        let r = root.to_str().unwrap().to_string();
        fs::write(root.join("a.txt"), "one\n").unwrap();
        let seen = file_stamp(r.clone(), "a.txt".into()).unwrap();
        // the stamp read back matches: the save goes through and returns the new stamp
        let next = write_file(r.clone(), "a.txt".into(), "two\n".into(), None, Some(seen.clone())).unwrap();
        assert_eq!(next, file_stamp(r.clone(), "a.txt".into()).unwrap());
        assert_ne!(next, seen);
        // another program writes meanwhile: the old stamp no longer matches, nothing is replaced
        std::thread::sleep(Duration::from_millis(5));
        fs::write(root.join("a.txt"), "theirs\n").unwrap();
        assert_eq!(write_file(r.clone(), "a.txt".into(), "mine\n".into(), None, Some(next)).unwrap_err(), CHANGED_ON_DISK);
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "theirs\n");
        // overwrite: a save without a stamp
        write_file(r.clone(), "a.txt".into(), "mine\n".into(), None, None).unwrap();
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "mine\n");
        // same size, new time still counts as a change
        let s1 = file_stamp(r.clone(), "a.txt".into()).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        fs::write(root.join("a.txt"), "MINE\n").unwrap();
        assert_ne!(s1, file_stamp(r.clone(), "a.txt".into()).unwrap());
        assert!(file_stamp(r.clone(), "../repo/a.txt".into()).is_err());
        assert!(file_stamp(r, "gone.txt".into()).is_err());
    }

    #[test]
    #[cfg(unix)]
    fn reveal_selects_in_finder_inside_the_folder_only() {
        let d = tmp("reveal");
        let root = d.join("repo");
        fs::write(d.join("secret.txt"), "s").unwrap();
        fs::write(root.join("run.command"), "x").unwrap();
        symlink(d.join("secret.txt"), root.join("out.txt")).unwrap();
        let r = root.to_str().unwrap().to_string();
        let full = inside(&r, "run.command").unwrap();
        assert_eq!(reveal_argv(&full), vec![std::ffi::OsString::from("-R"), full.into_os_string()]);
        // refused before `open` runs
        assert_eq!(reveal_file(r.clone(), "out.txt".into()).unwrap_err(), "path leads outside the folder");
        assert!(reveal_file(r.clone(), "../secret.txt".into()).is_err());
        assert!(reveal_file(r, "/etc/hosts".into()).is_err());
    }

    /// Two empty pages, 200 x 100 points: enough for PDFKit (it rebuilds the missing cross-reference table).
    const MINI_PDF: &str = "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>endobj\n\
        3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>endobj\n4 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>endobj\n\
        trailer<</Root 1 0 R>>\n%%EOF\n";

    /// Three pages with a line of text each (Helvetica, which every PDF reader has).
    fn text_pdf() -> String {
        pdf_of(&["alpha", "bravo", "charlie"].map(|w| format!("BT /F1 12 Tf 10 50 Td (page {w} here) Tj ET")), 200, 100)
    }

    /// A PDF whose pages draw these content streams, on pages w by h points.
    fn pdf_of(streams: &[String], w: u32, h: u32) -> String {
        let n = streams.len();
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i)).collect();
        let mut objs = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string(), format!("<</Type/Pages/Kids[{}]/Count {n}>>", kids.join(" "))];
        for i in 0..n { objs.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {w} {h}]/Contents {} 0 R/Resources<</Font<</F1 {} 0 R>>>>>>", 3 + n + i, 3 + 2 * n)) }
        for st in streams { objs.push(format!("<</Length {}>>stream\n{st}\nendstream", st.len())) }
        objs.push("<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into());
        let mut out = "%PDF-1.4\n".to_string();
        for (i, o) in objs.iter().enumerate() { out += &format!("{} 0 obj{o}endobj\n", i + 1) }
        out + "trailer<</Root 1 0 R>>\n%%EOF\n"
    }

    #[test]
    #[cfg(target_os = "macos")]   // PDFKit, textutil or Quick Look
    fn a_docx_converts_to_html_in_a_temp_folder_that_is_removed() {
        let _one = PDF_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let d = tmp("office");
        let root = d.join("repo");
        fs::write(d.join("in.txt"), "Hello from Word <script>x()</script>").unwrap();
        assert!(Command::new("/usr/bin/textutil").args(["-convert", "docx", "-output"]).arg(root.join("memo.docx")).arg(d.join("in.txt")).status().unwrap().success());
        let r = root.to_str().unwrap().to_string();
        let html = render_office(r.clone(), "memo.docx".into()).unwrap();
        assert!(html.contains("Hello from Word") && !html.contains("<script>"), "{html}");
        fs::write(root.join("notes.txt"), "x").unwrap();
        assert!(render_office(r.clone(), "notes.txt".into()).is_err(), "only office documents");
        assert!(render_office(r.clone(), "../in.txt".into()).is_err());
        assert_eq!(left_behind(), [""; 0]);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_locked_document_is_shown_and_its_copy_goes() {
        let _one = PDF_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let d = tmp("locked");
        let root = d.join("repo");
        fs::write(root.join("memo.rtf"), "{\\rtf1 Hello locked}").unwrap();
        let flags = |f| assert_eq!(unsafe { libc::chflags(std::ffi::CString::new(root.join("memo.rtf").to_str().unwrap()).unwrap().as_ptr(), f) }, 0);
        flags(libc::UF_IMMUTABLE);   // "Locked" in the Finder
        let html = render_office(root.to_str().unwrap().into(), "memo.rtf".into());
        flags(0);
        assert!(html.unwrap().contains("Hello locked"));
        assert_eq!(left_behind(), [""; 0]);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_copy_of_a_compressed_document_has_the_same_bytes() {
        use std::os::macos::fs::MetadataExt as _;
        let d = tmp("compressed");
        let (plain, full) = (d.join("plain.rtf"), d.join("memo.rtf"));
        let text = "Hello compressed ".repeat(10_000);
        fs::write(&plain, &text).unwrap();
        assert!(Command::new("/usr/bin/ditto").args(["--noclone", "--hfsCompression"]).args([&plain, &full]).status().unwrap().success());
        let path = std::ffi::CString::new(full.to_str().unwrap()).unwrap();
        let before = fs::metadata(&full).unwrap().st_flags();
        assert_ne!(before & libc::UF_COMPRESSED, 0, "the file is compressed");
        for lock in [0, libc::UF_IMMUTABLE, libc::UF_APPEND] {
            let tmp = TempDir::new().unwrap();
            assert_eq!(unsafe { libc::chflags(path.as_ptr(), before | lock) }, 0);
            let copy = cloned(&tmp.0, &full);
            assert_eq!(unsafe { libc::chflags(path.as_ptr(), before) }, 0);
            assert_ne!(copy, full);
            assert!(fs::read_to_string(&copy).unwrap() == text, "the copy reads as the file, lock {lock}");
            assert_eq!(fs::metadata(&copy).unwrap().st_flags() & (libc::UF_IMMUTABLE | libc::UF_APPEND), 0);
        }
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_pdf_is_read_from_a_copy_by_a_program_without_the_apps_permissions() {
        let _one = PDF_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let pdf = tmp("pdf-apart").join("repo/t.pdf");
        fs::write(&pdf, text_pdf()).unwrap();
        const WHO: &str = "ObjC.import('unistd'); ObjC.bindFunction('responsibility_get_pid_responsible_for_pid', ['int', ['int']]); \
            function run(argv) { return $.responsibility_get_pid_responsible_for_pid($.getpid()) + ' ' + argv.join(' ') }";
        let said = String::from_utf8(osa_js(WHO, &pdf, &["more".as_ref()], "late").unwrap()).unwrap();
        let (who, args) = said.trim().split_once(' ').unwrap();
        assert_ne!(who.parse::<i32>().unwrap(), crate::grants::probe::answers_for(std::process::id() as i32), "it goes by the app");
        assert!(args.ends_with(" more") && !args.contains(pdf.to_str().unwrap()), "{args}");
    }

    /// This process's temp folders that stay: another test's (a PDF attachment, a workbook) go within seconds.
    #[cfg(target_os = "macos")]
    fn left_behind() -> Vec<String> {
        let mut left = vec![];
        for _ in 0..200 {
            left = fs::read_dir(std::env::temp_dir()).unwrap().filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(&format!("practorum-pdf-{}-", std::process::id()))).collect();
            if left.is_empty() { break }
            std::thread::sleep(Duration::from_millis(50));
        }
        left
    }

    /// The PDF tests count this process's temp folders: one at a time.
    static PDF_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    #[cfg(target_os = "macos")]   // PDFKit, textutil or Quick Look
    fn render_pdf_returns_a_requested_page_range_and_page_text() {
        let _one = PDF_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let d = tmp("pdf-range");
        let root = d.join("repo");
        fs::write(root.join("t.pdf"), text_pdf()).unwrap();
        let r = root.to_str().unwrap().to_string();
        let v = render_pdf(r.clone(), "t.pdf".into(), Some(1), Some(1)).unwrap();
        assert_eq!((v["total"].as_u64(), v["from"].as_u64(), v["pages"].as_array().unwrap().len()), (Some(3), Some(1), 1), "{v}");
        let first = render_pdf(r.clone(), "t.pdf".into(), Some(0), Some(1)).unwrap();
        let texts: Vec<String> = first["texts"].as_array().unwrap().iter().map(|t| t.as_str().unwrap().to_string()).collect();
        assert_eq!(texts.len(), 3, "every page's text, for find");
        assert!(texts[0].contains("alpha") && texts[1].contains("bravo") && texts[2].contains("charlie"), "{texts:?}");
        let all = render_pdf(r.clone(), "t.pdf".into(), None, None).unwrap();
        assert_eq!((all["from"].as_u64(), all["pages"].as_array().unwrap().len()), (Some(0), 3));
        let past = render_pdf(r.clone(), "t.pdf".into(), Some(9), Some(5)).unwrap();
        assert_eq!(past["pages"].as_array().unwrap().len(), 0);
        let many = render_pdf(r, "t.pdf".into(), Some(0), Some(500)).unwrap();
        assert_eq!(many["pages"].as_array().unwrap().len(), 3, "at most PDF_PAGES a call");
    }

    #[test]
    fn quick_look_lengths_without_a_unit_get_px_in_its_css_only() {
        let html = r#"<style>div.slide, div.loading-slide { width: 720; height: 540;}
p {line-height:1.38; margin: 0 5 -2 .5; font-size:44}
a:hover{top:0} td {width: 50%; border-width: thin}</style>
<div style="position:absolute; top:21; left:36; width:648;"><p class="s3">width: 720; height: 540</p></div><img style='width:120;height:80'>"#;
        let got = px_lengths(html);
        assert!(got.contains("{ width: 720px; height: 540px;}") && got.contains("line-height:1.38;") && got.contains("margin: 0px 5px -2px .5px;")
                && got.contains("font-size:44px}") && got.contains("a:hover{top:0px}") && got.contains("width: 50%;") && got.contains("border-width: thin"), "{got}");
        assert!(got.contains(r#"style="position:absolute; top:21px; left:36px; width:648px;""#) && got.contains("style='width:120px;height:80px'"), "{got}");
        assert!(got.contains(">width: 720; height: 540</p>"), "the document's own text stays: {got}");
    }

    #[test]
    fn a_spreadsheet_picture_quick_look_sized_zero_shows_below_the_sheet() {
        let html = r#"<table></table><img src="A5.png" style="position:absolute; top:0; left:0; width:0; height:0;"><img src="b.png" style="width:120; height:80">"#;
        assert_eq!(unhide_pictures(html), r#"<table></table><img src="A5.png" style="display:block; max-width:100%; margin-top:8px"><img src="b.png" style="width:120; height:80">"#);
    }

    #[test]
    fn every_sheet_of_a_workbook_shows_under_its_name_with_its_own_styles() {
        let d = TempDir::new().unwrap();
        let sheet = |css: &str, cell: &str| format!(r#"<html><head><link href="{css}" rel="stylesheet"><style type="text/css">.s0.s0.s0 {{font-size:11px}}</style></head><body><div><table style="width:53;"><tr><td class="s0">{cell}</td></tr></table></div></body></html>"#);
        fs::write(d.0.join("A1.css"), "table.worksheet { border-collapse:collapse; }").unwrap();
        fs::write(d.0.join("A2.html"), sheet("A1.css", "alpha cell")).unwrap();
        fs::write(d.0.join("A9.html"), sheet("A1.css", "beta cell")).unwrap();
        fs::write(d.0.join("Preview.html"), r#"<html><head><script src="A7.js"></script></head><body onload="x()"><div id="wrapper"><iframe id="SheetFrame" src="A2.html"></iframe></div><div class="TabView" id="tabs"><div class="TabViewItem selected"><div class="TabHeader">Alpha &amp; co</div><a href="A2.html"></a></div><div class="TabViewItem"><div class="TabHeader">Beta</div><a href="A9.html"></a></div><div class="TabViewItem"><div class="TabHeader">Gone</div><a href="../../etc/passwd.html"></a></div></div></body></html>"#).unwrap();
        let html = sheets(&fs::read_to_string(d.0.join("Preview.html")).unwrap(), &d.0);
        let (a, b) = (html.find("alpha cell").unwrap(), html.find("beta cell").unwrap());
        assert!(html.find("Alpha &amp; co").unwrap() < a && a < html.find(">Beta<").unwrap() && html.find(">Beta<").unwrap() < b, "{html}");
        assert!(html.contains("@scope (#sheet-1)") && html.contains("@scope (#sheet-2)") && html.contains("border-collapse"), "each sheet keeps its own styles: {html}");
        assert!(!html.contains("iframe") && !html.contains("<script") && !html.contains("Gone"), "no frame, no script, no file outside the folder: {html}");
        let one = sheet("A1.css", "only");
        assert_eq!(sheets(&one, &d.0), one, "a single sheet stays as it is");
    }

    #[test]
    #[cfg(unix)]
    fn an_office_preview_carries_its_own_pictures_and_nothing_else() {
        let d = tmp("office-pics");
        let out = d.join("out");
        fs::create_dir_all(out.join("sub")).unwrap();
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        fs::write(out.join("Attachment.png"), &png).unwrap();
        fs::write(out.join("sub/Pic 1.png"), &png).unwrap();
        fs::write(out.join("fake.png"), "not a picture").unwrap();
        fs::write(d.join("secret.png"), &png).unwrap();
        std::os::unix::fs::symlink(d.join("secret.png"), out.join("link.png")).unwrap();
        let html = r#"<p>a</p><img src="file:///Attachment.png" alt="x"><IMG SRC='sub/Pic%201.png'><img src="fake.png"><img src="../secret.png">
<img src="link.png"><img src="file:///etc/hosts"><img src="https://example.com/a.png"><img src="/Attachment.png">"#;
        let got = inline_pictures(html, &out);
        let data = format!("data:image/png;base64,{}", base64(&png));
        assert_eq!(got.matches(&data).count(), 3, "its own pictures, by file URL, relative or root-relative: {got}");
        for kept in [r#"src="fake.png""#, r#"src="../secret.png""#, r#"src="link.png""#, r#"src="file:///etc/hosts""#, r#"src="https://example.com/a.png""#] {
            assert!(got.contains(kept), "{kept} is left as it was (the frame cannot load it): {got}");
        }
        assert!(got.starts_with("<p>a</p><img src=\"data:") && got.contains(r#"alt="x""#));
        let many = r#"<img src="Attachment.png">"#.repeat(400);
        assert_eq!(inline_pictures(&many, &out).matches("data:").count(), 300, "at most PICTURES files");
    }

    #[test]
    #[cfg(target_os = "macos")]   // PDFKit, textutil or Quick Look
    fn find_in_a_pdf_reads_past_the_text_the_first_batch_carries() {
        let _one = PDF_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let d = tmp("pdf-find");
        let root = d.join("repo");
        let line = "word ".repeat(30);
        // page 2 holds more than PDF_TEXT characters, its one "Zebra" at the end
        let page = |p: usize| format!("BT /F1 5 Tf 5 1390 Td 6 TL {} ET", (0..200).map(|l| format!("(p{p} l{l} {line}{}) '", if p == 1 && l == 199 { "Zebra" } else { "" })).collect::<Vec<_>>().join(" "));
        fs::write(root.join("long.pdf"), pdf_of(&(0..3).map(page).collect::<Vec<_>>(), 1000, 1400)).unwrap();
        let r = root.to_str().unwrap().to_string();
        let v = render_pdf(r.clone(), "long.pdf".into(), None, Some(1)).unwrap();
        assert_eq!(v["cut"], true, "the panel's own text of page 2 stops at PDF_TEXT");
        assert!(!v["texts"][1].as_str().unwrap().contains("Zebra"));
        let hits = find_in_pdf(r.clone(), "long.pdf".into(), "zEBRA".into()).unwrap();
        let hits = hits.as_array().unwrap();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0]["page"], 1);
        assert!(hits[0]["text"].as_str().unwrap().contains("Zebra") && hits[0]["text"].as_str().unwrap().len() < 200, "a short piece around it");
        assert!(find_in_pdf(r.clone(), "long.pdf".into(), "".into()).unwrap().as_array().unwrap().is_empty());
        assert!(find_in_pdf(r.clone(), "../x.pdf".into(), "a".into()).is_err(), "inside the folder only");
        fs::write(root.join("fake.pdf"), "hello").unwrap();
        assert!(find_in_pdf(r.clone(), "fake.pdf".into(), "a".into()).is_err(), "a PDF by its bytes");
        fs::write(root.join("t.pdf"), text_pdf()).unwrap();
        assert_eq!(render_pdf(r, "t.pdf".into(), None, None).unwrap()["cut"], false);
    }

    #[test]
    #[cfg(target_os = "macos")]   // PDFKit, textutil or Quick Look
    fn a_pdf_with_more_text_than_a_pipe_holds_draws_and_later_batches_skip_the_text() {
        let _one = PDF_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let d = tmp("pdf-big");
        let root = d.join("repo");
        let line = "word ".repeat(30);
        let page = |p: usize| format!("BT /F1 5 Tf 5 1390 Td 6 TL {} ET", (0..200).map(|l| format!("(p{p} l{l} {line}) '")).collect::<Vec<_>>().join(" "));
        fs::write(root.join("big.pdf"), pdf_of(&(0..4).map(page).collect::<Vec<_>>(), 1000, 1400)).unwrap();
        let r = root.to_str().unwrap().to_string();
        let t0 = Instant::now();
        let v = render_pdf(r.clone(), "big.pdf".into(), None, Some(1)).unwrap();
        let size: usize = v["texts"].as_array().unwrap().iter().map(|t| t.as_str().unwrap().len()).sum();
        assert!(size > 65_536 && t0.elapsed() < Duration::from_secs(20), "{size} chars in {:?}", t0.elapsed());
        let later = render_pdf(r, "big.pdf".into(), Some(1), Some(1)).unwrap();
        assert_eq!((later["pages"].as_array().unwrap().len(), later["texts"].as_array().unwrap().len()), (1, 0), "the text came with the first batch");
    }

    #[test]
    #[cfg(target_os = "macos")]   // PDFKit, textutil or Quick Look
    fn renders_pdf_pages_to_png_and_removes_its_temp_folder() {
        let _one = PDF_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let d = tmp("pdf");
        let root = d.join("repo");
        fs::write(root.join("doc.pdf"), MINI_PDF).unwrap();
        let t = TempDir::new().unwrap();
        let dir = t.0.clone();
        assert!(dir.starts_with(std::env::temp_dir()));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        let (pages, total, _, _) = render_pdf_into(&inside(root.to_str().unwrap(), "doc.pdf").unwrap(), &dir, 0, PDF_PAGES).unwrap();
        assert_eq!((pages.len(), total), (2, 2));
        assert!(pages.iter().all(|p| p.starts_with("data:image/png;base64,iVBORw0K")));
        drop(t);
        assert!(!dir.exists(), "the temp folder is removed");
        // the command makes and removes its own folder, also when drawing fails
        let r = root.to_str().unwrap().to_string();
        let v = render_pdf(r.clone(), "doc.pdf".into(), None, None).unwrap();
        assert_eq!(v["total"], 2);
        fs::write(root.join("broken.pdf"), "%PDF-1.4\nnothing here").unwrap();
        assert_eq!(render_pdf(r.clone(), "broken.pdf".into(), None, None).unwrap_err(), "could not draw the PDF");
        assert_eq!(left_behind(), [""; 0]);
    }

    #[test]
    #[cfg(unix)]
    fn pdf_preview_checks_the_path_and_the_bytes_before_drawing() {
        let d = tmp("pdf-refuse");
        let root = d.join("repo");
        fs::write(d.join("secret.pdf"), MINI_PDF).unwrap();
        symlink(d.join("secret.pdf"), root.join("out.pdf")).unwrap();
        fs::write(root.join("fake.pdf"), "<html>not a pdf</html>").unwrap();
        fs::write(root.join("empty.pdf"), "").unwrap();
        let r = root.to_str().unwrap().to_string();
        assert_eq!(render_pdf(r.clone(), "out.pdf".into(), None, None).unwrap_err(), "path leads outside the folder");
        assert!(render_pdf(r.clone(), "../secret.pdf".into(), None, None).is_err());
        assert_eq!(render_pdf(r.clone(), "fake.pdf".into(), None, None).unwrap_err(), "not a PDF file");
        assert_eq!(render_pdf(r.clone(), "empty.pdf".into(), None, None).unwrap_err(), "not a PDF file");
        let big = fs::File::create(root.join("big.pdf")).unwrap();
        big.set_len(PDF_CAP + 1).unwrap();
        assert!(render_pdf(r, "big.pdf".into(), None, None).unwrap_err().contains("too large"));
    }
}
