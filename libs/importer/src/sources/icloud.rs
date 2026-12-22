//! iCloud Notes, from two places: the browser extension (`<id>.note.json`, with the index `drain.json`) and Apple's own data export
//! (privacy.apple.com: a folder per note with a `.txt` and its attachments, no formatting).

use azul_appkit::job::Stop;
use serde_json::Value;

use super::{flag, json, list, str_of, Reader};
use crate::{
    clean::{self, base, folder, notebook_name, plausible, split_ext},
    html,
    limits::MAX_TEXT_BYTES,
    model::{asset_mark, Asset, Body, NoteItem, Service, Why},
};

/// The bytes of a `data:` address and the extension of its type.
fn data_uri(src: &str) -> Option<(Vec<u8>, String)> {
    let (mime, bytes) = azul_pim::data_uri::parse_data_uri(src)?;
    let kind = mime.split(['/', ';', '+']).nth(1).unwrap_or("bin").to_ascii_lowercase();
    let ext = match kind.as_str() {
        "jpeg" => "jpg",
        "plain" => "txt",
        "svg" | "png" | "gif" | "webp" | "pdf" | "heic" => return Some((bytes, kind)),
        _ => "bin",
    };
    Some((bytes, ext.to_string()))
}

/// A moment as the extension writes it: ISO 8601, or what the page showed.
fn moment(note: &Value, field: &str) -> Option<u64> {
    clean::rfc3339(str_of(note, field)).and_then(plausible)
}

/// When the extension copied this note: it says so, and the folder of its run is named after the moment it began (in UTC).
fn copied(note: &Value, path: &str) -> Option<u64> {
    let stamp = || chrono::NaiveDateTime::parse_from_str(base(folder(path)), "%Y%m%d-%H%M%S").ok().and_then(|at| u64::try_from(at.and_utc().timestamp()).ok());
    moment(note, "copied").or_else(stamp)
}

/// One note the extension saved.
pub(super) fn note(r: &mut Reader<'_>, index: usize) -> Result<(), Stop> {
    let Some(note) = json(r, index)? else { return Ok(()) };
    r.take(index);
    let path = r.entry(index).path.clone();
    let mut id = str_of(&note, "id").to_string();
    if id.is_empty() {
        r.leave(&path, Why::Unreadable(String::from("no id")));
        return Ok(());
    }
    let (title, full) = clean::title(str_of(&note, "title"), 300);
    let mut assets: Vec<Asset> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    // files the extension saved beside the note, by the address the page had for them
    let saved = list(&note, "files");
    let mut files: Vec<(String, usize, String)> = Vec::new();
    for file in saved {
        let at = str_of(file, "file");
        let full = if folder(&path).is_empty() { at.to_string() } else { format!("{}/{at}", folder(&path)) };
        if let Some(found) = r.by_path(&full).filter(|i| !at.is_empty() && !r.is_taken(*i)) {
            files.push((str_of(file, "src").to_string(), found, clean::line(str_of(file, "name"), 200)));
        }
    }
    let sizes: Vec<(String, usize, u64, String)> = files.iter().map(|(src, at, _)| (src.clone(), *at, r.entry(*at).size, base(&r.entry(*at).path).to_string())).collect();
    let mut markdown = html::to_markdown(str_of(&note, "bodyHtml"), &mut |src, name| {
        if let Some((_, at, size, file)) = sizes.iter().find(|(s, ..)| s == src) {
            let mark = asset_mark(assets.len());
            assets.push(Asset { name: if name.is_empty() { file.clone() } else { name.to_string() }, body: Body::Entry { index: *at, size: *size } });
            return mark;
        }
        if let Some((bytes, ext)) = data_uri(src) {
            let mark = asset_mark(assets.len());
            let name = if split_ext(name).1.is_empty() { format!("{}.{ext}", if name.is_empty() { "image" } else { name }) } else { name.to_string() };
            assets.push(Asset { name, body: Body::Bytes(bytes) });
            return mark;
        }
        missing.push(if name.is_empty() { clean::line(src, 120) } else { name.to_string() });
        String::new()
    });
    // a file that was saved and that the text has no place for (a link without its mark, a picture in a block of code) stands at its end
    let shown: std::collections::HashSet<usize> = assets.iter().filter_map(|a| if let Body::Entry { index, .. } = &a.body { Some(*index) } else { None }).collect();
    for (n, (_, at, name)) in files.iter().enumerate() {
        r.take(*at);
        if shown.contains(at) {
            continue;
        }
        let Some((_, _, size, file)) = sizes.get(n) else { continue };
        let name = if name.is_empty() { file.clone() } else { name.clone() };
        markdown.push_str(&format!("\n\n{}[{}]({})", if super::photos::is_picture(file) { "!" } else { "" }, html::escape(&name), asset_mark(assets.len())));
        assets.push(Asset { name, body: Body::Entry { index: *at, size: *size } });
    }
    let mut markdown = markdown.trim_start().to_string();
    // the body begins with the title: it is not said twice
    let first = markdown.lines().next().unwrap_or_default().trim_start_matches(['#', ' ']).trim_matches('*').trim().to_string();
    if !title.is_empty() && first == html::escape(&title) {
        markdown = markdown.lines().skip(1).collect::<Vec<_>>().join("\n").trim().to_string();
    }
    // what the extension could not save, with its reason; then what the text shows and nobody named
    for file in list(&note, "missing") {
        let (src, name) = (clean::line(str_of(file, "src"), 120), clean::line(str_of(file, "name"), 200));
        if let Some(at) = missing.iter().position(|m| *m == name || (!src.is_empty() && *m == src)) {
            missing.remove(at);
        }
        r.leave(&format!("{title}: {}", if name.is_empty() { &src } else { &name }), Why::NotSaved(clean::line(str_of(file, "reason"), 200)));
    }
    for name in missing {
        r.leave(&format!("{title}: {name}"), Why::NotInExport);
    }
    if flag(&note, "empty") {
        r.leave(&title, Why::NoText);
    }
    if flag(&note, "unchecked") {
        r.leave(&title, Why::NotCompared);
    }
    if flag(&note, "moving") {
        r.leave(&title, Why::StillChanging);
    }
    if let Some(count) = note.get("beside").and_then(Value::as_u64).filter(|n| *n > 0) {
        r.leave(&title, Why::NotRecorded(count));
    }
    if flag(&note, "locked") {
        r.leave(&title, Why::Encrypted);
        return Ok(());
    }
    if let Some(full) = full {
        // the body mostly begins with it already
        if !markdown.starts_with(&html::escape(&full)) {
            markdown = format!("{}\n\n{markdown}", html::escape(&full));
        }
        r.leave(&title, Why::Shortened);
    }
    // The page's list had no ids: the name of the file is made of the row's words, and those change ("10:32", "Yesterday"). Then the note is
    // what stands in it, its files too: the same note is the same in every run, and two notes never pass for two versions of one.
    if str_of(&note, "idFrom") == "words" {
        let files: Vec<Option<u32>> = assets.iter().map(|a| crate::plan::crc_of_body(r.bundle, &a.body, None)).collect();
        id = format!("text:{}", crate::hash::of(format!("{title}\n{markdown}\n{files:?}").as_bytes()));
    }
    // a date the page says in words ("Yesterday, 10:32") stands in the note as it was said
    let mut unread = false;
    for (field, word) in [("created", &r.words.created), ("modified", &r.words.modified)] {
        let said = clean::line(str_of(&note, field), 200);
        if !said.is_empty() && moment(&note, field).is_none() {
            markdown.push_str(&format!("\n\n{word}: {}", html::escape(&said)));
            unread = true;
        }
    }
    if unread {
        r.leave(&title, Why::DateAsText);
    }
    let folders: Vec<String> = str_of(&note, "folder").split('/').filter(|f| !f.trim().is_empty()).take(6).map(notebook_name).collect();
    let modified = moment(&note, "modified");
    r.note(NoteItem {
        service: Service::ICloudNotes,
        source_id: id,
        notebook: folders.join("/"),
        title,
        markdown,
        created: moment(&note, "created").or(modified),
        modified,
        exported: copied(&note, &path),
        doubt: if flag(&note, "empty") { 2 } else { u8::from(flag(&note, "unchecked")) },
        tags: Vec::new(),
        pinned: false,
        front: Vec::new(),
        assets,
    });
    Ok(())
}

/// The extension's list of what it saved: a run that was stopped, items that failed and files that are gone are named.
pub(super) fn index(r: &mut Reader<'_>, index: usize) -> Result<(), Stop> {
    let Some(run) = json(r, index)? else { return Ok(()) };
    r.take(index);
    let dir = folder(&r.entry(index).path).to_string();
    let service = clean::line(str_of(&run, "service"), 100);
    let mut gone = 0;
    let names: std::collections::HashSet<String> = r.bundle.entries().iter().map(|e| e.path.clone()).collect();
    for file in list(&run, "files") {
        let name = str_of(file, "name");
        let full = if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") };
        if !names.contains(&full) {
            gone += 1;
        }
    }
    r.leave_many(&service, Why::NotInExport, gone);
    for failed in list(&run, "failed") {
        r.leave(&format!("{service}: {}", clean::line(str_of(failed, "title"), 200)), Why::Unreadable(clean::line(str_of(failed, "reason"), 200)));
    }
    for same in list(&run, "same") {
        r.leave(&format!("{service}: {}", clean::line(str_of(same, "title"), 200)), Why::SameText);
    }
    let total = super::number(&run, "total").unwrap_or(0);
    let done = super::number(&run, "done").unwrap_or(0);
    r.leave_many(&service, Why::NotInExport, usize::try_from(total.saturating_sub(done).saturating_sub(list(&run, "failed").len() as u64)).unwrap_or(0));
    Ok(())
}

/// Apple's data export: `iCloud Notes/<folder>/<title>/<title>.txt` and the attachments in the same folder.
pub(super) fn apple_export(r: &mut Reader<'_>) -> Result<(), Stop> {
    let mut ticker = r.token.ticker(64);
    // the files of each folder: a note's attachments are the files beside its text
    let mut beside: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
    for index in r.free() {
        beside.entry(folder(&r.entry(index).path).to_string()).or_default().push(index);
    }
    for index in r.free() {
        ticker.tick()?;
        let path = r.entry(index).path.clone();
        let names: Vec<&str> = path.split('/').collect();
        let Some(root) = names.iter().position(|n| n.starts_with("iCloud Notes") || n.starts_with("iCloud-Notizen")) else { continue };
        if clean::extension(&path) != "txt" || r.is_taken(index) {
            continue;
        }
        let Some(text) = r.text(index, MAX_TEXT_BYTES) else { continue };
        r.take(index);
        let entry = r.entry(index).clone();
        let dir = folder(&path).to_string();
        let stem = split_ext(base(&path)).0.to_string();
        // the note's own folder is named after it; above it are the folders of the account
        let own = base(&dir) == stem;
        let mut folders: Vec<String> = names.get(root + 1..names.len() - 1).unwrap_or_default().iter().map(|n| notebook_name(n)).collect();
        let mut assets = Vec::new();
        let mut blocks = vec![html::paragraphs(&clean::text(&text))];
        if own {
            folders.pop();
            for other in beside.get(&dir).cloned().unwrap_or_default() {
                let file = r.entry(other).clone();
                if r.is_taken(other) || clean::extension(&file.path) == "txt" {
                    continue;
                }
                let name = base(&file.path).to_string();
                let image = super::photos::is_picture(&name);
                blocks.push(format!("{}[{}]({})", if image { "!" } else { "" }, html::escape(&name), asset_mark(assets.len())));
                assets.push(Asset { name, body: Body::Entry { index: other, size: file.size } });
                r.take(other);
            }
        }
        folders.truncate(6);
        r.note(NoteItem {
            service: Service::ICloudNotes,
            source_id: format!("export/{}", names.get(root + 1..).unwrap_or_default().join("/")),
            notebook: folders.join("/"),
            title: clean::line(&stem, 300),
            markdown: without_title(blocks.join("\n\n"), &stem),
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
    Ok(())
}

/// The text without its first paragraph when that is the title.
pub(super) fn without_title(markdown: String, title: &str) -> String {
    let first = markdown.split("\n\n").next().unwrap_or_default().trim_start_matches(['#', ' ']).trim();
    if !title.is_empty() && first == html::escape(title) {
        markdown.split_once("\n\n").map_or(String::new(), |(_, rest)| rest.trim_start().to_string())
    } else {
        markdown
    }
}
