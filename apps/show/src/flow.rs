//! The deck as one document, for the flow view. [`project`] reads the deck into a list of blocks:
//! per slide the directive lines (the layout when the content does not say it, the section, hidden,
//! transition and background), the title, the text of the columns with a bubble where an object
//! stands in it, and the elements that stand free; a [`FlowBlock::Rule`] stands between two slides.
//! [`sync`] takes the list back after an edit and writes it into the deck.
//!
//! The blocks are the same thing the Markdown file shows (`md_export.rs` writes them, `md_import.rs`
//! reads them), so the file, the flow view and the Slides view agree on the layout of a slide.
//!
//! - A slide whose blocks did not change is not touched. A slide that was edited keeps its id and its
//!   elements; the paragraphs of its placeholders are replaced and the size, the ink and the font of
//!   the text stay with the placeholder.
//! - A slide is found again after a `---` was typed, deleted or a slide moved: the blocks of the new
//!   document are lined up with the slides they came from (the unchanged ones first, the changed ones
//!   in order between them). A split keeps the id on its first half.
//! - An object block names its element by id. A bubble that stands on another slide now moves the
//!   element there; one that appears twice makes a copy; one that is gone deletes the element.
//! - What a sync takes out of the deck is not lost for good: a [`Graveyard`] keeps the slides that
//!   left (with their notes and settings) and the bubbles that left their slide, and a later sync
//!   puts them back when the same blocks, or the bubble's id, come again. That is what an undo of
//!   the editor does (it hands the old text back and knows nothing of the slide's notes), and what
//!   a slide cut from one place and pasted in another needs to keep its id.
//!
//! - A slide always has a line to write in: a slide with a place for a title shows its title line, also
//!   when it is empty, and a slide with no text at all an empty paragraph. The layout line shows where the
//!   content says too little ([`says_enough`]); a slide without one keeps the layout it has while its
//!   content fits it.
//! - A slide is changed when its text in the document changed, and by nothing else: [`sync_between`] compares what the
//!   document said before with what it says now. The deck says more than a document can (runs of the same look side by
//!   side, the level of a plain line), and a slide nobody touched keeps that.
//! - A slide that is written back keeps the order of its elements (what lies over what), and an object that
//!   was moved by hand its place. A slide that gets another layout by an edit gives its text the alignment of the new
//!   one where it had that of the old one; the document is told ([`alignments`]).
//! - Two slides joined into one keep the notes of both.
//!
//! Plain Rust (the deck's own types), tested without a window.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    limits::{MAX_NOTES_CHARS, MAX_SLIDES, MAX_TITLE_CHARS},
    markdown::{hints_of, Flow, Para, SlideDoc},
    md_dialect::{background_from, color_from, layout_from_name, media_ref, transition_from, BackgroundValue, MediaRef},
    md_export::{directives_of, slide_doc_of, slide_doc_with_blank_lines},
    md_import::{align_in, fill_doc, mint_all, Stats},
    md_text::{looks_like_key_value, read_directive_value},
    model::{
        Align, Background, BackgroundImage, Deck, Element, ElementKind, LayoutKind, ObjectKind, Paragraph,
        PlaceholderRole, Slide,
    },
    structure::{infer_layout, main_role, Hints},
};

/// The longest middle part of two lists of slides the alignment compares slide against slide
/// (`old * new`); a longer one is paired in order.
const MAX_ALIGN_CELLS: usize = 4_000_000;

/// How many slides and how many bubbles a [`Graveyard`] keeps; the oldest are forgotten first.
const GRAVE_SLIDES: usize = 64;
const GRAVE_ELEMENTS: usize = 512;

/// One block of the flow document.
#[derive(Debug, Clone, PartialEq)]
pub enum FlowBlock {
    /// The line between two slides (typed as `---`).
    Rule,
    /// A line of the slide's settings: `layout: two-content`, `section: Intro`, `hidden: true`,
    /// `transition: fade 500`, `background: #112233`. Drawn muted as `<!-- key: value -->`.
    Directive { key: String, value: String },
    /// The title of the slide (level 1) or the heading of a column (level 2).
    Heading { level: u8, paragraph: Paragraph },
    /// A paragraph or a bullet of the text of a column.
    Text(Paragraph),
    /// The start of the second column.
    Column,
    /// An element of the slide: a bubble (a picture, chart, table, video, embedded block or block of
    /// code) where it stands in the text, or a `free` element that stands where its frame says.
    Object {
        element: u64,
        /// What the element is; `None` for a shape, a text box or a group.
        kind: Option<ObjectKind>,
        free: bool,
        /// What the bubble says besides its kind: a file name, a chart title, the size of a table,
        /// the first line of a block of code.
        detail: String,
    },
}

/// What a [`sync`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Slides in the deck now.
    pub slides: usize,
    /// Slides that came from a rule that was typed.
    pub added: usize,
    /// Slides that are gone.
    pub removed: usize,
    /// Slides whose blocks changed and were written back.
    pub changed: usize,
    /// Directive lines that were not understood and bubbles whose element is nowhere.
    pub ignored: usize,
    /// Headings that stand where a heading has no place and were read as plain paragraphs.
    pub plain: usize,
    /// Slides past the cap.
    pub cut: usize,
    /// Texts cut by the cap of one text.
    pub text_cut: usize,
}

// ==== the text forms of the blocks ====

/// Whether a paragraph's whole text is a rule (`---`, `***`, `___`, three or more): the flow turns
/// such a paragraph into a [`FlowBlock::Rule`].
#[must_use]
pub fn is_rule_text(text: &str) -> bool {
    let text = text.trim();
    let mut chars = text.chars();
    match chars.next() {
        Some(first @ ('-' | '*' | '_')) => text.chars().count() >= 3 && chars.all(|c| c == first),
        _ => false,
    }
}

/// A directive as the paragraph that shows it.
#[must_use]
pub fn directive_text(key: &str, value: &str) -> String {
    format!("<!-- {key}: {value} -->")
}

/// The key and the value of a paragraph that is a directive line, when it is one.
#[must_use]
pub fn parse_directive_text(text: &str) -> Option<(String, String)> {
    let inner = text.trim().strip_prefix("<!--")?.strip_suffix("-->")?.trim();
    if !looks_like_key_value(inner) {
        return None;
    }
    let (key, value) = inner.split_once(':')?;
    Some((key.trim().to_string(), value.trim().to_string()))
}

// ==== the deck as blocks ====

/// Whether `file` is a name the app made up (an id of letters and digits in five groups): it says nothing to a person.
fn is_made_up(file: &str) -> bool {
    let stem = file.split('.').next().unwrap_or(file);
    stem.len() == 36 && stem.split('-').count() == 5 && stem.chars().all(|c| c == '-' || c.is_ascii_hexdigit())
}

/// The name of an object: the file of a picture (none for a name the app made up), the title of a chart, the size of a table, the first line
/// of a text.
pub(crate) fn detail_of(element: &Element) -> String {
    let name = |media: &str| {
        let file = media.rsplit('/').next().unwrap_or(media);
        if is_made_up(file) { String::new() } else { file.to_string() }
    };
    match &element.kind {
        ElementKind::Image { media, .. } | ElementKind::Video { media } => name(media),
        ElementKind::Chart { title, .. } => title.clone(),
        ElementKind::Table { rows, .. } => {
            format!("{} x {}", rows.len(), rows.iter().map(Vec::len).max().unwrap_or(0))
        }
        ElementKind::Embed { key, .. } => key.clone(),
        ElementKind::Text { body } if element.placeholder.is_none() => {
            body.text().lines().next().unwrap_or("").chars().take(40).collect()
        }
        _ => String::new(),
    }
}

/// What an element that stood in the text is, whether it is still anchored or not.
fn bubble_kind(element: &Element) -> Option<ObjectKind> {
    match &element.kind {
        ElementKind::Image { .. } => Some(ObjectKind::Image),
        ElementKind::Chart { .. } => Some(ObjectKind::Chart),
        ElementKind::Table { .. } => Some(ObjectKind::Table),
        ElementKind::Video { .. } => Some(ObjectKind::Video),
        ElementKind::Embed { .. } => Some(ObjectKind::Embed),
        ElementKind::Text { .. } if element.placeholder.is_none() => Some(ObjectKind::Code),
        _ => None,
    }
}

/// What a free element is: a picture, chart, table, video or embedded block that is not in the text;
/// a text box, a shape and a group are no bubble.
fn free_kind(element: &Element) -> Option<ObjectKind> {
    match element.kind {
        ElementKind::Text { .. } => None,
        _ => bubble_kind(element),
    }
}

/// Whether a paragraph has no letter in it: an empty place of the slide and not content.
fn is_blank(paragraph: &Paragraph) -> bool {
    paragraph.runs.iter().all(|r| r.text.is_empty())
}

/// The most plain lines under the title that are the subtitle of a title slide (a name, a date, a place).
const SUBTITLE_LINES: usize = 3;

/// Whether the content of a slide goes with `layout`, so that no line has to name it: it is the layout
/// the content infers, or the layout a first slide has while there is a title and a few plain lines at most, or the one a
/// new slide has while there is a title at most.
fn says_enough(layout: LayoutKind, hints: &Hints) -> bool {
    if layout == infer_layout(hints) {
        return true;
    }
    let lines = !hints.columns && hints.bullets + hints.objects == 0;
    match layout {
        LayoutKind::TitleAndContent => lines && hints.plain == 0,
        LayoutKind::TitleSlide => lines && hints.first_slide && hints.plain <= SUBTITLE_LINES,
        _ => false,
    }
}

/// `title_place` is the empty title line of the slide, when it has a place for a title.
fn blocks_of(doc: &SlideDoc, title_place: Option<Paragraph>) -> Vec<FlowBlock> {
    let mut out: Vec<FlowBlock> = directives_of(doc)
        .into_iter()
        .map(|(key, value)| FlowBlock::Directive { key, value })
        .collect();
    let settings = out.len();
    for para in &doc.title {
        out.push(FlowBlock::Heading {
            level: 1,
            paragraph: para.p.clone(),
        });
    }
    if let Some(paragraph) = title_place.filter(|_| doc.title.is_empty()) {
        out.push(FlowBlock::Heading { level: 1, paragraph });
    }
    for (c, flow) in doc.columns.iter().enumerate() {
        if c > 0 {
            out.push(FlowBlock::Column);
        }
        for item in flow {
            match item {
                Flow::Heading(paras) => {
                    out.extend(paras.iter().map(|p| FlowBlock::Heading {
                        level: 2,
                        paragraph: p.p.clone(),
                    }));
                }
                Flow::Para(p) => out.push(FlowBlock::Text(p.p.clone())),
                Flow::Object(e) => out.push(FlowBlock::Object {
                    element: e.id,
                    kind: bubble_kind(e),
                    free: false,
                    detail: detail_of(e),
                }),
            }
        }
    }
    for e in &doc.free {
        out.push(FlowBlock::Object {
            element: e.id,
            kind: free_kind(e),
            free: true,
            detail: detail_of(e),
        });
    }
    // a slide with no line of text has nowhere to write
    if !out.iter().any(|b| matches!(b, FlowBlock::Heading { .. } | FlowBlock::Text(_))) {
        out.insert(settings, FlowBlock::Text(Paragraph::default()));
    }
    out
}

/// The blocks of slide `index`, without the rule before it.
#[must_use]
pub fn project_slide(deck: &Deck, index: usize) -> Vec<FlowBlock> {
    let Some(slide) = deck.slides.get(index) else {
        return Vec::new();
    };
    let content = slide_doc_of(deck, index);
    let doc = SlideDoc {
        // an empty line says nothing about the layout
        layout: content.layout.filter(|layout| !says_enough(*layout, &hints_of(&content, index == 0))),
        ..slide_doc_with_blank_lines(deck, index)
    };
    let title_place = slide.placeholder(PlaceholderRole::Title).and_then(Element::body).map(|body| Paragraph {
        align: body.paragraphs.first().map_or(Align::Left, |p| p.align),
        ..Paragraph::default()
    });
    blocks_of(&doc, title_place)
}

/// The whole deck as blocks: the slides one after the other with a [`FlowBlock::Rule`] between.
#[must_use]
pub fn project(deck: &Deck) -> Vec<FlowBlock> {
    let mut out = Vec::new();
    for index in 0..deck.slides.len() {
        if index > 0 {
            out.push(FlowBlock::Rule);
        }
        out.extend(project_slide(deck, index));
    }
    out
}

/// The block of `blocks` slide `slide` is shown at: its title, else its first line of text, else its first block.
#[must_use]
pub fn head_of_slide(blocks: &[FlowBlock], slide: usize) -> usize {
    let mut at = 0;
    let mut first = None;
    let mut text = None;
    for (index, block) in blocks.iter().enumerate() {
        if *block == FlowBlock::Rule {
            at += 1;
            continue;
        }
        if at < slide {
            continue;
        }
        if at > slide {
            break;
        }
        let _ = first.get_or_insert(index);
        match block {
            FlowBlock::Heading { level: 1, .. } => return index,
            FlowBlock::Heading { .. } | FlowBlock::Text(_) => {
                let _ = text.get_or_insert(index);
            }
            _ => {}
        }
    }
    text.or(first).unwrap_or(0)
}

/// Whether two lists of blocks say the same: a bubble is the same bubble when its element and its place
/// (in the text or free) are, whatever else the list knows of it. What the editor hands back of a bubble is
/// its id and nothing more (the kind and the detail are the deck's), so a slide read back from the editor
/// is not a changed slide because of its bubbles.
#[must_use]
pub fn same_blocks(a: &[FlowBlock], b: &[FlowBlock]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|pair| match pair {
            (FlowBlock::Object { element: e1, free: f1, .. }, FlowBlock::Object { element: e2, free: f2, .. }) => e1 == e2 && f1 == f2,
            (x, y) => x == y,
        })
}

// ==== blocks back into the deck ====

/// Splits at the rules into one group per slide (at least one); the groups past [`MAX_SLIDES`] are cut.
fn split<'b>(blocks: &'b [FlowBlock], report: &mut SyncReport) -> Vec<&'b [FlowBlock]> {
    let mut groups = Vec::new();
    let mut start = 0;
    for (i, block) in blocks.iter().enumerate() {
        if *block == FlowBlock::Rule {
            groups.push(&blocks[start..i]);
            start = i + 1;
        }
    }
    groups.push(&blocks[start..]);
    if groups.len() > MAX_SLIDES {
        report.cut += groups.len() - MAX_SLIDES;
        groups.truncate(MAX_SLIDES);
    }
    groups
}

/// A paragraph of a block as a paragraph of the slide document: its alignment is its own.
fn para_of(paragraph: &Paragraph) -> Para {
    Para {
        p: paragraph.clone(),
        align: Some(paragraph.align),
    }
}

pub(crate) fn truthy(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "on" | "1" | "")
}

/// Applies one directive line to a slide document; whether the line was understood.
fn set_directive(doc: &mut SlideDoc, key: &str, value: &str) -> bool {
    let value = read_directive_value(value);
    match key.trim().to_ascii_lowercase().as_str() {
        "layout" => layout_from_name(&value).map(|layout| doc.layout = Some(layout)).is_some(),
        "section" => {
            let name: String = value.trim().chars().take(MAX_TITLE_CHARS).collect();
            if name.is_empty() {
                return false;
            }
            doc.section = Some(name);
            true
        }
        "hidden" | "hide" => {
            doc.hidden = truthy(&value);
            true
        }
        "transition" => {
            doc.transition = Some(transition_from(&value));
            true
        }
        "background" => match background_from(&value) {
            Some(BackgroundValue::Ground(ground)) => {
                doc.background = Some(ground);
                true
            }
            Some(BackgroundValue::Picture(path, fit)) => match media_ref(&path) {
                MediaRef::Local(key) => {
                    doc.background_image = Some((key, fit));
                    true
                }
                _ => false,
            },
            None => color_from(&value)
                .map(|color| doc.background = Some(Background::Solid { color }))
                .is_some(),
        },
        _ => false,
    }
}

/// A slide that left the deck, with the blocks it had.
#[derive(Debug, Clone)]
struct Grave {
    blocks: Vec<FlowBlock>,
    slide: Slide,
    /// The sync that buried it.
    round: u64,
}

/// What syncs took out of the deck and may be asked for again: the slides that left (with their
/// notes, settings and elements) and the bubbles that left their slide. One belongs to one flow
/// view; a sync that is given none starts with an empty one.
#[derive(Debug, Clone, Default)]
pub struct Graveyard {
    slides: Vec<Grave>,
    /// Oldest first.
    elements: Vec<Element>,
    round: u64,
}

impl Graveyard {
    /// How many slides and bubbles it keeps.
    #[must_use]
    pub fn len(&self) -> (usize, usize) {
        (self.slides.len(), self.elements.len())
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slides.is_empty() && self.elements.is_empty()
    }

    fn bury_slide(&mut self, blocks: Vec<FlowBlock>, slide: Slide) {
        if self.slides.len() >= GRAVE_SLIDES {
            self.slides.remove(0);
        }
        self.slides.push(Grave {
            blocks,
            slide,
            round: self.round,
        });
    }

    fn bury_element(&mut self, element: Element) {
        self.elements.retain(|e| e.id != element.id);
        if self.elements.len() >= GRAVE_ELEMENTS {
            self.elements.remove(0);
        }
        self.elements.push(element);
    }

    /// The slide that left with exactly these blocks, and whether it left in this very sync (a slide
    /// that was moved).
    fn dig_slide(&mut self, blocks: &[FlowBlock]) -> Option<(Slide, bool)> {
        // an empty slide is like any other empty slide: a new one is not the one that left
        if !blocks.iter().any(is_content) {
            return None;
        }
        let at = self.slides.iter().position(|g| same_blocks(&g.blocks, blocks))?;
        let grave = self.slides.remove(at);
        let ids: BTreeSet<u64> = grave.slide.elements.iter().map(|e| e.id).collect();
        self.elements.retain(|e| !ids.contains(&e.id));
        Some((grave.slide, grave.round == self.round))
    }

    fn dig_element(&mut self, id: u64) -> Option<Element> {
        let at = self.elements.iter().position(|e| e.id == id)?;
        Some(self.elements.remove(at))
    }
}

/// Where a bubble's element comes from when a slide is written back.
struct Elements {
    /// What the slides that changed or went gave up, by id.
    pool: BTreeMap<u64, Element>,
    /// A copy of every element that was taken from the pool, for a second bubble of the same id.
    taken: BTreeMap<u64, Element>,
    grave: Graveyard,
}

impl Elements {
    /// The element of bubble `id`: the one the pool holds, a copy of it when another bubble took it
    /// already, a copy of the one a slide that did not change still holds, else the one an earlier
    /// sync took out of the deck (it comes back with its id).
    fn resolve(&mut self, deck: &mut Deck, id: u64) -> Option<Element> {
        if let Some(element) = self.pool.remove(&id) {
            self.taken.insert(id, element.clone());
            return Some(element);
        }
        let source = self.taken.get(&id).cloned().or_else(|| {
            deck.slides
                .iter()
                .flat_map(|s| s.elements.iter())
                .find(|e| e.id == id && e.placeholder.is_none())
                .cloned()
        });
        let Some(source) = source else {
            let element = self.grave.dig_element(id)?;
            self.taken.insert(id, element.clone());
            return Some(element);
        };
        let mut copy = source;
        mint_all(deck, &mut copy);
        Some(copy)
    }
}

/// The document a group of blocks shows, with the elements its bubbles name; `keep` are the ids of the
/// elements the slide keeps anyway (its placeholders).
fn doc_of_blocks(
    blocks: &[FlowBlock],
    deck: &mut Deck,
    elements: &mut Elements,
    keep: &BTreeSet<u64>,
    report: &mut SyncReport,
) -> SlideDoc {
    let mut doc = SlideDoc::empty();
    // the title is the run of level 1 headings that starts at the first one; a later one is plain text
    let mut title_closed = false;
    let mut in_title = false;
    for block in blocks {
        let is_title = matches!(block, FlowBlock::Heading { level: 1, .. }) && !title_closed;
        if in_title && !is_title {
            title_closed = true;
        }
        in_title = is_title;
        match block {
            FlowBlock::Rule => {}
            FlowBlock::Directive { key, value } => {
                if !set_directive(&mut doc, key, value) {
                    report.ignored += 1;
                }
            }
            FlowBlock::Heading { paragraph, .. } if is_title => doc.title.push(para_of(paragraph)),
            FlowBlock::Heading { level, paragraph } => {
                let column = doc.columns.last_mut().expect("a column");
                if *level == 1 {
                    report.plain += 1;
                    column.push(Flow::Para(para_of(paragraph)));
                } else if let Some(Flow::Heading(paras)) = column.last_mut() {
                    paras.push(para_of(paragraph));
                } else {
                    column.push(Flow::Heading(vec![para_of(paragraph)]));
                }
            }
            FlowBlock::Text(paragraph) => {
                doc.columns.last_mut().expect("a column").push(Flow::Para(para_of(paragraph)));
            }
            FlowBlock::Column => {
                if doc.columns.len() < 2 {
                    doc.columns.push(Vec::new());
                } else {
                    report.ignored += 1;
                }
            }
            FlowBlock::Object { element, free, .. } => {
                if keep.contains(element) {
                    continue;
                }
                match elements.resolve(deck, *element) {
                    // a bubble that stands free stands where its frame says, whatever text it was anchored in
                    Some(mut resolved) if *free => {
                        resolved.anchor = None;
                        doc.free.push(resolved);
                    }
                    Some(resolved) => doc.columns.last_mut().expect("a column").push(Flow::Object(resolved)),
                    None => report.ignored += 1,
                }
            }
        }
    }
    doc
}

/// Whether an item of a column is an empty paragraph.
fn is_blank_item(item: &Flow) -> bool {
    match item {
        Flow::Heading(paras) => paras.iter().all(|p| is_blank(&p.p)),
        Flow::Para(p) => is_blank(&p.p),
        Flow::Object(_) => false,
    }
}

/// Takes the empty places out of a document: a title and a column with no letter in them, the empty lines over the heading of a column (which is
/// one because it comes first). Every other empty line stays: the person made it.
fn without_empty_places(doc: &mut SlideDoc) {
    if doc.title.iter().all(|p| is_blank(&p.p)) {
        doc.title.clear();
    }
    for column in &mut doc.columns {
        let blank = column.iter().take_while(|item| is_blank_item(item)).count();
        if matches!(column.get(blank), None | Some(Flow::Heading(_))) {
            column.drain(..blank);
        }
    }
}

/// The layout a document asks for: the one its line names, else the one the slide has while the content fits it, else the one the
/// content infers. An empty paragraph says nothing.
fn layout_for(doc: &SlideDoc, now: LayoutKind, first: bool) -> LayoutKind {
    if let Some(layout) = doc.layout {
        return layout;
    }
    let mut content = doc.clone();
    for column in &mut content.columns {
        column.retain(|item| !is_blank_item(item));
    }
    let hints = hints_of(&content, first);
    if says_enough(now, &hints) {
        now
    } else {
        infer_layout(&hints)
    }
}

/// What a slide was before its blocks are written back.
struct Before {
    /// Its elements by id, the one that lies lowest first.
    order: Vec<u64>,
    /// The layout its text has the alignment of: its own, for a new slide the one of the slide the text was typed on.
    layout: LayoutKind,
    /// The slide is new: a left line is one nobody aligned.
    fresh: bool,
}

/// The paragraphs of a document with the role each has on a slide of `layout`.
fn with_roles(doc: &mut SlideDoc, layout: LayoutKind) -> Vec<(PlaceholderRole, &mut Para)> {
    let mut out: Vec<(PlaceholderRole, &mut Para)> = doc.title.iter_mut().map(|p| (PlaceholderRole::Title, p)).collect();
    for (c, column) in doc.columns.iter_mut().enumerate() {
        let (body, heading) = if c == 0 {
            (main_role(layout), PlaceholderRole::Heading)
        } else {
            (PlaceholderRole::Body2, PlaceholderRole::Heading2)
        };
        for item in column {
            match item {
                Flow::Heading(paras) => out.extend(paras.iter_mut().map(|p| (heading, p))),
                Flow::Para(p) => out.push((body, p)),
                Flow::Object(_) => {}
            }
        }
    }
    out
}

/// Puts the elements of a slide back into the order they had; a new one lies over them. Objects at one place in the text stand in the order
/// of the text (`in_text`).
fn keep_order(slide: &mut Slide, order: &[u64], in_text: &[u64]) {
    let rank = |id: u64| order.iter().position(|o| *o == id).unwrap_or(usize::MAX);
    slide.elements.sort_by_key(|e| rank(e.id));
    let mut places: Vec<(PlaceholderRole, usize, Vec<usize>)> = Vec::new();
    for (i, e) in slide.elements.iter().enumerate() {
        let Some(anchor) = e.anchor.filter(|_| in_text.contains(&e.id)) else {
            continue;
        };
        match places.iter_mut().find(|(role, after, _)| (*role, *after) == (anchor.role, anchor.after_paragraph)) {
            Some((_, _, list)) => list.push(i),
            None => places.push((anchor.role, anchor.after_paragraph, vec![i])),
        }
    }
    for (_, _, list) in places.into_iter().filter(|(_, _, list)| list.len() > 1) {
        let mut objects: Vec<Element> = list.iter().map(|&i| slide.elements[i].clone()).collect();
        objects.sort_by_key(|e| in_text.iter().position(|id| *id == e.id));
        for (i, e) in list.into_iter().zip(objects) {
            slide.elements[i] = e;
        }
    }
}

/// The plain lines of a slide that have a level, which no document shows: the text and the level.
fn levels_of(slide: &Slide) -> Vec<(String, u8)> {
    slide
        .elements
        .iter()
        .filter(|e| e.placeholder.is_some())
        .filter_map(Element::body)
        .flat_map(|b| b.paragraphs.iter())
        .filter(|p| !p.bullet && p.level > 0)
        .map(|p| (p.text(), p.level))
        .collect()
}

/// Writes a document into slide `at`, which keeps its id, its notes and the elements its placeholders
/// are: the layout the document says (or its content infers), the settings, the text of every
/// placeholder, the bubbles in the text and the free elements. Whether the text got the alignment of another layout.
fn write_slide(deck: &mut Deck, at: usize, mut doc: SlideDoc, before: &Before, stats: &mut Stats) -> bool {
    without_empty_places(&mut doc);
    let mut levels = levels_of(&deck.slides[at]);
    stats.longest_text = deck.slides[at].elements.iter().filter_map(Element::body).map(|b| b.text().chars().count()).max().unwrap_or(0);
    let layout = layout_for(&doc, deck.slides[at].layout, at == 0);
    let realigned = before.fresh || before.layout != layout;
    if realigned {
        for (role, para) in with_roles(&mut doc, before.layout) {
            let of_the_layout = para.p.align == align_in(deck, before.layout, role) || (before.fresh && para.p.align == Align::Left);
            para.align = (!of_the_layout).then_some(para.p.align);
        }
    }
    if deck.slides[at].layout != layout {
        deck.apply_layout(at, layout);
    }
    {
        let slide = &mut deck.slides[at];
        slide.section = doc.section;
        slide.hidden = doc.hidden;
        slide.transition = doc.transition.unwrap_or_default();
        slide.background = doc.background;
        slide.background_image = doc.background_image.map(|(media, fit)| BackgroundImage { media, fit });
    }
    // every text placeholder starts empty: what the blocks hold is written over it
    let specs = deck.layout_specs(layout);
    let mut seen: Vec<PlaceholderRole> = Vec::new();
    for element in &mut deck.slides[at].elements {
        let Some(role) = element.placeholder else {
            continue;
        };
        // a second text of the same role stands free: it keeps what it holds
        if seen.contains(&role) || !matches!(element.kind, ElementKind::Text { .. }) {
            continue;
        }
        seen.push(role);
        let spec = specs.iter().find(|s| s.role == role);
        if let Some(body) = element.body_mut() {
            body.paragraphs = vec![Paragraph {
                runs: Vec::new(),
                align: spec.map_or(Paragraph::default().align, |s| s.align),
                bullet: spec.is_some_and(|s| s.bullets),
                level: 0,
            }];
        }
    }
    let objects = fill_doc(deck, at, layout, doc.title, doc.columns, stats);
    let in_text: Vec<u64> = objects.iter().map(|e| e.id).collect();
    let slide = &mut deck.slides[at];
    slide.elements.extend(objects.into_iter().chain(doc.free));
    // the place of a layout the slide no longer has goes with its text (the second column of two that were joined)
    slide.elements.retain(|e| {
        e.placeholder.is_none_or(|role| specs.iter().any(|s| s.role == role)) || e.body().is_none_or(|b| !b.paragraphs.iter().all(is_blank))
    });
    keep_order(slide, &before.order, &in_text);
    for p in slide.elements.iter_mut().filter(|e| e.placeholder.is_some()).filter_map(Element::body_mut).flat_map(|b| b.paragraphs.iter_mut()) {
        if let Some(found) = levels.iter().position(|(text, _)| !p.bullet && p.level == 0 && *text == p.text()) {
            p.level = levels.swap_remove(found).1;
        }
    }
    deck.place_objects(at);
    realigned
}

/// The alignment blocks of text have on the slide and not in the document: the index in `typed` and the alignment. The blocks are those of one
/// slide, as the document and as the deck have them ([`project_slide`]).
#[must_use]
pub fn alignments(typed: &[FlowBlock], shown: &[FlowBlock]) -> Vec<(usize, Align)> {
    let text = |block: &FlowBlock| match block {
        FlowBlock::Heading { level, paragraph } => Some((*level, paragraph.text(), paragraph.align)),
        FlowBlock::Text(paragraph) => Some((0, paragraph.text(), paragraph.align)),
        _ => None,
    };
    let mut left: Vec<(u8, String, Align)> = shown.iter().filter_map(text).collect();
    let mut out = Vec::new();
    for (index, block) in typed.iter().enumerate() {
        let Some((level, words, align)) = text(block) else {
            continue;
        };
        // a line without a letter is the same line only when it is of the same kind
        let found = left.iter().position(|(l, w, _)| *w == words && (!words.is_empty() || *l == level));
        if let Some(found) = found {
            let (_, _, there) = left.remove(found);
            if there != align {
                out.push((index, there));
            }
        }
    }
    out
}

// ==== lining the new slides up with the old ones ====

/// Where a slide of the new document comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Origin {
    /// The old slide it is, if any.
    old: Option<usize>,
    /// Its blocks are the old slide's blocks.
    same: bool,
}

/// Lines `new` up with `old`: the slides at the start and at the end that did not change, then the
/// ones in between that did not (a longest common run), then the changed ones between those in order.
/// Returns the origin of every new slide and the old slides that are gone.
fn align(old: &[Vec<FlowBlock>], new: &[&[FlowBlock]]) -> (Vec<Origin>, Vec<usize>) {
    let same = |i: usize, j: usize| same_blocks(&old[i], new[j]);
    let mut origins: Vec<Option<Origin>> = vec![None; new.len()];
    let mut taken_old = vec![false; old.len()];
    let mut start = 0;
    while start < old.len() && start < new.len() && same(start, start) {
        origins[start] = Some(Origin { old: Some(start), same: true });
        taken_old[start] = true;
        start += 1;
    }
    let (mut end_old, mut end_new) = (old.len(), new.len());
    while end_old > start && end_new > start && same(end_old - 1, end_new - 1) {
        end_old -= 1;
        end_new -= 1;
        origins[end_new] = Some(Origin { old: Some(end_old), same: true });
        taken_old[end_old] = true;
    }
    let (rows, cols) = (end_old - start, end_new - start);
    if rows > 0 && cols > 0 && rows.saturating_mul(cols) <= MAX_ALIGN_CELLS {
        // the table of the longest common run of the tails
        let width = cols + 1;
        let mut table = vec![0u32; (rows + 1) * width];
        for i in (0..rows).rev() {
            for j in (0..cols).rev() {
                table[i * width + j] = if same(start + i, start + j) {
                    table[(i + 1) * width + j + 1] + 1
                } else {
                    table[(i + 1) * width + j].max(table[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < rows && j < cols {
            if same(start + i, start + j) {
                origins[start + j] = Some(Origin { old: Some(start + i), same: true });
                taken_old[start + i] = true;
                i += 1;
                j += 1;
            } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    // what is left between two lined-up slides: the changed ones, in order
    let mut next_old = 0;
    let mut j = 0;
    while j < new.len() {
        if origins[j].is_some() {
            next_old = origins[j].and_then(|o| o.old).map_or(next_old, |k| k + 1);
            j += 1;
            continue;
        }
        // the old slides before the next lined-up one that nothing took
        let limit = origins[j..]
            .iter()
            .find_map(|o| o.as_ref().and_then(|o| o.old))
            .unwrap_or(old.len());
        let mut k = next_old;
        while k < limit && taken_old[k] {
            k += 1;
        }
        if k < limit {
            origins[j] = Some(Origin { old: Some(k), same: false });
            taken_old[k] = true;
            next_old = k + 1;
        } else {
            origins[j] = Some(Origin { old: None, same: false });
        }
        j += 1;
    }
    let removed = (0..old.len()).filter(|k| !taken_old[*k]).collect();
    (origins.into_iter().flatten().collect(), removed)
}

/// Writes the blocks of the flow document into the deck. See the module's text. What leaves the deck
/// is gone for good; [`sync_with`] keeps it.
pub fn sync(deck: &mut Deck, blocks: &[FlowBlock]) -> SyncReport {
    sync_with(deck, blocks, &mut Graveyard::default())
}

/// [`sync`] with a [`Graveyard`]: the slides and the bubbles that leave the deck are put in it, and
/// a slide with the blocks of one that left, or a bubble of an id that left, is taken out of it again
/// (a slide with its id, notes and settings, a bubble with its id and frame).
pub fn sync_with(deck: &mut Deck, blocks: &[FlowBlock], graveyard: &mut Graveyard) -> SyncReport {
    let said = project(deck);
    sync_between(deck, &said, blocks, graveyard).0
}

/// Whether `blocks` have as many slides as the deck, so that each of their slides is the deck's at the same place.
#[must_use]
pub fn is_of(blocks: &[FlowBlock], deck: &Deck) -> bool {
    blocks.iter().filter(|b| **b == FlowBlock::Rule).count() + 1 == deck.slides.len()
}

/// [`sync_with`] for a document that said `said` when the deck was last what it is now, and says `blocks` now: a slide is changed when its
/// blocks are other ones than before, whatever the deck knows of it besides. Returns the slides whose text got the alignment of another
/// layout as well.
pub fn sync_between(
    deck: &mut Deck,
    said: &[FlowBlock],
    blocks: &[FlowBlock],
    graveyard: &mut Graveyard,
) -> (SyncReport, Vec<usize>) {
    let mut report = SyncReport::default();
    let groups = split(blocks, &mut report);
    let old: Vec<Vec<FlowBlock>> = if is_of(said, deck) {
        split(said, &mut SyncReport::default()).into_iter().map(<[FlowBlock]>::to_vec).collect()
    } else {
        (0..deck.slides.len()).map(|i| project_slide(deck, i)).collect()
    };
    let (mut origins, removed) = align(&old, &groups);
    let mut elements = Elements {
        pool: BTreeMap::new(),
        taken: BTreeMap::new(),
        grave: core::mem::take(graveyard),
    };
    elements.grave.round += 1;
    let joined = joined_notes(deck, &old, &groups, &origins, &removed);
    let orders: BTreeMap<u64, Vec<u64>> =
        deck.slides.iter().map(|s| (s.id, s.elements.iter().map(|e| e.id).collect())).collect();
    let mut old_slides: Vec<Option<Slide>> = core::mem::take(&mut deck.slides).into_iter().map(Some).collect();
    // what a slide that changed or went gives up: the elements that are not its placeholders
    let give_up = |slide: &mut Slide, pool: &mut BTreeMap<u64, Element>| {
        let (keep, give): (Vec<Element>, Vec<Element>) = core::mem::take(&mut slide.elements)
            .into_iter()
            .partition(|e| e.placeholder.is_some());
        slide.elements = keep;
        for e in give {
            pool.insert(e.id, e);
        }
    };
    for &k in &removed {
        if let Some(slide) = old_slides[k].as_mut() {
            elements.grave.bury_slide(old[k].clone(), slide.clone());
            give_up(slide, &mut elements.pool);
        }
        old_slides[k] = None;
        report.removed += 1;
    }
    for origin in &origins {
        if let (Some(k), false) = (origin.old, origin.same) {
            if let Some(slide) = old_slides[k].as_mut() {
                give_up(slide, &mut elements.pool);
            }
        }
    }
    // the slides in their new order; a rule that was typed made a slide with the default layout, unless
    // the blocks are those of a slide that left, which comes back as it was
    for (at, origin) in origins.iter_mut().enumerate() {
        match origin.old {
            Some(k) => {
                if let Some(slide) = old_slides[k].take() {
                    deck.slides.push(slide);
                }
            }
            None => match elements.grave.dig_slide(groups[at]) {
                Some((slide, moved)) => {
                    if moved {
                        report.removed = report.removed.saturating_sub(1);
                    } else {
                        report.added += 1;
                    }
                    let slide = restored(deck, &old_slides, slide, &mut elements.pool);
                    // a slide that was joined to the one before it left its notes there: they go back with it
                    if let Some(before) = deck.slides.last_mut().filter(|_| !slide.notes.is_empty()) {
                        if let Some(own) = before.notes.strip_suffix(&format!("\n\n{}", slide.notes)) {
                            before.notes = own.to_string();
                        }
                    }
                    deck.slides.push(slide);
                    origin.same = true;
                }
                None => {
                    let at = deck.slides.len();
                    deck.add_slide(at, LayoutKind::TitleAndContent);
                    report.added += 1;
                }
            },
        }
    }
    for (at, notes) in joined {
        add_notes(&mut deck.slides[at].notes, &notes);
    }
    // the layout the text of each slide was typed on: a slide that is new has it from the one before it
    let mut layouts: Vec<LayoutKind> = Vec::with_capacity(deck.slides.len());
    for (slide, origin) in deck.slides.iter().zip(&origins) {
        let fresh = origin.old.is_none() && !origin.same;
        layouts.push(layouts.last().copied().filter(|_| fresh).unwrap_or(slide.layout));
    }
    let mut realigned = Vec::new();
    let mut stats = Stats::default();
    for (at, (origin, group)) in origins.iter().zip(&groups).enumerate() {
        if origin.same || (origin.old.is_none() && group.is_empty()) {
            continue;
        }
        let keep: BTreeSet<u64> = deck.slides[at].elements.iter().filter(|e| e.placeholder.is_some()).map(|e| e.id).collect();
        let doc = doc_of_blocks(group, deck, &mut elements, &keep, &mut report);
        let before = Before {
            order: orders.get(&deck.slides[at].id).cloned().unwrap_or_default(),
            layout: layouts[at],
            fresh: origin.old.is_none(),
        };
        if write_slide(deck, at, doc, &before, &mut stats) {
            realigned.push(at);
        }
        report.changed += 1;
    }
    report.plain += stats.plain;
    report.text_cut += stats.text_cut;
    report.slides = deck.slides.len();
    // what no bubble took leaves the deck, but not for good
    let present: BTreeSet<u64> = deck.slides.iter().flat_map(|s| s.elements.iter().map(|e| e.id)).collect();
    for (_, element) in core::mem::take(&mut elements.pool) {
        if !present.contains(&element.id) {
            elements.grave.bury_element(element);
        }
    }
    *graveyard = elements.grave;
    (report, realigned)
}

/// Whether a block is something the person wrote or put on the slide: a text with letters in it, a bubble.
fn is_content(block: &FlowBlock) -> bool {
    match block {
        FlowBlock::Heading { paragraph, .. } | FlowBlock::Text(paragraph) => !is_blank(paragraph),
        FlowBlock::Object { .. } => true,
        FlowBlock::Rule | FlowBlock::Directive { .. } | FlowBlock::Column => false,
    }
}

/// What a join of two slides (the rule between them is gone) leaves of the second one's notes: the new slide that took its blocks,
/// and the notes. They go only when nothing of the slide is left: then it was deleted and not joined.
fn joined_notes(
    deck: &Deck,
    old: &[Vec<FlowBlock>],
    new: &[&[FlowBlock]],
    origins: &[Origin],
    removed: &[usize],
) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for &k in removed {
        let notes = &deck.slides[k].notes;
        if notes.trim().is_empty() {
            continue;
        }
        // the slide before it that is still there took it, if its blocks are there now
        let taker = (0..new.len())
            .filter(|&j| !origins[j].same && origins[j].old.is_some_and(|o| o < k))
            .max_by_key(|&j| origins[j].old);
        let Some(j) = taker else {
            continue;
        };
        let has = |block: &FlowBlock| new[j].iter().any(|b| same_blocks(core::slice::from_ref(b), core::slice::from_ref(block)));
        let mut content = old[k].iter().filter(|b| is_content(b)).peekable();
        if content.peek().is_none() || content.any(has) {
            out.push((j, notes.clone()));
        }
    }
    out
}

/// The notes of a slide with those of the slide that was joined to it after them, held to the cap of the notes.
fn add_notes(notes: &mut String, more: &str) {
    if notes.trim().is_empty() {
        notes.clear();
    } else {
        notes.push_str("\n\n");
    }
    notes.push_str(more);
    if let Some(cut) = crate::limits::over(notes, MAX_NOTES_CHARS).map(str::len) {
        notes.truncate(cut);
    }
}

/// A slide taken out of the graveyard, fit to stand in the deck again: an element of it that is in the
/// deck on another slide now (a bubble that was pasted there) is a copy with an id of its own, and the
/// elements the pool still holds are the slide's.
fn restored(deck: &mut Deck, waiting: &[Option<Slide>], mut slide: Slide, pool: &mut BTreeMap<u64, Element>) -> Slide {
    let used: BTreeSet<u64> = deck
        .slides
        .iter()
        .chain(waiting.iter().flatten())
        .flat_map(|s| s.elements.iter().map(|e| e.id))
        .collect();
    for element in &mut slide.elements {
        pool.remove(&element.id);
        if used.contains(&element.id) {
            mint_all(deck, element);
        }
    }
    slide
}

#[cfg(test)]
#[path = "flow_test.rs"]
pub(crate) mod flow_test;
