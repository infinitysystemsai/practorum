// Generated documents: an agent (or the user) writes a document spec as JSON next to where the document should be,
// `report.pdf.json`, `memo.docx.json` or `data.xlsx.json`, and the Files panel turns it into the real file beside it
// (`report.pdf` …) and opens it. The spec is untrusted text: it is size-capped, only text is taken from it (no file,
// address or script), and the file is written only inside the folder, never under .git and never over a file
// without the user's yes.
//
// The spec:
//   { "title": "…", "blocks": [ {"heading": "…"}, {"text": "…"}, {"list": ["…"]}, {"table": [["…", 1], …]} ] }
//   or { "title": "…", "markdown": "# Heading\n\nText\n\n- item\n\n| a | b |" }
//   and for a workbook { "sheets": [ {"name": "…", "rows": [["…", 1], …]} ] } (blocks' tables also become sheets).
// A PDF is drawn here (Helvetica, A4), a Word file by macOS's textutil from HTML, a workbook as a plain zip of its XML.

use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use crate::grants::NoGrants as _;

const MAX_SPEC: u64 = 2 * 1024 * 1024;
const MAX_BLOCKS: usize = 5000;
const MAX_CELLS: usize = 200_000;
const MAX_PAGES: usize = 2000;

#[derive(Debug, Clone, PartialEq)]
enum Block { Heading(String), Text(String), List(Vec<String>), Table(Vec<Vec<String>>) }

#[derive(Debug, Default, PartialEq)]
struct Doc { title: String, blocks: Vec<Block>, sheets: Vec<(String, Vec<Vec<String>>)> }

/// Text from the spec: no control characters but newline and tab, at most 10 000 characters.
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() || *c == '\n' || *c == '\t').take(10_000).collect()
}

fn cell(v: &Value) -> String {
    match v { Value::String(s) => clean(s), Value::Null => String::new(), v => clean(&v.to_string()) }
}

fn rows(v: &Value) -> Vec<Vec<String>> {
    v.as_array().map(|r| r.iter().map(|row| match row.as_array() { Some(c) => c.iter().take(1000).map(cell).collect(), None => vec![cell(row)] }).collect()).unwrap_or_default()
}

/// Markdown's headings, lists, tables and paragraphs as blocks (anything else is text).
fn markdown(md: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut para = String::new();
    let flush = |para: &mut String, out: &mut Vec<Block>| if !para.trim().is_empty() { out.push(Block::Text(std::mem::take(para).trim().into())) } else { para.clear() };
    for line in md.lines() {
        let l = line.trim();
        let item = l.strip_prefix("- ").or_else(|| l.strip_prefix("* "))
            .or_else(|| l.split_once(". ").filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).map(|(_, r)| r));
        if let Some(h) = l.strip_prefix('#') {
            flush(&mut para, &mut out);
            out.push(Block::Heading(h.trim_start_matches('#').trim().into()));
        } else if let Some(it) = item {
            flush(&mut para, &mut out);
            match out.last_mut() { Some(Block::List(v)) => v.push(it.into()), _ => out.push(Block::List(vec![it.into()])) }
        } else if l.starts_with('|') {
            flush(&mut para, &mut out);
            let cells: Vec<String> = l.trim_matches('|').split('|').map(|c| c.trim().to_string()).collect();
            if cells.iter().all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' '))) { continue }  // |---|---|
            match out.last_mut() { Some(Block::Table(t)) => t.push(cells), _ => out.push(Block::Table(vec![cells])) }
        } else if l.is_empty() {
            flush(&mut para, &mut out);
        } else {
            if !para.is_empty() { para.push(' ') }
            para.push_str(l);
        }
    }
    flush(&mut para, &mut out);
    out
}

/// The spec's document; an error names what is wrong with it.
fn parse(text: &str) -> Result<Doc, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("the spec is not valid JSON: {e}"))?;
    let o = v.as_object().ok_or("the spec must be a JSON object")?;
    let mut d = Doc { title: o.get("title").map(cell).unwrap_or_default(), ..Default::default() };
    if let Some(md) = o.get("markdown").and_then(Value::as_str) {
        d.blocks.extend(markdown(md).into_iter().map(|b| match b {
            Block::Heading(x) => Block::Heading(clean(&x)),
            Block::Text(x) => Block::Text(clean(&x)),
            Block::List(l) => Block::List(l.iter().map(|x| clean(x)).collect()),
            Block::Table(t) => Block::Table(t.iter().map(|r| r.iter().map(|x| clean(x)).collect()).collect()),
        }));
    }
    for b in o.get("blocks").and_then(Value::as_array).into_iter().flatten() {
        let b = b.as_object().ok_or("each block must be an object")?;
        d.blocks.push(if let Some(h) = b.get("heading") { Block::Heading(cell(h)) }
            else if let Some(t) = b.get("text") { Block::Text(cell(t)) }
            else if let Some(l) = b.get("list") { Block::List(l.as_array().map(|a| a.iter().map(cell).collect()).unwrap_or_default()) }
            else if let Some(t) = b.get("table") { Block::Table(rows(t)) }
            else { return Err("a block needs heading, text, list or table".into()) });
    }
    for s in o.get("sheets").and_then(Value::as_array).into_iter().flatten() {
        d.sheets.push((s.get("name").map(cell).unwrap_or_default(), rows(s.get("rows").unwrap_or(&Value::Null))));
    }
    if d.blocks.len() > MAX_BLOCKS { return Err("the spec has too many blocks".into()) }
    let cells: usize = d.sheets.iter().map(|s| s.1.iter().map(Vec::len).sum::<usize>()).sum::<usize>()
        + d.blocks.iter().map(|b| match b { Block::Table(t) => t.iter().map(Vec::len).sum(), Block::List(l) => l.len(), _ => 1 }).sum::<usize>();
    if cells > MAX_CELLS { return Err("the spec is too large".into()) }
    if d.title.is_empty() && d.blocks.is_empty() && d.sheets.is_empty() { return Err("the spec has nothing in it".into()) }
    Ok(d)
}

// ---------- PDF ----------

/// Helvetica's widths of the printable ASCII characters (thousandths of the font size); others count as 556.
const HELV: [u16; 95] = [278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556,
    556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222,
    222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584];

#[cfg(test)]
fn width(s: &str, size: f64, bold: bool) -> f64 {
    s.chars().map(|c| cw(c, size, bold)).sum()
}

fn cw(c: char, size: f64, bold: bool) -> f64 {
    (if (' '..='~').contains(&c) { HELV[c as usize - 32] } else { 556 }) as f64 * size / 1000.0 * if bold { 1.06 } else { 1.0 }
}

/// Lines of at most `max` points (a word longer than a line is cut), in one pass over the text.
fn wrap(text: &str, size: f64, bold: bool, max: f64) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        let (mut line, mut lw) = (String::new(), 0.0);
        for word in para.split_whitespace() {
            let ww: f64 = word.chars().map(|c| cw(c, size, bold)).sum();
            let gap = if line.is_empty() { 0.0 } else { cw(' ', size, bold) };
            if lw + gap + ww <= max {
                if !line.is_empty() { line.push(' ') }
                line.push_str(word);
                lw += gap + ww;
                continue;
            }
            if !line.is_empty() { out.push(std::mem::take(&mut line)); lw = 0.0 }
            for c in word.chars() {   // the word on lines of its own, cut where it is wider than a line
                let w = cw(c, size, bold);
                if lw + w > max && !line.is_empty() { out.push(std::mem::take(&mut line)); lw = 0.0 }
                line.push(c);
                lw += w;
            }
        }
        out.push(line);
    }
    out
}

/// A PDF string of `s` in WinAnsi (Latin-1 here; other characters become "?").
fn pdf_str(s: &str) -> String {
    let mut o = String::from("(");
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => { o.push('\\'); o.push(c) }
            ' '..='~' => o.push(c),
            c if (c as u32) >= 0xA0 && (c as u32) <= 0xFF => o += &format!("\\{:03o}", c as u32),
            _ => o.push('?'),
        }
    }
    o + ")"
}

fn pdf(d: &Doc) -> Vec<u8> {
    const W: f64 = 595.0;
    const H: f64 = 842.0;
    const M: f64 = 56.0;
    let max = W - 2.0 * M;
    // (font, size, x, text) lines laid out top to bottom; a page break when the next one does not fit
    let mut pages: Vec<String> = vec![String::new()];
    let mut y = H - M;
    let mut put = |font: &str, size: f64, x: f64, text: &str, gap: f64| {
        if y - size < M { if pages.len() >= MAX_PAGES { return } pages.push(String::new()); y = H - M; }
        y -= size * 1.25;
        let p = pages.last_mut().unwrap();
        *p += &format!("BT /{font} {size} Tf {x:.1} {y:.1} Td {} Tj ET\n", pdf_str(text));
        y -= gap;
    };
    if !d.title.is_empty() { for l in wrap(&d.title, 20.0, true, max) { put("F2", 20.0, M, &l, 0.0) } put("F1", 6.0, M, "", 0.0) }
    for b in &d.blocks {
        match b {
            Block::Heading(h) => { put("F1", 6.0, M, "", 0.0); for l in wrap(h, 14.0, true, max) { put("F2", 14.0, M, &l, 0.0) } }
            Block::Text(t) => { for l in wrap(t, 11.0, false, max) { put("F1", 11.0, M, &l, 0.0) } put("F1", 4.0, M, "", 0.0) }
            Block::List(items) => {
                for it in items {
                    for (i, l) in wrap(it, 11.0, false, max - 14.0).iter().enumerate() {
                        if i == 0 { put("F1", 11.0, M, "-", -13.75) }   // the dash, then the line on the same baseline
                        put("F1", 11.0, M + 14.0, l, 0.0);
                    }
                }
                put("F1", 4.0, M, "", 0.0);
            }
            Block::Table(t) => {
                // Courier 9: 5.4 points a character; columns as wide as their widest cell, cut to fit the page
                let cols = t.iter().map(Vec::len).max().unwrap_or(0);
                if cols == 0 { continue }
                let fit = ((max / 5.4) as usize).saturating_sub(2 * cols) / cols;
                let w: Vec<usize> = (0..cols).map(|c| t.iter().map(|r| r.get(c).map_or(0, |s| s.chars().count())).max().unwrap_or(0).min(fit.max(3))).collect();
                for (i, r) in t.iter().enumerate() {
                    let line: Vec<String> = (0..cols).map(|c| {
                        let s = r.get(c).map_or("", String::as_str).replace('\n', " ");
                        let s: String = if s.chars().count() > w[c] { s.chars().take(w[c].saturating_sub(3)).collect::<String>() + "..." } else { s };
                        format!("{s:<width$}", width = w[c])
                    }).collect();
                    put(if i == 0 { "F4" } else { "F3" }, 9.0, M, &line.join("  "), 0.0);
                }
                put("F1", 6.0, M, "", 0.0);
            }
        }
    }
    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offs = Vec::new();
    let mut obj = |out: &mut Vec<u8>, body: String| { offs.push(out.len()); out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", offs.len()).as_bytes()); };
    let n = pages.len();
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 7 + 2 * i)).collect();
    obj(&mut out, "<< /Type /Catalog /Pages 2 0 R >>".into());
    obj(&mut out, format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")));
    for f in ["Helvetica", "Helvetica-Bold", "Courier", "Courier-Bold"] {
        obj(&mut out, format!("<< /Type /Font /Subtype /Type1 /BaseFont /{f} /Encoding /WinAnsiEncoding >>"));
    }
    for (i, p) in pages.iter().enumerate() {
        obj(&mut out, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {W} {H}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R >> >> /Contents {} 0 R >>", 8 + 2 * i));
        obj(&mut out, format!("<< /Length {} >>\nstream\n{p}endstream", p.len()));
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offs.len() + 1).as_bytes());
    for o in &offs { out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes()) }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offs.len() + 1).as_bytes());
    out
}

// ---------- Word (textutil) ----------

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn html(d: &Doc) -> String {
    let mut h = format!("<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title></head><body>", esc(&d.title));
    if !d.title.is_empty() { h += &format!("<h1>{}</h1>", esc(&d.title)) }
    for b in &d.blocks {
        h += &match b {
            Block::Heading(x) => format!("<h2>{}</h2>", esc(x)),
            Block::Text(x) => format!("<p>{}</p>", esc(x).replace('\n', "<br>")),
            Block::List(l) => format!("<ul>{}</ul>", l.iter().map(|i| format!("<li>{}</li>", esc(i))).collect::<String>()),
            Block::Table(t) => format!("<table border=\"1\" cellpadding=\"4\" style=\"border-collapse:collapse\">{}</table>",
                t.iter().enumerate().map(|(i, r)| format!("<tr>{}</tr>", r.iter().map(|c| if i == 0 { format!("<th>{}</th>", esc(c)) } else { format!("<td>{}</td>", esc(c)) }).collect::<String>())).collect::<String>()),
        }
    }
    h + "</body></html>"
}

/// The Word file's bytes, made by textutil in a private temp folder (never in the project folder).
fn docx(d: &Doc) -> Result<Vec<u8>, String> {
    struct Tmp(PathBuf);
    impl Drop for Tmp { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
    let tmp = Tmp(std::env::temp_dir().join(format!("practorum-docx-{}-{}", std::process::id(), crate::preview::prefix()?)));
    crate::private_dir(&tmp.0).map_err(|e| format!("could not make a temp folder: {e}"))?;
    let (src, out) = (tmp.0.join("in.html"), tmp.0.join("out.docx"));
    fs::write(&src, html(d)).map_err(|e| e.to_string())?;
    if cfg!(not(target_os = "macos")) { return Err("Word files are made on macOS only for now (textutil)".into()) }
    let r = Command::new("/usr/bin/textutil").args(["-convert", "docx", "-output"]).arg(&out).arg(&src)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).no_grants().status();
    if !matches!(r, Ok(s) if s.success()) || !fs::symlink_metadata(&out).is_ok_and(|m| m.is_file()) { return Err("could not make the Word file".into()) }
    fs::read(&out).map_err(|e| e.to_string())
}

// ---------- Excel (a stored zip of the workbook's XML) ----------

fn crc32(b: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &x in b {
        c ^= x as u32;
        for _ in 0..8 { c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 } }
    }
    !c
}

/// A zip of these files, stored (no compression): enough for a workbook.
fn zip(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let (crc, len, at) = (crc32(data), data.len() as u32, out.len() as u32);
        let head = |sig: u32, central: bool| {
            let mut h = sig.to_le_bytes().to_vec();
            if central { h.extend_from_slice(&20u16.to_le_bytes()) }   // made by
            for v in [20u16, 0, 0, 0, 0x21] { h.extend_from_slice(&v.to_le_bytes()) }   // version, flags, stored, time, date
            for v in [crc, len, len] { h.extend_from_slice(&v.to_le_bytes()) }
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            if central { for v in [0u16, 0, 0] { h.extend_from_slice(&v.to_le_bytes()) } h.extend_from_slice(&0u32.to_le_bytes()); h.extend_from_slice(&at.to_le_bytes()) }
            h.extend_from_slice(name.as_bytes());
            h
        };
        out.extend(head(0x0403_4b50, false));
        out.extend_from_slice(data);
        central.extend(head(0x0201_4b50, true));
    }
    let (at, size, n) = (out.len() as u32, central.len() as u32, files.len() as u16);
    out.extend(central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    for v in [0u16, 0, n, n] { out.extend_from_slice(&v.to_le_bytes()) }
    for v in [size, at] { out.extend_from_slice(&v.to_le_bytes()) }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn col(mut i: usize) -> String {
    let mut s = String::new();
    loop { s.insert(0, (b'A' + (i % 26) as u8) as char); if i < 26 { return s } i = i / 26 - 1 }
}

/// Sheet names as Excel takes them: at most 31 characters, none of []:*?/\\, and none twice (any case).
fn sheet_names<'a>(wanted: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (i, n) in wanted.enumerate() {
        let base: String = n.chars().filter(|c| !"[]:*?/\\".contains(*c) && !c.is_control()).take(31).collect::<String>().trim().to_string();
        let base = if base.is_empty() { format!("Sheet {}", i + 1) } else { base };
        let (mut name, mut k) = (base.clone(), 2);
        while names.iter().any(|x| x.eq_ignore_ascii_case(&name)) {   // a new suffix each time, so this always ends
            let tail = format!(" {k}");
            name = format!("{}{tail}", base.chars().take(31 - tail.len()).collect::<String>());
            k += 1;
        }
        names.push(name);
    }
    names
}

fn xlsx(d: &Doc) -> Vec<u8> {
    let mut sheets = d.sheets.clone();
    for (i, b) in d.blocks.iter().filter_map(|b| match b { Block::Table(t) => Some(t), _ => None }).enumerate() {
        sheets.push((format!("Table {}", i + 1), b.clone()));
    }
    if sheets.is_empty() { sheets.push(("Sheet 1".into(), vec![])) }
    let names = sheet_names(sheets.iter().map(|(n, _)| n.as_str()));
    let x = |s: &str| esc(s).replace('\'', "&apos;");
    let mut files = vec![
        ("[Content_Types].xml".to_string(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>{}</Types>"#,
            (1..=names.len()).map(|i| format!(r#"<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#)).collect::<String>()).into_bytes()),
        ("_rels/.rels".to_string(), br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec()),
        ("xl/workbook.xml".to_string(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{}</sheets></workbook>"#,
            names.iter().enumerate().map(|(i, n)| format!(r#"<sheet name="{}" sheetId="{}" r:id="rId{}"/>"#, x(n), i + 1, i + 1)).collect::<String>()).into_bytes()),
        ("xl/_rels/workbook.xml.rels".to_string(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{}</Relationships>"#,
            (1..=names.len()).map(|i| format!(r#"<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i}.xml"/>"#)).collect::<String>()).into_bytes()),
    ];
    for (i, (_, rows)) in sheets.iter().enumerate() {
        let data: String = rows.iter().enumerate().map(|(r, row)| format!("<row r=\"{}\">{}</row>", r + 1, row.iter().enumerate().map(|(c, v)| {
            let at = format!("{}{}", col(c), r + 1);
            // a number stays a number (summable in the sheet), anything else is text
            if !v.is_empty() && v.len() < 30 && v.parse::<f64>().is_ok_and(f64::is_finite) && !v.starts_with('+') && !(v.len() > 1 && v.starts_with('0') && !v.starts_with("0.")) {
                format!("<c r=\"{at}\"><v>{v}</v></c>")
            } else { format!("<c r=\"{at}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>", x(v)) }
        }).collect::<String>())).collect();
        files.push((format!("xl/worksheets/sheet{}.xml", i + 1), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{data}</sheetData></worksheet>"#).into_bytes()));
    }
    zip(&files)
}

// ---------- the command ----------

/// What a spec makes: "report.pdf.json" → ("report.pdf", "pdf").
fn target_of(path: &str) -> Option<(&str, &'static str)> {
    let t = path.strip_suffix(".json")?;
    let kind = ["pdf", "docx", "xlsx"].into_iter().find(|k| t.to_ascii_lowercase().ends_with(&format!(".{k}")))?;
    (t.len() > kind.len() + 1 && !t.ends_with(&format!("/.{kind}"))).then_some((t, kind))
}

/// Write `bytes` to `full` in one rename (a reader never sees half a file).
fn put(full: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = full.file_name().unwrap_or_default().to_string_lossy();
    let tmp = full.with_file_name(format!(".{name}.practorum-{}.tmp", std::process::id()));
    let done = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)
        .and_then(|mut f| { f.write_all(bytes)?; f.sync_all() }).and_then(|_| fs::rename(&tmp, full));
    if done.is_err() { let _ = fs::remove_file(&tmp); }
    done.map_err(|e| format!("could not write the document: {e}"))
}

/// Make the document a spec of the folder describes, beside it; gives the new file's path (relative to the folder).
/// "exists:<path>" when that file is there already and `overwrite` is not set (the panel asks first).
#[tauri::command(async)]
pub fn make_document(root: String, path: String, overwrite: Option<bool>) -> Result<String, String> {
    crate::permissions::known(&root)?;
    let (target, kind) = target_of(&path).ok_or("not a document spec (.pdf.json, .docx.json or .xlsx.json)")?;
    let spec = crate::files::inside(&root, &path)?;
    if fs::metadata(&spec).map_err(|e| e.to_string())?.len() > MAX_SPEC { return Err("the spec is too large (over 2 MB)".into()) }
    let doc = parse(&fs::read_to_string(&spec).map_err(|_| "the spec is not text".to_string())?)?;
    let full: PathBuf = match crate::files::write_target(&root, target, true) {
        Ok(f) => f,
        Err(e) if e == "there is a file of that name already" && overwrite == Some(true) => crate::files::write_target(&root, target, false)?,
        Err(e) if e == "there is a file of that name already" => return Err(format!("exists:{target}")),
        Err(e) => return Err(e),
    };
    match kind {
        "pdf" => put(&full, &pdf(&doc))?,
        "xlsx" => put(&full, &xlsx(&doc))?,
        _ => put(&full, &docx(&doc)?)?,
    }
    Ok(target.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gen-docs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }
    const SPEC: &str = r##"{ "title": "Quarter report", "markdown": "# Summary\n\nSales went up.\nA lot.\n\n- north\n- south\n\n| Region | Total |\n|---|---|\n| North | 12 |",
        "blocks": [ {"heading": "Notes"}, {"text": "Done (mostly) \\ really"} ] }"##;

    #[test]
    fn a_spec_reads_as_blocks_from_markdown_and_json() {
        let d = parse(SPEC).unwrap();
        assert_eq!(d.title, "Quarter report");
        assert_eq!(d.blocks, vec![Block::Heading("Summary".into()), Block::Text("Sales went up. A lot.".into()), Block::List(vec!["north".into(), "south".into()]),
            Block::Table(vec![vec!["Region".into(), "Total".into()], vec!["North".into(), "12".into()]]), Block::Heading("Notes".into()), Block::Text("Done (mostly) \\ really".into())]);
        for bad in ["[]", "nope", "{}", r#"{"blocks": [{"image": "/etc/passwd"}]}"#, r#"{"blocks": [1]}"#] { assert!(parse(bad).is_err(), "{bad}") }
        let many = format!(r#"{{"sheets": [{{"rows": [{}]}}]}}"#, vec!["[1,2,3,4,5,6,7,8,9,10]"; 25_000].join(","));
        assert!(parse(&many).unwrap_err().contains("too large"));
    }

    #[test]
    #[cfg(target_os = "macos")]   // PDFKit, textutil or Quick Look
    fn a_pdf_spec_makes_a_pdf_with_its_text_beside_it() {
        let d = folder("pdf");
        fs::write(d.join("report.pdf.json"), SPEC).unwrap();
        assert_eq!(make_document(d.to_string_lossy().into(), "report.pdf.json".into(), None).unwrap(), "report.pdf");
        let b = fs::read(d.join("report.pdf")).unwrap();
        assert!(b.starts_with(b"%PDF-1.4") && b.ends_with(b"%%EOF\n"));
        let tmp = d.join("pages");
        fs::create_dir_all(&tmp).unwrap();
        let (_, pages, texts, _) = crate::files::render_pdf_into(&d.join("report.pdf"), &tmp, 0, 1).unwrap();
        assert_eq!(pages, 1);
        assert!(texts[0].contains("Quarter report") && texts[0].contains("Sales went up") && texts[0].contains("Done (mostly) \\ really"), "{:?}", texts[0]);
        assert_eq!(make_document(d.to_string_lossy().into(), "report.pdf.json".into(), None).unwrap_err(), "exists:report.pdf", "never over a file without a yes");
        assert!(make_document(d.to_string_lossy().into(), "report.pdf.json".into(), Some(true)).is_ok());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_long_pdf_wraps_and_breaks_into_pages() {
        let text = "word ".repeat(4000);
        let b = pdf(&parse(&format!(r#"{{"blocks": [{{"text": "{text}"}}]}}"#)).unwrap());
        let s = String::from_utf8_lossy(&b);
        assert!(s.matches("/Type /Page ").count() > 1, "several pages");
        assert!(wrap(&"x".repeat(500), 11.0, false, 100.0).iter().all(|l| width(l, 11.0, false) <= 100.0), "a long word is cut to the line");
    }

    #[test]
    fn layout_stays_linear_and_markdown_text_is_capped_like_json_text() {
        let t = std::time::Instant::now();
        let lines = wrap(&"W".repeat(200_000), 11.0, false, 483.0);
        assert!(t.elapsed() < std::time::Duration::from_millis(500), "one long word: {:?}", t.elapsed());
        assert!(lines.len() > 100 && lines.iter().all(|l| width(l, 11.0, false) <= 483.0));
        let md = parse(&format!(r#"{{"markdown": "{}\u0007x"}}"#, "y".repeat(50_000))).unwrap();
        let Block::Text(x) = &md.blocks[0] else { panic!() };
        assert!(x.chars().count() <= 10_000 && !x.contains('\u{7}'), "{}", x.len());
    }

    #[test]
    #[cfg(target_os = "macos")]   // PDFKit, textutil or Quick Look
    fn a_workbook_spec_makes_an_xlsx_that_shows_every_sheet() {
        let d = folder("xlsx");
        fs::write(d.join("data.xlsx.json"), r#"{"sheets": [{"name": "Alpha", "rows": [["name", "qty"], ["pens", 3]]}, {"name": "Beta/2", "rows": [["<b>x</b>", "007"]]}]}"#).unwrap();
        assert_eq!(make_document(d.to_string_lossy().into(), "data.xlsx.json".into(), None).unwrap(), "data.xlsx");
        let html = crate::files::render_office(d.to_string_lossy().into(), "data.xlsx".into()).unwrap();
        assert!(html.contains("Alpha") && html.contains("Beta2") && html.contains("pens") && html.contains("&lt;b") && !html.contains("<b>x") && html.contains("007"), "{html}");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn sheet_names_that_collide_at_the_length_cap_get_new_suffixes_and_end() {
        let (a31, a28) = ("A".repeat(31), "A".repeat(28));
        let names = sheet_names([a31.as_str(), &format!("{a28} 3"), &a31, &a31, "x", "X", "a/b", ""].into_iter());
        assert_eq!(names.len(), 8);
        for (i, n) in names.iter().enumerate() {
            assert!(n.chars().count() <= 31 && !names[..i].iter().any(|m| m.eq_ignore_ascii_case(n)), "{names:?}");
        }
        assert_eq!((names[4].as_str(), names[5].as_str(), names[6].as_str(), names[7].as_str()), ("x", "X 2", "ab", "Sheet 8"));
    }

    #[test]
    #[cfg(target_os = "macos")]   // PDFKit, textutil or Quick Look
    fn a_word_spec_makes_a_docx_with_its_text() {
        let d = folder("docx");
        fs::write(d.join("memo.docx.json"), SPEC).unwrap();
        assert_eq!(make_document(d.to_string_lossy().into(), "memo.docx.json".into(), None).unwrap(), "memo.docx");
        let out = Command::new("/usr/bin/textutil").args(["-convert", "txt", "-stdout"]).arg(d.join("memo.docx")).output().unwrap();
        let txt = String::from_utf8_lossy(&out.stdout);
        assert!(txt.contains("Quarter report") && txt.contains("north") && txt.contains("Region"), "{txt}");
        assert!(fs::read_dir(&d).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains("practorum")), "no temp file left");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn refuses_other_names_paths_outside_and_git() {
        let d = folder("refuse");
        let r = d.to_string_lossy().to_string();
        for bad in ["notes.json", "x.exe.json", ".pdf.json", "a/.pdf.json"] { assert!(target_of(bad).is_none(), "{bad}") }
        assert!(make_document(r.clone(), "../x.pdf.json".into(), None).is_err());
        fs::create_dir_all(d.join(".git")).unwrap();
        fs::write(d.join(".git/hooks.pdf.json"), SPEC).unwrap();
        assert!(make_document(r.clone(), ".git/hooks.pdf.json".into(), None).unwrap_err().contains(".git"));
        let _ = fs::remove_dir_all(&d);
    }
}
