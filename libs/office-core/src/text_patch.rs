//! Changing the text of a Word or PowerPoint file without writing the file again.
//!
//! AzWriter shows a Word file as blocks of formatted runs and writes a new file from them when the person saves. AzShow does the same for a
//! deck. What the editors do not show (styles, numbering, headers, fields, comments, pictures, masters, animations) would not be in that
//! file. [`patch`] and [`patch_part`] do the other thing for the commonest change, typing in a paragraph: they take the original file and
//! change the text of the `<w:t>` (Word) or `<a:t>` (PowerPoint) elements that hold the changed run. Every other byte of the part and every
//! other part stay as they were ([`crate::patch`]).
//!
//! A paragraph is found by its whole text. The text the editor has must be the text of exactly one paragraph of the part (or, for equal
//! paragraphs, the same number of them as the part has), else the change is [`Unpatchable`] and the app writes the file from its model.
//! A paragraph with a tab, a line break, a symbol or a field cannot be matched by text and is never changed here.

use std::collections::{BTreeMap, HashMap};

use crate::{
    package::read_part,
    patch::{self, Patch},
    xlsx_patch::{attributes, escape, scan, unescape, Kind},
};

/// A change of the text of one run of one paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    /// The text of the whole paragraph before the change.
    pub paragraph: String,
    /// Which one it is among the paragraphs with exactly that text (0-based), and how many there are.
    pub nth: usize,
    pub of: usize,
    /// The run that changed: the position of its first character in the paragraph (in characters), its text before and its text after.
    pub run_start: usize,
    pub old: String,
    pub new: String,
}

/// Why a change cannot be made into the file as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unpatchable {
    /// The file is no zip or has no main part.
    NoMain,
    /// The main part is no XML this reads.
    Malformed(String),
    /// No paragraph of the file has the text of the one that changed.
    NotFound(String),
    /// The file has another number of paragraphs with that text than the editor.
    Ambiguous(String),
    /// The text of the run is not where the edit says.
    Moved(String),
}

impl std::fmt::Display for Unpatchable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Unpatchable {}

impl From<crate::xlsx_patch::Unpatchable> for Unpatchable {
    fn from(e: crate::xlsx_patch::Unpatchable) -> Self {
        Self::Malformed(e.to_string())
    }
}

/// One `<w:t>` of a paragraph: where its start tag and its text are.
struct Node {
    tag_start: usize,
    text_start: usize,
    text_end: usize,
    text: String,
    /// The start tag already says that spaces count.
    preserves: bool,
}

#[derive(Default)]
struct Paragraph {
    nodes: Vec<Node>,
    /// The paragraph has something that is text in the editor and is not a `<w:t>`.
    exotic: bool,
}

impl Paragraph {
    fn text(&self) -> String {
        self.nodes.iter().map(|n| n.text.as_str()).collect()
    }
}

/// The elements of a run that stand for text in the editor and are no `<w:t>` or `<a:t>` (a line break, a tab, a field).
static EXOTIC: [&str; 9] = ["tab", "br", "cr", "sym", "noBreakHyphen", "softHyphen", "ptab", "fldSimple", "fld"];

/// The paragraphs of the main part, in the order they start. A paragraph inside a paragraph (a text box) is its own.
fn paragraphs(xml: &str) -> Result<Vec<Paragraph>, Unpatchable> {
    let mut list: Vec<Paragraph> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    // the `<w:t>` being read: its start, and where its text starts
    let mut node: Option<(usize, usize, bool)> = None;
    scan(xml, |t| {
        let local = t.local();
        match (local, t.kind) {
            ("p", Kind::Open) => {
                list.push(Paragraph::default());
                open.push(list.len() - 1);
            }
            ("p", Kind::SelfClosing) => list.push(Paragraph::default()),
            ("p", Kind::Close) => {
                open.pop();
            }
            ("t", Kind::Open) => {
                let preserves = attributes(t.attrs).iter().any(|(k, v)| k.ends_with("space") && v == "preserve");
                node = Some((t.start, t.end, preserves));
            }
            ("t", Kind::Close) => {
                if let (Some((tag_start, text_start, preserves)), Some(&at)) = (node.take(), open.last()) {
                    list[at].nodes.push(Node { tag_start, text_start, text_end: t.start, text: unescape(&xml[text_start..t.start]), preserves });
                }
            }
            (name, Kind::Open | Kind::SelfClosing) if EXOTIC.contains(&name) => {
                if let Some(&at) = open.last() {
                    list[at].exotic = true;
                }
            }
            _ => {}
        }
    })
    .map_err(|e| Unpatchable::Malformed(e.to_string()))?;
    Ok(list)
}

/// The characters from `from` for `len` of them.
fn chars_of(text: &str, from: usize, len: usize) -> String {
    text.chars().skip(from).take(len).collect()
}

/// Makes the change `edit` in the texts of the nodes of one paragraph.
fn apply_edit(texts: &mut [String], edit: &TextEdit) -> Result<(), Unpatchable> {
    let (old, new): (Vec<char>, Vec<char>) = (edit.old.chars().collect(), edit.new.chars().collect());
    // only what differs is changed: the start and the end of the run stay as they are, and so does the formatting around them
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let room = old.len().min(new.len()) - prefix;
    let suffix = old.iter().rev().zip(new.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
    let cut_from = edit.run_start + prefix;
    let cut_len = old.len() - prefix - suffix;
    let put: String = new[prefix..new.len() - suffix].iter().collect();
    // the paragraph's text must have the run where the edit says it is
    let whole: String = texts.iter().map(String::as_str).collect();
    if chars_of(&whole, edit.run_start, old.len()) != edit.old {
        return Err(Unpatchable::Moved(edit.paragraph.clone()));
    }
    let starts: Vec<usize> = texts
        .iter()
        .scan(0usize, |at, t| {
            let start = *at;
            *at += t.chars().count();
            Some(start)
        })
        .collect();
    let lens: Vec<usize> = texts.iter().map(|t| t.chars().count()).collect();
    if cut_len == 0 {
        if put.is_empty() {
            return Ok(());
        }
        // an insertion goes into the node that holds the character before it, or the first node of the run at the run's start
        let at = if cut_from > edit.run_start { cut_from - 1 } else { cut_from };
        let Some(k) = (0..texts.len()).find(|&k| starts[k] <= at && at < starts[k] + lens[k]) else {
            return Err(Unpatchable::Moved(edit.paragraph.clone()));
        };
        let local = cut_from - starts[k];
        let byte = texts[k].char_indices().nth(local).map_or(texts[k].len(), |(b, _)| b);
        texts[k].insert_str(byte, &put);
        return Ok(());
    }
    let (cut_to, mut first) = (cut_from + cut_len, true);
    for (k, node) in texts.iter_mut().enumerate() {
        let (a, b) = (starts[k].max(cut_from), (starts[k] + lens[k]).min(cut_to));
        if a >= b {
            continue;
        }
        let (la, lb) = (a - starts[k], b - starts[k]);
        let chars: Vec<char> = node.chars().collect();
        let mut rebuilt: String = chars[..la].iter().collect();
        if first {
            rebuilt.push_str(&put);
            first = false;
        }
        rebuilt.extend(chars[lb..].iter());
        *node = rebuilt;
    }
    if first {
        return Err(Unpatchable::Moved(edit.paragraph.clone()));
    }
    Ok(())
}

/// The XML text `xml` of a part with the `edits` made in the text of its `<w:t>` or `<a:t>` elements; the text itself when no edit changes it.
///
/// # Errors
/// [`Unpatchable`] when an edit cannot be made.
pub(crate) fn edit_xml(xml: &str, edits: &[TextEdit]) -> Result<String, Unpatchable> {
    let list = paragraphs(xml)?;
    // the paragraphs that a text names
    let mut by_text: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, p) in list.iter().enumerate() {
        if !p.exotic && !p.nodes.is_empty() {
            by_text.entry(p.text()).or_default().push(i);
        }
    }
    // the edits of one paragraph, the later ones in the paragraph first, so that an edit does not move the place of the next
    let mut per_paragraph: BTreeMap<usize, Vec<&TextEdit>> = BTreeMap::new();
    for edit in edits {
        let found = by_text.get(&edit.paragraph).ok_or_else(|| Unpatchable::NotFound(edit.paragraph.clone()))?;
        if found.len() != edit.of || edit.nth >= found.len() {
            return Err(Unpatchable::Ambiguous(edit.paragraph.clone()));
        }
        per_paragraph.entry(found[edit.nth]).or_default().push(edit);
    }
    struct Splice {
        start: usize,
        end: usize,
        text: String,
    }
    let mut splices: Vec<Splice> = Vec::new();
    for (index, mut changes) in per_paragraph {
        changes.sort_by_key(|e| std::cmp::Reverse(e.run_start));
        let paragraph = &list[index];
        let mut texts: Vec<String> = paragraph.nodes.iter().map(|n| n.text.clone()).collect();
        for edit in changes {
            apply_edit(&mut texts, edit)?;
        }
        for (node, text) in paragraph.nodes.iter().zip(&texts) {
            if *text == node.text {
                continue;
            }
            let needs_space = text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace);
            if needs_space && !node.preserves {
                // `<w:t>` becomes `<w:t xml:space="preserve">`
                let tag = &xml[node.tag_start..node.text_start];
                let name_end = tag.find(|c: char| c.is_ascii_whitespace() || c == '>').unwrap_or(tag.len() - 1);
                splices.push(Splice { start: node.tag_start, end: node.text_start, text: format!("{} xml:space=\"preserve\"{}", &tag[..name_end], &tag[name_end..]) });
            }
            splices.push(Splice { start: node.text_start, end: node.text_end, text: escape(text) });
        }
    }
    splices.sort_by_key(|s| std::cmp::Reverse(s.start));
    let mut out = xml.to_string();
    for s in &splices {
        out.replace_range(s.start..s.end, &s.text);
    }
    Ok(out)
}

/// The texts of the paragraphs that [`patch_part`] can find: the ones with text in a `<w:t>` or `<a:t>` and nothing the editor shows as
/// something else (a tab, a line break, a field), in the order they start.
///
/// # Errors
/// [`Unpatchable::Malformed`] when `xml` is no XML this reads.
pub fn paragraph_texts(xml: &str) -> Result<Vec<String>, Unpatchable> {
    Ok(paragraphs(xml)?.iter().filter(|p| !p.exotic && !p.nodes.is_empty()).map(Paragraph::text).collect())
}

/// The original file with the `edits` made in the text of the part `part` (`word/document.xml`, `ppt/slides/slide3.xml`). Every other part
/// is copied byte for byte, and in this part only the text of the elements that hold a changed run is different.
///
/// # Errors
/// [`Unpatchable`] when a change cannot be made into the file as it is: the caller writes the file from its model instead.
pub fn patch_part(original: &[u8], part: &str, edits: &[TextEdit]) -> Result<Vec<u8>, Unpatchable> {
    let info = patch::listing(original).map_err(|_| Unpatchable::NoMain)?;
    if !info.has(part) {
        return Err(Unpatchable::NoMain);
    }
    let bytes = read_part(original, part, 128 << 20).ok_or(Unpatchable::NoMain)?;
    let xml = String::from_utf8(bytes).map_err(|_| Unpatchable::Malformed(format!("{part} is no UTF-8")))?;
    let out = edit_xml(&xml, edits)?;
    if out == xml {
        return Ok(original.to_vec());
    }
    let mut changes = Patch::default();
    changes.set(part, out.into_bytes(), &info);
    patch::apply(original, &changes).map_err(Unpatchable::Malformed)
}

/// The slide parts of a PowerPoint file in the order of the presentation (`ppt/slides/slide1.xml`, ...). Empty when the file does not say.
#[must_use]
pub fn slide_parts(original: &[u8]) -> Vec<String> {
    let text = |name: &str| read_part(original, name, 16 << 20).and_then(|b| String::from_utf8(b).ok());
    let (Some(presentation), Some(rels)) = (text("ppt/presentation.xml"), text("ppt/_rels/presentation.xml.rels")) else { return Vec::new() };
    let mut ids: Vec<String> = Vec::new();
    let _ = scan(&presentation, |t| {
        if t.local() == "sldId" && t.kind != Kind::Close {
            if let Some((_, id)) = attributes(t.attrs).into_iter().find(|(k, _)| k.ends_with(":id")) {
                ids.push(id);
            }
        }
    });
    let mut targets: HashMap<String, String> = HashMap::new();
    let _ = scan(&rels, |t| {
        if t.local() == "Relationship" && t.kind != Kind::Close {
            let attrs = attributes(t.attrs);
            let get = |key: &str| attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
            if let (Some(id), Some(target)) = (get("Id"), get("Target")) {
                targets.insert(id, target);
            }
        }
    });
    ids.iter()
        .filter_map(|id| targets.get(id))
        .map(|target| {
            let target = target.replace('\\', "/");
            target.strip_prefix('/').map_or_else(|| format!("ppt/{target}"), str::to_string)
        })
        .collect()
}

/// The original file with the `edits` made in the text of its main part (a Word document). Every part that is not the main part is copied
/// byte for byte.
///
/// # Errors
/// [`Unpatchable`] when a change cannot be made into the file as it is: the caller writes the file from its model instead.
pub fn patch(original: &[u8], edits: &[TextEdit]) -> Result<Vec<u8>, Unpatchable> {
    let info = patch::listing(original).map_err(|_| Unpatchable::NoMain)?;
    let main = info.docx_main().ok_or(Unpatchable::NoMain)?.to_string();
    patch_part(original, &main, edits)
}

#[cfg(test)]
#[path = "text_patch_test.rs"]
mod text_patch_test;
