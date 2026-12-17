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
//! Plain Rust (the deck's own types), tested without a window.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    limits::{MAX_SLIDES, MAX_TITLE_CHARS},
    markdown::{hints_of, Flow, Para, SlideDoc},
    md_dialect::{background_from, color_from, layout_from_name, media_ref, transition_from, BackgroundValue, MediaRef},
    md_export::{directives_of, slide_doc_of},
    md_import::{fill_doc, mint_all, Stats},
    md_text::{looks_like_key_value, read_directive_value},
    model::{
        Background, BackgroundImage, Deck, Element, ElementKind, LayoutKind, ObjectKind, Paragraph, PlaceholderRole,
        Slide,
    },
    structure::infer_layout,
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
    /// Texts and slides cut by a cap.
    pub cut: usize,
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

fn detail_of(element: &Element) -> String {
    let name = |media: &str| media.rsplit('/').next().unwrap_or(media).to_string();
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

fn blocks_of(doc: &SlideDoc) -> Vec<FlowBlock> {
    let mut out: Vec<FlowBlock> = directives_of(doc)
        .into_iter()
        .map(|(key, value)| FlowBlock::Directive { key, value })
        .collect();
    for para in &doc.title {
        out.push(FlowBlock::Heading {
            level: 1,
            paragraph: para.p.clone(),
        });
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
    out
}

/// The blocks of slide `index`, without the rule before it.
#[must_use]
pub fn project_slide(deck: &Deck, index: usize) -> Vec<FlowBlock> {
    if index >= deck.slides.len() {
        return Vec::new();
    }
    blocks_of(&slide_doc_of(deck, index))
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

fn truthy(value: &str) -> bool {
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
        if blocks.is_empty() {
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

/// Writes a document into slide `at`, which keeps its id, its notes and the elements its placeholders
/// are: the layout the document says (or its content infers), the settings, the text of every
/// placeholder, the bubbles in the text and the free elements.
fn write_slide(deck: &mut Deck, at: usize, doc: SlideDoc, stats: &mut Stats) {
    let layout = doc.layout.unwrap_or_else(|| infer_layout(&hints_of(&doc, at == 0)));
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
    deck.slides[at].elements.extend(objects.into_iter().chain(doc.free));
    deck.place_objects(at);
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
    let mut report = SyncReport::default();
    let groups = split(blocks, &mut report);
    let old: Vec<Vec<FlowBlock>> = (0..deck.slides.len()).map(|i| project_slide(deck, i)).collect();
    let (mut origins, removed) = align(&old, &groups);
    let mut elements = Elements {
        pool: BTreeMap::new(),
        taken: BTreeMap::new(),
        grave: core::mem::take(graveyard),
    };
    elements.grave.round += 1;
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
    let mut stats = Stats::default();
    for (at, (origin, group)) in origins.iter().zip(&groups).enumerate() {
        if origin.same || (origin.old.is_none() && group.is_empty()) {
            continue;
        }
        let keep: BTreeSet<u64> = deck.slides[at].elements.iter().filter(|e| e.placeholder.is_some()).map(|e| e.id).collect();
        let doc = doc_of_blocks(group, deck, &mut elements, &keep, &mut report);
        write_slide(deck, at, doc, &mut stats);
        report.changed += 1;
    }
    report.plain += stats.plain;
    report.cut += stats.text_cut;
    report.slides = deck.slides.len();
    // what no bubble took leaves the deck, but not for good
    let present: BTreeSet<u64> = deck.slides.iter().flat_map(|s| s.elements.iter().map(|e| e.id)).collect();
    for (_, element) in core::mem::take(&mut elements.pool) {
        if !present.contains(&element.id) {
            elements.grave.bury_element(element);
        }
    }
    *graveyard = elements.grave;
    report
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
