//! Part names of a package, written the way the standard writes them.
//!
//! Some tools write a package whose part names break a rule of the standard, and Office opens it anyway:
//!
//! - the names use a backslash (`xl\worksheets\sheet1.xml`) or start with a slash,
//! - the names are in another case (`[content_types].xml`, `xl/sharedstrings.xml`),
//! - the main part is not where Office puts it (`workbook.xml` at the top, `xl/workbook2.xml`).
//!
//! The readers look for the standard names. [`fixed`] gives the same package with the standard names. The parts themselves are copied as
//! they are, still deflated.

use std::{collections::HashSet, io::Cursor, io::Read};

use zip::{ZipArchive, ZipWriter};

use crate::xlsx_patch::{attributes, scan, Kind};

/// The parts that a reader looks for by name, as the standard writes them.
static KNOWN: [&str; 15] = [
    "[Content_Types].xml",
    "_rels/.rels",
    "word/document.xml",
    "word/_rels/document.xml.rels",
    "word/styles.xml",
    "word/numbering.xml",
    "xl/workbook.xml",
    "xl/_rels/workbook.xml.rels",
    "xl/styles.xml",
    "xl/sharedStrings.xml",
    "ppt/presentation.xml",
    "ppt/_rels/presentation.xml.rels",
    "docProps/core.xml",
    "docProps/app.xml",
    "docProps/custom.xml",
];

/// The kinds of main part: the word of its content type, the folder and the name Office gives it.
static MAIN: [(&str, &str, &str); 3] = [("spreadsheetml", "xl", "workbook"), ("wordprocessingml", "word", "document"), ("presentationml", "ppt", "presentation")];

/// The most bytes of a relationships or content types part that is read.
const SMALL_PART_BYTES: u64 = 1 << 20;

/// A name with forward slashes, no slash or `./` in front, and the case of the standard for the parts that a reader looks for.
fn clean(name: &str) -> String {
    let slashed = name.replace('\\', "/");
    let trimmed = slashed.trim_start_matches('/');
    let trimmed = trimmed.strip_prefix("./").unwrap_or(trimmed);
    KNOWN.iter().find(|known| known.eq_ignore_ascii_case(trimmed)).map_or_else(|| trimmed.to_string(), |known| (*known).to_string())
}

/// The text of the part `wanted` (by its clean name), read up to a small limit.
fn text_of(zip: &mut ZipArchive<Cursor<&[u8]>>, names: &[String], wanted: &str) -> Option<String> {
    let at = names.iter().position(|n| n == wanted)?;
    let mut part = zip.by_index(at).ok()?;
    let mut out = Vec::new();
    (&mut part).take(SMALL_PART_BYTES).read_to_end(&mut out).ok()?;
    String::from_utf8(out).ok()
}

/// The `Target` of the relationship of the main part, from the text of `_rels/.rels`.
fn main_target(rels: &str) -> Option<String> {
    let mut found: Option<String> = None;
    let _ = scan(rels, |t| {
        if found.is_none() && t.local() == "Relationship" && t.kind != Kind::Close {
            let attrs = attributes(t.attrs);
            let get = |key: &str| attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
            if get("Type").is_some_and(|ty| ty.ends_with("/officeDocument")) {
                found = get("Target");
            }
        }
    });
    found
}

/// The content type that `[Content_Types].xml` gives the part `part` (a clean name).
fn content_type(types: &str, part: &str) -> Option<String> {
    let mut found: Option<String> = None;
    let _ = scan(types, |t| {
        if found.is_none() && t.local() == "Override" && t.kind != Kind::Close {
            let attrs = attributes(t.attrs);
            let get = |key: &str| attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
            if get("PartName").is_some_and(|p| clean(&p).eq_ignore_ascii_case(part)) {
                found = get("ContentType");
            }
        }
    });
    found
}

/// Where the main part is and where Office puts it.
struct Move {
    /// The folder of the main part (empty for the top of the package).
    dir: String,
    main: String,
    main_rels: String,
    std_dir: String,
    std_main: String,
    std_rels: String,
}

/// How the main part has to move, `None` when it is where Office puts it or the package does not say what it is.
fn relocation(zip: &mut ZipArchive<Cursor<&[u8]>>, names: &[String]) -> Option<Move> {
    let rels = text_of(zip, names, "_rels/.rels")?;
    let main = clean(&main_target(&rels)?);
    let types = text_of(zip, names, "[Content_Types].xml")?;
    let kind = content_type(&types, &main)?;
    let (_, std_dir, std_stem) = MAIN.iter().find(|(key, _, _)| kind.contains(key))?;
    let std_main = format!("{std_dir}/{std_stem}.xml");
    if main == std_main || !names.contains(&main) {
        return None;
    }
    let (dir, file) = match main.rsplit_once('/') {
        Some((d, f)) => (d.to_string(), f.to_string()),
        None => (String::new(), main.clone()),
    };
    let main_rels = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
    Some(Move { dir, main, main_rels, std_dir: (*std_dir).to_string(), std_main, std_rels: format!("{std_dir}/_rels/{std_stem}.xml.rels") })
}

/// The new name of the part `name`.
fn moved(name: &str, m: &Move) -> String {
    if name.ends_with('/') {
        return name.to_string();
    }
    if name == m.main {
        return m.std_main.clone();
    }
    if name == m.main_rels {
        return m.std_rels.clone();
    }
    let std_prefix = format!("{}/", m.std_dir);
    if m.dir.is_empty() {
        // a package with its parts at the top: they go into the folder, except the ones that belong at the top
        let stays = name == "[Content_Types].xml" || name.starts_with("_rels/.") || name.starts_with("docProps/") || name.starts_with("customXml/") || name.starts_with(&std_prefix);
        return if stays { name.to_string() } else { format!("{std_prefix}{name}") };
    }
    match name.strip_prefix(&format!("{}/", m.dir)) {
        Some(rest) if m.dir != m.std_dir => format!("{std_prefix}{rest}"),
        _ => name.to_string(),
    }
}

/// The package with the standard names, or `None` when its names are right (or it is no zip, or two parts would get one name).
#[must_use]
pub fn fixed(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut raw: Vec<String> = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i).ok()?;
        raw.push(file.name().ok()?.to_string());
    }
    let names: Vec<String> = raw.iter().map(|n| clean(n)).collect();
    let target: Vec<String> = match relocation(&mut zip, &names) {
        Some(m) => names.iter().map(|n| moved(n, &m)).collect(),
        None => names,
    };
    if target == raw {
        return None;
    }
    let unique: HashSet<&String> = target.iter().collect();
    if unique.len() != target.len() {
        return None;
    }
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for (i, name) in target.iter().enumerate() {
        let file = zip.by_index_raw(i).ok()?;
        out.raw_copy_file_rename(file, name).ok()?;
    }
    Some(out.finish().ok()?.into_inner())
}

#[cfg(test)]
#[path = "names_test.rs"]
mod names_test;
