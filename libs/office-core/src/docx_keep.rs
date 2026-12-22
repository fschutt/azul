//! A changed document written into the Word file it came from.
//!
//! AzWriter shows a Word file as blocks of text. Headers, footnotes, comments, text boxes, fields, styles and most of the formatting are
//! not in those blocks. [`save`] compares the blocks of the file with the blocks the document has now, and makes exactly that difference in
//! the file:
//!
//! - A block that did not change is not touched: its bytes stay.
//! - In a changed paragraph every character that stayed keeps its run. What stands between the characters (a footnote mark, a bookmark, a
//!   field, a picture) stays between them.
//! - A paragraph that was split, joined or moved takes along what belongs to it.
//! - A new paragraph looks like its neighbours of the same kind. A style, a list or a link the file does not have is added to it.
//! - What the editor does not show is never taken out because the paragraph beside it went. A note or a comment goes with the text it
//!   belongs to, as in Word.
//!
//! Every part of the package that is not named by a change is copied byte for byte ([`crate::patch`]). Afterwards the new file is read
//! back: it must have every word of the document, or it is not used. Then the body is written new into the old package, with its styles,
//! headers and notes; and when that is impossible too, a new file is written. [`Kept::lost`] names what the new file has less than the old
//! one, counted in the two files.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use crate::{
    docx::{self, Align, Block, Document, Kind, Run},
    docx_read,
    keep_diff::{self, Face, Fate, Origin},
    keep_parts::{quoted, ListKind, Need, Parts},
    keep_table,
    package::{read_part, Limits},
    patch,
    report::{self, Feature, Report},
    text_patch::Unpatchable,
    wml::{self, children_of, element_of, put, Atom, Children, FieldPart, Flow, Para, Segment, What, WrapKind},
    xlsx_patch::escape,
};

/// How the new file came about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// It is the old file: nothing changed.
    Same,
    /// The old file with the changes made in it.
    Changed,
    /// The old package with a new body.
    Body,
    /// A new file.
    New,
}

/// A saved Word file.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub bytes: Vec<u8>,
    pub how: How,
    /// A table could not be changed and was written anew: its look may be another one.
    pub rebuilt: bool,
    /// What the old file had and the new one has not.
    pub lost: Report,
}

/// The most bytes of the main part that is changed in place.
const MAIN_BYTES: u64 = 128 << 20;

/// Writes the document `after` into the Word file `original`, which was the document `before` when it was opened.
///
/// Both documents name the pictures of the file by [`Kind::Linked`] (`media/image1.png` is the first picture the reader gives).
///
/// # Errors
/// The words of the failure when not even a new file can be written.
pub fn save(original: &[u8], before: &Document, after: &Document, limits: &Limits) -> Result<Kept, String> {
    let (before, after) = (&writable(before), &writable(after));
    if before.blocks == after.blocks {
        return Ok(Kept { bytes: original.to_vec(), how: How::Same, rebuilt: false, lost: Report::default() });
    }
    let first = docx_read::read(original, limits).ok().map(|r| r.document);
    // words the document had from the start that the file does not give back are no loss of the save
    let spare = first.as_ref().map_or(0, |d| missing_words(&words_of(&d.blocks), before));
    let pictures: Vec<docx::Image> = first.map(|d| d.images).unwrap_or_default();
    for how in [How::Changed, How::Body] {
        let Ok((bytes, rebuilt)) = change(original, before, after, &pictures, how) else { continue };
        if holds(original, &bytes, before, after, spare, limits) {
            let lost = lost_between(original, &bytes, before, after);
            return Ok(Kept { bytes, how, rebuilt, lost });
        }
    }
    let bytes = docx::write(&with_pictures(after, &pictures))?;
    let lost = lost_between(original, &bytes, before, after);
    Ok(Kept { bytes, how: How::New, rebuilt: false, lost })
}

/// `text` with the characters a Word file can hold: the line ends of other programs (U+000B, U+000C, CR) as line ends, and without the
/// characters that XML has no place for.
fn writable_text(text: &str) -> String {
    let holds = |c: char| matches!(c, '\t' | '\n') || (c >= ' ' && c != '\u{FFFE}' && c != '\u{FFFF}');
    if text.chars().all(holds) {
        return text.to_string();
    }
    text.replace("\r\n", "\n").chars().map(|c| if matches!(c, '\u{B}' | '\u{C}' | '\r') { '\n' } else { c }).filter(|c| holds(*c)).collect()
}

/// The document with [`writable_text`] everywhere.
fn writable(doc: &Document) -> Document {
    let mut out = doc.clone();
    for block in &mut out.blocks {
        for run in &mut block.runs {
            run.text = writable_text(&run.text);
        }
        match &mut block.kind {
            Kind::Table(t) => t.rows.iter_mut().flatten().for_each(|cell| *cell = writable_text(cell)),
            Kind::Image { alt, .. } | Kind::Linked { alt, .. } => *alt = writable_text(alt),
            _ => {}
        }
    }
    out
}

/// The Word file as a document that was kept as Markdown has it: the pictures by the names the editor gives them, cells and headings in one line,
/// no blanks at the ends. For a caller whose document comes from there and that has nothing else from the time the file was opened.
#[must_use]
pub fn as_reopened(original: &[u8], limits: &Limits) -> Option<Document> {
    let mut doc = docx_read::read(original, limits).ok()?.document;
    for block in &mut doc.blocks {
        if let Kind::Image { index, alt, .. } = &block.kind {
            let extension = doc.images.get(*index).map_or("png", |i| i.format.extension());
            block.kind = Kind::Linked { src: format!("media/image{}.{extension}", index + 1), alt: alt.clone() };
        }
    }
    doc.images.clear();
    doc.blocks.retain(|b| !(b.kind == Kind::Paragraph && b.text().trim().is_empty()));
    for b in &mut doc.blocks {
        match &mut b.kind {
            Kind::Table(t) => {
                t.rows.iter_mut().flatten().for_each(|c| *c = c.replace('\n', " ").trim().to_string());
                // Markdown reads no empty head row; a table without a head gets an empty one of its own there, and keeps its first row
                if t.header && t.rows.len() > 1 && t.rows[0].iter().all(String::is_empty) {
                    t.rows.remove(0);
                    t.header = false;
                }
                let width = t.rows.iter().map(Vec::len).max().unwrap_or(0);
                t.rows.iter_mut().for_each(|r| r.resize(width, String::new()));
            }
            Kind::Heading(_) => b.runs.iter_mut().for_each(|r| r.text = r.text.replace('\n', " ")),
            Kind::Paragraph => {}
            _ => b.align = Align::Left,
        }
        if let Some(r) = b.runs.first_mut() {
            r.text = r.text.trim_start_matches([' ', '\t']).to_string();
        }
        if let Some(r) = b.runs.last_mut() {
            r.text = r.text.trim_end().to_string();
        }
        b.runs.retain(|r| !r.text.is_empty());
    }
    Some(doc)
}

/// The document with the bytes of the pictures it names.
fn with_pictures(doc: &Document, pictures: &[docx::Image]) -> Document {
    let mut out = doc.clone();
    for block in &mut out.blocks {
        let Kind::Linked { src, alt } = &block.kind else { continue };
        let Some(image) = named_picture(src, pictures) else { continue };
        let (width_px, height_px) = docx::sniff_image(&image.bytes).map_or((1, 1), |(_, w, h)| (w, h));
        out.images.push(image.clone());
        block.kind = Kind::Image { index: out.images.len() - 1, alt: alt.clone(), width_px, height_px };
    }
    out
}

/// The picture that the editor calls `media/image<n>.<ext>`.
fn named_picture<'p>(src: &str, pictures: &'p [docx::Image]) -> Option<&'p docx::Image> {
    let digits: String = src.strip_prefix("media/image")?.chars().take_while(char::is_ascii_digit).collect();
    pictures.get(digits.parse::<usize>().ok()?.checked_sub(1)?)
}

fn hash_of(bytes: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// The file as a document, with the extension it must have: a template becomes a document that is made from it, and a file with macros is
/// a `docm`. Word does not open a file whose content is not what its name says.
#[must_use]
pub fn as_document(bytes: Vec<u8>) -> (Vec<u8>, &'static str) {
    static MACROS: &str = "application/vnd.ms-word.document.macroEnabled.main+xml";
    let types = read_part(&bytes, "[Content_Types].xml", 16 << 20).and_then(|t| String::from_utf8(t).ok()).unwrap_or_default();
    if types.contains(MACROS) {
        return (bytes, "docm");
    }
    for (template, document, extension) in [
        ("application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml", "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml", "docx"),
        ("application/vnd.ms-word.template.macroEnabledTemplate.main+xml", MACROS, "docm"),
    ] {
        if types.contains(template) {
            let mut set = patch::Patch::default();
            set.replaced.insert("[Content_Types].xml".into(), types.replace(template, document).into_bytes());
            return patch::apply(&bytes, &set).map_or((bytes, "docx"), |changed| (changed, extension));
        }
    }
    (bytes, "docx")
}

// ---- looking back ----

/// The words of a text, in order.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// The text of a block, the cells of a table one after the other.
fn text_of(block: &Block) -> String {
    match &block.kind {
        Kind::Table(t) => t.rows.iter().flatten().cloned().collect::<Vec<_>>().join("\n"),
        _ => block.text(),
    }
}

/// The words of a document, each with how often it is there.
type Words = HashMap<String, usize>;

fn count_words<'t>(texts: impl Iterator<Item = &'t str>) -> Words {
    let mut out = Words::new();
    for word in texts.flat_map(words) {
        *out.entry(word).or_default() += 1;
    }
    out
}

fn words_of(blocks: &[Block]) -> Words {
    let texts: Vec<String> = blocks.iter().map(text_of).collect();
    count_words(texts.iter().map(String::as_str))
}

/// How many words of `doc` are not among `have`.
fn missing_words(have: &Words, doc: &Document) -> usize {
    words_of(&doc.blocks).into_iter().map(|(word, n)| n.saturating_sub(have.get(&word).copied().unwrap_or(0))).sum()
}

/// The text of every paragraph of the main part, wherever it stands (a table in a cell, a text box). Hidden text of a paragraph is a text of its own.
/// A shape that is written twice, once for old programs, is there once.
fn all_text(xml: &str) -> Vec<String> {
    use crate::xlsx_patch::Kind as Tag;
    let mut done: Vec<String> = Vec::new();
    // the shown and the hidden text of each open paragraph, and whether the run is hidden
    let mut open: Vec<(String, String)> = Vec::new();
    let mut hidden = false;
    let mut old_version = 0usize;
    let mut text_from: Option<usize> = None;
    let _ = crate::xlsx_patch::scan(xml, |t| {
        let local = t.name.rsplit(':').next().unwrap_or(t.name);
        match (local, t.kind) {
            ("Fallback", Tag::Open) => old_version += 1,
            ("Fallback", Tag::Close) => old_version = old_version.saturating_sub(1),
            _ if old_version > 0 => {}
            ("p", Tag::Open) => open.push(Default::default()),
            ("p", Tag::Close) => done.extend(open.pop().into_iter().flat_map(|(shown, hidden)| [shown, hidden]).filter(|t| !t.is_empty())),
            ("r", _) => hidden = false,
            ("vanish", Tag::Open | Tag::SelfClosing) => hidden = !matches!(wml::attr_of(t.attrs, "val").as_deref(), Some("0" | "false" | "off")),
            ("t", Tag::Open) => text_from = Some(t.end),
            ("t", Tag::Close) => {
                if let (Some(from), Some(paragraph)) = (text_from.take(), open.last_mut()) {
                    let text = crate::xml_lite::unescape(&xml[from..t.start]);
                    if hidden { &mut paragraph.1 } else { &mut paragraph.0 }.push_str(&text);
                }
            }
            ("tab" | "br" | "cr" | "sym" | "noBreakHyphen", Tag::Open | Tag::SelfClosing) => {
                if let Some(paragraph) = open.last_mut() {
                    paragraph.0.push(' ');
                }
            }
            _ => {}
        }
    });
    done.extend(open.into_iter().flat_map(|(shown, hidden)| [shown, hidden]).filter(|t| !t.is_empty()));
    done
}

/// The main part of a Word file.
fn main_text(bytes: &[u8]) -> String {
    let main = patch::listing(bytes).ok().and_then(|info| info.docx_main().and_then(|m| read_part(bytes, m, MAIN_BYTES)));
    String::from_utf8_lossy(&main.unwrap_or_default()).into_owned()
}

/// Whether the file `bytes`, made from `original`, can be read and has every word of `doc`, but for `spare` words. The reader leaves out some text
/// (a caption that stands above its table, what comes after the last block it takes) and cuts words at breaks: then the text of the file itself
/// decides. What `original` had and the editor did not show (`before`) stands for nothing of `doc`.
fn holds(original: &[u8], bytes: &[u8], before: &Document, doc: &Document, spare: usize, limits: &Limits) -> bool {
    let Ok(read) = docx_read::read(bytes, limits) else { return false };
    if missing_words(&words_of(&read.document.blocks), doc) <= spare {
        return true;
    }
    let (old, new) = (all_text(&main_text(original)), all_text(&main_text(bytes)));
    let shown = words_of(&before.blocks);
    let mut have = count_words(new.iter().map(String::as_str));
    for (word, n) in count_words(old.iter().map(String::as_str)) {
        let unseen = n.saturating_sub(shown.get(&word).copied().unwrap_or(0));
        if let Some(there) = have.get_mut(&word) {
            *there = there.saturating_sub(unseen);
        }
    }
    if missing_words(&have, doc) <= spare {
        return true;
    }
    // words that are cut in another way: every text with a word too few must be there letter by letter, as often as it should
    let letters = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let together = |texts: &[String]| texts.iter().map(|t| letters(t)).collect::<String>();
    let pieces = |doc: &Document| -> HashMap<String, usize> {
        let mut out: HashMap<String, usize> = HashMap::new();
        for block in &doc.blocks {
            let texts = match &block.kind {
                Kind::Table(t) => t.rows.iter().flatten().cloned().collect(),
                _ => vec![block.text()],
            };
            for text in texts {
                *out.entry(text).or_default() += 1;
            }
        }
        out
    };
    let (old, new, was, wanted) = (together(&old), together(&new), pieces(before), pieces(doc));
    let want = words_of(&doc.blocks);
    let too_few = |word: &String| want.get(word).copied().unwrap_or(0) > have.get(word).copied().unwrap_or(0);
    wanted.iter().filter(|(text, _)| words(text).iter().any(&too_few)).all(|(text, n)| {
        let key = letters(text);
        let unseen = old.matches(key.as_str()).count().saturating_sub(was.get(text).copied().unwrap_or(0));
        new.matches(key.as_str()).count() >= n + unseen
    })
}

/// What the file `original` has more of than the file `result`. `before` and `after` are what the editor showed of them: words the person
/// never saw and that are gone are counted too.
#[must_use]
pub fn lost_between(original: &[u8], result: &[u8], before: &Document, after: &Document) -> Report {
    let (old, new) = (main_text(original), main_text(result));
    let (mut had, mut has) = (report::in_word_text(&old), report::in_word_text(&new));
    for (bytes, counts) in [(original, &mut had), (result, &mut has)] {
        let macros = patch::listing(bytes).is_ok_and(|info| info.has("word/vbaProject.bin"));
        counts.insert(Feature::Macros, usize::from(macros));
    }
    let count = |xml: &str| count_words(all_text(xml).iter().map(String::as_str));
    let (old, new, shown_old, shown_new) = (count(&old), count(&new), words_of(&before.blocks), words_of(&after.blocks));
    let of = |list: &Words, word: &str| list.get(word).copied().unwrap_or(0);
    let unseen = old.iter().map(|(word, n)| {
        let unseen = n.saturating_sub(of(&shown_old, word));
        // words the reader took from somewhere else (a chart) are in no paragraph
        let elsewhere = of(&shown_old, word).saturating_sub(*n);
        let still = of(&new, word).saturating_sub(of(&shown_new, word).saturating_sub(elsewhere));
        unseen.saturating_sub(still)
    });
    had.insert(Feature::UnseenWords, unseen.sum());
    let mut out = Report::default();
    for feature in Feature::ALL {
        let (a, b) = (had.get(&feature).copied().unwrap_or(0), has.get(&feature).copied().unwrap_or(0));
        if a > b {
            out.dropped.push(report::Dropped { feature, count: a - b });
        }
    }
    out
}

/// Whether the fields of the text are nested as they were: every one that ends has begun.
fn fields_nest(xml: &str) -> i64 {
    let mut open = 0i64;
    let mut lowest = 0i64;
    let mut from = 0;
    while let Some(at) = xml[from..].find("fldCharType=").map(|i| from + i) {
        let value = &xml[at + "fldCharType=".len()..];
        if value.get(1..).is_some_and(|v| v.starts_with("begin")) {
            open += 1;
        } else if value.get(1..).is_some_and(|v| v.starts_with("end")) {
            open -= 1;
            lowest = lowest.min(open);
        }
        from = at + 12;
    }
    // what is left open and what was closed without a beginning, as one number
    open * 1_000_003 + lowest
}

// ---- which block is which element ----

/// The part of a paragraph or the table a block was made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// The text between two hard breaks: which one.
    Text(usize),
    /// All text of the paragraph.
    Whole,
    /// The hard break after this stretch.
    Break(usize),
    /// The page break the paragraph's properties ask for before it.
    Before,
    /// The picture at this atom.
    Picture(usize),
    /// The line under an empty paragraph.
    Rule,
    Table,
    /// A part of another document that the file shows at this place.
    Chunk,
}

impl Part {
    const fn is_text(self) -> bool {
        matches!(self, Self::Text(_) | Self::Whole)
    }
}

/// The element a block was made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slot {
    pub(crate) unit: usize,
    pub(crate) part: Part,
}

/// Which element each block was made from, and the blocks of each element in order.
#[derive(Debug, Clone, Default)]
pub(crate) struct Map {
    pub(crate) slots: Vec<Option<Slot>>,
    pub(crate) units: Vec<Vec<usize>>,
}

const fn is_text_kind(kind: &Kind) -> bool {
    matches!(kind, Kind::Paragraph | Kind::Heading(_) | Kind::Bullet(_) | Kind::Numbered(_) | Kind::Check { .. } | Kind::Code)
}

/// The text without its spaces: the reader and the file may differ in them.
fn bare(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn has_child(children: &Children, name: &str) -> bool {
    children.iter().any(|(n, _)| n == name)
}

fn is_off(xml: &str) -> bool {
    wml::attr_in(xml, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false" | "off"))
}

/// Finds the element of each block of `before`.
fn align(xml: &str, flow: &Flow, before: &[Block], pictures: &[Option<u64>], parts: &Parts<'_>) -> Result<Map, Unpatchable> {
    // the texts of headings and list items: such a paragraph is read whole, with a hard break in it
    let whole: HashSet<String> = before.iter().filter(|b| matches!(b.kind, Kind::Heading(_) | Kind::Bullet(_) | Kind::Numbered(_))).map(|b| bare(&b.text())).collect();
    let mut found: Vec<(Slot, String, String)> = Vec::new();
    // the paragraphs that are items of a list, and those that are signs of a symbol font alone, with how many they are
    let mut items: HashSet<usize> = HashSet::new();
    let mut signs: HashMap<usize, usize> = HashMap::new();
    let mut seen: HashMap<String, Option<u64>> = HashMap::new();
    for (u, unit) in flow.units.iter().enumerate() {
        let piece = &xml[unit.start..unit.end];
        if unit.chunk {
            continue;
        }
        if unit.table {
            let text = keep_table::text_of(piece)?;
            found.push((Slot { unit: u, part: Part::Table }, format!("T{}", bare(&text)), text));
            continue;
        }
        let para = Para::parse(piece)?;
        let ppr = children_of(para.ppr.unwrap_or_default())?;
        if ppr.iter().any(|(n, x)| n == "pageBreakBefore" && !is_off(x)) {
            found.push((Slot { unit: u, part: Part::Before }, "b".into(), String::new()));
        }
        let style = ppr.iter().find(|(n, _)| n == "pStyle").and_then(|(_, x)| wml::attr_in(x, "val"));
        if ppr.iter().any(|(n, x)| n == "numPr" && !x.contains("numId w:val=\"0\"")) || style.is_some_and(|s| parts.is_list_style(&s)) {
            items.insert(u);
        }
        let shown: Vec<&Atom<'_>> = para.atoms.iter().filter(|a| matches!(&a.what, What::Fixed { .. }) || matches!(a.what, What::Char(c) if !c.is_whitespace())).collect();
        if !shown.is_empty() && shown.iter().all(|a| a.is_sign()) {
            signs.insert(u, shown.len());
        }
        let segments = para.segments();
        let all: String = segments.iter().flat_map(|s| s.text.iter()).collect();
        let line = bare(&all).is_empty() && segments.len() == 1 && ppr.iter().any(|(n, x)| n == "pBdr" && x.contains("bottom"));
        if line {
            found.push((Slot { unit: u, part: Part::Rule }, "r".into(), String::new()));
        } else if segments.len() > 1 && whole.contains(&bare(&all)) {
            found.push((Slot { unit: u, part: Part::Whole }, format!("t{}", bare(&all)), all));
        } else {
            for (n, s) in segments.iter().enumerate() {
                let text: String = s.text.iter().collect();
                found.push((Slot { unit: u, part: Part::Text(n) }, format!("t{}", bare(&text)), text));
                if s.brk.is_some_and(|(_, page)| page) {
                    found.push((Slot { unit: u, part: Part::Break(n) }, "b".into(), String::new()));
                }
            }
        }
        // the reader gives floating pictures first, then those in the line
        for in_line in [false, true] {
            for (at, atom) in para.atoms.iter().enumerate() {
                let What::Drawing { embed, inline, .. } = &atom.what else { continue };
                if *inline != in_line {
                    continue;
                }
                let picture = *seen.entry(embed.clone()).or_insert_with(|| parts.picture(embed).map(|b| hash_of(&b)));
                if let Some(hash) = picture {
                    found.push((Slot { unit: u, part: Part::Picture(at) }, format!("i{hash}"), String::new()));
                }
            }
        }
    }
    let faces: Vec<(String, String)> = before
        .iter()
        .zip(pictures)
        .map(|(b, picture)| match (&b.kind, picture) {
            (Kind::PageBreak, _) => ("b".to_string(), String::new()),
            (Kind::Rule, _) => ("r".to_string(), String::new()),
            (_, Some(hash)) => (format!("i{hash}"), String::new()),
            (Kind::Table(_), _) => (format!("T{}", bare(&text_of(b))), text_of(b)),
            (kind, _) if is_text_kind(kind) => (format!("t{}", bare(&b.text())), b.text()),
            _ => ("?".to_string(), String::new()),
        })
        .collect();
    let mut map = Map { slots: vec![None; before.len()], units: vec![Vec::new(); flow.units.len()] };
    // things with a face of their own first; an empty paragraph is mostly not shown
    let (solid_slots, solid_blocks): (Vec<usize>, Vec<usize>) = ((0..found.len()).filter(|&s| found[s].1 != "t").collect(), (0..before.len()).filter(|&b| faces[b].0 != "t").collect());
    let mut ids = keep_diff::Ids::default();
    let a: Vec<u32> = solid_slots.iter().map(|&s| ids.of(&found[s].1)).collect();
    let b: Vec<u32> = solid_blocks.iter().map(|&k| ids.of(&faces[k].0)).collect();
    let mut slot_of: Vec<Option<usize>> = vec![None; before.len()];
    for op in keep_diff::script(&a, &b) {
        if let keep_diff::Op::Keep(s, k) = op {
            slot_of[solid_blocks[k]] = Some(solid_slots[s]);
        }
    }
    // the others between their neighbours: the first one that is alike
    let mut next_slot = 0;
    for k in 0..before.len() {
        if let Some(s) = slot_of[k] {
            next_slot = s + 1;
            continue;
        }
        let limit = slot_of[k..].iter().flatten().next().copied().unwrap_or(found.len());
        let (face, text) = &faces[k];
        let class = face.chars().next().unwrap_or('?');
        let is_item = is_list(&before[k].kind);
        let blank = |s: usize| face == "t" && found[s].1 == "t";
        // a blank item is one of the blank paragraphs that are items, when there is one
        let item = (next_slot..limit).find(|&s| blank(s) && items.contains(&found[s].0.unit) == is_item);
        let fit = item.or_else(|| (next_slot..limit).find(|&s| {
            let (slot, other, other_text) = &found[s];
            if face == "t" || other == "t" {
                return face == other;
            }
            let count = text.chars().filter(|c| !c.is_whitespace()).count();
            if signs.get(&slot.unit) == Some(&count) && !text.chars().any(char::is_alphanumeric) {
                return true;
            }
            other.starts_with(class) && (class != 't' && class != 'T' || keep_diff::likeness(text, other_text) >= 0.5)
        }));
        if let Some(s) = fit {
            slot_of[k] = Some(s);
            next_slot = s + 1;
        }
    }
    for (k, s) in slot_of.iter().enumerate() {
        if let Some(s) = s {
            map.slots[k] = Some(found[*s].0);
            map.units[found[*s].0.unit].push(k);
        }
    }
    // the text of another document in the file is what no paragraph has between the neighbours of its place
    for (u, unit) in flow.units.iter().enumerate().filter(|(_, x)| x.chunk) {
        // a piece the reader does not show (a Word document in this one) has no blocks, and stays
        let Some(own) = wml::attr_in(&xml[unit.start..unit.end], "id").and_then(|id| parts.piece_text(&id)).map(|t| bare(&t)) else { continue };
        let first = map.slots.iter().rposition(|s| s.is_some_and(|s| s.unit < u)).map_or(0, |k| k + 1);
        let last = map.slots.iter().position(|s| s.is_some_and(|s| s.unit > u)).unwrap_or(before.len());
        for k in first..last.max(first) {
            let text = bare(&text_of(&before[k]));
            if map.slots[k].is_none() && !text.is_empty() && own.contains(&text) {
                map.slots[k] = Some(Slot { unit: u, part: Part::Chunk });
                map.units[u].push(k);
            }
        }
    }
    // a page break no element shows comes from the style of the paragraph after it
    for k in 0..before.len().saturating_sub(1) {
        if before[k].kind == Kind::PageBreak && map.slots[k].is_none() {
            if let Some(next) = map.slots[k + 1].filter(|s| flow.units[s.unit].is_paragraph() && map.units[s.unit].first() == Some(&(k + 1))) {
                map.slots[k] = Some(Slot { unit: next.unit, part: Part::Before });
                map.units[next.unit].insert(0, k);
            }
        }
    }
    Ok(map)
}

// ---- the change ----

/// The runs without the empty ones, neighbours of one look joined.
fn runs_of(runs: &[Run]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for run in runs.iter().filter(|r| !r.text.is_empty()) {
        match out.last_mut() {
            Some(last) if last.same_look(run) => last.text.push_str(&run.text),
            _ => out.push(run.clone()),
        }
    }
    out
}

/// The blocks as the comparison sees them. `pictures`: what each picture block shows.
fn faces(blocks: &[Block], pictures: &[Option<u64>]) -> Vec<Face> {
    blocks
        .iter()
        .zip(pictures)
        .map(|(b, picture)| {
            if is_text_kind(&b.kind) {
                let all = format!("{:?}|{:?}|{}|{:?}", b.kind, b.align, b.quote_depth, runs_of(&b.runs));
                return Face { all, text: b.text(), class: "t".into() };
            }
            match (&b.kind, picture) {
                (Kind::Table(t), _) => Face { all: format!("{t:?}"), text: text_of(b), class: "T".into() },
                (Kind::Image { alt, .. } | Kind::Linked { alt, .. }, Some(hash)) => Face { all: format!("image{hash}|{alt}"), text: String::new(), class: format!("image{hash}") },
                (kind, _) => Face { all: format!("{kind:?}"), text: String::new(), class: format!("{kind:?}") },
            }
        })
        .collect()
}

/// What each picture block of a document shows, by its bytes.
fn picture_marks(doc: &Document, pictures: &[docx::Image]) -> Vec<Option<u64>> {
    let of_file: Vec<u64> = pictures.iter().map(|p| hash_of(&p.bytes)).collect();
    doc.blocks
        .iter()
        .map(|b| match &b.kind {
            Kind::Image { index, .. } => doc.images.get(*index).map(|i| hash_of(&i.bytes)),
            Kind::Linked { src, .. } => {
                let digits: String = src.strip_prefix("media/image")?.chars().take_while(char::is_ascii_digit).collect();
                of_file.get(digits.parse::<usize>().ok()?.checked_sub(1)?).copied()
            }
            _ => None,
        })
        .collect()
}

/// Makes the change in the file. With [`How::Body`] the body is written new, and only the properties of its last section stay.
fn change(original: &[u8], before: &Document, after: &Document, pictures: &[docx::Image], how: How) -> Result<(Vec<u8>, bool), Unpatchable> {
    let info = patch::listing(original).map_err(|_| Unpatchable::NoMain)?;
    let main = info.docx_main().ok_or(Unpatchable::NoMain)?.to_string();
    let bytes = read_part(original, &main, MAIN_BYTES).ok_or(Unpatchable::NoMain)?;
    let xml = String::from_utf8(bytes).map_err(|_| Unpatchable::Malformed(format!("{main} is no UTF-8")))?;
    let flow = wml::flow(&xml, "body")?;
    let mut parts = Parts::of(original, info, &main);
    let after = Document { images: after.images.clone(), blocks: after.blocks.clone(), ..Document::default() };
    let (old_marks, new_marks) = (picture_marks(before, pictures), picture_marks(&after, pictures));
    let (content, rebuilt) = if how == How::Body {
        // the body is empty but for its last section
        let tail = flow.units.last().map_or(flow.start, |u| u.end);
        let section = xml[tail..flow.end].find(&format!("<{}sectPr", flow.prefix)).map_or("", |at| &xml[tail + at..flow.end]);
        let bare = Flow { start: 0, end: section.len(), units: Vec::new(), prefix: flow.prefix.clone() };
        let map = Map::default();
        let fate = Fate { same: vec![None; after.blocks.len()], moved: vec![false; after.blocks.len()], stretches: vec![(Vec::new(), (0..after.blocks.len()).collect())], pairs: Vec::new() };
        let gallery = with_pictures(&after, pictures);
        let mut job = Job::new(section, &bare, &[], &gallery.blocks, &gallery.images, &map, &fate, &mut parts, &xml[..flow.start])?;
        (job.run()?, false)
    } else {
        let map = align(&xml, &flow, &before.blocks, &old_marks, &parts)?;
        let fate = keep_diff::fate(&faces(&before.blocks, &old_marks), &faces(&after.blocks, &new_marks));
        // a picture of the file that stands somewhere new is made from its bytes
        let gallery = with_pictures(&after, pictures);
        let mut job = Job::new(&xml, &flow, &before.blocks, &gallery.blocks, &gallery.images, &map, &fate, &mut parts, &xml[..flow.start])?;
        (job.run()?, job.rebuilt)
    };
    let body = format!("{}{content}{}", &xml[..flow.start], &xml[flow.end..]);
    // the new body is whole before it is used
    let check = wml::flow(&body, "body")?;
    for unit in check.units.iter().filter(|u| u.is_paragraph()) {
        Para::parse(&body[unit.start..unit.end])?;
    }
    if how == How::Changed && fields_nest(&body) != fields_nest(&xml) {
        return Err(Unpatchable::Moved("a field would lose its end".into()));
    }
    let set = parts.finish(body);
    Ok((patch::apply(original, &set).map_err(Unpatchable::Malformed)?, rebuilt))
}

/// The text of an old block and the atoms its characters are.
struct Source {
    unit: usize,
    segment: Segment,
    /// The run of the block each character is in.
    look: Vec<usize>,
    /// The atom each character is, `None` for one the file does not have.
    atom: Vec<Option<usize>>,
}

/// What is written for a stretch of the new blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Out {
    /// The element as it is.
    Raw(usize),
    /// A paragraph made of these blocks, from this element or new.
    Para(Option<usize>, Vec<usize>),
    /// The table of this element, changed into this block.
    Table(usize, usize),
    /// A block that is made new.
    Fresh(usize),
    /// Nothing: the block shows something that lies elsewhere in the file.
    Nothing,
}

/// What became of an element that is not written at its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// Its text is gone.
    Gone,
    /// It stands somewhere else.
    Moved,
    /// Its text is in the paragraph beside it.
    Joined,
}

struct Group {
    out: Out,
    /// The element whose place it takes; `None` when it follows the one before it.
    anchor: Option<usize>,
}

/// A wrapper around a piece of a paragraph.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Around {
    Old(usize, usize),
    Link(String),
}

/// The run a piece is in.
#[derive(Debug, Clone, PartialEq, Eq)]
enum InRun {
    /// None: it stands between runs.
    No,
    /// A run of the file, with its properties.
    Old(usize, usize, String),
    /// A new run.
    New(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Body {
    Char(char),
    Xml(String),
    Keeper,
}

/// A piece of a paragraph that is written.
#[derive(Debug, Clone)]
struct Item {
    around: Vec<Around>,
    run: InRun,
    body: Body,
    /// It is a page or column break: whether the editor showed what stands before and behind it as two paragraphs.
    brk: Option<bool>,
}

/// Things beside the text, by the character they stand at.
#[derive(Default)]
struct Pins {
    /// After a character that stayed: the atom, and whether it stood right behind it.
    after: HashMap<(usize, usize), Vec<(usize, usize, bool)>>,
    /// Before a character that stayed.
    before: HashMap<(usize, usize), Vec<(usize, usize)>>,
    /// In a new block that has nothing of the old text: whether it stood before the text.
    lead: HashMap<usize, Vec<(usize, usize, bool)>>,
    /// In a group, at its start.
    home: HashMap<usize, Vec<(usize, usize)>>,
}

pub(crate) struct Job<'x, 'p, 'o> {
    xml: &'x str,
    flow: &'x Flow,
    before: &'x [Block],
    after: &'x [Block],
    images: &'x [docx::Image],
    map: &'x Map,
    fate: &'x Fate,
    parts: &'p mut Parts<'o>,
    /// What stands before the flow: it says which prefixes are known.
    root: &'x str,
    paras: HashMap<usize, Para<'x>>,
    sources: HashMap<usize, Source>,
    /// For the characters of each new text block, where they come from (old block, character).
    origins: HashMap<usize, Vec<Origin>>,
    primary: Vec<Option<usize>>,
    kept: HashMap<usize, HashSet<usize>>,
    pins: Pins,
    /// The atoms that stay at the old place of an element that moved or went.
    stay: HashSet<(usize, usize)>,
    /// The atoms that go: fields without their text.
    gone: HashSet<(usize, usize)>,
    /// The wrappers that were written once.
    opened: HashSet<(usize, usize)>,
    /// The wrappers in which text was typed or taken out.
    touched: HashSet<(usize, usize)>,
    /// The wrappers in which text was typed.
    typed_in: HashSet<(usize, usize)>,
    /// The elements whose start tag was written once.
    started: HashSet<usize>,
    /// The list each new block is in, by its number in the file.
    lists: Vec<Option<String>>,
    /// Whether each new block stands somewhere else than what it is made from.
    moved: Vec<bool>,
    /// The old characters that stand somewhere else, in a paragraph with other text: cut out and put in there.
    strayed: HashSet<(usize, usize)>,
    /// The new block and the place in it of every old character that stayed.
    goes: HashMap<(usize, usize), (usize, usize)>,
    /// The elements that are shown and not written as they are.
    changed: HashSet<usize>,
    /// A table was written anew.
    rebuilt: bool,
    /// The new text block, and the new block that is no text, made from each old block.
    heirs: HashMap<usize, usize>,
    others: HashMap<usize, usize>,
    /// The new text blocks with characters of each element.
    news_of: HashMap<usize, Vec<usize>>,
    /// The pictures that are written with the text around them.
    in_line: HashSet<(usize, usize)>,
    /// The properties of runs and the paragraphs to copy that were found before.
    known_rpr: HashMap<(usize, usize, usize, usize, usize, usize), String>,
    known_like: HashMap<(String, usize), Option<usize>>,
}

/// The order of the children of `<w:pPr>`.
static PPR_ORDER: [&str; 36] = [
    "pStyle", "keepNext", "keepLines", "pageBreakBefore", "framePr", "widowControl", "numPr", "suppressLineNumbers", "pBdr", "shd", "tabs", "suppressAutoHyphens", "kinsoku", "wordWrap",
    "overflowPunct", "topLinePunct", "autoSpaceDE", "autoSpaceDN", "bidi", "adjustRightInd", "snapToGrid", "spacing", "ind", "contextualSpacing", "mirrorIndents", "suppressOverlap", "jc",
    "textDirection", "textAlignment", "textboxTightWrap", "outlineLvl", "divId", "cnfStyle", "rPr", "sectPr", "pPrChange",
];

/// The order of the children of `<w:rPr>`.
static RPR_ORDER: [&str; 39] = [
    "rStyle", "rFonts", "b", "bCs", "i", "iCs", "caps", "smallCaps", "strike", "dstrike", "outline", "shadow", "emboss", "imprint", "noProof", "snapToGrid", "vanish", "webHidden", "color",
    "spacing", "w", "kern", "position", "sz", "szCs", "highlight", "u", "effect", "bdr", "shd", "fitText", "vertAlign", "rtl", "cs", "em", "lang", "eastAsianLayout", "specVanish", "oMath",
];

const fn is_list(kind: &Kind) -> bool {
    matches!(kind, Kind::Bullet(_) | Kind::Numbered(_) | Kind::Check { .. })
}

const fn level_of(kind: &Kind) -> u8 {
    match kind {
        Kind::Bullet(n) | Kind::Numbered(n) | Kind::Check { indent: n, .. } => *n,
        _ => 0,
    }
}

/// Whether two blocks have the same paragraph properties but for the alignment.
fn same_kind(a: &Block, b: &Block) -> bool {
    a.kind == b.kind && a.quote_depth == b.quote_depth
}

fn hex(rgb: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

impl<'x, 'p, 'o> Job<'x, 'p, 'o> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        xml: &'x str,
        flow: &'x Flow,
        before: &'x [Block],
        after: &'x [Block],
        images: &'x [docx::Image],
        map: &'x Map,
        fate: &'x Fate,
        parts: &'p mut Parts<'o>,
        root: &'x str,
    ) -> Result<Self, Unpatchable> {
        Ok(Self {
            xml,
            flow,
            before,
            after,
            images,
            map,
            fate,
            parts,
            root,
            paras: HashMap::new(),
            sources: HashMap::new(),
            origins: HashMap::new(),
            primary: vec![None; after.len()],
            kept: HashMap::new(),
            pins: Pins::default(),
            stay: HashSet::new(),
            gone: HashSet::new(),
            opened: HashSet::new(),
            touched: HashSet::new(),
            typed_in: HashSet::new(),
            started: HashSet::new(),
            lists: vec![None; after.len()],
            moved: fate.moved.clone(),
            strayed: HashSet::new(),
            changed: HashSet::new(),
            rebuilt: false,
            goes: HashMap::new(),
            heirs: HashMap::new(),
            others: HashMap::new(),
            news_of: HashMap::new(),
            in_line: HashSet::new(),
            known_rpr: HashMap::new(),
            known_like: HashMap::new(),
        })
    }

    /// The new content of the flow.
    pub(crate) fn run(&mut self) -> Result<String, Unpatchable> {
        self.find_origins()?;
        let raw = self.untouched()?;
        let groups = self.groups(&raw);
        self.find_pins(&groups)?;
        self.find_lists()?;
        self.write(&groups)
    }

    fn unit_xml(&self, u: usize) -> &'x str {
        &self.xml[self.flow.units[u].start..self.flow.units[u].end]
    }

    fn para(&mut self, u: usize) -> Result<&Para<'x>, Unpatchable> {
        if !self.paras.contains_key(&u) {
            let para = Para::parse(self.unit_xml(u))?;
            self.paras.insert(u, para);
        }
        self.paras.get(&u).ok_or(Unpatchable::NoMain)
    }

    /// The text block `i` of the old document and its characters in the file.
    fn source(&mut self, i: usize) -> Result<Option<&Source>, Unpatchable> {
        if !self.sources.contains_key(&i) {
            let Some(slot) = self.map.slots[i].filter(|s| s.part.is_text()) else { return Ok(None) };
            let para = self.para(slot.unit)?;
            let segment = match slot.part {
                Part::Text(n) => para.segments().into_iter().nth(n).unwrap_or_default(),
                _ => para.whole(),
            };
            let signs: Vec<bool> = segment.atom.iter().map(|&a| para.atoms[a].is_sign()).collect();
            let (mut chars, mut look) = (Vec::new(), Vec::new());
            for (n, run) in self.before[i].runs.iter().enumerate() {
                for ch in run.text.chars() {
                    chars.push(ch);
                    look.push(n);
                }
            }
            let atom = if chars == segment.text {
                segment.atom.iter().map(|a| Some(*a)).collect()
            } else {
                let found = keep_diff::origins(std::slice::from_ref(&segment.text), std::slice::from_ref(&chars));
                let mut link: Vec<Option<usize>> = found[0].iter().map(|o| if let Origin::Kept(_, c) = o { Some(*c) } else { None }).collect();
                pair_signs(&mut link, &signs);
                link.into_iter().map(|c| c.map(|c| segment.atom[c])).collect()
            };
            self.sources.insert(i, Source { unit: slot.unit, segment, look, atom });
        }
        Ok(self.sources.get(&i))
    }

    /// Where the characters of every new block come from, and the old block each new one is made from.
    fn find_origins(&mut self) -> Result<(), Unpatchable> {
        let fate = self.fate;
        for (k, same) in fate.same.iter().enumerate() {
            if let Some(i) = same {
                self.primary[k] = Some(*i);
                if is_text_kind(&self.after[k].kind) {
                    let n = self.before[*i].text().chars().count();
                    let in_file = self.map.slots[*i].is_some_and(|s| s.part.is_text());
                    self.origins.insert(k, (0..n).map(|c| if in_file { Origin::Kept(*i, c) } else { Origin::New(None) }).collect());
                    if in_file {
                        self.kept.entry(*i).or_default().extend(0..n);
                    }
                }
            }
        }
        for &(i, k) in &fate.pairs {
            self.primary[k] = Some(i);
        }
        for (olds, news) in &fate.stretches {
            let texts = |blocks: &[Block], list: &[usize]| -> Vec<Vec<char>> { list.iter().map(|&n| blocks[n].text().chars().collect()).collect() };
            let found = keep_diff::origins(&texts(self.before, olds), &texts(self.after, news));
            for (n, list) in found.into_iter().enumerate() {
                // text that lies in no paragraph of the file (the words of a chart) is written like typed text
                let in_file = |t: usize| self.map.slots[olds[t]].is_some_and(|s| s.part.is_text());
                let list: Vec<Origin> = list
                    .into_iter()
                    .map(|o| match o {
                        Origin::Kept(t, c) if in_file(t) => Origin::Kept(olds[t], c),
                        Origin::New(Some((t, c))) if in_file(t) => Origin::New(Some((olds[t], c))),
                        _ => Origin::New(None),
                    })
                    .collect();
                for o in &list {
                    if let Origin::Kept(i, c) = o {
                        self.kept.entry(*i).or_default().insert(*c);
                    }
                }
                self.origins.insert(news[n], list);
            }
        }
        self.find_strayed();
        self.keep_things_whole()?;
        for (olds, news) in &fate.stretches {
            let mut silent: Vec<usize> = Vec::new();
            for &k in news {
                // the old block that gave the most of the text; spaces and signs do not decide
                let mut count: Vec<(usize, usize, bool)> = Vec::new();
                for (o, ch) in self.origins.get(&k).into_iter().flatten().zip(self.after[k].text().chars()) {
                    if let Origin::Kept(i, c) = o {
                        let weight = if ch.is_alphanumeric() { 100 } else { 1 };
                        let stays = !self.strayed.contains(&(*i, *c));
                        match count.iter_mut().find(|(b, ..)| b == i) {
                            Some((_, n, in_place)) => {
                                *n += weight;
                                *in_place |= stays;
                            }
                            None => count.push((*i, weight, stays)),
                        }
                    }
                }
                // of two that gave the same the first
                let most = count.iter().rev().max_by_key(|(_, n, _)| *n);
                self.primary[k] = most.map(|(i, ..)| *i);
                if let Some((.., in_place)) = most {
                    self.moved[k] |= !in_place;
                } else {
                    silent.push(k);
                }
            }
            // a paragraph that was typed over from its first to its last letter is still that paragraph
            let mut lost: Vec<usize> = olds.iter().copied().filter(|&i| self.map.slots[i].is_some() && self.kept.get(&i).is_none_or(HashSet::is_empty)).collect();
            for k in silent {
                let place = news.iter().position(|&n| n == k).unwrap_or(0);
                let before = news[..place].iter().rev().filter(|&&n| !self.moved[n]).find_map(|&n| self.primary[n]);
                let after = news[place + 1..].iter().filter(|&&n| !self.moved[n]).find_map(|&n| self.primary[n]);
                if let Some(at) = lost.iter().position(|&i| before.is_none_or(|b| i > b) && after.is_none_or(|a| i < a)) {
                    self.primary[k] = Some(lost.remove(at));
                }
            }
        }
        for (k, list) in &self.origins {
            for (n, o) in list.iter().enumerate() {
                if let Origin::Kept(i, c) = o {
                    self.goes.insert((*i, *c), (*k, n));
                }
            }
        }
        for (k, i) in self.primary.iter().enumerate().filter_map(|(k, i)| i.map(|i| (k, i))) {
            let list = if is_text_kind(&self.after[k].kind) { &mut self.heirs } else { &mut self.others };
            list.entry(i).or_insert(k);
        }
        for (k, list) in &self.origins {
            let mut last = None;
            for o in list {
                let Origin::Kept(i, _) = o else { continue };
                if last == Some(*i) {
                    continue;
                }
                last = Some(*i);
                if let Some(slot) = self.map.slots[*i] {
                    let news = self.news_of.entry(slot.unit).or_default();
                    if !news.contains(k) {
                        news.push(*k);
                    }
                }
            }
        }
        Ok(())
    }

    /// Text that is gone in one place and new in another was cut out there and put in here: it takes its formatting and what stands in it along.
    /// Two words with ten letters are the least that is no chance, or two words that are most of a short paragraph.
    fn find_strayed(&mut self) {
        /// Words of a run of characters: the text, and where they are.
        fn words_in(chars: &[(char, usize)]) -> Vec<(String, usize, usize)> {
            let mut out: Vec<(String, usize, usize)> = Vec::new();
            for (n, (ch, _)) in chars.iter().enumerate() {
                if ch.is_alphanumeric() {
                    match out.last_mut() {
                        Some((word, _, end)) if *end == n => {
                            word.push(*ch);
                            *end = n + 1;
                        }
                        _ => out.push((ch.to_string(), n, n + 1)),
                    }
                }
            }
            out
        }
        /// The stretches of characters without a gap.
        fn stretches(chars: impl Iterator<Item = (char, usize)>) -> Vec<Vec<(char, usize)>> {
            let mut out: Vec<Vec<(char, usize)>> = Vec::new();
            for (ch, at) in chars {
                match out.last_mut() {
                    Some(run) if run.last().is_some_and(|l| l.1 + 1 == at) => run.push((ch, at)),
                    _ => out.push(vec![(ch, at)]),
                }
            }
            out
        }
        const WORDS: usize = 2;
        // what is gone, by its words
        let none = HashSet::new();
        let mut runs: Vec<(usize, Vec<(char, usize)>)> = Vec::new();
        for i in self.fate.stretches.iter().flat_map(|(olds, _)| olds).copied().filter(|&i| self.map.slots[i].is_some_and(|s| s.part.is_text())) {
            let kept = self.kept.get(&i).unwrap_or(&none);
            let gone = self.before[i].text().chars().enumerate().filter(|(c, _)| !kept.contains(c)).map(|(c, ch)| (ch, c)).collect::<Vec<_>>();
            runs.extend(stretches(gone.into_iter()).into_iter().map(|run| (i, run)));
        }
        let mut index: HashMap<Vec<String>, Vec<(usize, usize)>> = HashMap::new();
        for (r, (_, run)) in runs.iter().enumerate() {
            let words = words_in(run);
            for window in words.windows(WORDS) {
                let list = index.entry(window.iter().map(|w| w.0.clone()).collect()).or_default();
                // a phrase that is everywhere says nothing
                if list.len() < 8 {
                    list.push((r, window[0].1));
                }
            }
        }
        if index.is_empty() {
            return;
        }
        let mut taken: HashSet<(usize, usize)> = HashSet::new();
        // the old and the new text that share a piece now
        let mut pairs: std::collections::BTreeSet<(usize, usize)> = std::collections::BTreeSet::new();
        let news: Vec<usize> = self.fate.stretches.iter().flat_map(|(_, news)| news).copied().collect();
        for k in news {
            let Some(list) = self.origins.get_mut(&k) else { continue };
            let text: Vec<char> = self.after[k].text().chars().collect();
            let new: Vec<(char, usize)> = text.iter().zip(list.iter()).enumerate().filter(|(_, (_, o))| matches!(o, Origin::New(_))).map(|(n, (ch, _))| (*ch, n)).collect();
            for run in stretches(new.into_iter()) {
                let words = words_in(&run);
                let mut w = 0;
                while w + WORDS <= words.len() {
                    let key: Vec<String> = words[w..w + WORDS].iter().map(|x| x.0.clone()).collect();
                    // the longest that goes on from here, and what is the same before it
                    let from = words[w].1;
                    let best = index
                        .get(&key)
                        .into_iter()
                        .flatten()
                        .map(|&(r, at)| {
                            let (old, chars) = (runs[r].0, &runs[r].1);
                            let free = |x: usize, y: usize| chars[x].0 == run[y].0 && !taken.contains(&(old, chars[x].1));
                            let ahead = (0..).take_while(|n| at + n < chars.len() && from + n < run.len() && free(at + n, from + n)).count();
                            let back = (1..).take_while(|n| *n <= at && *n <= from && free(at - n, from - n)).count();
                            (ahead, back, r, at)
                        })
                        .max();
                    let letters = |chars: &[(char, usize)]| chars.iter().filter(|x| x.0.is_alphanumeric()).count();
                    let enough = |b: &(usize, usize, usize, usize)| {
                        let found = letters(&run[from - b.1..from + b.0]);
                        found >= 10 || (found >= 6 && found * 3 >= self.before[runs[b.2].0].text().chars().filter(|c| c.is_alphanumeric()).count() * 2)
                    };
                    let Some((ahead, back, r, at)) = best.filter(enough) else {
                        w += 1;
                        continue;
                    };
                    let old = runs[r].0;
                    for n in 0..ahead + back {
                        let (c, place) = (runs[r].1[at - back + n].1, run[from - back + n].1);
                        list[place] = Origin::Kept(old, c);
                        taken.insert((old, c));
                    }
                    pairs.insert((old, k));
                    while w < words.len() && words[w].1 < from + ahead {
                        w += 1;
                    }
                }
            }
        }
        // what stands between two such pieces and is the same came along with them, however short it is
        for (i, k) in pairs {
            let Some(list) = self.origins.get_mut(&k) else { continue };
            let kept = self.kept.get(&i).unwrap_or(&none);
            let texts = |blocks: &[Block], n: usize| vec![blocks[n].text().chars().collect::<Vec<char>>()];
            let found = keep_diff::origins(&texts(self.before, i), &texts(self.after, k));
            let mut at: Vec<(usize, usize)> = list.iter().enumerate().filter_map(|(n, o)| if let Origin::Kept(b, c) = o { (*b == i).then_some((n, *c)) } else { None }).collect();
            for (n, o) in found[0].iter().enumerate() {
                let Origin::Kept(_, c) = *o else { continue };
                if !matches!(list[n], Origin::New(_)) || kept.contains(&c) || taken.contains(&(i, c)) {
                    continue;
                }
                let place = at.partition_point(|x| x.0 < n);
                let rises = place.checked_sub(1).is_none_or(|x| at[x].1 < c) && at.get(place).is_none_or(|x| x.1 > c);
                if rises {
                    list[n] = Origin::Kept(i, c);
                    taken.insert((i, c));
                    at.insert(place, (n, c));
                }
            }
        }
        for (i, c) in taken {
            self.kept.entry(i).or_default().insert(c);
            self.strayed.insert((i, c));
        }
    }

    /// An equation is one thing with a text. When a part of its text went or something was typed into it, what is left of the text is text and
    /// the equation is gone.
    fn keep_things_whole(&mut self) -> Result<(), Unpatchable> {
        let mut broken: HashSet<(usize, usize)> = HashSet::new();
        for i in self.fate.stretches.iter().flat_map(|(olds, _)| olds).copied().collect::<Vec<_>>() {
            let Some(atoms) = self.source(i)?.map(|s| s.atom.clone()) else { continue };
            let mut c = 0;
            while c < atoms.len() {
                let end = c + atoms[c..].iter().take_while(|a| a.is_some() && **a == atoms[c]).count().max(1);
                if end - c > 1 {
                    broken.extend((c..end).map(|n| (i, n)));
                }
                c = end;
            }
        }
        if broken.is_empty() {
            return Ok(());
        }
        // the comparison may have found a letter of it somewhere else: a place that has all of its text comes first
        let news: Vec<usize> = self.fate.stretches.iter().flat_map(|(_, news)| news).copied().collect();
        let mut things: Vec<(usize, usize)> = broken.iter().copied().filter(|(i, c)| *c == 0 || !self.sources.get(i).is_some_and(|s| s.atom[c - 1] == s.atom[*c])).collect();
        things.sort_unstable();
        for (i, c) in things {
            let Some(source) = self.sources.get(&i) else { continue };
            let length = source.atom[c..].iter().take_while(|a| **a == source.atom[c]).count();
            let text: Vec<char> = self.before[i].text().chars().skip(c).take(length).collect();
            let own = |o: &Origin| matches!(o, Origin::Kept(b, x) if *b == i && (c..c + length).contains(x));
            let place = news.iter().find_map(|&k| {
                let (list, new) = (self.origins.get(&k)?, self.after[k].text().chars().collect::<Vec<char>>());
                let fits = |n: &usize| new[*n..*n + length] == text[..] && list[*n..*n + length].iter().all(|o| own(o) || matches!(o, Origin::New(_)));
                (0..(new.len() + 1).saturating_sub(length)).find(fits).map(|n| (k, n))
            });
            let Some((k, n)) = place else { continue };
            for list in self.origins.values_mut() {
                for o in list.iter_mut().filter(|o| own(o)) {
                    *o = Origin::New(None);
                }
            }
            if let Some(list) = self.origins.get_mut(&k) {
                for x in 0..length {
                    list[n + x] = Origin::Kept(i, c + x);
                }
            }
            self.kept.entry(i).or_default().extend(c..c + length);
        }
        // whole is: every character of it, one behind the other, in one paragraph
        for list in self.origins.values() {
            for (n, o) in list.iter().enumerate() {
                let Origin::Kept(i, c) = *o else { continue };
                if !broken.contains(&(i, c)) {
                    continue;
                }
                let Some(atoms) = self.sources.get(&i).map(|s| &s.atom) else { continue };
                if c > 0 && atoms[c - 1] == atoms[c] {
                    continue;
                }
                let length = atoms[c..].iter().take_while(|a| **a == atoms[c]).count();
                if (0..length).all(|x| list.get(n + x) == Some(&Origin::Kept(i, c + x))) {
                    for x in 0..length {
                        broken.remove(&(i, c + x));
                    }
                }
            }
        }
        for list in self.origins.values_mut() {
            for o in list.iter_mut() {
                match *o {
                    Origin::Kept(i, c) if broken.contains(&(i, c)) => *o = Origin::New(None),
                    Origin::New(Some(at)) if broken.contains(&at) => *o = Origin::New(None),
                    _ => {}
                }
            }
        }
        for (i, c) in broken {
            if let Some(kept) = self.kept.get_mut(&i) {
                kept.remove(&c);
            }
            self.strayed.remove(&(i, c));
        }
        Ok(())
    }

    /// Whether the paragraph of `members` has something of the element `u` that stands where it stood.
    fn stands(&self, unit: Option<usize>, members: &[usize], u: usize) -> bool {
        !members.iter().any(|&k| self.moved[k])
            && (unit == Some(u)
                || members.iter().filter_map(|k| self.origins.get(k)).flatten().any(|o| matches!(o, Origin::Kept(i, c) if self.map.slots[*i].is_some_and(|s| s.unit == u) && !self.strayed.contains(&(*i, *c)))))
    }

    /// The elements that are written as they are: every block of them stands in the new document as it was, one after the other. By the new
    /// block that is their first.
    fn untouched(&mut self) -> Result<HashMap<usize, usize>, Unpatchable> {
        let mut at: HashMap<usize, usize> = HashMap::new();
        for (k, same) in self.fate.same.iter().enumerate() {
            if let Some(i) = same {
                at.insert(*i, k);
            }
        }
        let mut raw = HashMap::new();
        for u in 0..self.flow.units.len() {
            let blocks = &self.map.units[u];
            let Some(first) = blocks.first().and_then(|b| at.get(b)).copied() else { continue };
            if !blocks.iter().enumerate().all(|(n, b)| at.get(b) == Some(&(first + n))) {
                continue;
            }
            let moved = self.moved[first];
            if moved && self.flow.units[u].is_paragraph() && self.stays_behind(u)?.is_some() {
                continue;
            }
            raw.insert(first, u);
        }
        Ok(raw)
    }

    /// What of the element `u` holds on to its place: ends of fields and ranges that begin elsewhere, the end of a section. `None` when
    /// there is nothing.
    fn stays_behind(&mut self, u: usize) -> Result<Option<Vec<usize>>, Unpatchable> {
        let para = self.para(u)?;
        let section = has_child(&children_of(para.ppr.unwrap_or_default())?, "sectPr");
        let atoms = loose_ends(para);
        Ok((section || !atoms.is_empty()).then_some(atoms))
    }

    /// The new blocks as the paragraphs and tables they are written as.
    fn groups(&mut self, raw: &HashMap<usize, usize>) -> Vec<Group> {
        let mut out: Vec<Group> = Vec::new();
        let mut last_anchor: Option<usize> = None;
        let mut k = 0;
        while k < self.after.len() {
            let moved = self.moved[k];
            let mut push = |what: Out, unit: Option<usize>| {
                let anchor = unit.filter(|u| !moved && last_anchor.is_none_or(|l| *u > l));
                if anchor.is_some() {
                    last_anchor = anchor;
                }
                out.push(Group { out: what, anchor });
            };
            if let Some(&u) = raw.get(&k) {
                push(Out::Raw(u), Some(u));
                k += self.map.units[u].len().max(1);
                continue;
            }
            let i = self.primary[k];
            let slot = i.and_then(|i| self.map.slots[i]);
            let text = is_text_kind(&self.after[k].kind);
            match (slot, &self.after[k].kind) {
                (None, _) if self.fate.same[k].is_some() => push(Out::Nothing, None),
                (None, _) if text => push(Out::Para(None, vec![k]), None),
                (None, _) => push(Out::Fresh(k), None),
                (Some(s), Kind::Table(_)) if s.part == Part::Table => push(Out::Table(s.unit, k), Some(s.unit)),
                // the piece of another document is written out: its text is text of this one now
                (Some(s), _) if s.part == Part::Chunk && text => push(Out::Para(None, vec![k]), Some(s.unit)),
                (Some(s), _) if s.part == Part::Chunk => push(Out::Fresh(k), Some(s.unit)),
                (Some(s), _) if self.flow.units[s.unit].table => push(Out::Fresh(k), None),
                (Some(s), _) => {
                    // two stretches with a column break between them are two blocks of one paragraph
                    let columns: HashSet<usize> = self.para(s.unit).map(|p| p.segments().iter().enumerate().filter(|(_, x)| matches!(x.brk, Some((_, false)))).map(|(n, _)| n).collect()).unwrap_or_default();
                    let mut members = vec![k];
                    let place = |i: usize| self.map.units[s.unit].iter().position(|&b| b == i);
                    let mut last = (s.part, i.and_then(place).unwrap_or(0));
                    while let Some(next) = members.last().map(|m| m + 1).filter(|&n| n < self.after.len()) {
                        let Some(j) = self.primary[next] else { break };
                        let Some(other) = self.map.slots[j].filter(|o| o.unit == s.unit) else { break };
                        let at = place(j).unwrap_or(0);
                        // and only while both are what they were: a paragraph has one style
                        let as_before = |k: usize| self.primary[k].is_some_and(|i| same_kind(&self.before[i], &self.after[k]) && self.before[i].align == self.after[k].align);
                        let one = matches!((last.0, other.part), (Part::Text(a), Part::Text(b)) if b == a + 1 && columns.contains(&a)) && as_before(next - 1) && as_before(next);
                        if at <= last.1 || (last.0.is_text() && other.part.is_text() && !one) || self.moved[next] != moved {
                            break;
                        }
                        // a break before the paragraph is a property of the paragraph with its text
                        if last.0 == Part::Before && !other.part.is_text() {
                            break;
                        }
                        // the reader shows no hard break in a heading or a list item, and no picture in a list item: they stand in a
                        // paragraph before or after it
                        let unshown = |k: usize, brk: Part| is_list(&self.after[k].kind) || (matches!(self.after[k].kind, Kind::Heading(_)) && brk != Part::Before);
                        let cut = match (last.0, other.part) {
                            (brk @ (Part::Before | Part::Break(_)), _) if other.part.is_text() => unshown(next, brk),
                            (_, brk @ Part::Break(_)) if last.0.is_text() => unshown(next - 1, brk),
                            (_, Part::Picture(_)) if last.0.is_text() => is_list(&self.after[next - 1].kind),
                            _ => false,
                        };
                        if cut {
                            break;
                        }
                        members.push(next);
                        last = (other.part, at);
                    }
                    let count = members.len();
                    if s.part == Part::Before && count == 1 {
                        push(Out::Fresh(k), None);
                    } else {
                        push(Out::Para(Some(s.unit), members), Some(s.unit));
                    }
                    k += count;
                    continue;
                }
            }
            k += 1;
        }
        out
    }

    /// Decides for everything that is no text where it goes.
    fn find_pins(&mut self, groups: &[Group]) -> Result<(), Unpatchable> {
        // the group of every new block, and the first group each element is in
        let mut group_of: HashMap<usize, usize> = HashMap::new();
        let mut home: HashMap<usize, usize> = HashMap::new();
        let mut still: HashSet<usize> = HashSet::new();
        for (g, group) in groups.iter().enumerate() {
            let Out::Para(unit, members) = &group.out else { continue };
            for &k in members {
                group_of.insert(k, g);
            }
            let mut units: Vec<usize> = unit.iter().copied().collect();
            for &k in members {
                for o in self.origins.get(&k).into_iter().flatten() {
                    if let Origin::Kept(i, _) = o {
                        units.extend(self.map.slots[*i].map(|s| s.unit));
                    }
                }
            }
            units.dedup();
            for u in units {
                home.entry(u).or_insert(g);
                // a paragraph that was joined to another leaves the ends of fields and ranges of other paragraphs where it was
                if *unit == Some(u) && self.stands(*unit, members, u) {
                    still.insert(u);
                }
            }
        }
        let raw: HashSet<usize> = groups.iter().filter_map(|g| if let Out::Raw(u) = g.out { Some(u) } else { None }).collect();
        for u in 0..self.flow.units.len() {
            if !self.flow.units[u].is_paragraph() || raw.contains(&u) || self.map.units[u].is_empty() {
                continue;
            }
            let Some(&g) = home.get(&u) else { continue };
            self.pin_unit(u, g, groups, &group_of, still.contains(&u))?;
        }
        Ok(())
    }

    /// The atoms of the element `u` that are no text, by the character they stand at. `g` is the first group with anything of the element.
    fn pin_unit(&mut self, u: usize, g: usize, groups: &[Group], group_of: &HashMap<usize, usize>, still: bool) -> Result<(), Unpatchable> {
        let blocks = self.map.units[u].clone();
        // the text blocks of the element with their stretches, and what each character became
        let mut texts: Vec<(usize, Segment, HashMap<usize, usize>)> = Vec::new();
        for &i in &blocks {
            if let Some(source) = self.source(i)? {
                let mut at: HashMap<usize, usize> = HashMap::new();
                for (c, atom) in source.atom.iter().enumerate() {
                    if let Some(a) = atom {
                        at.insert(*a, c);
                    }
                }
                texts.push((i, source.segment.clone(), at));
            }
        }
        let kept = std::mem::take(&mut self.kept);
        let none = HashSet::new();
        let kept_of = |i: usize| kept.get(&i).unwrap_or(&none);
        let para = self.para(u)?.clone();
        // fields whose text went
        let is_gone = |atom: usize| texts.iter().any(|(i, _, at)| at.iter().any(|(a, c)| *a == atom && !kept_of(*i).contains(c)));
        let is_shown = |atom: usize| texts.iter().any(|(_, _, at)| at.contains_key(&atom));
        let mut gone: HashSet<usize> = HashSet::new();
        for (from, to) in para.fields().0 {
            let shown: Vec<usize> = (from..=to).filter(|&a| is_shown(a)).collect();
            if !shown.is_empty() && shown.iter().all(|&a| is_gone(a)) {
                gone.extend((from..=to).filter(|&a| matches!(para.atoms[a].what, What::Field(..))));
            }
        }
        // typed text in a field that is worked out again would be replaced: the text stays, the field goes
        for (from, to) in para.fields().0 {
            if !wml::is_typed_field(&para.instruction(from, to)) && self.is_typed_into(u, &texts, from, to) {
                gone.extend((from..=to).filter(|&a| matches!(para.atoms[a].what, What::Field(..))));
            }
        }
        // a control that lost a part of its text
        for (a, atom) in para.atoms.iter().enumerate() {
            let mut at = atom.wrap.filter(|_| is_shown(a) && is_gone(a));
            while let Some(w) = at {
                self.touched.insert((u, w));
                at = para.wraps[w].parent;
            }
        }
        // where the characters that stayed went, in the order of the file
        let mut path: Vec<(usize, (usize, usize))> = texts.iter().flat_map(|(i, _, at)| at.iter().filter_map(|(a, c)| self.goes.get(&(*i, *c)).map(|g| (*a, *g)))).collect();
        path.sort_unstable();
        // a field whose text was torn apart and put together in another order is no field any more
        for (from, to) in para.fields().0 {
            let inside: Vec<(usize, usize)> = path.iter().filter(|(a, _)| (from..=to).contains(a)).map(|(_, g)| *g).collect();
            if inside.windows(2).any(|w| w[1] < w[0]) {
                gone.extend((from..=to).filter(|&a| matches!(para.atoms[a].what, What::Field(..))));
            }
        }
        // a range whose end would come before its start ends where it starts
        let mut turned: HashMap<usize, usize> = HashMap::new();
        for (a, atom) in para.atoms.iter().enumerate() {
            let What::Range { kind, id, start: true, .. } = &atom.what else { continue };
            let end = para.atoms.iter().position(|x| matches!(&x.what, What::Range { kind: k, id: i, start: false, .. } if k == kind && i == id));
            let Some(end) = end else { continue };
            let first = path.iter().find(|(x, _)| *x > a).map(|(_, g)| *g);
            let last = path.iter().rev().find(|(x, _)| *x < end).map(|(_, g)| *g);
            if end < a || matches!((first, last), (Some(f), Some(l)) if f > l) && path.iter().any(|(x, _)| (a..end).contains(x)) {
                turned.insert(a, end);
            }
        }
        let turned_ends: HashSet<usize> = turned.values().copied().collect();
        // a field that is a link and lost its link on a part of its text is no field any more
        for (from, to) in para.fields().0 {
            let is_link = para.atoms[from..=to].iter().any(|a| matches!(&a.what, What::Field(FieldPart::Instr, x) if x.to_ascii_uppercase().contains("HYPERLINK")));
            if is_link && self.unlinked(u, &texts, from, to) {
                gone.extend((from..=to).filter(|&a| matches!(para.atoms[a].what, What::Field(..))));
            }
        }
        // pictures that are shown as blocks: written where their block is
        let mut pictures: HashMap<usize, Option<usize>> = HashMap::new();
        let mut breaks: HashSet<usize> = HashSet::new();
        let segments = para.segments();
        for &i in &blocks {
            let new = self.others.get(&i).copied();
            match self.map.slots[i].map(|s| s.part) {
                Some(Part::Picture(atom)) => {
                    pictures.insert(atom, new);
                }
                Some(Part::Break(n)) => {
                    if let Some((atom, _)) = segments.get(n).and_then(|s| s.brk) {
                        breaks.insert(atom);
                    }
                }
                _ => {}
            }
        }
        let behind: HashSet<usize> = if still { HashSet::new() } else { loose_ends(&para).into_iter().collect() };
        for (a, atom) in para.atoms.iter().enumerate() {
            if gone.contains(&a) || breaks.contains(&a) {
                continue;
            }
            if behind.contains(&a) {
                self.stay.insert((u, a));
                continue;
            }
            // a break belongs to the stretch before it
            let text = texts.iter().find(|(_, s, _)| (s.range.0..s.range.1).contains(&a) || s.brk.is_some_and(|b| b.0 == a));
            // a picture of a block stays in the line when its block still follows the text
            if let Some(new) = pictures.get(&a) {
                let in_line = new.is_some_and(|k| group_of.get(&k).is_some_and(|gk| text.is_some_and(|(i, ..)| self.holds_text(*i, &groups[*gk]))));
                if !in_line {
                    continue;
                }
                self.in_line.insert((u, a));
            }
            let Some((i, segment, at)) = text else {
                // the stretch is not shown (it is empty): what stands in it goes to the first paragraph of the element
                if !matches!(atom.what, What::Char(_)) || !is_blank(&atom.what) {
                    self.pins.home.entry(g).or_default().push((u, a));
                }
                continue;
            };
            if at.contains_key(&a) {
                continue;
            }
            if turned_ends.contains(&a) {
                continue;
            }
            // the characters before and behind it that stayed
            let behind_char = (segment.range.0..a).rev().find_map(|b| at.get(&b).copied());
            let list = kept_of(*i);
            let near = |b: usize| at.get(&b).copied().filter(|c| list.contains(c));
            let before = (segment.range.0..a).rev().find_map(near);
            let after = (a + 1..segment.range.1).find_map(near);
            let goes = |c: usize| self.goes.get(&(*i, c)).copied();
            // where the text was cut, what begins here goes with the text behind it
            let cut = matches!((before.and_then(goes), after.and_then(goes)), (Some((k, n)), Some(next)) if next != (k, n + 1));
            let begins = |x: usize| matches!(para.atoms[x].what, What::Field(FieldPart::Begin | FieldPart::Instr | FieldPart::Separate, _) | What::Range { start: true, .. });
            let to_next = cut && (a..segment.range.1).take_while(|x| near(*x).is_none()).all(|x| begins(x) || at.contains_key(&x));
            let mut own = vec![a];
            own.extend(turned.get(&a));
            for x in own {
                if let (Some(c), false) = (before, to_next) {
                    self.pins.after.entry((*i, c)).or_default().push((u, x, Some(c) == behind_char));
                } else if let Some(c) = after {
                    self.pins.before.entry((*i, c)).or_default().push((u, x));
                } else if let Some(k) = self.heirs.get(i).copied() {
                    self.pins.lead.entry(k).or_default().push((u, x, behind_char.is_none()));
                } else if goes_with_text(&para, x) {
                    // the text is gone and the note with it
                } else {
                    self.pins.home.entry(g).or_default().push((u, x));
                }
            }
        }
        self.gone.extend(gone.into_iter().map(|a| (u, a)));
        self.kept = kept;
        Ok(())
    }

    /// Whether the paragraph of the group has text of the old block `i`.
    fn holds_text(&self, i: usize, group: &Group) -> bool {
        let Out::Para(_, members) = &group.out else { return false };
        members.iter().any(|&k| is_text_kind(&self.after[k].kind) && (self.primary[k] == Some(i) || self.origins.get(&k).is_some_and(|list| list.iter().any(|o| matches!(o, Origin::Kept(b, _) if *b == i)))))
    }

    /// Whether text was typed between or over the characters of the atoms `from` to `to`.
    fn is_typed_into(&self, u: usize, texts: &[(usize, Segment, HashMap<usize, usize>)], from: usize, to: usize) -> bool {
        let inside: HashSet<(usize, usize)> = texts.iter().flat_map(|(i, _, at)| at.iter().filter(|(a, _)| (from..=to).contains(a)).map(|(_, c)| (*i, *c))).collect();
        self.news_of.get(&u).into_iter().flatten().filter_map(|k| self.origins.get(k)).any(|list| {
            let mut before: Option<(usize, usize)> = None;
            let mut typed = false;
            for o in list {
                match o {
                    Origin::New(Some(over)) if inside.contains(over) => return true,
                    Origin::New(_) => typed = true,
                    Origin::Kept(i, c) => {
                        if typed && inside.contains(&(*i, *c)) && before.is_some_and(|b| inside.contains(&b)) {
                            return true;
                        }
                        typed = false;
                        before = Some((*i, *c));
                    }
                }
            }
            false
        })
    }

    /// Whether a character between the atoms `from` and `to` stayed and has another link now.
    fn unlinked(&self, u: usize, texts: &[(usize, Segment, HashMap<usize, usize>)], from: usize, to: usize) -> bool {
        let inside: HashMap<(usize, usize), ()> = texts.iter().flat_map(|(i, _, at)| at.iter().filter(|(a, _)| (from..=to).contains(a)).map(|(_, c)| ((*i, *c), ()))).collect();
        self.news_of.get(&u).into_iter().flatten().filter_map(|k| self.origins.get(k).map(|list| (k, list))).any(|(k, list)| {
            let looks = looks_of(&self.after[*k].runs);
            list.iter().enumerate().any(|(n, o)| match o {
                Origin::Kept(i, c) if inside.contains_key(&(*i, *c)) => {
                    let old = self.sources.get(i).and_then(|s| s.look.get(*c)).and_then(|&r| self.before[*i].runs.get(r));
                    let new = looks.get(n).and_then(|&r| self.after[*k].runs.get(r));
                    old.map(|r| &r.link) != new.map(|r| &r.link)
                }
                _ => false,
            })
        })
    }

    // ---- lists ----

    /// The number of the list each new block is in, as far as its element says so.
    fn find_lists(&mut self) -> Result<(), Unpatchable> {
        for k in 0..self.after.len() {
            if !is_list(&self.after[k].kind) {
                continue;
            }
            let Some(i) = self.primary[k].filter(|&i| is_list(&self.before[i].kind)) else { continue };
            // an item that became another kind of item leaves its list
            if std::mem::discriminant(&self.before[i].kind) == std::mem::discriminant(&self.after[k].kind) {
                self.lists[k] = self.list_of(i)?;
            }
        }
        Ok(())
    }

    /// The number of the list the old block `i` is in, when its paragraph says it.
    fn list_of(&mut self, i: usize) -> Result<Option<String>, Unpatchable> {
        let Some(slot) = self.map.slots[i].filter(|s| s.part.is_text()) else { return Ok(None) };
        let para = self.para(slot.unit)?;
        let children = children_of(para.ppr.unwrap_or_default())?;
        let Some((_, num)) = children.into_iter().find(|(n, _)| n == "numPr") else { return Ok(None) };
        Ok(children_of(&num)?.into_iter().find(|(n, _)| n == "numId").and_then(|(_, x)| wml::attr_in(&x, "val")))
    }

    /// The nearest old block of the same kind, whose paragraph a new one is made like.
    fn like(&mut self, k: usize) -> Result<Option<usize>, Unpatchable> {
        let block = &self.after[k];
        let near = (0..k).rev().find_map(|n| self.primary[n]).or_else(|| (k + 1..self.after.len()).find_map(|n| self.primary[n])).unwrap_or(0);
        let key = (format!("{:?}|{}", block.kind, block.quote_depth), near);
        if let Some(known) = self.known_like.get(&key) {
            return Ok(*known);
        }
        let fits = |i: &usize| {
            let b = &self.before[*i];
            self.map.slots[*i].is_some_and(|s| s.part.is_text()) && b.quote_depth == block.quote_depth && (b.kind == block.kind || (is_list(&b.kind) && std::mem::discriminant(&b.kind) == std::mem::discriminant(&block.kind)))
        };
        let mut all: Vec<usize> = (0..self.before.len()).filter(fits).collect();
        // an item of the same depth before one of another
        if all.iter().any(|&i| self.before[i].kind == block.kind) {
            all.retain(|&i| self.before[i].kind == block.kind);
        }
        if block.kind == Kind::Paragraph && all.len() > 1 {
            // like most paragraphs of the document, not like the caption or the note that happens to be next
            let mut count: Vec<(String, usize)> = Vec::new();
            let mut styles: Vec<String> = Vec::new();
            // a book is not counted to its end
            all.sort_by_key(|&i| i.abs_diff(near));
            all.truncate(200);
            for &i in &all {
                let style = match self.map.slots[i] {
                    Some(slot) => {
                        let mut ppr = children_of(self.para(slot.unit)?.ppr.unwrap_or_default())?;
                        ppr.retain(|(n, _)| !matches!(n.as_str(), "sectPr" | "pageBreakBefore" | "framePr" | "pPrChange" | "rPr" | "cnfStyle"));
                        ppr.into_iter().map(|(_, x)| x).collect::<String>()
                    }
                    None => String::new(),
                };
                match count.iter_mut().find(|(s, _)| *s == style) {
                    Some((_, n)) => *n += 1,
                    None => count.push((style.clone(), 1)),
                }
                styles.push(style);
            }
            let most = count.iter().rev().max_by_key(|(_, n)| *n).map(|(s, _)| s.clone()).unwrap_or_default();
            all = all.into_iter().zip(styles).filter(|(_, s)| *s == most).map(|(i, _)| i).collect();
        }
        let found = all.into_iter().min_by_key(|&i| i.abs_diff(near));
        self.known_like.insert(key, found);
        Ok(found)
    }

    // ---- the properties of paragraphs ----

    /// The properties of the paragraph that is the new block `k`. `unit`: the element it is made from. `first`: it is the first one made
    /// from it. `section`: the end of a section that stays with it.
    fn ppr(&mut self, k: usize, unit: Option<usize>, first: bool, section: Option<String>, before_gone: bool) -> Result<String, Unpatchable> {
        let prefix = self.flow.prefix.clone();
        let block = &self.after[k];
        let old = self.primary[k].filter(|&i| is_text_kind(&self.before[i].kind));
        // the paragraph the properties come from, and the block it was
        let (mut children, was): (Children, Option<&'x Block>) = match (unit, old) {
            (Some(u), Some(i)) if self.map.slots[i].is_some_and(|s| s.unit == u) => (children_of(self.para(u)?.ppr.unwrap_or_default())?, Some(&self.before[i])),
            _ => match self.like(k)? {
                Some(i) => {
                    let u = self.map.slots[i].map_or(0, |s| s.unit);
                    let mut c = children_of(self.para(u)?.ppr.unwrap_or_default())?;
                    c.retain(|(n, _)| !matches!(n.as_str(), "framePr" | "pageBreakBefore" | "cnfStyle"));
                    (c, Some(&self.before[i]))
                }
                None => (Vec::new(), None),
            },
        };
        let own = unit.is_some() && old.is_some();
        children.retain(|(n, _)| n != "sectPr");
        if !own || !first {
            children.retain(|(n, _)| !matches!(n.as_str(), "pPrChange" | "pageBreakBefore"));
            clean_mark(&mut children, &prefix)?;
        }
        if before_gone && first {
            put(&mut children, &PPR_ORDER, &["pageBreakBefore"], "pageBreakBefore", format!("<{prefix}pageBreakBefore {prefix}val=\"0\"/>"));
        }
        let plain = Block::new(Kind::Paragraph, Vec::new());
        let was = was.unwrap_or(&plain);
        if !same_kind(was, block) {
            self.restyle(&mut children, was, k)?;
        } else if !own && is_list(&block.kind) {
            self.join_list(&mut children, k)?;
        }
        if was.align != block.align {
            let jc = match block.align {
                Align::Left => "left",
                Align::Center => "center",
                Align::Right => "right",
                Align::Justify => "both",
            };
            put(&mut children, &PPR_ORDER, &["jc"], "jc", format!("<{prefix}jc {prefix}val=\"{jc}\"/>"));
        }
        if let Some(section) = section {
            put(&mut children, &PPR_ORDER, &["sectPr"], "sectPr", section);
        }
        Ok(element_of(&prefix, "pPr", &children))
    }

    /// The list a new item goes into: the one before it, the one after it, or a new one that looks like the others.
    fn join_list(&mut self, children: &mut Children, k: usize) -> Result<(), Unpatchable> {
        let prefix = self.flow.prefix.clone();
        let kind = self.after[k].kind.clone();
        let same = |job: &Self, n: usize| std::mem::discriminant(&job.after[n].kind) == std::mem::discriminant(&kind) && job.after[n].kind != Kind::Paragraph;
        let mut number = None;
        if matches!(kind, Kind::Bullet(_) | Kind::Numbered(_)) {
            // the neighbours, over items of other depths and kinds
            let mut n = k;
            while number.is_none() && n > 0 && is_list(&self.after[n - 1].kind) {
                n -= 1;
                number = if same(self, n) { self.lists[n].clone() } else { None };
            }
            n = k + 1;
            while number.is_none() && n < self.after.len() && is_list(&self.after[n].kind) {
                number = if same(self, n) { self.lists[n].clone() } else { None };
                n += 1;
            }
        }
        let given = children.iter().find(|(n, _)| n == "numPr").and_then(|(_, x)| children_of(x).ok()).and_then(|c| c.into_iter().find(|(n, _)| n == "numId")).and_then(|(_, x)| wml::attr_in(&x, "val"));
        let number = match (number, &kind) {
            (Some(n), _) => n,
            (None, Kind::Numbered(_)) => match given.as_deref().and_then(|g| self.parts.list_like(g)) {
                Some(n) => n.to_string(),
                None if has_child(children, "pStyle") && given.is_none() && self.like(k)?.is_some() => {
                    // the style of the paragraph numbers it
                    return Ok(());
                }
                None => self.parts.new_list(ListKind::Numbered).to_string(),
            },
            (None, Kind::Bullet(_)) => match given {
                Some(g) => g,
                None if has_child(children, "pStyle") && self.like(k)?.is_some() => return Ok(()),
                None => self.parts.new_list(ListKind::Bullet).to_string(),
            },
            (None, Kind::Check { checked, .. }) => self.parts.new_list(if *checked { ListKind::Done } else { ListKind::Open }).to_string(),
            _ => return Ok(()),
        };
        let level = level_of(&kind).min(8);
        put(children, &PPR_ORDER, &["numPr"], "numPr", format!("<{prefix}numPr><{prefix}ilvl {prefix}val=\"{level}\"/><{prefix}numId {prefix}val=\"{}\"/></{prefix}numPr>", quoted(&number)));
        self.lists[k] = Some(number);
        Ok(())
    }

    /// The paragraph was the block `was` and is another kind now: its style, its list and its indent change, the rest of its properties stays.
    fn restyle(&mut self, children: &mut Children, was: &Block, k: usize) -> Result<(), Unpatchable> {
        let prefix = self.flow.prefix.clone();
        let block = &self.after[k];
        // deeper or higher in the same list
        if is_list(&block.kind) && std::mem::discriminant(&was.kind) == std::mem::discriminant(&block.kind) && !matches!(block.kind, Kind::Check { .. }) {
            if let Some((_, num)) = children.iter().find(|(n, _)| n == "numPr").cloned() {
                let inner = children_of(&num)?;
                let value = |name: &str| inner.iter().find(|(n, _)| n == name).and_then(|(_, x)| wml::attr_in(x, "val"));
                if let Some(id) = value("numId") {
                    let depth = value("ilvl").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0) + i32::from(level_of(&block.kind)) - i32::from(level_of(&was.kind));
                    put(children, &PPR_ORDER, &["numPr"], "numPr", format!("<{prefix}numPr><{prefix}ilvl {prefix}val=\"{}\"/><{prefix}numId {prefix}val=\"{}\"/></{prefix}numPr>", depth.clamp(0, 8), quoted(&id)));
                    // the depth gives the indent
                    children.retain(|(n, _)| n != "ind");
                    self.lists[k] = Some(id);
                    return Ok(());
                }
            }
        }
        let indented = |b: &Block| is_list(&b.kind) || b.quote_depth > 0;
        children.retain(|(n, _)| !matches!(n.as_str(), "pStyle" | "numPr" | "outlineLvl"));
        if indented(was) || indented(block) {
            children.retain(|(n, _)| !matches!(n.as_str(), "ind" | "contextualSpacing"));
        }
        if let Some(like) = self.like(k)? {
            let u = self.map.slots[like].map_or(0, |s| s.unit);
            let theirs = children_of(self.para(u)?.ppr.unwrap_or_default())?;
            for (name, xml) in theirs {
                let wanted = matches!(name.as_str(), "pStyle" | "numPr" | "outlineLvl") || (indented(block) && matches!(name.as_str(), "ind" | "contextualSpacing"));
                if wanted {
                    put(children, &PPR_ORDER, &[name.as_str()], &name, xml);
                }
            }
            if is_list(&block.kind) {
                if self.before[like].kind != block.kind {
                    children.retain(|(n, _)| n != "ind");
                }
                self.join_list(children, k)?;
            }
            return Ok(());
        }
        let need = match block.kind {
            Kind::Heading(n) => Some(Need::Heading(n.clamp(1, 6))),
            Kind::Code => Some(Need::Code),
            _ if is_list(&block.kind) => Some(Need::List),
            _ if block.quote_depth > 0 => Some(Need::Quote),
            _ => None,
        };
        if let Some(need) = need {
            let id = self.parts.style(need);
            put(children, &PPR_ORDER, &["pStyle"], "pStyle", format!("<{prefix}pStyle {prefix}val=\"{}\"/>", quoted(&id)));
        }
        if block.quote_depth > 0 {
            put(children, &PPR_ORDER, &["ind"], "ind", format!("<{prefix}ind {prefix}left=\"{}\"/>", 720 * u32::from(block.quote_depth.min(8))));
        }
        if is_list(&block.kind) {
            self.join_list(children, k)?;
        }
        Ok(())
    }

    // ---- the properties of runs ----

    /// The properties of a run that looks like `want`, made from the properties `base` of a run that looked like `had`.
    fn rpr(&mut self, base: &str, had: &Run, want: &Run) -> Result<String, Unpatchable> {
        if had.same_look(want) {
            return Ok(base.to_string());
        }
        let p = self.flow.prefix.clone();
        let mut c = children_of(base)?;
        let mut had = had.clone();
        if want.link.is_none() && had.link.is_some() {
            // the look of a link goes with the link
            let style = c.iter().find(|(n, _)| n == "rStyle").and_then(|(_, x)| wml::attr_in(x, "val"));
            if style.is_some_and(|s| self.parts.is_link_style(&s)) {
                c.retain(|(n, _)| n != "rStyle");
                if !has_child(&c, "color") {
                    had.color = None;
                }
                if !has_child(&c, "u") {
                    had.underline = false;
                }
            }
        } else if want.link.is_some() && had.link.is_none() && !has_child(&c, "rStyle") {
            let id = self.parts.style(Need::Link);
            put(&mut c, &RPR_ORDER, &["rStyle"], "rStyle", format!("<{p}rStyle {p}val=\"{}\"/>", quoted(&id)));
        }
        let mut set = |names: &[&str], xml: Option<String>| match xml {
            Some(xml) => put(&mut c, &RPR_ORDER, names, names[0], xml),
            None => c.retain(|(n, _)| !names.contains(&n.as_str())),
        };
        for (names, now, was) in [(["b", "bCs"], want.bold, had.bold), (["i", "iCs"], want.italic, had.italic)] {
            if now != was {
                // off is said: a style may give the format
                let value = if now { String::new() } else { format!(" {p}val=\"0\"") };
                set(&names, None);
                set(&names[..1], Some(format!("<{p}{}{value}/>", names[0])));
                set(&names[1..], Some(format!("<{p}{}{value}/>", names[1])));
            }
        }
        if want.strike != had.strike {
            set(&["strike", "dstrike"], Some(if want.strike { format!("<{p}strike/>") } else { format!("<{p}strike {p}val=\"0\"/>") }));
        }
        if want.underline != had.underline {
            set(&["u"], Some(format!("<{p}u {p}val=\"{}\"/>", if want.underline { "single" } else { "none" })));
        }
        if want.color != had.color {
            set(&["color"], Some(format!("<{p}color {p}val=\"{}\"/>", want.color.map_or_else(|| "auto".to_string(), hex))));
        }
        if want.half_points != had.half_points {
            let size = |name: &str| (want.half_points > 0).then(|| format!("<{p}{name} {p}val=\"{}\"/>", want.half_points));
            set(&["sz"], size("sz"));
            set(&["szCs"], size("szCs"));
        }
        if want.family != had.family || want.code != had.code {
            let family = want.family.clone().filter(|f| !f.is_empty()).or_else(|| want.code.then(|| "Consolas".to_string()));
            set(&["rFonts"], family.map(|f| format!("<{p}rFonts {p}ascii=\"{0}\" {p}hAnsi=\"{0}\" {p}cs=\"{0}\"/>", quoted(&f))));
        }
        if want.highlight != had.highlight {
            set(&["highlight"], None);
            set(&["shd"], want.highlight.map(|h| format!("<{p}shd {p}val=\"clear\" {p}color=\"auto\" {p}fill=\"{}\"/>", hex(h))));
        }
        Ok(element_of(&p, "rPr", &c))
    }

    // ---- pieces ----

    fn chain(&self, u: usize, wrap: Option<usize>) -> Vec<Around> {
        let Some(para) = self.paras.get(&u) else { return Vec::new() };
        let mut out = Vec::new();
        let mut at = wrap;
        while let Some(w) = at {
            out.push(Around::Old(u, w));
            at = para.wraps[w].parent;
        }
        out.reverse();
        out
    }

    fn is_link(&self, around: &Around) -> bool {
        match around {
            Around::Link(_) => true,
            Around::Old(u, w) => self.paras.get(u).is_some_and(|p| p.wraps[*w].kind == WrapKind::Link),
        }
    }

    /// The wrappers with the link taken off and `link` put on.
    fn relinked(&self, chain: Vec<Around>, link: Option<&str>) -> Vec<Around> {
        let mut out: Vec<Around> = chain.into_iter().filter(|a| !self.is_link(a)).collect();
        if let Some(link) = link {
            // around insertions, inside controls and fields
            let at = out.iter().rposition(|a| matches!(a, Around::Old(u, w) if self.paras.get(u).is_some_and(|p| matches!(p.wraps[*w].kind, WrapKind::Control | WrapKind::Field)))).map_or(0, |i| i + 1);
            out.insert(at, Around::Link(link.to_string()));
        }
        out
    }

    /// An atom at its new place, in the run and the wrappers it had.
    fn atom_item(&self, u: usize, a: usize) -> Option<Item> {
        let para = self.paras.get(&u)?;
        let Atom { what, run, wrap } = &para.atoms[a];
        let body = match what {
            What::Char(c) => Body::Char(*c),
            What::Keeper => Body::Keeper,
            What::Fixed { xml, .. } | What::Break { xml, .. } | What::Drawing { xml, .. } | What::Range { xml, .. } | What::Note { xml, .. } | What::Object { xml } | What::Local { xml } | What::Field(_, xml) => {
                Body::Xml((*xml).to_string())
            }
        };
        let run = run.map_or(InRun::No, |r| InRun::Old(u, r, para.runs[r].rpr.unwrap_or_default().to_string()));
        let brk = matches!(what, What::Break { .. }).then(|| self.map.units[u].iter().filter(|&&i| self.map.slots[i].is_some_and(|s| matches!(s.part, Part::Text(_)))).count() > 1);
        Some(Item { around: self.chain(u, *wrap), run, body, brk })
    }

    /// Whether new text goes before the atom rather than behind it: a field or a range begins there, or the page or column ends.
    fn opens(&self, u: usize, a: usize) -> bool {
        self.paras.get(&u).is_some_and(|p| matches!(p.atoms[a].what, What::Field(FieldPart::Begin, _) | What::Range { start: true, .. } | What::Break { .. }))
    }

    /// Takes the page and column breaks out of the middle of a text the reader cuts at them: Backspace joined what stood before and behind
    /// one. A break the editor never showed goes to the start of the paragraph, and one between two columns goes, as its two texts are one now.
    fn without_breaks(&self, k: usize, items: Vec<Item>) -> Vec<Item> {
        let shows = |i: &Item| matches!(i.body, Body::Char(_));
        let whole = is_list(&self.after[k].kind) || matches!(self.after[k].kind, Kind::Heading(_));
        let (first, last) = (items.iter().position(shows), items.iter().rposition(shows));
        let (Some(first), Some(last)) = (first.filter(|_| !whole), last) else { return items };
        let mut front: Vec<Item> = Vec::new();
        let mut rest: Vec<Item> = Vec::new();
        for (n, item) in items.into_iter().enumerate() {
            match item.brk {
                Some(shown) if (first..last).contains(&n) => {
                    if !shown {
                        front.push(item);
                    }
                }
                _ => rest.push(item),
            }
        }
        front.extend(rest);
        front
    }

    /// The pieces of the new text block `k`.
    fn text_items(&mut self, k: usize) -> Result<Vec<Item>, Unpatchable> {
        let origins = self.origins.get(&k).cloned().unwrap_or_default();
        let chars: Vec<char> = self.after[k].text().chars().collect();
        let looks = looks_of(&self.after[k].runs);
        let mut out: Vec<Item> = Vec::new();
        let mut lead = self.pins.lead.remove(&k).unwrap_or_default();
        lead.retain(|(u, a, _)| !self.gone.contains(&(*u, *a)));
        let late: Vec<(usize, usize)> = lead.iter().filter(|(.., first)| !first).map(|(u, a, _)| (*u, *a)).collect();
        out.extend(lead.iter().filter(|(.., first)| *first).filter_map(|(u, a, _)| self.atom_item(*u, *a)));
        let mut last_atom: Option<(usize, usize)> = None;
        // what waits until the typed text is written
        let mut waiting: Vec<(usize, usize)> = Vec::new();
        let mut n = 0;
        while n < chars.len() {
            match origins.get(n).copied().unwrap_or(Origin::New(None)) {
                Origin::Kept(i, c) => {
                    out.extend(std::mem::take(&mut waiting).into_iter().filter_map(|(u, a)| self.atom_item(u, a)));
                    let first = self.pins.before.remove(&(i, c)).unwrap_or_default();
                    out.extend(first.into_iter().filter_map(|(u, a)| self.atom_item(u, a)));
                    let had = self.source(i)?.map(|s| (s.unit, s.atom.get(c).copied().flatten(), s.look.get(c).copied().unwrap_or(0)));
                    // a character without an atom is one the reader made: it is no text of the file
                    if let Some((u, Some(a), look)) = had {
                        // an equation is written once
                        if last_atom != Some((u, a)) {
                            out.extend(self.kept_item(u, a, (i, look), (k, looks[n]))?);
                        }
                        last_atom = Some((u, a));
                    }
                    let pins = self.pins.after.remove(&(i, c)).unwrap_or_default();
                    let typed = matches!(origins.get(n + 1), Some(Origin::New(_)));
                    // typed text goes behind a footnote mark and the end of a field, and before what begins there
                    let cut = if typed { pins.iter().position(|(u, a, near)| !near || self.opens(*u, *a)).unwrap_or(pins.len()) } else { pins.len() };
                    out.extend(pins[..cut].iter().filter_map(|(u, a, _)| self.atom_item(*u, *a)));
                    waiting.extend(pins[cut..].iter().map(|(u, a, _)| (*u, *a)));
                    n += 1;
                }
                Origin::New(replaced) => {
                    let end = n + origins[n..].iter().take_while(|o| matches!(o, Origin::New(_))).count();
                    // at the very start: behind marks, before a field
                    if n == 0 {
                        if let Some(Origin::Kept(i, c)) = origins.get(end).copied() {
                            let mut first = self.pins.before.remove(&(i, c)).unwrap_or_default();
                            let cut = first.iter().position(|(u, a)| self.paras.get(u).is_some_and(|p| matches!(p.atoms[*a].what, What::Field(FieldPart::Begin, _)))).unwrap_or(first.len());
                            let rest = first.split_off(cut);
                            out.extend(first.into_iter().filter_map(|(u, a)| self.atom_item(u, a)));
                            self.pins.before.insert((i, c), rest);
                        }
                    }
                    let items = self.typed(k, n, end, replaced, &origins, &chars, &looks)?;
                    out.extend(items);
                    n = end;
                }
            }
        }
        out.extend(waiting.into_iter().chain(late).filter_map(|(u, a)| self.atom_item(u, a)));
        Ok(self.without_breaks(k, out))
    }

    /// A character that stayed, in the look it has now.
    fn kept_item(&mut self, u: usize, a: usize, old: (usize, usize), new: (usize, usize)) -> Result<Option<Item>, Unpatchable> {
        let (before, after) = (self.before, self.after);
        let none = Run::default();
        let (old_run, want) = (before[old.0].runs.get(old.1).unwrap_or(&none), &after[new.0].runs[new.1]);
        let Some(mut item) = self.atom_item(u, a) else { return Ok(None) };
        let in_link = item.around.iter().any(|w| self.is_link(w));
        // the link of a field stays with the field, unless the field goes
        let by_field = old_run.link.is_some() && !in_link;
        let field_gone = by_field && self.in_gone_field(u, a);
        if old_run.link != want.link || field_gone {
            item.around = self.relinked(std::mem::take(&mut item.around), want.link.as_deref());
        }
        if !old_run.same_look(want) {
            if let InRun::Old(u, r, rpr) = &item.run {
                let (u, r) = (*u, *r);
                let key = (u, r, old.0, old.1, new.0, new.1);
                let rpr = match self.known_rpr.get(&key) {
                    Some(known) => known.clone(),
                    None => {
                        let made = self.rpr(&rpr.clone(), old_run, want)?;
                        self.known_rpr.insert(key, made.clone());
                        made
                    }
                };
                item.run = InRun::Old(u, r, rpr);
            }
        }
        Ok(Some(item))
    }

    /// Whether the atom stands in a field that goes.
    fn in_gone_field(&self, u: usize, a: usize) -> bool {
        self.paras.get(&u).is_some_and(|p| p.fields().0.iter().any(|(from, to)| (*from..=*to).contains(&a) && self.gone.contains(&(u, *from))))
    }

    /// The text that was typed: the characters `from` to `to` of the new block `k`.
    #[allow(clippy::too_many_arguments)]
    fn typed(&mut self, k: usize, from: usize, to: usize, replaced: Option<(usize, usize)>, origins: &[Origin], chars: &[char], looks: &[usize]) -> Result<Vec<Item>, Unpatchable> {
        let at = |o: Option<&Origin>| if let Some(Origin::Kept(i, c)) = o { Some((*i, *c)) } else { None };
        let left = from.checked_sub(1).and_then(|n| at(origins.get(n)));
        let right = at(origins.get(to));
        let (left, right) = (self.place_of(left)?, self.place_of(right)?);
        let over = self.place_of(replaced)?;
        // the run it is typed in: the one it takes the place of, the one before it, the one after it, one of the paragraph, one of a paragraph like it
        let mut base = over.clone().or_else(|| left.clone()).or_else(|| right.clone());
        if base.is_none() {
            let like = match self.primary[k].filter(|&i| self.map.slots[i].is_some_and(|s| s.part.is_text())) {
                Some(i) => Some(i),
                None => self.like(k)?,
            };
            if let Some(i) = like {
                base = self.main_run(i)?;
            }
        }
        let chain = |job: &Self, p: &Option<Place>| p.as_ref().map(|p| job.chain(p.unit, p.wrap)).unwrap_or_default();
        let around = if over.is_some() {
            chain(self, &over)
        } else {
            let (x, y) = (chain(self, &left), chain(self, &right));
            x.into_iter().zip(y).take_while(|(a, b)| a == b).map(|(a, _)| a).collect()
        };
        for a in &around {
            if let Around::Old(u, w) = a {
                self.touched.insert((*u, *w));
                self.typed_in.insert((*u, *w));
            }
        }
        let mut out = Vec::new();
        let mut made: Option<(usize, Vec<Around>, InRun)> = None;
        for n in from..to {
            if made.as_ref().is_none_or(|m| m.0 != looks[n]) {
                let want = self.after[k].runs[looks[n]].clone();
                let link = want.link.as_deref();
                let near = [&over, &left, &right].into_iter().flatten().find(|p| link.is_some() && p.look.link.as_deref() == link).cloned();
                let wraps = match near {
                    Some(p) if self.chain(p.unit, p.wrap).iter().any(|a| self.is_link(a)) => self.chain(p.unit, p.wrap),
                    // the text of a field that is a link: it is in the field already
                    Some(p) if left.as_ref() == Some(&p) && right.as_ref().is_some_and(|r| r.look.link == p.look.link) && !self.in_gone_field(p.unit, p.atom) => self.chain(p.unit, p.wrap),
                    _ => self.relinked(around.clone(), link),
                };
                let run = match &base {
                    Some(b) => {
                        let rpr = self.rpr(&b.rpr, &b.look, &want)?;
                        // typed in a run and looking like it: a part of the run
                        match b.run.filter(|_| rpr == b.rpr && [&over, &left, &right].into_iter().flatten().any(|p| p == b)) {
                            Some(r) => InRun::Old(b.unit, r, rpr),
                            None => InRun::New(rpr),
                        }
                    }
                    None => InRun::New(self.rpr("", &Run::default(), &want)?),
                };
                made = Some((looks[n], wraps, run));
            }
            let Some((_, wraps, run)) = made.clone() else { continue };
            let p = &self.flow.prefix;
            let body = match chars[n] {
                '\n' => Body::Xml(format!("<{p}br/>")),
                '\t' => Body::Xml(format!("<{p}tab/>")),
                '\r' => continue,
                c => Body::Char(c),
            };
            out.push(Item { around: wraps, run, body, brk: None });
        }
        Ok(out)
    }

    /// The run and the wrappers of an old character.
    fn place_of(&mut self, at: Option<(usize, usize)>) -> Result<Option<Place>, Unpatchable> {
        let Some((i, c)) = at else { return Ok(None) };
        let Some((unit, Some(atom), look)) = self.source(i)?.map(|s| (s.unit, s.atom.get(c).copied().flatten(), s.look.get(c).copied().unwrap_or(0))) else { return Ok(None) };
        let look = Run { text: String::new(), ..self.before[i].runs.get(look).cloned().unwrap_or_default() };
        let Some(para) = self.paras.get(&unit) else { return Ok(None) };
        let Atom { run, wrap, .. } = &para.atoms[atom];
        let rpr = run.and_then(|r| para.runs[r].rpr).unwrap_or_default().to_string();
        Ok(Some(Place { unit, atom, run: *run, wrap: *wrap, rpr, look }))
    }

    /// The run with the most text of the old block `i`, without the links.
    fn main_run(&mut self, i: usize) -> Result<Option<Place>, Unpatchable> {
        let Some(source) = self.source(i)? else { return Ok(None) };
        let (unit, atoms) = (source.unit, source.atom.clone());
        let mut count: HashMap<usize, (usize, usize)> = HashMap::new();
        let looks = source.look.clone();
        if let Some(para) = self.paras.get(&unit) {
            for (c, a) in atoms.iter().enumerate() {
                let linked = looks.get(c).and_then(|&r| self.before[i].runs.get(r)).is_some_and(|r| r.link.is_some());
                if let Some(run) = a.and_then(|a| para.atoms[a].run).filter(|_| !linked) {
                    count.entry(run).or_insert((0, c)).0 += 1;
                }
            }
        }
        let best = count.values().max_by_key(|(n, c)| (*n, std::cmp::Reverse(*c))).map(|(_, c)| *c);
        self.place_of(best.map(|c| (i, c)))
    }

    /// The pieces as the content of a paragraph.
    fn content(&mut self, items: Vec<Item>) -> Result<String, Unpatchable> {
        let p = self.flow.prefix.clone();
        let mut out = String::new();
        let mut stack: Vec<(Around, String)> = Vec::new();
        let mut run: Option<InRun> = None;
        let mut text = String::new();
        // a control and a field are written once: their text elsewhere is text
        let once = |job: &Self, a: &Around| matches!(a, Around::Old(u, w) if job.paras.get(u).is_some_and(|p| matches!(p.wraps[*w].kind, WrapKind::Control | WrapKind::Field)));
        let flush = |out: &mut String, text: &mut String| {
            if !text.is_empty() {
                out.push_str(&format!("<{p}t xml:space=\"preserve\">{}</{p}t>", escape(text)));
                text.clear();
            }
        };
        for item in items {
            if item.body == Body::Keeper {
                let Some(Around::Old(u, w)) = item.around.last() else { continue };
                if self.opened.contains(&(*u, *w)) {
                    continue;
                }
            }
            // typed text in a field that is worked out again would be replaced: the text stays, the field goes
            let gone = |a: &Around| matches!(a, Around::Old(u, w) if self.typed_in.contains(&(*u, *w)) && self.paras.get(u).is_some_and(|p| p.wraps[*w].kind == WrapKind::Field));
            let around: Vec<Around> = item.around.into_iter().filter(|a| !gone(a)).filter(|a| !once(self, a) || stack.iter().any(|(s, _)| s == a) || matches!(a, Around::Old(u, w) if !self.opened.contains(&(*u, *w)))).collect();
            let same = stack.iter().zip(&around).take_while(|((s, _), a)| s == *a).count();
            let new_run = same < stack.len() || same < around.len() || run.as_ref() != Some(&item.run);
            if new_run {
                flush(&mut out, &mut text);
                if run.take().is_some_and(|r| r != InRun::No) {
                    out.push_str(&format!("</{p}r>"));
                }
                while stack.len() > same {
                    if let Some((_, close)) = stack.pop() {
                        out.push_str(&close);
                    }
                }
                for a in &around[same..] {
                    let (open, close) = match a {
                        Around::Old(u, w) => {
                            self.opened.insert((*u, *w));
                            let Some(wrap) = self.paras.get(u).map(|p| &p.wraps[*w]) else { continue };
                            let open = if wrap.kind == WrapKind::Control && self.touched.contains(&(*u, *w)) { wml::unbound(wrap.open) } else { wrap.open.to_string() };
                            (open, wrap.close.to_string())
                        }
                        Around::Link(url) => (format!("<{p}hyperlink {}>", self.parts.link(url, &p, self.root)), format!("</{p}hyperlink>")),
                    };
                    out.push_str(&open);
                    stack.push((a.clone(), close));
                }
                match &item.run {
                    InRun::No => {}
                    InRun::Old(u, r, rpr) => {
                        let open = self.paras.get(u).map_or_else(|| format!("<{p}r>"), |para| wml::opened(para.runs[*r].open));
                        out.push_str(&open);
                        out.push_str(rpr);
                    }
                    InRun::New(rpr) => out.push_str(&format!("<{p}r>{rpr}")),
                }
                run = Some(item.run);
            }
            match item.body {
                Body::Char(c) => text.push(c),
                Body::Xml(xml) => {
                    flush(&mut out, &mut text);
                    out.push_str(&xml);
                }
                // a content control without text still has a place for it
                Body::Keeper => out.push_str(&format!("<{p}r><{p}t></{p}t></{p}r>")),
            }
        }
        flush(&mut out, &mut text);
        if run.is_some_and(|r| r != InRun::No) {
            out.push_str(&format!("</{p}r>"));
        }
        while let Some((_, close)) = stack.pop() {
            out.push_str(&close);
        }
        Ok(out)
    }

    // ---- writing ----

    /// The start tag of a paragraph made from the element `u`: its own once, then a copy without what may be there only once.
    fn start(&mut self, unit: Option<usize>) -> Result<String, Unpatchable> {
        let plain = format!("<{}p>", self.flow.prefix);
        let Some(u) = unit else { return Ok(plain) };
        let open = wml::opened(self.para(u)?.open);
        Ok(if self.started.insert(u) { open } else { wml::without_ids(&open) })
    }

    /// The paragraph of the group `g`.
    fn paragraph(&mut self, g: usize, unit: Option<usize>, members: &[usize], first: bool, section: Option<String>) -> Result<String, Unpatchable> {
        let text = members.iter().copied().find(|&k| is_text_kind(&self.after[k].kind));
        let break_here = members.iter().any(|&k| self.primary[k].and_then(|i| self.map.slots[i]).is_some_and(|s| s.part == Part::Before));
        let had_break = unit.is_some_and(|u| self.map.units[u].iter().any(|&i| self.map.slots[i].is_some_and(|s| s.part == Part::Before)));
        let ppr = match (text, unit) {
            (Some(k), _) => self.ppr(k, unit, first, section, had_break && !break_here)?,
            (None, Some(u)) => {
                let mut children = children_of(self.para(u)?.ppr.unwrap_or_default())?;
                children.retain(|(n, _)| n != "sectPr" && (first || !matches!(n.as_str(), "pPrChange" | "pageBreakBefore")));
                if let Some(section) = section {
                    put(&mut children, &PPR_ORDER, &["sectPr"], "sectPr", section);
                }
                element_of(&self.flow.prefix, "pPr", &children)
            }
            (None, None) => String::new(),
        };
        let mut items: Vec<Item> = Vec::new();
        let home = self.pins.home.remove(&g).unwrap_or_default();
        items.extend(home.into_iter().filter(|at| !self.gone.contains(at)).filter_map(|(u, a)| self.atom_item(u, a)));
        for &k in members {
            if is_text_kind(&self.after[k].kind) {
                items.extend(self.text_items(k)?);
                continue;
            }
            let Some(slot) = self.primary[k].and_then(|i| self.map.slots[i]) else { continue };
            match slot.part {
                Part::Break(n) => {
                    let atom = self.para(slot.unit)?.segments().get(n).and_then(|s| s.brk).map(|(a, _)| a);
                    items.extend(atom.and_then(|a| self.atom_item(slot.unit, a)));
                }
                Part::Picture(a) => {
                    self.para(slot.unit)?;
                    if !self.in_line.contains(&(slot.unit, a)) {
                        items.extend(self.atom_item(slot.unit, a));
                    }
                    if self.fate.same[k].is_none() {
                        self.describe(&mut items, slot.unit, a, k);
                    }
                }
                _ => {}
            }
        }
        let open = self.start(unit)?;
        let content = self.content(items)?;
        Ok(format!("{open}{ppr}{content}</{}p>", self.flow.prefix))
    }

    /// The picture at the atom `a` has other words now.
    fn describe(&self, items: &mut [Item], u: usize, a: usize, k: usize) {
        let (Kind::Image { alt, .. } | Kind::Linked { alt, .. }) = &self.after[k].kind else { return };
        let Some(What::Drawing { xml, .. }) = self.paras.get(&u).map(|p| &p.atoms[a].what) else { return };
        for item in items.iter_mut() {
            if let Body::Xml(own) = &mut item.body {
                if own.as_str() == *xml {
                    *own = described(own, alt);
                }
            }
        }
    }

    /// What an element leaves behind.
    fn residue(&mut self, u: usize, how: Left) -> Result<String, Unpatchable> {
        let blocks = self.map.units[u].clone();
        let pictures: HashSet<usize> = blocks.iter().filter_map(|&i| if let Some(Part::Picture(a)) = self.map.slots[i].map(|s| s.part) { Some(a) } else { None }).collect();
        let para = self.para(u)?.clone();
        let loose: HashSet<usize> = loose_ends(&para).into_iter().collect();
        let mut marks = String::new();
        let mut items = Vec::new();
        for (a, atom) in para.atoms.iter().enumerate() {
            let stays = if loose.contains(&a) {
                true
            } else {
                how == Left::Gone && matches!(atom.what, What::Object { .. } | What::Drawing { .. }) && !pictures.contains(&a)
            };
            if !stays {
                continue;
            }
            match &atom.what {
                What::Range { xml, .. } => marks.push_str(xml),
                _ => {
                    // out of its wrappers: they went with the text
                    if let Some(item) = self.atom_item(u, a) {
                        items.push(Item { around: Vec::new(), ..item });
                    }
                }
            }
        }
        let section = children_of(para.ppr.unwrap_or_default())?.into_iter().find(|(n, _)| n == "sectPr" && how != Left::Joined).map(|(_, x)| x);
        if items.is_empty() && section.is_none() {
            return Ok(marks);
        }
        let p = self.flow.prefix.clone();
        let content = self.content(items)?;
        let ppr = section.map_or_else(String::new, |s| format!("<{p}pPr>{s}</{p}pPr>"));
        Ok(format!("{marks}<{p}p>{ppr}{content}</{p}p>"))
    }

    /// A block that has no element in the file.
    fn fresh(&mut self, k: usize) -> Result<String, Unpatchable> {
        let p = self.flow.prefix.clone();
        let block = &self.after[k];
        let jc = match block.align {
            Align::Left => String::new(),
            Align::Center => format!("<{p}pPr><{p}jc {p}val=\"center\"/></{p}pPr>"),
            Align::Right => format!("<{p}pPr><{p}jc {p}val=\"right\"/></{p}pPr>"),
            Align::Justify => format!("<{p}pPr><{p}jc {p}val=\"both\"/></{p}pPr>"),
        };
        Ok(match &block.kind {
            Kind::PageBreak => format!("<{p}p><{p}r><{p}br {p}type=\"page\"/></{p}r></{p}p>"),
            Kind::Rule => format!("<{p}p><{p}pPr><{p}pBdr><{p}bottom {p}val=\"single\" {p}sz=\"6\" {p}space=\"1\" {p}color=\"808080\"/></{p}pBdr></{p}pPr></{p}p>"),
            Kind::Image { index, alt, width_px, height_px } => match self.images.get(*index) {
                Some(image) => {
                    let drawing = self.parts.drawing(image, alt, (*width_px, *height_px), &p);
                    format!("<{p}p>{jc}<{p}r>{drawing}</{p}r></{p}p>")
                }
                None => format!("<{p}p>{jc}<{p}r><{p}t xml:space=\"preserve\">{}</{p}t></{p}r></{p}p>", escape(alt)),
            },
            Kind::Linked { src, alt } => format!("<{p}p>{jc}<{p}r><{p}t xml:space=\"preserve\">{}</{p}t></{p}r></{p}p>", escape(if alt.is_empty() { src } else { alt })),
            Kind::Table(table) => {
                let style = self.parts.style(Need::Table);
                keep_table::fresh(table, &style, &p)
            }
            _ => String::new(),
        })
    }

    /// The new content of the flow, element by element.
    fn write(&mut self, groups: &[Group]) -> Result<String, Unpatchable> {
        let sections = self.sections(groups)?;
        let mut first: HashSet<usize> = HashSet::new();
        // what every element of the file becomes, and what is written behind which element
        let mut texts: Vec<(Option<usize>, String, bool)> = Vec::new();
        let mut done: HashSet<usize> = HashSet::new();
        for (g, group) in groups.iter().enumerate() {
            let (text, table) = match &group.out {
                Out::Raw(u) => {
                    done.insert(*u);
                    (self.unit_xml(*u).to_string(), self.flow.units[*u].table)
                }
                Out::Table(u, k) => {
                    done.insert(*u);
                    (self.table(*u, *k)?, true)
                }
                Out::Fresh(k) => (self.fresh(*k)?, matches!(self.after[*k].kind, Kind::Table(_))),
                Out::Nothing => continue,
                Out::Para(unit, members) => {
                    let is_first = unit.is_some_and(|u| first.insert(u));
                    let mut own = sections.get(&g).cloned().unwrap_or_default().into_iter();
                    let section = own.next();
                    let mut text = self.paragraph(g, *unit, members, is_first, section)?;
                    let p = self.flow.prefix.clone();
                    for more in own {
                        text.push_str(&format!("<{p}p><{p}pPr>{more}</{p}pPr></{p}p>"));
                    }
                    (text, false)
                }
            };
            texts.push((group.anchor, text, table));
        }
        // the elements whose text went somewhere
        let mut alive: HashSet<usize> = done;
        self.changed = (0..self.flow.units.len()).filter(|&u| !self.map.units[u].is_empty() && !groups.iter().any(|g| g.out == Out::Raw(u))).collect();
        let mut left: HashMap<usize, Left> = HashMap::new();
        for group in groups {
            let Out::Para(unit, members) = &group.out else { continue };
            let from: std::collections::BTreeSet<usize> = members.iter().filter_map(|k| self.origins.get(k)).flatten().filter_map(|o| if let Origin::Kept(i, _) = o { self.map.slots[*i].map(|s| s.unit) } else { None }).collect();
            for u in unit.iter().copied().chain(from) {
                let how = if !self.stands(*unit, members, u) {
                    Left::Moved
                } else if *unit != Some(u) {
                    Left::Joined
                } else {
                    alive.insert(u);
                    continue;
                };
                left.entry(u).and_modify(|h| if how == Left::Joined { *h = how }).or_insert(how);
            }
        }
        left.retain(|u, _| !alive.contains(u));
        self.assemble(&texts, &alive, &left)
    }

    /// The section ends that go with each group: with the last one that has something of their paragraph.
    fn sections(&mut self, groups: &[Group]) -> Result<HashMap<usize, Vec<String>>, Unpatchable> {
        let mut out: HashMap<usize, Vec<String>> = HashMap::new();
        for u in 0..self.flow.units.len() {
            if !self.flow.units[u].is_paragraph() || !self.unit_xml(u).contains("sectPr") {
                continue;
            }
            let Some((_, section)) = children_of(self.para(u)?.ppr.unwrap_or_default())?.into_iter().find(|(n, _)| n == "sectPr") else { continue };
            let last = groups.iter().rposition(|g| {
                let Out::Para(unit, members) = &g.out else { return false };
                self.stands(*unit, members, u)
            });
            if let Some(g) = last {
                out.entry(g).or_default().push(section);
            }
        }
        Ok(out)
    }

    /// The table of the element `u` as the block `k`.
    fn table(&mut self, u: usize, k: usize) -> Result<String, Unpatchable> {
        let Kind::Table(new) = &self.after[k].kind else { return Err(Unpatchable::NoMain) };
        let old = match self.primary[k].map(|i| &self.before[i].kind) {
            Some(Kind::Table(old)) => old.clone(),
            _ => docx::Table::default(),
        };
        let xml = self.unit_xml(u);
        let root = self.root;
        match keep_table::change(xml, &old, new, &mut *self.parts, root) {
            Ok(text) => Ok(text),
            Err(_) => {
                self.rebuilt = true;
                let style = self.parts.style(Need::Table);
                Ok(keep_table::fresh(new, &style, &self.flow.prefix))
            }
        }
    }

    /// Puts the pieces between the elements of the file that stay.
    fn assemble(&mut self, texts: &[(Option<usize>, String, bool)], alive: &HashSet<usize>, left: &HashMap<usize, Left>) -> Result<String, Unpatchable> {
        let units = &self.flow.units;
        let p = self.flow.prefix.clone();
        let mut out = Page { text: String::new(), table_last: false, changed: false, prefix: p };
        // the field depth after each element: text that is put into a field goes when the field is updated
        let mut depth = vec![0i32; units.len() + 1];
        for u in 0..units.len() {
            let piece = self.unit_xml(u);
            depth[u + 1] = depth[u] + if piece.contains("fldChar") { field_balance(piece) } else { 0 };
        }
        let mut pending: Vec<(&str, bool)> = Vec::new();
        let mut at: Option<usize> = None;
        for (anchor, text, table) in texts {
            match anchor {
                None => pending.push((text, *table)),
                Some(u) => {
                    self.between(&mut out, at, Some(*u), &mut pending, &depth, alive, left)?;
                    out.unit(text, *table, false);
                    at = Some(*u);
                }
            }
        }
        self.between(&mut out, at, None, &mut pending, &depth, alive, left)?;
        Ok(out.text)
    }

    /// Whether an element changed in the content control that opens before the element `n`.
    fn control_changed(&self, n: usize) -> bool {
        let units = &self.flow.units;
        let gap = |n: usize| &self.xml[if n == 0 { self.flow.start } else { units[n - 1].end }..units.get(n).map_or(self.flow.end, |u| u.start)];
        let mut level = nesting(gap(n));
        for u in n..units.len() {
            if level <= 0 {
                return false;
            }
            if self.changed.contains(&u) {
                return true;
            }
            level += nesting(gap(u + 1));
        }
        false
    }

    /// Writes what stands between the elements `from` and `to`, and the new pieces at the best place in it.
    #[allow(clippy::too_many_arguments)]
    fn between(&mut self, out: &mut Page, from: Option<usize>, to: Option<usize>, pending: &mut Vec<(&str, bool)>, depth: &[i32], alive: &HashSet<usize>, left: &HashMap<usize, Left>) -> Result<(), Unpatchable> {
        let (xml, flow) = (self.xml, self.flow);
        let units = &flow.units;
        let first = from.map_or(0, |u| u + 1);
        let last = to.unwrap_or(units.len());
        // the gaps: before each element from `first` to `last`
        let gap = |n: usize| {
            let a = if n == 0 { flow.start } else { units[n - 1].end };
            let b = units.get(n).map_or(flow.end, |u| u.start);
            &xml[a..b]
        };
        let mut best: Option<(i64, usize, usize)> = None;
        let mut nest = 0i32;
        for n in first..=last {
            for (offset, level) in places_in(gap(n)) {
                let cost = i64::from(depth[n]) * 1_000 + i64::from(nest + level);
                if best.is_none_or(|b| cost < b.0) {
                    best = Some((cost, n, offset));
                }
            }
            nest += nesting(gap(n));
        }
        let (_, place, offset) = best.unwrap_or((0, first, 0));
        for n in first..=last {
            let text = gap(n);
            // a control around paragraphs that changed holds its own text from now on
            let free = (text.contains("dataBinding") || text.contains("showingPlcHdr")) && self.control_changed(n);
            let own = |piece: &str| if free { wml::unbound(piece) } else { piece.to_string() };
            if n == place && !pending.is_empty() {
                out.glue(&own(&text[..offset]));
                for (piece, table) in pending.drain(..) {
                    out.unit(piece, table, true);
                }
                out.glue(&own(&text[offset..]));
            } else {
                out.glue(&own(text));
            }
            if n < last {
                let xml = self.unit_xml(n);
                if self.map.units.get(n).is_none_or(Vec::is_empty) {
                    // never shown: it stays as it is
                    out.unit(xml, units[n].table, false);
                } else if alive.contains(&n) {
                    // written with another element
                    out.changed = true;
                } else if units[n].chunk {
                    out.hole("");
                } else if units[n].table {
                    out.hole(&loose_in_table(xml)?);
                } else {
                    let rest = self.residue(n, left.get(&n).copied().unwrap_or(Left::Gone))?;
                    out.hole(&rest);
                }
            }
        }
        Ok(())
    }
}

/// The text of a flow as it grows.
struct Page {
    text: String,
    table_last: bool,
    /// Something was put in or taken out since the last element that stands where it stood.
    changed: bool,
    prefix: String,
}

impl Page {
    fn empty_paragraph(&mut self) {
        self.text.push_str(&format!("<{0}p></{0}p>", self.prefix));
        self.table_last = false;
    }

    /// What the file has between its elements.
    fn glue(&mut self, text: &str) {
        // a content control whose only paragraph went keeps an empty one
        if self.changed && text.trim_start().starts_with(&format!("</{}sdtContent", self.prefix)) && self.text.trim_end().ends_with(&format!("<{}sdtContent>", self.prefix)) {
            self.empty_paragraph();
        }
        // a body does not end with a table
        if self.table_last && self.changed && text.contains(&format!("<{}sectPr", self.prefix)) {
            self.empty_paragraph();
        }
        self.text.push_str(text);
    }

    /// A paragraph or a table. `new`: it did not stand here before.
    fn unit(&mut self, text: &str, table: bool, new: bool) {
        if text.is_empty() {
            return;
        }
        // two tables without a paragraph between them are one table
        if table && self.table_last && (new || self.changed) && self.text.trim_end().ends_with(&format!("</{}tbl>", self.prefix)) {
            self.empty_paragraph();
        }
        self.text.push_str(text);
        self.table_last = table;
        self.changed = new;
    }

    /// The place of an element that went, with what it leaves.
    fn hole(&mut self, rest: &str) {
        if rest.ends_with(&format!("</{}p>", self.prefix)) {
            self.unit(rest, false, true);
        } else {
            self.text.push_str(rest);
        }
        self.changed = true;
    }
}

/// The run and the wrappers a character was in.
#[derive(Debug, Clone, PartialEq)]
struct Place {
    unit: usize,
    atom: usize,
    run: Option<usize>,
    wrap: Option<usize>,
    rpr: String,
    look: Run,
}

/// The run each character is in.
fn looks_of(runs: &[Run]) -> Vec<usize> {
    runs.iter().enumerate().flat_map(|(n, r)| r.text.chars().map(move |_| n)).collect()
}

fn is_blank(what: &What<'_>) -> bool {
    matches!(what, What::Char(c) if c.is_whitespace())
}

/// The atoms of a paragraph that belong to something beyond it: the ends of ranges and fields that begin or end in another paragraph, and the
/// mark of a comment that begins in another.
fn loose_ends(para: &Para<'_>) -> Vec<usize> {
    let mut out = para.fields().1;
    let has = |kind: &str, id: &str, start: bool| para.atoms.iter().any(|a| matches!(&a.what, What::Range { kind: k, id: i, start: s, .. } if k == kind && i == id && *s == start));
    for (n, atom) in para.atoms.iter().enumerate() {
        match &atom.what {
            What::Range { kind, id, start, .. } if !has(kind, id, !start) => out.push(n),
            What::Note { comment: Some(id), .. } if has("comment", id, false) && !has("comment", id, true) => out.push(n),
            _ => {}
        }
    }
    out.sort_unstable();
    out
}

/// Whether the atom means nothing without the text it stood in, when all of that text went: a note, a comment, a mark.
fn goes_with_text(para: &Para<'_>, at: usize) -> bool {
    match &para.atoms[at].what {
        What::Note { .. } | What::Range { .. } => !loose_ends(para).contains(&at),
        What::Local { .. } | What::Keeper => true,
        _ => false,
    }
}

/// Takes the marks of tracked changes out of the properties of a paragraph that is a copy.
fn clean_mark(children: &mut Children, prefix: &str) -> Result<(), Unpatchable> {
    let Some(at) = children.iter().position(|(n, _)| n == "rPr") else { return Ok(()) };
    let mut inner = children_of(&children[at].1)?;
    inner.retain(|(n, _)| !matches!(n.as_str(), "ins" | "del" | "moveFrom" | "moveTo" | "rPrChange"));
    children[at].1 = element_of(prefix, "rPr", &inner);
    if inner.is_empty() {
        children.remove(at);
    }
    Ok(())
}

/// The drawing with other words for people who do not see it.
fn described(xml: &str, alt: &str) -> String {
    let mut found: Option<(usize, usize)> = None;
    let _ = crate::xlsx_patch::scan(xml, |t| {
        if found.is_none() && t.kind != crate::xlsx_patch::Kind::Close && t.local() == "docPr" {
            found = Some((t.start, t.end));
        }
    });
    let Some((start, end)) = found else { return xml.to_string() };
    let tag = &xml[start..end];
    let value = quoted(alt);
    let new = match tag.find(" descr=\"") {
        Some(at) => {
            let from = at + " descr=\"".len();
            let to = tag[from..].find('"').map_or(from, |i| from + i);
            format!("{}{value}{}", &tag[..from], &tag[to..])
        }
        None => {
            let name = tag.find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>').unwrap_or(tag.len());
            format!("{} descr=\"{value}\"{}", &tag[..name], &tag[name..])
        }
    };
    format!("{}{new}{}", &xml[..start], &xml[end..])
}

/// How many fields a piece opens more than it closes.
fn field_balance(xml: &str) -> i32 {
    if let Ok(para) = Para::parse(xml) {
        return para.field_balance();
    }
    let count = |what: &str| i32::try_from(xml.matches(&format!("fldCharType=\"{what}\"")).count()).unwrap_or(0);
    count("begin") - count("end")
}

/// The places in a gap where an element can stand, with their depth in it: its start, and behind each of its elements.
fn places_in(gap: &str) -> Vec<(usize, i32)> {
    let mut out = vec![(0, 0)];
    let mut level = 0i32;
    let _ = crate::xlsx_patch::scan(gap, |t| {
        match t.kind {
            crate::xlsx_patch::Kind::Open => level += 1,
            crate::xlsx_patch::Kind::Close => {
                level -= 1;
                out.push((t.end, level));
            }
            crate::xlsx_patch::Kind::SelfClosing => {}
        }
    });
    out
}

/// How much deeper the end of a gap is than its start.
fn nesting(gap: &str) -> i32 {
    let mut level = 0;
    let _ = crate::xlsx_patch::scan(gap, |t| match t.kind {
        crate::xlsx_patch::Kind::Open => level += 1,
        crate::xlsx_patch::Kind::Close => level -= 1,
        crate::xlsx_patch::Kind::SelfClosing => {}
    });
    level
}

/// The marks in a table that went which belong to something beyond it.
fn loose_in_table(xml: &str) -> Result<String, Unpatchable> {
    let tree = wml::Tree::parse(xml)?;
    let mut found: Vec<(String, String, bool, &str)> = Vec::new();
    for (i, tag) in tree.tags.iter().enumerate() {
        if tag.kind != crate::xlsx_patch::Kind::Close {
            if let Some((kind, id, start)) = wml::range_of(&tree, i) {
                found.push((kind, id, start, tree.outer(i)));
            }
        }
    }
    let loose = found.iter().filter(|(kind, id, start, _)| !found.iter().any(|(k, i, s, _)| k == kind && i == id && s != start));
    Ok(loose.map(|(.., x)| *x).collect())
}

/// Gives the characters the reader shows and that were found nowhere (`None`) the signs of a symbol font that were left over at the same place, when
/// they are as many. `link`: the character of the file for each shown one; `sign`: which characters of the file are such signs.
fn pair_signs(link: &mut [Option<usize>], sign: &[bool]) {
    let mut from = 0;
    let mut file = 0;
    while from <= link.len() {
        let end = (from..link.len()).find(|&n| link[n].is_some()).unwrap_or(link.len());
        let to = if end < link.len() { link[end].unwrap_or(sign.len()) } else { sign.len() };
        let rest: Vec<usize> = (file..to.max(file)).filter(|&c| sign[c]).collect();
        if end > from && rest.len() == end - from {
            for (n, c) in (from..end).zip(rest) {
                link[n] = Some(c);
            }
        }
        file = to + 1;
        from = end + 1;
    }
}

/// Writes the lines `new` in the place of the lines `old` into the flow of a cell. `flow` is the flow of the cell in `xml`; the lines are its
/// paragraphs. The reader may show less than the paragraphs have (hidden text, a table in the cell) and other signs, and Markdown holds a cell in
/// one line without the blanks at its ends. So the shown text is laid beside the text of the file first, and what is not shown stays.
pub(crate) fn change_lines(xml: &str, flow: &Flow, old: &str, new: &str, parts: &mut Parts<'_>, root: &str) -> Result<String, Unpatchable> {
    // the paragraphs of the file, one behind the other, with a line end between them
    let mut texts: Vec<(usize, String)> = Vec::new();
    let (mut file, mut owner, mut sign): (Vec<char>, Vec<Option<usize>>, Vec<bool>) = (Vec::new(), Vec::new(), Vec::new());
    for (u, unit) in flow.units.iter().enumerate().filter(|(_, u)| u.is_paragraph()) {
        let para = Para::parse(&xml[unit.start..unit.end])?;
        let whole = para.whole();
        if !texts.is_empty() {
            file.push('\n');
            owner.push(None);
            sign.push(false);
        }
        for (ch, atom) in whole.text.iter().zip(&whole.atom) {
            file.push(*ch);
            owner.push(Some(texts.len()));
            sign.push(para.atoms[*atom].is_sign());
        }
        texts.push((u, whole.text.into_iter().collect()));
    }
    let shown: Vec<char> = old.chars().collect();
    let flat = |chars: &[char]| -> Vec<char> { chars.iter().map(|c| if *c == '\n' { ' ' } else { *c }).collect() };
    let (flat_file, flat_shown) = (flat(&file), flat(&shown));
    let mut link: Vec<Option<usize>> = if flat_file == flat_shown {
        (0..shown.len()).map(Some).collect()
    } else {
        let found = keep_diff::origins(std::slice::from_ref(&flat_file), std::slice::from_ref(&flat_shown));
        found[0].iter().map(|o| if let Origin::Kept(_, c) = o { Some(*c) } else { None }).collect()
    };
    pair_signs(&mut link, &sign);
    // the shown text cut where a paragraph of the file ends
    let ends = |n: usize| match link[n] {
        Some(c) => file[c] == '\n' && owner[c].is_none(),
        None => shown[n] == '\n',
    };
    let letter = |n: usize| link[n].map_or(shown[n], |c| if file[c] == '\n' { '\n' } else { shown[n] });
    let mut pieces: Vec<(usize, usize)> = Vec::new();
    let mut from = 0;
    for n in 0..shown.len() {
        if ends(n) {
            pieces.push((from, n));
            from = n + 1;
        }
    }
    pieces.push((from, shown.len()));
    // the paragraph each piece is: the one most of its characters are of, in the order of the file
    let mut is: Vec<Option<usize>> = Vec::new();
    let mut last: Option<usize> = None;
    for &(from, to) in &pieces {
        let mut count: Vec<(usize, usize)> = Vec::new();
        for t in (from..to).filter_map(|n| owner[link[n]?]) {
            match count.iter_mut().find(|c| c.0 == t) {
                Some(c) => c.1 += 1,
                None => count.push((t, 1)),
            }
        }
        let most = count.iter().rev().max_by_key(|c| c.1).map(|c| c.0).filter(|t| last.is_none_or(|l| *t > l));
        last = most.or(last);
        is.push(most);
    }
    // a piece that was found nowhere is a paragraph between its neighbours that nobody else is: a blank one a blank one
    for n in 0..pieces.len() {
        if is[n].is_some() {
            continue;
        }
        let low = is[..n].iter().rev().flatten().next().map_or(0, |t| t + 1);
        let high = is[n + 1..].iter().flatten().next().copied().unwrap_or(texts.len());
        let blank = (pieces[n].0..pieces[n].1).all(|c| shown[c].is_whitespace());
        is[n] = (low..high.max(low)).find(|&t| texts[t].1.trim().is_empty() == blank);
    }
    let mut map = Map { slots: Vec::new(), units: vec![Vec::new(); flow.units.len()] };
    let mut before: Vec<Block> = Vec::new();
    for (&(from, to), t) in pieces.iter().zip(&is) {
        let unit = t.map(|t| texts[t].0);
        if let Some(u) = unit {
            map.units[u].push(before.len());
        }
        map.slots.push(unit.map(|u| Slot { unit: u, part: Part::Whole }));
        before.push(Block::paragraph(&(from..to).map(letter).collect::<String>()));
    }
    // the new text cut at the same ends, and at the new ones
    let typed: Vec<char> = new.chars().filter(|c| *c != '\r').collect();
    let found = keep_diff::origins(std::slice::from_ref(&shown), std::slice::from_ref(&typed));
    let mut lines: Vec<String> = vec![String::new()];
    for (ch, origin) in typed.iter().zip(&found[0]) {
        let (end, ch) = match origin {
            Origin::Kept(_, c) => (ends(*c), letter(*c)),
            Origin::New(_) => (*ch == '\n', *ch),
        };
        if end {
            lines.push(String::new());
        } else if let Some(line) = lines.last_mut() {
            line.push(ch);
        }
    }
    let after: Vec<Block> = lines.iter().map(|l| Block::paragraph(l)).collect();
    let none_old = vec![None; before.len()];
    let none_new = vec![None; after.len()];
    let fate = keep_diff::fate(&faces(&before, &none_old), &faces(&after, &none_new));
    let mut job = Job::new(xml, flow, &before, &after, &[], &map, &fate, parts, root)?;
    let mut text = job.run()?;
    // the last thing in a cell is a paragraph
    if !text.trim_end().ends_with(&format!("</{}p>", flow.prefix)) && !text.trim_end().ends_with(&format!("<{}p/>", flow.prefix)) && !text.contains("sdtContent>") {
        text.push_str(&format!("<{0}p></{0}p>", flow.prefix));
    }
    Ok(text)
}

#[cfg(test)]
#[path = "docx_keep_test.rs"]
mod docx_keep_test;
