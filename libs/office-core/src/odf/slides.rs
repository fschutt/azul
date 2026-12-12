//! An OpenDocument presentation (`.odp`, `.otp`) read into [`crate::pptx::Deck`], and written as a PowerPoint package.
//!
//! What is read: the slides in their order, their size, background colour and hidden state, the speaker notes, and on each slide the
//! shapes in their z-order: text boxes and placeholders (title, subtitle, outline) with paragraphs, bullets and the looks the model has,
//! pictures (PNG, JPEG, GIF), tables of text, rectangles, ellipses, lines, a few custom shapes, and groups. A placeholder that has no
//! place of its own takes the place of the same placeholder on its master page. What is not: the master pages themselves (their
//! background, logos and footers), layouts, transitions and animations, charts, formulas, rotation and the look of arrow heads.

use std::collections::HashMap;

use roxmltree::{Document as Xml, Node};

use super::{
    attr,
    text::{paragraph_runs, read_table},
    elements, emu, is, part, parse, Pictures, Props, Styles, MAX_DEPTH, NS_DRAW, NS_OFFICE, NS_PRESENTATION, NS_STYLE, NS_SVG, NS_TABLE, NS_TEXT, NS_XLINK, NS_FO,
};
use crate::{
    docx::Run as WordRun,
    package::{self, Limits, Refusal},
    pptx::{self, Align, Deck, Paragraph, Preset, Role, Run, Shape, ShapeKind, Slide, TextBody, VAlign},
};

/// The most slides one file converts to, and the most shapes of one slide.
const MAX_SLIDES: usize = 2_000;
const MAX_SHAPES: usize = 2_000;

/// A place: left, top, width and height in EMU.
type Rect = (i64, i64, i64, i64);

/// The deck of the OpenDocument presentation at `bytes`.
///
/// # Errors
/// A [`Refusal`] when a part is over a limit or its XML cannot be read.
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Deck, Refusal> {
    let content = part(bytes, "content.xml", limits)?.ok_or_else(|| Refusal::Unreadable("the file has no content.xml".to_string()))?;
    let styles_text = part(bytes, "styles.xml", limits)?;
    let content_doc = parse(&content, "content.xml")?;
    let styles_doc = styles_text.as_deref().map(|t| parse(t, "styles.xml")).transpose()?;
    let mut sources = Vec::new();
    sources.extend(styles_doc.as_ref());
    sources.push(&content_doc);
    let styles = Styles::read(&sources);
    let body = elements(content_doc.root_element())
        .find(|n| is(*n, NS_OFFICE, "body"))
        .and_then(|body| elements(body).find(|n| is(*n, NS_OFFICE, "presentation")))
        .ok_or_else(|| Refusal::Unreadable("the file has no slides".to_string()))?;
    let masters = Masters::read(styles_doc.as_ref(), &content_doc);
    let mut reader = Reader { styles: &styles, masters: &masters, pictures: Pictures::new(bytes, limits) };
    let mut deck = Deck { title: super::title(bytes, limits), ..Deck::default() };
    let mut size = None;
    for page in elements(body).filter(|n| is(*n, NS_DRAW, "page")).take(MAX_SLIDES) {
        size = size.or_else(|| attr(page, NS_DRAW, "master-page-name").and_then(|name| masters.by_name.get(name)).and_then(|m| m.size));
        deck.slides.push(reader.slide(page));
    }
    let (width, height) = size.unwrap_or(pptx::STANDARD);
    deck.width = width;
    deck.height = height;
    deck.images = reader.pictures.images;
    Ok(deck)
}

/// The PowerPoint package of the OpenDocument presentation at `bytes`.
///
/// # Errors
/// A [`Refusal`] when the file is over a limit or cannot be read.
pub fn convert(bytes: &[u8], limits: &Limits) -> Result<Vec<u8>, Refusal> {
    package::open(bytes, limits)?;
    let deck = read(bytes, limits)?;
    let made = pptx::write(&deck).map_err(Refusal::Unreadable)?;
    package::open(&made, limits)?;
    Ok(made)
}

/// A master page: the size of its pages and the places of its placeholders.
#[derive(Debug, Default)]
struct Master {
    size: Option<(i64, i64)>,
    places: Vec<(String, Rect)>,
}

impl Master {
    fn place(&self, class: &str) -> Option<Rect> {
        self.places.iter().find(|(c, _)| c == class).map(|(_, r)| *r)
    }
}

#[derive(Debug, Default)]
struct Masters {
    by_name: HashMap<String, Master>,
}

impl Masters {
    fn read(styles: Option<&Xml<'_>>, content: &Xml<'_>) -> Masters {
        let mut masters = Masters::default();
        let Some(styles) = styles else { return masters };
        let mut layouts: HashMap<&str, (i64, i64)> = HashMap::new();
        for document in [styles, content] {
            for group in elements(document.root_element()).filter(|n| is(*n, NS_OFFICE, "automatic-styles")) {
                for layout in elements(group).filter(|n| is(*n, NS_STYLE, "page-layout")) {
                    let Some(name) = attr(layout, NS_STYLE, "name") else { continue };
                    let Some(props) = elements(layout).find(|n| is(*n, NS_STYLE, "page-layout-properties")) else { continue };
                    let width = attr(props, NS_FO, "page-width").and_then(emu);
                    let height = attr(props, NS_FO, "page-height").and_then(emu);
                    if let (Some(w), Some(h)) = (width, height) {
                        layouts.insert(name, (w, h));
                    }
                }
            }
        }
        for group in elements(styles.root_element()).filter(|n| is(*n, NS_OFFICE, "master-styles")) {
            for page in elements(group).filter(|n| is(*n, NS_STYLE, "master-page")) {
                let Some(name) = attr(page, NS_STYLE, "name") else { continue };
                let mut master = Master { size: attr(page, NS_STYLE, "page-layout-name").and_then(|l| layouts.get(l).copied()), places: Vec::new() };
                for frame in elements(page).filter(|n| is(*n, NS_DRAW, "frame")) {
                    if let (Some(class), Some(rect)) = (attr(frame, NS_PRESENTATION, "class"), rect_of(frame)) {
                        master.places.push((class.to_string(), rect));
                    }
                }
                masters.by_name.insert(name.to_string(), master);
            }
        }
        masters
    }
}

/// The place an element says: `svg:x`, `svg:y`, `svg:width`, `svg:height`; `None` without a size.
fn rect_of(node: Node<'_, '_>) -> Option<Rect> {
    let length = |name: &str| attr(node, NS_SVG, name).and_then(emu);
    let (w, h) = (length("width")?, length("height")?);
    Some((length("x").unwrap_or(0), length("y").unwrap_or(0), w.max(0), h.max(0)))
}

/// The place of a line: the box that holds both ends.
fn line_rect(node: Node<'_, '_>) -> Option<Rect> {
    let length = |name: &str| attr(node, NS_SVG, name).and_then(emu);
    let (x1, y1, x2, y2) = (length("x1")?, length("y1")?, length("x2")?, length("y2")?);
    Some((x1.min(x2), y1.min(y2), (x1 - x2).abs(), (y1 - y2).abs()))
}

struct Reader<'a> {
    styles: &'a Styles,
    masters: &'a Masters,
    pictures: Pictures<'a>,
}

impl Reader<'_> {
    fn slide(&mut self, page: Node<'_, '_>) -> Slide {
        let master = attr(page, NS_DRAW, "master-page-name").and_then(|name| self.masters.by_name.get(name));
        let look = attr(page, NS_DRAW, "style-name").map(|name| self.styles.props("drawing-page", name)).unwrap_or_default();
        let mut slide = Slide {
            background: look.fill.flatten(),
            hidden: look.hidden.unwrap_or(false) || attr(page, NS_PRESENTATION, "visibility") == Some("hidden"),
            ..Slide::default()
        };
        self.shapes(page, master, &mut slide.shapes, 0);
        let mut notes: Vec<String> = Vec::new();
        for page_notes in elements(page).filter(|n| is(*n, NS_PRESENTATION, "notes")) {
            for frame in elements(page_notes).filter(|n| is(*n, NS_DRAW, "frame") && attr(*n, NS_PRESENTATION, "class") == Some("notes")) {
                for text_box in elements(frame).filter(|n| is(*n, NS_DRAW, "text-box")) {
                    for paragraph in self.paragraphs(text_box, &Props::default(), false, 0, 0) {
                        notes.push(paragraph.text());
                    }
                }
            }
        }
        slide.notes = notes.join("\n").trim_end().to_string();
        slide
    }

    fn shapes(&mut self, parent: Node<'_, '_>, master: Option<&Master>, out: &mut Vec<Shape>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        for node in elements(parent) {
            if out.len() >= MAX_SHAPES {
                return;
            }
            if node.tag_name().namespace() != Some(NS_DRAW) {
                continue;
            }
            let shape = match node.tag_name().name() {
                "frame" => self.frame(node, master),
                "rect" | "ellipse" | "custom-shape" | "line" | "connector" => self.geometry(node),
                "g" => {
                    let mut children = Vec::new();
                    self.shapes(node, master, &mut children, depth + 1);
                    group(children)
                }
                _ => None,
            };
            out.extend(shape);
        }
    }

    /// The look of a shape: its presentation style under its graphic style.
    fn look_of(&self, node: Node<'_, '_>) -> Props {
        let mut look = attr(node, NS_PRESENTATION, "style-name").map(|n| self.styles.props("presentation", n)).unwrap_or_default();
        if let Some(name) = attr(node, NS_DRAW, "style-name") {
            look.over(&self.styles.props("graphic", name));
        }
        look
    }

    fn frame(&mut self, node: Node<'_, '_>, master: Option<&Master>) -> Option<Shape> {
        let class = attr(node, NS_PRESENTATION, "class");
        if matches!(class, Some("notes" | "handout" | "page-number" | "date-time" | "footer" | "header")) {
            return None;
        }
        let role = match class {
            Some("title") => Some(Role::Title),
            Some("subtitle") => Some(Role::Subtitle),
            Some("outline") => Some(Role::Body),
            _ => None,
        };
        let (x, y, w, h) = rect_of(node).or_else(|| class.and_then(|c| master.and_then(|m| m.place(c))))?;
        let look = self.look_of(node);
        for child in elements(node) {
            if is(child, NS_DRAW, "text-box") {
                let body = self.body(child, &look, role == Some(Role::Body));
                let mut shape = Shape::new(x, y, w, h, ShapeKind::Text(body));
                shape.role = role;
                return Some(shape);
            }
            if is(child, NS_DRAW, "image") {
                let image = self.pictures.get(attr(child, NS_XLINK, "href")?)?;
                let alt = elements(node)
                    .find(|n| is(*n, NS_SVG, "title") || is(*n, NS_SVG, "desc"))
                    .and_then(|n| n.text())
                    .or_else(|| attr(node, NS_DRAW, "name"))
                    .unwrap_or("")
                    .trim()
                    .to_string();
                return Some(Shape::new(x, y, w, h, ShapeKind::Picture { image, alt }));
            }
            if is(child, NS_TABLE, "table") {
                let table = read_table(self.styles, child, 0)?;
                return Some(Shape::new(x, y, w, h, ShapeKind::Table { rows: table.rows, header: table.header }));
            }
        }
        None
    }

    /// A rectangle, an ellipse, a line or a custom shape, with the text in it.
    fn geometry(&mut self, node: Node<'_, '_>) -> Option<Shape> {
        let name = node.tag_name().name();
        let is_line = matches!(name, "line" | "connector");
        let (x, y, w, h) = if is_line { line_rect(node)? } else { rect_of(node)? };
        let preset = match name {
            "ellipse" => Preset::Ellipse,
            "line" | "connector" => Preset::Line,
            "custom-shape" => match elements(node).find(|n| is(*n, NS_DRAW, "enhanced-geometry")).and_then(|g| attr(g, NS_DRAW, "type")) {
                Some("ellipse") => Preset::Ellipse,
                Some("round-rectangle") => Preset::RoundRect,
                Some("diamond") => Preset::Diamond,
                Some("isosceles-triangle") => Preset::Triangle,
                Some("right-arrow") => Preset::Arrow,
                Some("chevron") => Preset::Chevron,
                _ => Preset::Rect,
            },
            _ => Preset::Rect,
        };
        let look = self.look_of(node);
        let text = if is_line { TextBody::default() } else { self.body(node, &look, false) };
        let fill = if is_line { None } else { look.fill.flatten() };
        let stroke = look.stroke.flatten();
        let stroke_emu = look.stroke_width.unwrap_or(12_700).max(0);
        Some(Shape::new(x, y, w, h, ShapeKind::Geometry { preset, fill, stroke, stroke_emu, text }))
    }

    /// The text of a shape: the paragraphs and the list items under `node`.
    fn body(&self, node: Node<'_, '_>, look: &Props, bullets: bool) -> TextBody {
        let mut paragraphs = self.paragraphs(node, look, false, 0, 0);
        if bullets {
            for paragraph in &mut paragraphs {
                paragraph.bullet = true;
            }
        }
        TextBody { paragraphs, valign: match look.valign { Some(1) => VAlign::Middle, Some(2) => VAlign::Bottom, _ => VAlign::Top } }
    }

    fn paragraphs(&self, node: Node<'_, '_>, base: &Props, in_list: bool, level: u8, depth: usize) -> Vec<Paragraph> {
        let mut out = Vec::new();
        if depth > MAX_DEPTH {
            return out;
        }
        for child in elements(node) {
            if child.tag_name().namespace() != Some(NS_TEXT) {
                continue;
            }
            match child.tag_name().name() {
                "p" | "h" => {
                    let style = attr(child, NS_TEXT, "style-name").map(|n| self.styles.props("paragraph", n)).unwrap_or_default();
                    let mut look = base.clone();
                    look.over(&style);
                    let runs = paragraph_runs(self.styles, child, &look).into_iter().map(run_of).collect();
                    let align = match style.align {
                        Some(1) => Align::Center,
                        Some(2) => Align::Right,
                        Some(3) => Align::Justify,
                        _ => Align::Left,
                    };
                    out.push(Paragraph { runs, align, bullet: in_list, level });
                }
                "list" => {
                    for item in elements(child).filter(|n| is(*n, NS_TEXT, "list-item") || is(*n, NS_TEXT, "list-header")) {
                        let deeper = if in_list { level.saturating_add(1).min(8) } else { 0 };
                        out.extend(self.paragraphs(item, base, true, deeper, depth + 1));
                    }
                }
                _ => {}
            }
        }
        out
    }
}

/// A run of the text reader as a run of a slide.
fn run_of(run: WordRun) -> Run {
    Run {
        size: u32::from(run.half_points) * 50,
        font: run.family.or_else(|| run.code.then(|| "Courier New".to_string())),
        text: run.text,
        bold: run.bold,
        italic: run.italic,
        underline: run.underline,
        strike: run.strike,
        color: run.color,
    }
}

/// The children as one shape that holds them, `None` for none. Their places are on the slide, so the group's is the box around them.
fn group(children: Vec<Shape>) -> Option<Shape> {
    let left = children.iter().map(|s| s.x).min()?;
    let top = children.iter().map(|s| s.y).min()?;
    let right = children.iter().map(|s| s.x + s.w).max()?;
    let bottom = children.iter().map(|s| s.y + s.h).max()?;
    Some(Shape::new(left, top, right - left, bottom - top, ShapeKind::Group(children)))
}

#[cfg(test)]
#[path = "slides_test.rs"]
mod slides_test;
