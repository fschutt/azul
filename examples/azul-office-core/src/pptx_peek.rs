//! The first slides of a PowerPoint file, read without the rest of it.
//!
//! [`first_slides`] reads `ppt/presentation.xml` and its relationships, and keeps the first slides of the list in them. It writes a
//! package of its own: the same masters, layouts and themes, the kept slides with their notes and pictures, and nothing of the other
//! slides. The slide parts, their relationships and the notes, pictures, charts and diagrams that only they use are left out. The
//! presentation and its relationships are cut to the kept slides, and the content types name only the parts that are there.
//! [`crate::pptx_read::read`] then reads that package, so the first slides are what the full read gives for them.
//!
//! A picture above 8 MiB and a part above 1 MiB that is not XML are left to the full import.

use std::{collections::HashSet, io::Read as _};

use crate::{
    package::{zip_refusal, Kind as PackageKind, Limits, Refusal},
    peek::{self, local_name, Source, Writer, COPY_BUDGET, COPY_SMALL_BYTES, COPY_XML_BYTES, EASY_PART_BYTES},
    pptx_read,
    xml_lite::{attr, attr_text, next_tag, Tag},
};

/// The first slides of a PowerPoint file, read.
#[derive(Debug, Clone, PartialEq)]
pub struct PeekDeck {
    /// What [`pptx_read::read`] returns for the package of the first slides. Its report counts what that package has, not the file.
    pub read: pptx_read::Read,
    /// The file has more slides than were read.
    pub more: bool,
    /// The slides the file lists in `ppt/presentation.xml`.
    pub slide_count_total: usize,
    /// The bytes inflated to decide the cut: the presentation, its relationships, and the relationships followed from the kept slides.
    pub bytes_read: u64,
}

const PRESENTATION: &str = "ppt/presentation.xml";
const PRESENTATION_RELS: &str = "ppt/_rels/presentation.xml.rels";
const CONTENT_TYPES: &str = "[Content_Types].xml";
const ROOT_RELS: &str = "_rels/.rels";

/// The most bytes of a picture (or another part that is no XML) of a kept slide that goes into the package.
const MEDIA_BYTES: u64 = 8 << 20;

/// The most relationship parts the walk from the kept slides reads.
const MAX_WALK_PARTS: usize = 20_000;

/// The most bytes the walk inflates in all.
const WALK_BYTES: u64 = 64 << 20;

/// The folders of the parts that belong to slides. A part in one of them goes into the package only when a kept part names it.
static SLIDE_FOLDERS: [&str; 10] = [
    "ppt/slides/",
    "ppt/notesslides/",
    "ppt/media/",
    "ppt/charts/",
    "ppt/diagrams/",
    "ppt/embeddings/",
    "ppt/comments/",
    "ppt/drawings/",
    "ppt/ink/",
    "ppt/tags/",
];

/// One `<p:sldId>` of the list of slides: where it stands in the text and the relationship it names.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SlideEntry {
    start: usize,
    end: usize,
    rid: Option<String>,
}

/// The end of the element that starts at `open`: after its closing tag, or after the tag itself when it has none.
fn element_end(xml: &str, open: &Tag<'_>) -> usize {
    if open.empty {
        return open.end;
    }
    let close = format!("</{}>", open.name);
    xml.get(open.end..).and_then(|rest| rest.find(&close)).map_or(open.end, |at| open.end + at + close.len())
}

/// The `<p:sldId>` entries of the presentation's own list of slides: `p:sldIdLst`, a child of the root. The list of a section
/// (`p14:sldIdLst`, deeper in the extensions) is not it.
fn slide_entries(xml: &str) -> Vec<SlideEntry> {
    let mut entries = Vec::new();
    let mut depth = 0_usize;
    let mut in_list = false;
    let mut at = 0;
    while let Some(tag) = next_tag(xml, at) {
        at = tag.end;
        let local = local_name(tag.name);
        if tag.closing {
            depth = depth.saturating_sub(1);
            if in_list && depth == 1 && local == "sldIdLst" {
                in_list = false;
            }
            continue;
        }
        if in_list && depth == 2 && local == "sldId" {
            let end = element_end(xml, &tag);
            entries.push(SlideEntry { start: tag.start, end, rid: attr_text(tag.text, "r:id") });
            at = end;
            continue;
        }
        if !tag.empty {
            if depth == 1 && local == "sldIdLst" {
                in_list = true;
            }
            depth += 1;
        }
    }
    entries
}

/// `text` without the byte ranges (ascending, apart from each other, on character boundaries).
fn without(text: &str, ranges: &[(usize, usize)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for &(start, end) in ranges {
        if start < at || start > end {
            continue;
        }
        out.push_str(text.get(at..start).unwrap_or(""));
        at = end;
    }
    out.push_str(text.get(at..).unwrap_or(""));
    out
}

/// `text` without the elements named `local` for which `remove` says so (it is given the opening tag).
fn without_elements(text: &str, local: &str, remove: impl Fn(&str) -> bool) -> String {
    let mut ranges = Vec::new();
    let mut at = 0;
    while let Some(tag) = next_tag(text, at) {
        at = tag.end;
        if !tag.closing && local_name(tag.name) == local && remove(tag.text) {
            let end = element_end(text, &tag);
            ranges.push((tag.start, end));
            at = end;
        }
    }
    without(text, &ranges)
}

/// A part of the package as text, inflated up to `cap` bytes; `None` when the package has no such part.
fn part_text(source: &mut Source<'_>, inflated: &mut u64, name: &str, cap: u64) -> Result<Option<String>, Refusal> {
    let Some(index) = source.index_of(name) else {
        return Ok(None);
    };
    let part = source.zip.by_index(index).map_err(|e| zip_refusal(&e))?;
    let mut bytes = Vec::new();
    part.take(cap + 1).read_to_end(&mut bytes).map_err(|e| Refusal::Unreadable(e.to_string()))?;
    if bytes.len() as u64 > cap {
        return Err(Refusal::PartTooLarge { name: name.to_string(), max: cap });
    }
    *inflated += bytes.len() as u64;
    String::from_utf8(bytes).map(Some).map_err(|_| Refusal::Unreadable(format!("{name} is not UTF-8 text")))
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// `%20` and its kind decoded.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        let decoded = if byte == b'%' {
            match (bytes.get(i + 1).copied().and_then(hex_digit), bytes.get(i + 2).copied().and_then(hex_digit)) {
                (Some(high), Some(low)) => Some(high * 16 + low),
                _ => None,
            }
        } else {
            None
        };
        match decoded {
            Some(value) => {
                out.push(value);
                i += 3;
            }
            None => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `path` without its `.` and `..` steps and its empty ones.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for step in path.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// The name of the part a relationship target names, from the part that holds the relationships (`""` for the package's own).
fn resolve(base_part: &str, target: &str) -> String {
    let target = target.split('#').next().unwrap_or("");
    if let Some(absolute) = target.strip_prefix('/') {
        return normalize(absolute);
    }
    let folder = base_part.rsplit_once('/').map_or("", |(folder, _)| folder);
    normalize(&format!("{folder}/{target}"))
}

/// The name of the part that holds the relationships of `part`.
fn rels_of(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((folder, file)) => format!("{folder}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// The parts the relationships `rels` of `base` name, inside the package. A relationship to another slide is left out unless
/// `follow_slides`.
fn targets(rels: &str, base: &str, follow_slides: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(tag) = next_tag(rels, at) {
        at = tag.end;
        if tag.closing || local_name(tag.name) != "Relationship" {
            continue;
        }
        if attr(tag.text, "TargetMode").is_some_and(|mode| mode.eq_ignore_ascii_case("External")) {
            continue;
        }
        if !follow_slides && attr(tag.text, "Type").is_some_and(|kind| kind.ends_with("/slide")) {
            continue;
        }
        let Some(target) = attr_text(tag.text, "Target") else {
            continue;
        };
        let decoded = percent_decode(&target);
        out.push(resolve(base, &decoded));
        if decoded != target {
            out.push(resolve(base, &target));
        }
    }
    out
}

/// The parts that the root relationships and the presentation reach, and the relationship parts of those. A relationship to another
/// slide is followed from the presentation only: a slide that links to a slide that is not kept does not keep it. `pres_rels` is the
/// presentation's relationships as they are cut.
fn reachable(source: &mut Source<'_>, inflated: &mut u64, pres_rels: &str) -> HashSet<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: Vec<String> = Vec::new();
    seen.insert(PRESENTATION.to_string());
    queue.push(PRESENTATION.to_string());
    if let Ok(Some(root)) = part_text(source, inflated, ROOT_RELS, EASY_PART_BYTES) {
        for target in targets(&root, "", true) {
            if source.index_of(&target).is_some() && seen.insert(target.clone()) {
                queue.push(target);
            }
        }
    }
    let mut reads = 0_usize;
    while let Some(part) = queue.pop() {
        let rels_name = rels_of(&part);
        let has_rels = source.index_of(&rels_name).is_some();
        let text = if part == PRESENTATION {
            Some(pres_rels.to_string())
        } else if has_rels {
            reads += 1;
            if reads > MAX_WALK_PARTS || *inflated > WALK_BYTES {
                break;
            }
            part_text(source, inflated, &rels_name, EASY_PART_BYTES).ok().flatten()
        } else {
            None
        };
        if has_rels {
            seen.insert(rels_name);
        }
        let Some(text) = text else {
            continue;
        };
        for target in targets(&text, &part, part == PRESENTATION) {
            if source.index_of(&target).is_some() && seen.insert(target.clone()) {
                queue.push(target);
            }
        }
    }
    seen
}

/// Whether a part other than the presentation, its relationships and the content types goes into the package of the first slides.
/// `budget` is what is left to spend on the parts that are not XML or that belong to slides.
fn keeps(name: &str, size: u64, packed: u64, reached: &HashSet<String>, budget: &mut u64) -> bool {
    let lower = name.to_ascii_lowercase();
    let xml = lower.ends_with(".xml") || lower.ends_with(".rels");
    let of_slides = SLIDE_FOLDERS.iter().any(|folder| lower.starts_with(folder));
    if of_slides && !reached.contains(name) {
        return false;
    }
    let cap = if xml {
        COPY_XML_BYTES
    } else if of_slides {
        MEDIA_BYTES
    } else {
        COPY_SMALL_BYTES
    };
    if size > cap {
        return false;
    }
    if xml && !of_slides {
        // masters, layouts, themes and properties are what the reader needs: they are not counted
        return true;
    }
    if packed > *budget {
        return false;
    }
    *budget -= packed;
    true
}

/// The package of the first slides and what finding them learned.
struct Cut {
    zip: Vec<u8>,
    more: bool,
    total: usize,
    bytes_read: u64,
}

/// Cuts the presentation to its first `max_slides` slides (at least one) and writes the package of them.
fn cut_deck(bytes: &[u8], limits: &Limits, max_slides: usize) -> Result<Cut, Refusal> {
    let want = max_slides.max(1);
    let mut source = peek::open(bytes, limits)?;
    let package = source.package();
    if package.kind() != PackageKind::Pptx {
        return Err(Refusal::WrongKind { found: package.kind() });
    }
    let mut inflated = 0_u64;
    let presentation = part_text(&mut source, &mut inflated, PRESENTATION, EASY_PART_BYTES)?.ok_or_else(|| Refusal::Unreadable(PRESENTATION.to_string()))?;
    let pres_rels = part_text(&mut source, &mut inflated, PRESENTATION_RELS, EASY_PART_BYTES)?.ok_or_else(|| Refusal::Unreadable(PRESENTATION_RELS.to_string()))?;
    let content_types = part_text(&mut source, &mut inflated, CONTENT_TYPES, EASY_PART_BYTES)?;

    let entries = slide_entries(&presentation);
    let total = entries.len();
    let dropped = entries.get(want..).unwrap_or_default();
    let dropped_ids: HashSet<String> = dropped.iter().filter_map(|entry| entry.rid.clone()).collect();
    let ranges: Vec<(usize, usize)> = dropped.iter().map(|entry| (entry.start, entry.end)).collect();
    let new_presentation = without(&presentation, &ranges);
    let new_rels = without_elements(&pres_rels, "Relationship", |tag| attr_text(tag, "Id").is_some_and(|id| dropped_ids.contains(id.as_str())));

    let reached = reachable(&mut source, &mut inflated, &new_rels);
    let mut budget = COPY_BUDGET;
    let mut plan: Vec<usize> = Vec::new();
    let mut names: HashSet<String> = HashSet::new();
    for name in [PRESENTATION, PRESENTATION_RELS, CONTENT_TYPES] {
        names.insert(name.to_ascii_lowercase());
    }
    for (i, item) in source.items.iter().enumerate() {
        let replaced = item.name == PRESENTATION || item.name == PRESENTATION_RELS || item.name == CONTENT_TYPES;
        if item.dir || replaced || !keeps(&item.name, item.size, item.packed, &reached, &mut budget) {
            continue;
        }
        names.insert(item.name.to_ascii_lowercase());
        plan.push(i);
    }
    let new_types = content_types.map(|text| {
        without_elements(&text, "Override", |tag| {
            attr_text(tag, "PartName").is_some_and(|part| !names.contains(&part.trim_start_matches('/').to_ascii_lowercase()))
        })
    });

    let mut out = Writer::empty();
    out.put(PRESENTATION, new_presentation.as_bytes())?;
    out.put(PRESENTATION_RELS, new_rels.as_bytes())?;
    if let Some(types) = &new_types {
        out.put(CONTENT_TYPES, types.as_bytes())?;
    }
    for i in plan {
        if let Some(item) = source.items.get(i) {
            out.copy(&mut source.zip, i, &item.name)?;
        }
    }
    Ok(Cut { zip: out.finish()?, more: total > want, total, bytes_read: inflated })
}

/// Reads the first slides of the PowerPoint file at `bytes`: at most `max_slides` of them (at least one), found from the list of
/// slides in `ppt/presentation.xml`, without inflating the other slides.
///
/// `more` is true when the file lists more slides than that, and `slide_count_total` is how many it lists. A file with fewer slides
/// is read whole, apart from the pictures and the parts named in the module's text, and `more` is false. The slides are the first
/// slides of what [`pptx_read::read`] gives for the file.
///
/// # Errors
/// The [`Refusal`] the checks of [`crate::package::open`] give, [`Refusal::PartTooLarge`] when the presentation or its relationships
/// have more than 4 MiB, and the refusal of [`pptx_read::read`] for the package of the first slides. The app then waits for the full
/// import.
pub fn first_slides(bytes: &[u8], limits: &Limits, max_slides: usize) -> Result<PeekDeck, Refusal> {
    let cut = cut_deck(bytes, limits, max_slides)?;
    let read = pptx_read::read(&cut.zip, limits)?;
    Ok(PeekDeck { read, more: cut.more, slide_count_total: cut.total, bytes_read: cut.bytes_read })
}

#[cfg(test)]
#[path = "pptx_peek_test.rs"]
mod pptx_peek_test;
