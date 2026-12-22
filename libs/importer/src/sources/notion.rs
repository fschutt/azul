//! A Notion export ("Markdown & CSV" or HTML): a page is `<title> <32 hex digits>.md`, its sub-pages and files are in a folder of the same
//! name, a database is a `.csv` beside the pages of its rows.
//!
//! [`linked`] also serves the Markdown files of other programs: it turns links to files of the export into the note's own files.

use std::collections::HashMap;

use azul_appkit::job::Stop;

use super::{file_item, Reader};
use crate::{
    clean::{self, base, extension, folder, notebook_name, split_ext},
    html,
    limits::MAX_NOTE_BYTES,
    model::{asset_mark, Asset, Body, NoteItem, Service, Why},
};

/// The title and the id in the name of a Notion file or folder.
#[must_use]
pub fn id_of(name: &str) -> Option<(String, String)> {
    let stem = split_ext(name).0;
    let at = stem.len().checked_sub(32)?;
    let (title, id) = (stem.get(..at)?, stem.get(at..)?);
    let hex = id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    // a name of nothing but 32 hex digits is a hash, not a page
    (hex && title.ends_with([' ', '-']) && !title.trim().is_empty()).then(|| (title.trim_end_matches([' ', '-']).to_string(), id.to_string()))
}

/// The folder names above a page without their ids.
fn folders_of(path: &str) -> Vec<String> {
    folder(path)
        .split('/')
        .filter(|f| !f.is_empty() && !f.starts_with("ExportBlock-") && !f.starts_with("Export-"))
        .map(|f| id_of(f).map_or_else(|| f.to_string(), |(title, _)| title))
        .collect()
}

pub(super) fn read(r: &mut Reader<'_>) -> Result<(), Stop> {
    let paths: HashMap<String, usize> = r.bundle.entries().iter().enumerate().map(|(i, e)| (e.path.clone(), i)).collect();
    let mut inputs: Vec<usize> = Vec::new();
    let mut links = 0;
    for index in r.free() {
        r.token.check()?;
        let entry = r.entry(index).clone();
        let ext = extension(&entry.path);
        if !matches!(ext.as_str(), "md" | "html") {
            continue;
        }
        let Some((name, id)) = id_of(base(&entry.path)) else { continue };
        let Some(text) = r.text(index, MAX_NOTE_BYTES as u64) else { continue };
        r.take(index);
        if !inputs.contains(&entry.input) {
            inputs.push(entry.input);
        }
        let dir = folder(&entry.path).to_string();
        let mut assets = Vec::new();
        let (markdown, pages) = if ext == "html" {
            page_of_html(r, &paths, &dir, &text, &mut assets)
        } else {
            linked(r, &paths, &dir, &asides(&text), &mut assets)
        };
        links += pages;
        let markdown = markdown.trim_start().to_string();
        // the first line is the title in full: a file name is cut and has no "/"
        let first = markdown.lines().next().and_then(|l| l.strip_prefix("# ")).map(|t| clean::title(t, 300)).filter(|(t, _)| !t.is_empty());
        let mut body = if first.is_some() { markdown.split_once('\n').map_or(String::new(), |(_, rest)| rest.trim_start().to_string()) } else { markdown };
        let title = first.map(|(title, full)| {
            if let Some(full) = full {
                body = format!("{full}\n\n{body}");
                r.leave(&title, Why::Shortened);
            }
            title
        });
        let folders: Vec<String> = folders_of(&entry.path).iter().take(6).map(|n| notebook_name(n)).collect();
        r.note(NoteItem {
            service: Service::Notion,
            source_id: id,
            notebook: folders.join("/"),
            title: title.map_or(name, |t| t.replace('\\', "")),
            markdown: body,
            created: entry.modified,
            modified: entry.modified,
            exported: None,
            doubt: 0,
            tags: Vec::new(),
            pinned: false,
            front: Vec::new(),
            assets,
        });
    }
    r.leave_many("Notion", Why::LinksKept, links);
    // the tables and the files no page shows stay files of Notion
    for index in r.free() {
        let entry = r.entry(index).clone();
        // In Notion's own zip every other file is Notion's. In a folder the person picked it is one when it lies in a page's folder or carries a
        // page's id itself: a `.md` beside them is somebody else's.
        let of_page = path_of_page(&entry.path);
        if !inputs.contains(&entry.input) || !(of_page || r.bundle.is_zipped(index)) {
            continue;
        }
        let folders = folders_of(&entry.path);
        let mut item = file_item(r, index, Service::Notion, folders, false);
        if let Some((title, _)) = id_of(&item.name) {
            // "Tasks <id>_all.csv" keeps its name: it is another table than "Tasks <id>.csv"
            item.name = format!("{title}.{}", extension(&item.name));
        }
        r.found.files.push(item);
    }
    Ok(())
}

/// Whether the file is in the folder of a page, in the folder of an export, or named with a page's id.
fn path_of_page(path: &str) -> bool {
    path.split('/').any(|name| id_of(name).is_some() || name.starts_with("ExportBlock-") || name.starts_with("Export-"))
        // "Tasks <id>_all.csv"
        || base(path).strip_suffix("_all.csv").is_some_and(|stem| id_of(&format!("{stem}.csv")).is_some())
}

/// Notion writes a callout as `<aside>` lines: a quote here.
fn asides(text: &str) -> String {
    if !text.contains("<aside>") {
        return text.to_string();
    }
    let mut inside = false;
    let mut out = Vec::new();
    for line in text.lines() {
        match line.trim() {
            "<aside>" => inside = true,
            "</aside>" => inside = false,
            _ if inside => out.push(format!("> {line}")),
            _ => out.push(line.to_string()),
        }
    }
    out.join("\n")
}

/// `%20` and friends as the characters they are; a broken code stays.
fn percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3)).flatten().and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match code {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// The path a link of a file in `dir` names inside the export; `None` when it leaves it.
fn resolve(dir: &str, link: &str) -> Option<String> {
    let link = percent(link.split(['#', '?']).next().unwrap_or_default());
    let mut names: Vec<&str> = dir.split('/').filter(|n| !n.is_empty()).collect();
    for name in link.split('/') {
        match name {
            "" | "." => {}
            ".." => {
                names.pop()?;
            }
            name => names.push(name),
        }
    }
    Some(names.join("/"))
}

/// Whether an address leads to the web (or is a mark of ours).
fn outside(link: &str) -> bool {
    let lower = link.trim().to_ascii_lowercase();
    lower.starts_with('\u{1}') || lower.starts_with('#') || lower.starts_with("data:") || lower.contains("://") || lower.starts_with("mailto:") || lower.starts_with("tel:")
}

/// The Markdown `text` of a file in `dir`, its links to files of the export turned into the note's own files. Links to other pages keep
/// their words; how many there were is the second value. Code blocks stay as they are.
pub(super) fn linked(r: &mut Reader<'_>, paths: &HashMap<String, usize>, dir: &str, text: &str, assets: &mut Vec<Asset>) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut pages = 0;
    let mut fence: Option<&str> = None;
    for (n, line) in text.lines().enumerate() {
        if n > 0 {
            out.push('\n');
        }
        let begin = line.trim_start();
        let mark = ["```", "~~~"].into_iter().find(|m| begin.starts_with(m));
        match (fence, mark) {
            (Some(open), Some(mark)) if open == mark => fence = None,
            (None, Some(mark)) => fence = Some(mark),
            _ => {}
        }
        if fence.is_some() || mark.is_some() {
            out.push_str(&line.replace('\u{1}', ""));
            continue;
        }
        let line = line.replace('\u{1}', "");
        let mut rest = line.as_str();
        while let Some(at) = rest.find("](") {
            let target = &rest[at + 2..];
            let Some(end) = closing(target) else { break };
            let link = target[..end].trim();
            let link = link.strip_prefix('<').and_then(|l| l.strip_suffix('>')).unwrap_or(link);
            // a title after the address: [a](b "c")
            let link = link.split(" \"").next().unwrap_or(link);
            let found = if link.is_empty() || outside(link) { None } else { resolve(dir, link).and_then(|p| paths.get(&p).copied().or_else(|| paths.get(&percent(&p)).copied())) };
            match found {
                Some(index) if matches!(extension(&r.entry(index).path).as_str(), "md" | "html" | "csv") => {
                    // the words stay, without a link that leads nowhere
                    pages += 1;
                    let open = rest[..at].rfind('[').unwrap_or(0);
                    out.push_str(&rest[..open]);
                    out.push_str(&rest[(open + 1).min(at)..at]);
                }
                Some(index) => {
                    out.push_str(&rest[..at + 2]);
                    out.push_str(&asset_mark(assets.len()));
                    out.push(')');
                    let size = r.entry(index).size;
                    assets.push(Asset { name: base(&r.entry(index).path).to_string(), body: Body::Entry { index, size } });
                    r.take(index);
                }
                None => {
                    if !link.is_empty() && !outside(link) {
                        pages += 1;
                    }
                    out.push_str(&rest[..at + 2 + end + 1]);
                }
            }
            rest = &target[end + 1..];
        }
        out.push_str(rest);
    }
    (out, pages)
}

/// The `)` that ends an address: brackets inside it count.
fn closing(text: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(i),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn page_of_html(r: &mut Reader<'_>, paths: &HashMap<String, usize>, dir: &str, text: &str, assets: &mut Vec<Asset>) -> (String, usize) {
    let mut wanted: Vec<(String, usize)> = Vec::new();
    let mut pages = 0;
    let markdown = html::to_markdown(text, &mut |src, _| {
        if outside(src) {
            return src.to_string();
        }
        match resolve(dir, src).and_then(|p| paths.get(&p).copied()) {
            Some(index) => {
                let mark = asset_mark(wanted.len());
                wanted.push((src.to_string(), index));
                mark
            }
            None => {
                pages += 1;
                String::new()
            }
        }
    });
    for (_, index) in wanted {
        let entry = r.entry(index).clone();
        assets.push(Asset { name: base(&entry.path).to_string(), body: Body::Entry { index, size: entry.size } });
        r.take(index);
    }
    (markdown, pages)
}
