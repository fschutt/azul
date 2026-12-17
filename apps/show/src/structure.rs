//! The structure of a slide: ONE reading of "what is on this slide", in the order a person reads
//! it. The Markdown file, the flow view, the semantic card and the organizing view's rows all call
//! [`parts`]; the paginated view is derived from it plus the template. Plain Rust (no azul types),
//! tested without a window.
//!
//! A slide's parts are, in this order: the title, the subtitle, the heading of the first column,
//! the body of the first column, the heading and the body of the second column. Inside a text a
//! paragraph is a part and so is every object (a picture, a chart, a table, a video, a block of
//! another document) that is anchored in it ([`Anchor`]: after how many paragraphs of that text it
//! stands). What is not anchored (a drawn shape, a text box, a group, an object from a PowerPoint
//! file) is a free part at the end. An empty paragraph is no part.
//!
//! The edits at the end of the file are the inverse: they change the slide the way a person
//! changes the structure (promote or demote a paragraph, make one the title, move a part up or
//! down, switch the kind of an object, insert an object) and keep what the structure does not
//! hold (sizes, inks, fonts, animations, frames).

use crate::{
    limits::MAX_LIST_LEVEL,
    model::{
        Align, Anchor, Deck, Element, ElementKind, Frame, LayoutKind, ObjectKind, Paragraph, PlaceholderRole,
        ShapeKind, Slide,
    },
};

/// The text placeholders in the order a slide is read.
pub const ROLES: [PlaceholderRole; 6] = [
    PlaceholderRole::Title,
    PlaceholderRole::Subtitle,
    PlaceholderRole::Heading,
    PlaceholderRole::Body,
    PlaceholderRole::Heading2,
    PlaceholderRole::Body2,
];

/// Where a role stands in the reading order.
#[must_use]
pub const fn rank(role: PlaceholderRole) -> u8 {
    match role {
        PlaceholderRole::Title => 0,
        PlaceholderRole::Subtitle => 1,
        PlaceholderRole::Heading => 2,
        PlaceholderRole::Body => 3,
        PlaceholderRole::Heading2 => 4,
        PlaceholderRole::Body2 => 5,
    }
}

/// The role the running text of a layout has: the subtitle of a title or section slide, else the body.
#[must_use]
pub const fn main_role(layout: LayoutKind) -> PlaceholderRole {
    match layout {
        LayoutKind::TitleSlide | LayoutKind::SectionHeader => PlaceholderRole::Subtitle,
        _ => PlaceholderRole::Body,
    }
}

/// One paragraph of a text placeholder.
#[derive(Debug, Clone, PartialEq)]
pub struct TextPart {
    pub role: PlaceholderRole,
    /// The placeholder's element id.
    pub element: u64,
    /// The paragraph's place in that element's paragraphs (empty paragraphs count).
    pub index: usize,
    pub paragraph: Paragraph,
}

/// A thing anchored in the text of a placeholder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectPart {
    pub element: u64,
    pub kind: ObjectKind,
    pub anchor: Anchor,
    /// Placed by hand: its frame stays when the template or the layout changes.
    pub pinned: bool,
}

/// What a free part is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FreeKind {
    /// A picture, chart, table, video or block of another document that is not anchored.
    Object(ObjectKind),
    Shape(ShapeKind),
    /// A text box, or a second placeholder of a role the slide has already.
    TextBox,
    Group,
}

/// An element that stands where its frame says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FreePart {
    pub element: u64,
    pub kind: FreeKind,
}

/// One part of a slide's structure.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(TextPart),
    Object(ObjectPart),
    Free(FreePart),
}

impl Part {
    /// The id of the element that holds the part.
    #[must_use]
    pub const fn element(&self) -> u64 {
        match self {
            Self::Text(t) => t.element,
            Self::Object(o) => o.element,
            Self::Free(f) => f.element,
        }
    }

    /// The role of a text part.
    #[must_use]
    pub const fn role(&self) -> Option<PlaceholderRole> {
        match self {
            Self::Text(t) => Some(t.role),
            _ => None,
        }
    }

    /// A line that says what the part is, without ids: `title: Hello`, `body (bullet 1): Text`,
    /// `object image after body 2`. Tests and the organizing view's rows compare these.
    #[must_use]
    pub fn outline(&self) -> String {
        match self {
            Self::Text(t) => {
                let name = match t.role {
                    PlaceholderRole::Title => "title",
                    PlaceholderRole::Subtitle => "subtitle",
                    PlaceholderRole::Heading => "heading",
                    PlaceholderRole::Heading2 => "heading2",
                    PlaceholderRole::Body => "body",
                    PlaceholderRole::Body2 => "body2",
                };
                let shape = if t.paragraph.bullet {
                    format!(" (bullet {})", t.paragraph.level)
                } else if t.paragraph.level > 0 {
                    format!(" (level {})", t.paragraph.level)
                } else {
                    String::new()
                };
                format!("{name}{shape}: {}", t.paragraph.text())
            }
            Self::Object(o) => format!(
                "object {} after {:?} {}{}",
                kind_name(o.kind),
                o.anchor.role,
                o.anchor.after_paragraph,
                if o.pinned { " pinned" } else { "" }
            ),
            Self::Free(f) => match f.kind {
                FreeKind::Object(k) => format!("free {}", kind_name(k)),
                FreeKind::Shape(s) => format!("free shape {s:?}"),
                FreeKind::TextBox => String::from("free text box"),
                FreeKind::Group => String::from("free group"),
            },
        }
    }
}

const fn kind_name(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Image => "image",
        ObjectKind::Chart => "chart",
        ObjectKind::Table => "table",
        ObjectKind::Video => "video",
        ObjectKind::Embed => "embed",
        ObjectKind::Code => "code",
    }
}

/// The outline lines of a slide's parts.
#[must_use]
pub fn outline(slide: &Slide) -> Vec<String> {
    parts(slide).iter().map(Part::outline).collect()
}

/// The element that is the text placeholder of `role`: the first text element with that role.
fn placeholder_of(slide: &Slide, role: PlaceholderRole) -> Option<&Element> {
    slide
        .elements
        .iter()
        .find(|e| e.placeholder == Some(role) && matches!(e.kind, ElementKind::Text { .. }))
}

/// The anchor of `element` when it counts as anchored: an object that has one.
fn anchor_of(element: &Element) -> Option<Anchor> {
    element.object_kind().and(element.anchor)
}

/// The parts of a slide, in reading order (see the module's text).
#[must_use]
pub fn parts(slide: &Slide) -> Vec<Part> {
    let mut out = Vec::new();
    let mut seen_placeholder: Vec<u64> = Vec::new();
    for role in ROLES {
        let holder = placeholder_of(slide, role);
        let mut stand = 0usize;
        let mut objects: Vec<(usize, &Element)> = slide
            .elements
            .iter()
            .filter_map(|e| anchor_of(e).filter(|a| a.role == role).map(|a| (a.after_paragraph, e)))
            .collect();
        // stable: objects with one anchor keep their z-order
        objects.sort_by_key(|(after, _)| *after);
        let mut next_object = 0usize;
        let mut push_objects = |out: &mut Vec<Part>, stand: usize, all: bool| {
            while next_object < objects.len() && (all || objects[next_object].0 <= stand) {
                let (_, e) = objects[next_object];
                if let (Some(kind), Some(anchor)) = (e.object_kind(), anchor_of(e)) {
                    out.push(Part::Object(ObjectPart {
                        element: e.id,
                        kind,
                        anchor,
                        pinned: e.pinned,
                    }));
                }
                next_object += 1;
            }
        };
        if let Some(element) = holder {
            seen_placeholder.push(element.id);
            push_objects(&mut out, 0, false);
            if let Some(body) = element.body() {
                for (index, paragraph) in body.paragraphs.iter().enumerate() {
                    if paragraph.runs.iter().all(|r| r.text.is_empty()) {
                        continue;
                    }
                    out.push(Part::Text(TextPart {
                        role,
                        element: element.id,
                        index,
                        paragraph: paragraph.clone(),
                    }));
                    stand += 1;
                    push_objects(&mut out, stand, false);
                }
            }
        }
        push_objects(&mut out, stand, true);
    }
    for element in &slide.elements {
        let anchored = anchor_of(element).is_some();
        if anchored || seen_placeholder.contains(&element.id) {
            continue;
        }
        let kind = match (&element.kind, element.object_kind()) {
            (_, Some(object)) => FreeKind::Object(object),
            (ElementKind::Shape { shape, .. }, _) => FreeKind::Shape(*shape),
            (ElementKind::Group { .. }, _) => FreeKind::Group,
            _ => FreeKind::TextBox,
        };
        out.push(Part::Free(FreePart {
            element: element.id,
            kind,
        }));
    }
    out
}

/// What the importer and the exporter know of a block before its layout is chosen; the layout a
/// block gets when no directive names one ([`infer_layout`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hints {
    /// The block is the deck's first slide.
    pub first_slide: bool,
    /// The block has a title.
    pub title: bool,
    /// Plain paragraphs outside the second column and the headings.
    pub plain: usize,
    /// List items outside the second column.
    pub bullets: usize,
    /// Objects anchored in the slide's text.
    pub objects: usize,
    /// There is a second column.
    pub columns: bool,
    /// A column starts with a heading.
    pub column_headings: bool,
}

impl Hints {
    /// The hints of a slide's parts.
    #[must_use]
    pub fn of_parts(parts: &[Part], first_slide: bool) -> Self {
        let mut hints = Self {
            first_slide,
            ..Self::default()
        };
        for part in parts {
            match part {
                Part::Text(t) => match t.role {
                    PlaceholderRole::Title => hints.title = true,
                    PlaceholderRole::Subtitle | PlaceholderRole::Body => {
                        if t.paragraph.bullet {
                            hints.bullets += 1;
                        } else {
                            hints.plain += 1;
                        }
                    }
                    PlaceholderRole::Heading => hints.column_headings = true,
                    PlaceholderRole::Heading2 => {
                        hints.column_headings = true;
                        hints.columns = true;
                    }
                    PlaceholderRole::Body2 => hints.columns = true,
                },
                Part::Object(o) => {
                    if o.anchor.role == PlaceholderRole::Body2 || o.anchor.role == PlaceholderRole::Heading2 {
                        hints.columns = true;
                    } else {
                        hints.objects += 1;
                    }
                }
                Part::Free(_) => {}
            }
        }
        hints
    }
}

/// The layout of a block that names none: nothing at all is a blank slide; two columns are Two
/// Content, with headings over the columns Comparison; a first slide with a title and one plain
/// paragraph is a Title Slide; a title alone is Title Only; the rest is Title and Content.
#[must_use]
pub fn infer_layout(hints: &Hints) -> LayoutKind {
    let content = hints.plain + hints.bullets + hints.objects;
    if hints.columns {
        if hints.column_headings {
            LayoutKind::Comparison
        } else {
            LayoutKind::TwoContent
        }
    } else if !hints.title && content == 0 {
        LayoutKind::Blank
    } else if hints.title && content == 0 {
        LayoutKind::TitleOnly
    } else if hints.title && hints.first_slide && hints.plain == 1 && hints.bullets == 0 && hints.objects == 0 {
        LayoutKind::TitleSlide
    } else {
        LayoutKind::TitleAndContent
    }
}

// ==== Edits ====

/// The paragraph `index` of the text element `element`.
fn paragraph_mut(slide: &mut Slide, element: u64, index: usize) -> Option<&mut Paragraph> {
    slide
        .element_mut(element)?
        .body_mut()?
        .paragraphs
        .get_mut(index)
}

/// Lowers the paragraph's level; a bullet at level 0 becomes a plain paragraph. `false` when the
/// paragraph is not there or is a plain one already.
pub fn promote(slide: &mut Slide, element: u64, index: usize) -> bool {
    let Some(p) = paragraph_mut(slide, element, index) else {
        return false;
    };
    if p.level > 0 {
        p.level -= 1;
        true
    } else if p.bullet {
        p.bullet = false;
        true
    } else {
        false
    }
}

/// Raises the paragraph's level: a plain paragraph becomes a bullet, a bullet goes one level
/// deeper (to [`MAX_LIST_LEVEL`]). `false` when the paragraph is not there or is at the deepest level.
pub fn demote(slide: &mut Slide, element: u64, index: usize) -> bool {
    let Some(p) = paragraph_mut(slide, element, index) else {
        return false;
    };
    if !p.bullet {
        p.bullet = true;
        p.level = 0;
        true
    } else if p.level < MAX_LIST_LEVEL {
        p.level += 1;
        true
    } else {
        false
    }
}

/// The text of a placeholder's non-empty paragraphs counted.
fn non_empty(paragraphs: &[Paragraph]) -> usize {
    paragraphs
        .iter()
        .filter(|p| p.runs.iter().any(|r| !r.text.is_empty()))
        .count()
}

/// Makes the paragraph `index` of the text `element` the slide's title. The text the title had
/// takes its place in the old text as a paragraph, so nothing is lost; a slide without a title
/// placeholder gets one. `false` when the paragraph is not there, is empty, or is in the title.
pub fn make_title(deck: &mut Deck, slide: usize, element: u64, index: usize) -> bool {
    let Some(target) = deck.slides.get(slide) else {
        return false;
    };
    let Some(source) = target.element(element) else {
        return false;
    };
    if source.placeholder == Some(PlaceholderRole::Title) {
        return false;
    }
    let Some(paragraph) = source.body().and_then(|b| b.paragraphs.get(index)).cloned() else {
        return false;
    };
    if paragraph.runs.iter().all(|r| r.text.is_empty()) {
        return false;
    }
    let had_title = placeholder_of(target, PlaceholderRole::Title).is_some();
    let title_id = if had_title {
        None
    } else {
        Some(deck.mint())
    };
    let size = deck.size;
    let target = &mut deck.slides[slide];
    if let Some(id) = title_id {
        let spec = LayoutKind::TitleAndContent
            .placeholders(size)
            .into_iter()
            .find(|s| s.role == PlaceholderRole::Title);
        let spec = target
            .layout
            .placeholders(size)
            .into_iter()
            .find(|s| s.role == PlaceholderRole::Title)
            .or(spec);
        if let Some(spec) = spec {
            // behind the other placeholders' text, in front of what is free: at the back
            target.elements.insert(0, spec.element(id));
        } else {
            return false;
        }
    }
    let Some(title_element) = target
        .elements
        .iter()
        .position(|e| e.placeholder == Some(PlaceholderRole::Title) && matches!(e.kind, ElementKind::Text { .. }))
    else {
        return false;
    };
    // the old title text, as paragraphs for the place the new title leaves
    let old: Vec<Paragraph> = target.elements[title_element]
        .body()
        .map(|b| {
            b.paragraphs
                .iter()
                .filter(|p| p.runs.iter().any(|r| !r.text.is_empty()))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let (bullet, level) = (paragraph.bullet, paragraph.level);
    if let Some(body) = target.elements[title_element].body_mut() {
        let align = body.paragraphs.first().map_or(Align::Left, |p| p.align);
        body.paragraphs = vec![Paragraph {
            runs: paragraph.runs,
            align,
            bullet: false,
            level: 0,
        }];
    }
    if let Some(source) = target.element_mut(element).and_then(Element::body_mut) {
        source.paragraphs.remove(index);
        let at = index.min(source.paragraphs.len());
        for (k, mut p) in old.into_iter().enumerate() {
            p.bullet = bullet;
            p.level = level;
            source.paragraphs.insert(at + k, p);
        }
        if source.paragraphs.is_empty() {
            source.paragraphs.push(Paragraph::default());
        }
    }
    true
}

/// The number of non-empty paragraphs of the text element `element`.
fn stand_total(slide: &Slide, element: u64) -> usize {
    slide
        .element(element)
        .and_then(Element::body)
        .map_or(0, |b| non_empty(&b.paragraphs))
}

/// Moves the part `at` of the slide's [`parts`] one place up (`down == false`) or down. A paragraph
/// swaps with its neighbour in the same text, or steps over an object anchored there; an object
/// steps over a paragraph (into the next text when it passes the end of its own) or over another
/// object. A free part, or a paragraph that would leave its text, does not move. `false` when
/// nothing moved.
pub fn move_part(slide: &mut Slide, at: usize, down: bool) -> bool {
    let list = parts(slide);
    let Some(part) = list.get(at) else {
        return false;
    };
    let neighbour = if down { list.get(at + 1) } else { at.checked_sub(1).and_then(|i| list.get(i)) };
    let Some(neighbour) = neighbour else {
        return false;
    };
    match (part, neighbour) {
        (Part::Text(a), Part::Text(b)) => {
            if a.element != b.element {
                return false;
            }
            let Some(body) = slide.element_mut(a.element).and_then(Element::body_mut) else {
                return false;
            };
            body.paragraphs.swap(a.index, b.index);
            true
        }
        (Part::Text(a), Part::Object(o)) => {
            // the object keeps its place in the text: the paragraph that passed changes its count
            let total = stand_total(slide, a.element);
            if o.anchor.role != a.role {
                return false;
            }
            let stand = o.anchor.after_paragraph.min(total);
            let after_paragraph = if down { stand.saturating_sub(1) } else { stand + 1 };
            set_anchor(slide, o.element, Anchor { role: a.role, after_paragraph })
        }
        (Part::Object(o), Part::Text(t)) => {
            let anchor = if o.anchor.role == t.role {
                let stand = o.anchor.after_paragraph.min(stand_total(slide, t.element));
                let after_paragraph = if down { stand + 1 } else { stand.saturating_sub(1) };
                Anchor { role: t.role, after_paragraph }
            } else if down {
                // over the first paragraph of the next text, into it
                Anchor { role: t.role, after_paragraph: 1 }
            } else {
                // before the last paragraph of the text above
                Anchor { role: t.role, after_paragraph: stand_total(slide, t.element).saturating_sub(1) }
            };
            set_anchor(slide, o.element, anchor)
        }
        (Part::Object(a), Part::Object(b)) => {
            let Some(from) = slide.index_of(a.element) else {
                return false;
            };
            let mut moved = slide.elements.remove(from);
            moved.anchor = Some(b.anchor);
            let to = slide
                .index_of(b.element)
                .map_or(slide.elements.len(), |i| if down { i + 1 } else { i });
            slide.elements.insert(to, moved);
            true
        }
        _ => false,
    }
}

fn set_anchor(slide: &mut Slide, element: u64, anchor: Anchor) -> bool {
    match slide.element_mut(element) {
        Some(e) => {
            e.anchor = Some(anchor);
            true
        }
        None => false,
    }
}

/// Switches the kind of an object (see [`Element::switch_kind`]); `false` for a part that is no
/// object or when the kind is the one it has.
pub fn switch_kind(slide: &mut Slide, element: u64, to: ObjectKind) -> bool {
    slide.element_mut(element).is_some_and(|e| e.switch_kind(to))
}

/// The frame a new object gets until the template places it: the middle of the text area of the
/// layout, a third of its height.
#[must_use]
pub fn default_object_frame(layout: LayoutKind, deck_size: crate::model::SlideSize) -> Frame {
    let area = layout
        .placeholders(deck_size)
        .into_iter()
        .find(|s| s.role == main_role(layout))
        .map_or_else(
            || Frame::new(120.0, 260.0, deck_size.width() - 240.0, 740.0),
            |s| s.frame,
        );
    Frame::new(area.x + area.w * 0.1, area.y + area.h * 0.3, area.w * 0.8, area.h * 0.4)
}

/// Adds a new, empty object of `kind` to slide `slide` at `anchor`; returns its id.
pub fn insert_object(deck: &mut Deck, slide: usize, anchor: Anchor, kind: ObjectKind) -> Option<u64> {
    let layout = deck.slides.get(slide)?.layout;
    let frame = default_object_frame(layout, deck.size);
    let id = deck.mint();
    let mut element = Element::new(id, frame, kind.empty());
    element.anchor = Some(anchor);
    deck.slides[slide].elements.push(element);
    Some(id)
}

#[cfg(test)]
#[path = "structure_test.rs"]
mod structure_test;
