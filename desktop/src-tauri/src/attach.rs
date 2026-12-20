// Attachments a chat message takes along: what may be attached, and what is taken out of a copy.
//
// - Files in folders that hold keys and sign-ins (~/.ssh, ~/.aws, the Keychains …) are refused, wherever a symlink
//   points from.
// - A text file is checked by the secret scan (secretscan.rs); a hit stops the send until the user gives a reason.
// - A JPEG loses its EXIF (GPS, camera, dates), XMP, IPTC and comments, keeping only the orientation; a PNG loses its
//   text and EXIF chunks. Pixels are copied byte for byte.

use std::fs;
use std::path::Path;
use crate::grants::NoGrants as _;

/// Folders (under the home folder) that hold keys, tokens and sign-ins.
const SENSITIVE_DIRS: [&str; 11] = [".ssh", ".aws", ".gnupg", "Library/Keychains", ".config/gcloud", ".kube", ".azure",
    ".password-store", ".docker", ".config/gh", ".practorum/secrets"];
/// Single files that hold passwords or tokens.
const SENSITIVE_FILES: [&str; 5] = [".netrc", ".git-credentials", ".pgpass", ".npmrc", ".pypirc"];

/// Why `path` (resolved) must not be attached, or None. `home`: the user's home folder.
pub fn sensitive_in(path: &Path, home: &Path) -> Option<String> {
    let real = fs::canonicalize(path).ok()?;
    let home = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let rel = real.strip_prefix(&home).ok()?;
    let low = rel.to_string_lossy().to_lowercase();
    let low = if cfg!(windows) { low.replace('\\', "/") } else { low };   // this Mac's file system does not tell .SSH from .ssh
    let inside = SENSITIVE_DIRS.iter().any(|d| low == *d || low.starts_with(&format!("{}/", d.to_lowercase())));
    let file = SENSITIVE_FILES.contains(&low.as_str());
    (inside || file).then(|| format!("{} is in ~/{}, which holds keys or sign-ins: it is never attached", path.display(),
                                      rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default()))
}

/// Why `path` (resolved) is in one of `hidden` (the folders Settings keeps from the sandbox), or None.
pub fn hidden_in(path: &Path, hidden: &[std::path::PathBuf]) -> Option<String> {
    let real = fs::canonicalize(path).ok()?;
    hidden.iter().any(|h| real.starts_with(fs::canonicalize(h).unwrap_or_else(|_| h.clone())))
        .then(|| format!("{} is in a folder Settings keeps from the sandbox: it is never attached", path.display()))
}

pub fn sensitive(path: &Path) -> Option<String> {
    hidden_in(path, &crate::sandbox_settings::hidden())
        .or_else(|| sensitive_in(path, Path::new(&std::env::var("HOME").ok()?)))
        .or_else(|| cfg!(windows).then(|| sensitive_in(path, &crate::wsl::home()))?)   // and the one inside WSL
}

/// The file's text when it looks like text (UTF-16 with its byte order mark, or without one when its zero bytes all
/// fall on one side, or no NUL byte in its first 8 KB), for the secret scan.
pub fn text_of(bytes: &[u8]) -> Option<String> {
    let units = |rest: &[u8], le: bool| rest.chunks_exact(2)
        .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect::<Vec<_>>();
    let utf16 = |rest: &[u8], le: bool| String::from_utf16_lossy(&units(rest, le));
    let valid = |le: bool| bytes.len() % 2 == 0 && char::decode_utf16(units(bytes, le)).all(|c| c.is_ok());
    let head = &bytes[..bytes.len().min(8192)];
    match bytes {
        [0xFF, 0xFE, rest @ ..] => Some(utf16(rest, true)),
        [0xFE, 0xFF, rest @ ..] => Some(utf16(rest, false)),
        _ if !head.contains(&0) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => {
            // ASCII in UTF-16 has a zero beside each letter: on the odd side for LE, the even side for BE
            let zeros = |side: usize| head.iter().skip(side).step_by(2).filter(|b| **b == 0).count();
            let (even, odd, pairs) = (zeros(0), zeros(1), head.len() / 2);
            if odd * 10 >= pairs && even * 20 <= odd { Some(utf16(bytes, true)) }
            else if even * 10 >= pairs && odd * 20 <= even { Some(utf16(bytes, false)) }
            // few zeros (Chinese or Japanese letters have none), but all on one side and the whole file decodes
            else if even == 0 && odd > 0 && valid(true) { Some(utf16(bytes, true)) }
            else if odd == 0 && even > 0 && valid(false) { Some(utf16(bytes, false)) }
            else { None }
        }
    }
}

/// PDFKit's text of a PDF (osascript, as files.rs draws PDFs); "" for a locked one, whose text the agent cannot read
/// either. Err when the PDF cannot be read.
const PDF_TEXT: &str = r#"ObjC.import('PDFKit')
function run(argv) {
  const doc = $.PDFDocument.alloc.initWithURL($.NSURL.fileURLWithPath(argv[0]))
  if (!doc || doc.isNil()) throw new Error('not a readable PDF')
  if (doc.isLocked) return ''
  const s = doc.string
  return s.isNil() ? '' : s.js
}"#;

fn pdf_text(path: &Path) -> Result<String, String> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let tmp = crate::files::TempDir::new()?;
    let mut child = Command::new("/usr/bin/osascript").args(["-l", "JavaScript", "-e", PDF_TEXT]).arg(crate::files::cloned(&tmp.0, path))
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).no_grants().spawn().map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().ok_or("no output")?;
    let reader = std::thread::spawn(move || { let mut b = Vec::new(); let _ = std::io::Read::read_to_end(&mut std::io::Read::take(&mut out, 16 << 20), &mut b); b });
    let end = Instant::now() + Duration::from_secs(20);
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err("the PDF took too long to read".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let ok = child.wait().map_err(|e| e.to_string())?.success();
    let text = reader.join().map_err(|_| "could not read the PDF".to_string())?;
    if !ok { return Err("not a readable PDF".into()) }
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// Hits of the secret scan in one attachment: a text file's lines, a PDF's text. A PDF whose text cannot be read is
/// one hit of its own, so it goes only with the user's reason, like a secret.
pub fn scan_attachment(name: &str, path: &Path, bytes: &[u8]) -> Vec<serde_json::Value> {
    if bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-") {   // readers take a header after some junk too
        return match pdf_text(path) {
            Ok(t) => scan_text(name, &t),
            Err(_) => vec![serde_json::json!({ "file": name, "line": 0, "rule": "unreadable-pdf", "name": "a PDF whose text could not be checked", "len": 0 })],
        };
    }
    text_of(bytes).map(|t| scan_text(name, &t)).unwrap_or_default()
}

/// Hits of the secret scan in a text, with `name` as their file.
pub fn scan_text(name: &str, text: &str) -> Vec<serde_json::Value> {
    text.split('\n').enumerate().flat_map(|(i, l)| crate::secretscan::scan_line(l).into_iter().map(move |mut h| {
        h["file"] = serde_json::json!(name);
        h["line"] = serde_json::json!(i + 1);
        h
    })).collect()
}

/// A copy of an image without its metadata, or None when it is not a JPEG or PNG this can read (copied as it is).
pub fn strip_metadata(b: &[u8]) -> Option<Vec<u8>> {
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        strip_jpeg(b)
    } else if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        strip_png(b)
    } else {
        None
    }
}

fn strip_png(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = b[..8].to_vec();
    let mut i = 8;
    while i + 12 <= b.len() {
        let len = u32::from_be_bytes(b[i..i + 4].try_into().ok()?) as usize;
        let end = i.checked_add(12)?.checked_add(len)?;
        if end > b.len() {
            return None;
        }
        if !matches!(&b[i + 4..i + 8], b"tEXt" | b"iTXt" | b"zTXt" | b"eXIf") {
            out.extend_from_slice(&b[i..end]);
        }
        i = end;
    }
    (i == b.len()).then_some(out)
}

fn strip_jpeg(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0xFF, 0xD8];
    let mut orientation = None;
    let mut i = 2;
    loop {
        while b.get(i) == Some(&0xFF) && b.get(i + 1) == Some(&0xFF) { i += 1 }   // fill bytes
        if b.get(i) != Some(&0xFF) {
            return None;
        }
        let marker = *b.get(i + 1)?;
        let len = u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]) as usize;
        let end = i + 2 + len;
        if len < 2 || end > b.len() {
            return None;
        }
        let body = &b[i + 4..end];
        match marker {
            0xE1 => { orientation = orientation.or_else(|| exif_orientation(body)); }   // EXIF, XMP
            0xED | 0xFE => {}   // IPTC / Photoshop, comment
            0xDA => {
                if let Some(o) = orientation {
                    out.extend(minimal_exif(o));
                }
                out.extend_from_slice(&b[i..]);   // the scan to the end: the pixels as they are
                return Some(out);
            }
            _ => out.extend_from_slice(&b[i..end]),
        }
        i = end;
    }
}

/// The orientation (tag 0x0112 of IFD0) of an EXIF APP1 body, with its byte order.
fn exif_orientation(body: &[u8]) -> Option<(bool, u16)> {
    let t = body.strip_prefix(b"Exif\0\0")?;
    let le = match t.get(..2)? { b"II" => true, b"MM" => false, _ => return None };
    let u16_at = |o: usize| t.get(o..o + 2).map(|s| if le { u16::from_le_bytes([s[0], s[1]]) } else { u16::from_be_bytes([s[0], s[1]]) });
    let u32_at = |o: usize| t.get(o..o + 4).map(|s| { let a = [s[0], s[1], s[2], s[3]]; if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) } });
    let ifd = u32_at(4)? as usize;
    (0..u16_at(ifd)? as usize).map(|k| ifd + 2 + 12 * k)
        .find(|&e| u16_at(e) == Some(0x0112) && u16_at(e + 2) == Some(3))
        .and_then(|e| u16_at(e + 8)).map(|v| (le, v))
}

/// An APP1 segment with an EXIF block holding only the orientation.
fn minimal_exif((le, v): (bool, u16)) -> Vec<u8> {
    let w16 = |x: u16| if le { x.to_le_bytes() } else { x.to_be_bytes() };
    let w32 = |x: u32| if le { x.to_le_bytes() } else { x.to_be_bytes() };
    let mut tiff = Vec::new();
    tiff.extend_from_slice(if le { b"II" } else { b"MM" });
    tiff.extend(w16(42));
    tiff.extend(w32(8));
    tiff.extend(w16(1));
    tiff.extend(w16(0x0112));
    tiff.extend(w16(3));
    tiff.extend(w32(1));
    tiff.extend(w16(v));
    tiff.extend([0, 0]);
    tiff.extend(w32(0));   // no next IFD
    let mut seg = vec![0xFF, 0xE1];
    seg.extend(((2 + 6 + tiff.len()) as u16).to_be_bytes());
    seg.extend_from_slice(b"Exif\0\0");
    seg.extend(tiff);
    seg
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(marker: u8, body: &[u8]) -> Vec<u8> {
        let mut s = vec![0xFF, marker];
        s.extend(((body.len() + 2) as u16).to_be_bytes());
        s.extend_from_slice(body);
        s
    }

    /// A big-endian EXIF block: IFD0 with the orientation and a GPS pointer, then a GPS IFD with a latitude ref.
    fn exif_with_gps(orientation: u16) -> Vec<u8> {
        let mut t: Vec<u8> = b"MM\0\x2a\0\0\0\x08".to_vec();
        t.extend(2u16.to_be_bytes());
        t.extend([0x01, 0x12, 0, 3, 0, 0, 0, 1]); t.extend(orientation.to_be_bytes()); t.extend([0, 0]);
        t.extend([0x88, 0x25, 0, 4, 0, 0, 0, 1]); t.extend(38u32.to_be_bytes());
        t.extend(0u32.to_be_bytes());
        t.extend(1u16.to_be_bytes());
        t.extend([0, 1, 0, 2, 0, 0, 0, 2]); t.extend(b"N\0\0\0");   // GPSLatitudeRef "N"
        t.extend(0u32.to_be_bytes());
        [b"Exif\0\0".to_vec(), t].concat()
    }

    #[test]
    fn attached_jpeg_and_png_lose_gps_and_text_but_keep_orientation() {
        let scan = [0xFF, 0xDA, 0, 8, 1, 1, 0, 0x3F, 0, 0x12, 0x34, 0xFF, 0x00, 0x56, 0xFF, 0xD9];   // SOS, pixels, EOI
        let jpeg = [vec![0xFF, 0xD8], seg(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0"), seg(0xE1, &exif_with_gps(6)),
                    seg(0xED, b"Photoshop 3.0\0caption: home"), seg(0xFE, b"taken at home"), seg(0xDB, &[0; 65]), scan.to_vec()].concat();
        let out = strip_metadata(&jpeg).unwrap();
        assert!(out.ends_with(&scan), "the pixels are byte-equal");
        assert!(!out.windows(2).any(|w| w == [0x88, 0x25]) && !out.windows(4).any(|w| w == b"N\0\0\0"), "no GPS");
        assert!(!out.windows(9).any(|w| w == b"Photoshop") && !out.windows(7).any(|w| w == b"at home"), "no IPTC or comment");
        let app1 = out.windows(6).position(|w| w == b"Exif\0\0").expect("an EXIF block with the orientation");
        assert_eq!(exif_orientation(&out[app1..]), Some((false, 6)), "orientation unchanged");
        assert!(out.windows(4).any(|w| w == b"JFIF") && out.windows(2).any(|w| w == [0xFF, 0xDB]), "other segments stay");

        let chunk = |kind: &[u8], data: &[u8]| [(data.len() as u32).to_be_bytes().to_vec(), kind.to_vec(), data.to_vec(), vec![0; 4]].concat();
        let ihdr = chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
        let idat = chunk(b"IDAT", &[1, 2, 3, 4]);
        let png = [b"\x89PNG\r\n\x1a\n".to_vec(), ihdr.clone(), chunk(b"tEXt", b"Author\0Ann"), chunk(b"eXIf", &exif_with_gps(1)),
                   chunk(b"iTXt", b"GPS\0\0\0\0\0x"), idat.clone(), chunk(b"IEND", &[])].concat();
        let out = strip_metadata(&png).unwrap();
        assert_eq!(out, [b"\x89PNG\r\n\x1a\n".to_vec(), ihdr, idat, chunk(b"IEND", &[])].concat());
        assert_eq!(strip_metadata(b"plain text"), None, "other files are copied as they are");
        assert_eq!(strip_metadata(&jpeg[..40]), None, "a cut file is copied as it is");
    }

    /// A one-page PDF that shows `text` (Helvetica), with a correct cross-reference table.
    fn pdf_with(text: &str) -> Vec<u8> {
        let content = format!("BT /F1 12 Tf 72 720 Td ({text}) Tj ET");
        let objs = ["<< /Type /Catalog /Pages 2 0 R >>".to_string(), "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_string(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len())];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut at = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            at.push(out.len());
            out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
        for a in at { out.extend(format!("{a:010} 00000 n \n").bytes()); }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).bytes());
        out
    }

    #[test]
    fn utf16_text_and_a_pdf_after_a_preamble_are_scanned() {
        let key = ["AKIA", "Z7QX4MLD2PRT8WNA"].concat();
        let line = format!("aws = {key}\n");
        let le: Vec<u8> = [0xFF, 0xFE].into_iter().chain(line.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let be: Vec<u8> = [0xFE, 0xFF].into_iter().chain(line.encode_utf16().flat_map(u16::to_be_bytes)).collect();
        for b in [le, be] {
            let hits = scan_attachment("notes.txt", Path::new("/nonexistent"), &b);
            assert!(hits.iter().any(|h| h["name"].as_str().unwrap_or("").contains("AWS")), "UTF-16 text is scanned: {hits:?}");
        }
        // no byte order mark: told by where its zero bytes fall (ASCII in UTF-16 puts one beside each letter)
        let text = format!("Notes from the meeting, in a Windows editor\r\n{line}more text\r\n");
        let le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let be: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for b in [le, be] {
            assert!(text_of(&b).is_some_and(|t| t.contains(&key)), "{:?}", text_of(&b));
            let hits = scan_attachment("notes.txt", Path::new("/nonexistent"), &b);
            assert!(hits.iter().any(|h| h["name"].as_str().unwrap_or("").contains("AWS")), "UTF-16 without a mark is scanned: {hits:?}");
        }
        // Chinese or Japanese text in UTF-16 has few zero bytes, but all on one side
        let cjk = format!("{}\r\n{line}{}\r\n", "会议记录：部署密钥。".repeat(60), "请勿外传。".repeat(40));
        let le: Vec<u8> = cjk.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let be: Vec<u8> = cjk.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for b in [&le, &be] {
            assert!(text_of(b).is_some_and(|t| t.contains(&key)), "CJK UTF-16 without a mark is text");
            let hits = scan_attachment("notes.txt", Path::new("/nonexistent"), b);
            assert!(hits.iter().any(|h| h["name"].as_str().unwrap_or("").contains("AWS")), "CJK UTF-16 is scanned: {hits:?}");
        }
        let broken = [le.as_slice(), &[0x01, 0xD8, 0x41, 0x00]].concat();   // a lone high surrogate: not UTF-16 after all
        assert!(text_of(&broken).is_none(), "zeros on one side but not valid UTF-16: still binary");
        let binary: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8 & if i % 7 == 0 { 0 } else { 0xFF }).collect();
        assert!(text_of(&binary).is_none(), "zero bytes on both sides: still binary");
        let late = [b"junk before the header\n".as_slice(), b"%PDF-1.4\n\x00\x01 not really"].concat();
        let hits = scan_attachment("f.pdf", Path::new("/nonexistent/f.pdf"), &late);
        assert_eq!(hits.first().map(|h| h["rule"].clone()), Some(serde_json::json!("unreadable-pdf")), "%PDF- after a preamble is a PDF");
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_pdf_attachment_is_scanned_for_secrets_and_an_unreadable_one_is_a_stop() {
        let dir = std::env::temp_dir().join(format!("practorum-attach-pdf-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (with, without, broken) = (dir.join("keys.pdf"), dir.join("plain.pdf"), dir.join("broken.pdf"));
        let key = ["AKIA", "Z7QX4MLD2PRT8WNA"].concat();   // made up, in two parts so no key sits in the source
        fs::write(&with, pdf_with(&format!("aws key {key} here"))).unwrap();
        fs::write(&without, pdf_with("just a report")).unwrap();
        fs::write(&broken, b"%PDF-1.4\n\x00\x01 not really").unwrap();
        let scan = |p: &Path| scan_attachment("f.pdf", p, &fs::read(p).unwrap());
        let hits = scan(&with);
        assert!(hits.iter().any(|h| h["name"].as_str().unwrap_or("").contains("AWS")), "{hits:?}");
        assert!(!serde_json::to_string(&hits).unwrap().contains(&key), "a hit never holds the value");
        assert!(scan(&without).is_empty());
        let unread = scan(&broken);
        assert_eq!(unread.len(), 1, "a PDF whose text cannot be read is not passed unscanned");
        assert_eq!(unread[0]["rule"], "unreadable-pdf");
    }

    #[test]
    #[cfg(unix)]
    fn files_in_a_folder_kept_from_the_sandbox_are_never_attached() {
        let root = std::env::temp_dir().join(format!("practorum-attach-hidden-{}", std::process::id()));
        fs::create_dir_all(root.join("private")).unwrap();
        fs::create_dir_all(root.join("work")).unwrap();
        fs::write(root.join("private/p.txt"), "x").unwrap();
        fs::write(root.join("work/w.txt"), "x").unwrap();
        let _ = fs::remove_file(root.join("work/link"));
        std::os::unix::fs::symlink(root.join("private/p.txt"), root.join("work/link")).unwrap();
        let hidden = [root.join("private")];
        assert!(hidden_in(&root.join("private/p.txt"), &hidden).is_some());
        assert!(hidden_in(&root.join("work/link"), &hidden).is_some(), "nor through a symlink");
        assert!(hidden_in(&root.join("work/w.txt"), &hidden).is_none());
    }

    #[test]
    #[cfg(unix)]
    fn files_in_key_folders_are_never_attached_even_through_a_symlink() {
        let home = std::env::temp_dir().join(format!("practorum-attach-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join(".ssh")).unwrap();
        fs::create_dir_all(home.join("Library/Keychains")).unwrap();
        fs::create_dir_all(home.join("work")).unwrap();
        for f in [".ssh/id_ed25519", "Library/Keychains/login.keychain-db", ".netrc", "work/notes.txt"] {
            fs::write(home.join(f), "x").unwrap();
        }
        std::os::unix::fs::symlink(home.join(".ssh/id_ed25519"), home.join("work/key")).unwrap();
        for f in [".ssh/id_ed25519", "Library/Keychains/login.keychain-db", ".netrc", "work/key"] {
            assert!(sensitive_in(&home.join(f), &home).is_some(), "{f} is refused");
        }
        assert!(sensitive_in(&home.join("work/notes.txt"), &home).is_none());
        let _ = fs::remove_dir_all(home);
    }
}
