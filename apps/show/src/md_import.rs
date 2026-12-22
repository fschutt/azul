//! A Markdown file read as a deck. The text is split (`md_scan.rs`), each block is read into the
//! items of a slide (`md_read.rs`), the items are collected into a [`SlideDoc`] and the slide is
//! built from it, with the layout the file names or its content infers. No input makes it fail: a
//! text that is too long, too deep or too wide is cut and the report says so.

use crate::{
    limits::{markdown_head, MAX_MARKDOWN_VALUE_CHARS, MAX_SLIDES, MAX_SLIDE_PARTS, MAX_TITLE_CHARS},
    markdown::{
        hints_of, Diag, Flow, Import, ImportOptions, ImportReport, Para, SlideDoc, MAX_DECK_TITLE_CHARS,
        MAX_NOTE_CHARS, MAX_TEXT_CHARS,
    },
    md_dialect::{
        background_from, bg_keywords, color_from, enum_from, is_video_path, layout_from_name, media_ref,
        size_from, transition_from, BackgroundValue, MediaRef, Side,
    },
    md_read::{read, Item, Tally},
    md_scan::{comment_after, div_fence_kind, parse_attrs, scan, split_divs, starts_comment, Attrs, Block, Div, Pairs, Seg},
    md_text::{looks_like_key_value, notes_unescape, read_directive_value, read_yaml_value},
    model::{
        Align, Anchor, Animation, AnimationEffect, Background, ChartKind, Deck, Element, ElementKind, Frame,
        ImageFit, LayoutKind, ObjectKind, Paragraph, PlaceholderRole, Run, ShapeKind, TextBody, CODE_FONT,
        CODE_SIZE,
    },
    structure::{infer_layout, main_role},
};

/// The size of the text of a shape or a text box read from a file (the template has no say there).
pub const FREE_TEXT_SIZE: f32 = 32.0;

/// What the whole import counts.
#[derive(Debug, Default)]
pub(crate) struct Stats {
    pub(crate) plain: usize,
    ignored: usize,
    pub(crate) text_cut: usize,
    refused: usize,
    remote: usize,
    tally: Tally,
    div_cuts: usize,
    parts_cut: Vec<(usize, usize)>,
    media: Vec<String>,
    /// The characters of the longest text the slide has already: a text over the cap that is there is not cut because another word changes.
    pub(crate) longest_text: usize,
}

/// Where the elements of a wrapper div go before they are placed.
struct Capture {
    flow: Vec<Flow>,
}

/// A slide being collected.
struct Collector<'s> {
    doc: SlideDoc,
    col: usize,
    title_seen: bool,
    /// Inside a `columns` div: a heading there heads its column, whatever its level.
    in_columns: bool,
    pending_align: Option<Align>,
    stats: &'s mut Stats,
    captures: Vec<Capture>,
    /// Free elements: the slide's, and one list per open group.
    free: Vec<Vec<Element>>,
    parts: usize,
    parts_cut: usize,
    /// A Marp picture that takes one side of the slide.
    split: Option<(Side, Element)>,
}

// ==== directives ====

/// The keys of an HTML comment that are directives of this app; the other tools' directives that
/// this app has no place for are listed in [`IGNORED_KEYS`].
const OWN_KEYS: [&str; 8] = [
    "layout",
    "section",
    "hidden",
    "hide",
    "transition",
    "background",
    "backgroundcolor",
    "align",
];

/// Directives of Marp and Slidev that a slide of this app has no place for: they are read and left out.
const IGNORED_KEYS: [&str; 24] = [
    "theme",
    "style",
    "class",
    "paginate",
    "header",
    "footer",
    "headingdivider",
    "size",
    "math",
    "title",
    "description",
    "author",
    "keywords",
    "url",
    "image",
    "lang",
    "color",
    "backgroundimage",
    "backgroundposition",
    "backgroundrepeat",
    "backgroundsize",
    "marp",
    "clicks",
    "name",
];

fn key_of(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('_')
        .chars()
        .filter(|c| *c != '-' && *c != '_')
        .collect::<String>()
        .to_ascii_lowercase()
}

pub(crate) fn is_known_key(key: &str) -> bool {
    let key = key_of(key);
    OWN_KEYS.contains(&key.as_str()) || IGNORED_KEYS.contains(&key.as_str())
}

/// What an HTML comment is.
#[derive(Debug, PartialEq, Eq)]
enum CommentKind {
    Directives(Pairs),
    /// reveal.js: `<!-- .slide: data-background="..." -->`.
    RevealSlide(Attrs),
    /// reveal.js: `<!-- .element: class="fragment" -->`: nothing to read.
    RevealElement,
    Note(String),
}

fn comment_kind(inside: &str) -> CommentKind {
    let text = inside.trim_matches(['\n', '\r']);
    // a blank first line says: this is a note, whatever its first line looks like
    let forced_note = inside.starts_with("\n\n") || inside.starts_with("\r\n\r\n");
    let trimmed = text.trim();
    if !forced_note {
        if let Some(rest) = trimmed.strip_prefix(".slide:") {
            return CommentKind::RevealSlide(parse_attrs(rest));
        }
        if trimmed.starts_with(".element:") {
            return CommentKind::RevealElement;
        }
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        if !lines.is_empty() && lines.iter().all(|l| looks_like_key_value(l)) {
            let pairs: Pairs = lines
                .iter()
                .filter_map(|l| {
                    let (key, value) = l.split_once(':')?;
                    Some((key.trim().to_string(), read_directive_value(value)))
                })
                .collect();
            if pairs.iter().all(|(k, _)| is_known_key(k)) {
                return CommentKind::Directives(pairs);
            }
        }
    }
    CommentKind::Note(notes_unescape(text.trim_matches(['\n', '\r'])))
}

fn parse_bool(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "on" | "1" | "")
}

/// A number of an attribute, held to the slide's neighbourhood.
fn number(attrs: &Attrs, key: &str) -> Option<f32> {
    attrs
        .get(key)
        .and_then(|v| v.trim().parse::<f32>().ok())
        .map(crate::limits::frame_value)
}

fn frame_of(attrs: &Attrs) -> Frame {
    Frame {
        x: number(attrs, "x").unwrap_or(0.0),
        y: number(attrs, "y").unwrap_or(0.0),
        w: number(attrs, "w").unwrap_or(400.0).max(0.0),
        h: number(attrs, "h").unwrap_or(300.0).max(0.0),
        rotation: number(attrs, "rot").unwrap_or(0.0),
    }
}

fn animation_of(attrs: &Attrs) -> Option<Animation> {
    let value = attrs.get("anim")?;
    let mut parts = value.split(',');
    let effect: AnimationEffect = enum_from(parts.next()?)?;
    let order = parts.next().and_then(|p| p.trim().parse::<u32>().ok()).unwrap_or(1).min(10_000);
    let duration_ms = parts
        .next()
        .and_then(|p| p.trim().parse::<u32>().ok())
        .unwrap_or(500)
        .min(crate::md_dialect::MAX_TRANSITION_MS);
    Some(Animation { effect, order, duration_ms })
}

fn cut_chars(text: &str, max: usize) -> (String, bool) {
    match crate::limits::over(text, max) {
        // a cut can leave a blank at the end; a text read back from the file has none
        Some(cut) => (cut.trim_end().to_string(), true),
        None => (text.to_string(), false),
    }
}

// ==== collecting ====

impl<'s> Collector<'s> {
    fn new(stats: &'s mut Stats) -> Self {
        Self {
            doc: SlideDoc::empty(),
            col: 0,
            title_seen: false,
            in_columns: false,
            pending_align: None,
            stats,
            captures: Vec::new(),
            free: Vec::new(),
            parts: 0,
            parts_cut: 0,
            split: None,
        }
    }

    fn emit(&mut self, flow: Flow) {
        self.parts += 1;
        if self.parts > MAX_SLIDE_PARTS {
            self.parts_cut += 1;
            return;
        }
        if let Some(capture) = self.captures.last_mut() {
            capture.flow.push(flow);
        } else {
            let col = self.col.min(self.doc.columns.len() - 1);
            self.doc.columns[col].push(flow);
        }
    }

    fn emit_free(&mut self, element: Element) {
        self.parts += 1;
        if self.parts > MAX_SLIDE_PARTS {
            self.parts_cut += 1;
            return;
        }
        match self.free.last_mut() {
            Some(group) => group.push(element),
            None => self.doc.free.push(element),
        }
    }

    fn note_media(&mut self, key: &str) {
        if !self.stats.media.iter().any(|m| m == key) {
            self.stats.media.push(key.to_string());
        }
    }

    fn take_align(&mut self) -> Option<Align> {
        self.pending_align.take()
    }

    fn set_note(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if !self.doc.notes.is_empty() {
            self.doc.notes.push_str("\n\n");
        }
        self.doc.notes.push_str(text);
    }

    fn directive(&mut self, raw_key: &str, value: &str) {
        let key = key_of(raw_key);
        match key.as_str() {
            "layout" => match layout_from_name(value) {
                Some(layout) => self.doc.layout = Some(layout),
                None => self.stats.ignored += 1,
            },
            "section" => {
                let (name, cut) = cut_chars(value.trim(), MAX_TITLE_CHARS);
                self.stats.text_cut += usize::from(cut);
                if !name.is_empty() {
                    self.doc.section = Some(name);
                }
            }
            "hidden" | "hide" => self.doc.hidden = parse_bool(value),
            "transition" => {
                let transition = transition_from(value);
                self.doc.transition = Some(transition);
            }
            "background" | "backgroundcolor" => match background_from(value) {
                Some(BackgroundValue::Ground(ground)) => self.doc.background = Some(ground),
                Some(BackgroundValue::Picture(path, fit)) => match media_ref(&path) {
                    MediaRef::Local(key) => {
                        self.note_media(&key);
                        self.doc.background_image = Some((key, fit));
                    }
                    MediaRef::Remote(_) => self.stats.remote += 1,
                    MediaRef::Refused => self.stats.refused += 1,
                },
                None => {
                    if let Some(color) = color_from(value) {
                        self.doc.background = Some(Background::Solid { color });
                    } else {
                        self.stats.ignored += 1;
                    }
                }
            },
            "align" => {
                self.pending_align = match value.trim().to_ascii_lowercase().as_str() {
                    "left" => Some(Align::Left),
                    "center" => Some(Align::Center),
                    "right" => Some(Align::Right),
                    "justify" => Some(Align::Justify),
                    _ => None,
                }
            }
            other => {
                if IGNORED_KEYS.contains(&other) {
                    self.stats.ignored += 1;
                }
            }
        }
    }

    fn comment(&mut self, inside: &str) {
        match comment_kind(inside) {
            CommentKind::Directives(pairs) => {
                for (key, value) in pairs {
                    self.directive(&key, &value);
                }
            }
            CommentKind::RevealSlide(attrs) => {
                if let Some(background) = attrs.get("data-background").or_else(|| attrs.get("data-background-color")) {
                    self.directive("background", background);
                }
                if let Some(transition) = attrs.get("data-transition") {
                    self.directive("transition", transition);
                }
            }
            CommentKind::RevealElement => {}
            CommentKind::Note(text) => self.set_note(&text),
        }
    }

    fn element(kind: ElementKind) -> Element {
        Element::new(0, Frame::new(0.0, 0.0, 400.0, 300.0), kind)
    }

    /// The object a picture's path makes, or `None` when it makes none (a background).
    fn image(&mut self, src: &str, alt: &str) {
        let keywords = bg_keywords(alt);
        match media_ref(src) {
            MediaRef::Local(key) => {
                self.note_media(&key);
                if let Some(bg) = keywords {
                    let element = Self::element(ElementKind::Image {
                        media: key.clone(),
                        fit: bg.fit.unwrap_or(ImageFit::Cover),
                    });
                    match bg.side {
                        Some(side) if self.split.is_none() => self.split = Some((side, element)),
                        Some(_) => {}
                        None => self.doc.background_image = Some((key, bg.fit.unwrap_or(ImageFit::Cover))),
                    }
                } else if is_video_path(&key) || alt.eq_ignore_ascii_case("video") {
                    self.emit(Flow::Object(Self::element(ElementKind::Video { media: key })));
                } else {
                    self.emit(Flow::Object(Self::element(ElementKind::Image {
                        media: key,
                        fit: ImageFit::Contain,
                    })));
                }
            }
            MediaRef::Remote(url) => {
                self.stats.remote += 1;
                if keywords.is_none() {
                    // a picture of the web stays a link line and an empty picture
                    self.emit(Flow::Object(Self::element(ObjectKind::Image.empty())));
                    self.emit(Flow::Para(Para::new(Paragraph {
                        runs: vec![Run::plain(&url)],
                        ..Paragraph::default()
                    })));
                }
            }
            MediaRef::Refused => {
                self.stats.refused += 1;
                if keywords.is_none() {
                    self.emit(Flow::Object(Self::element(ObjectKind::Image.empty())));
                }
            }
        }
    }

    fn code(&mut self, lang: &str, text: &str) {
        if lang.eq_ignore_ascii_case("chart") {
            let mut kind = ChartKind::Bar;
            let mut title = String::new();
            for line in text.lines() {
                if let Some((key, value)) = line.split_once(':') {
                    match key.trim().to_ascii_lowercase().as_str() {
                        "kind" => kind = enum_from(value).unwrap_or(ChartKind::Bar),
                        "title" => {
                            let (t, cut) = cut_chars(read_yaml_value(value).as_str(), MAX_TITLE_CHARS);
                            self.stats.text_cut += usize::from(cut);
                            title = t;
                        }
                        _ => {}
                    }
                }
            }
            self.emit(Flow::Object(Self::element(ElementKind::Chart { chart: kind, title })));
            return;
        }
        let (text, cut) = cut_chars(text, MAX_TEXT_CHARS);
        self.stats.text_cut += usize::from(cut);
        let paragraphs = text
            .lines()
            .map(|line| Paragraph {
                runs: if line.is_empty() { Vec::new() } else { vec![Run::plain(line)] },
                ..Paragraph::default()
            })
            .collect::<Vec<_>>();
        let body = TextBody {
            paragraphs: if paragraphs.is_empty() { vec![Paragraph::default()] } else { paragraphs },
            size: CODE_SIZE,
            font: Some(CODE_FONT.to_string()),
            ..TextBody::default()
        };
        self.emit(Flow::Object(Self::element(ElementKind::Text { body })));
    }

    fn heading(&mut self, paragraphs: Vec<Paragraph>, attrs: &Attrs) {
        if let Some(path) = attrs.get("background-image") {
            self.directive("background", path);
        }
        let align = self.take_align();
        let paras: Vec<Para> = paragraphs.into_iter().map(|p| Para { p, align }).collect();
        if !self.title_seen && !self.in_columns {
            self.title_seen = true;
            self.doc.title = paras;
            return;
        }
        let first_of_column = {
            let col = self.col.min(self.doc.columns.len() - 1);
            self.captures.is_empty() && self.doc.columns[col].is_empty()
        };
        if first_of_column {
            self.emit(Flow::Heading(paras));
        } else {
            self.stats.plain += 1;
            for para in paras {
                self.emit(Flow::Para(para));
            }
        }
    }

    fn item(&mut self, item: Item) {
        match item {
            Item::Heading { paragraphs, attrs, .. } => self.heading(paragraphs, &attrs),
            Item::Para(p) => {
                let align = self.take_align();
                self.emit(Flow::Para(Para { p, align }));
            }
            Item::Bullet(p) => self.emit(Flow::Para(Para::new(p))),
            Item::Image { src, alt } => self.image(&src, &alt),
            Item::Embed { app, key } => {
                let (app, _) = cut_chars(&app, MAX_MARKDOWN_VALUE_CHARS);
                let (key, _) = cut_chars(&key, MAX_MARKDOWN_VALUE_CHARS);
                self.emit(Flow::Object(Self::element(ElementKind::Embed { app, key })));
            }
            Item::Table { rows, header } => {
                self.emit(Flow::Object(Self::element(ElementKind::Table { rows, header })));
            }
            Item::Code { lang, text } => self.code(&lang, &text),
            Item::Comment(inside) => self.comment(&inside),
        }
    }

    fn lines(&mut self, lines: &[String]) {
        let items = read(lines, &mut self.stats.tally);
        for item in items {
            self.item(item);
        }
    }

    fn segs(&mut self, segs: &[Seg]) {
        for seg in segs {
            match seg {
                Seg::Lines(lines) => self.lines(lines),
                Seg::Div(div) => self.div(div),
            }
        }
    }

    /// The text of a div's lines as they stand (the notes of a Pandoc `::: notes` div).
    fn raw_text(segs: &[Seg], out: &mut Vec<String>) {
        for seg in segs {
            match seg {
                Seg::Lines(lines) => out.extend(lines.iter().cloned()),
                Seg::Div(div) => Self::raw_text(&div.children, out),
            }
        }
    }

    /// Runs `body` with a capture open and gives back what it collected.
    fn captured(&mut self, segs: &[Seg]) -> Vec<Flow> {
        self.captures.push(Capture { flow: Vec::new() });
        self.segs(segs);
        self.captures.pop().map(|c| c.flow).unwrap_or_default()
    }

    /// The paragraphs of a shape's or text box's text.
    fn paragraphs_of(flow: Vec<Flow>) -> Vec<Paragraph> {
        let mut out = Vec::new();
        for item in flow {
            match item {
                Flow::Para(p) => out.push(p.p),
                Flow::Heading(paras) => out.extend(paras.into_iter().map(|p| p.p)),
                Flow::Object(_) => {}
            }
        }
        out
    }

    fn body_of(flow: Vec<Flow>) -> TextBody {
        let mut paragraphs = Self::paragraphs_of(flow);
        if paragraphs.is_empty() {
            paragraphs.push(Paragraph::default());
        }
        TextBody {
            paragraphs,
            size: FREE_TEXT_SIZE,
            ..TextBody::default()
        }
    }

    fn div(&mut self, div: &Div) {
        let attrs = &div.attrs;
        let has = |c: &str| attrs.has_class(c);
        if has("columns") {
            if self.doc.columns.len() < 2 {
                self.doc.columns.push(Vec::new());
            }
            let mut next = 0usize;
            let was = core::mem::replace(&mut self.in_columns, true);
            for child in &div.children {
                match child {
                    Seg::Div(inner) if inner.attrs.has_class("column") => {
                        self.col = next.min(1);
                        next += 1;
                        self.segs(&inner.children);
                    }
                    other => self.segs(core::slice::from_ref(other)),
                }
            }
            self.in_columns = was;
            self.col = 1;
        } else if has("notes") {
            let mut lines = Vec::new();
            Self::raw_text(&div.children, &mut lines);
            self.set_note(&lines.join("\n"));
        } else if has("pinned") || has("free") || has("object") {
            let flow = self.captured(&div.children);
            let frame = frame_of(attrs);
            let animation = animation_of(attrs);
            let fit: Option<ImageFit> = attrs.get("fit").and_then(enum_from);
            for item in flow {
                match item {
                    Flow::Object(mut element) => {
                        element.animation = animation;
                        if let (Some(fit), ElementKind::Image { fit: slot, .. }) = (fit, &mut element.kind) {
                            *slot = fit;
                        }
                        if has("free") {
                            element.frame = frame;
                            self.emit_free(element);
                        } else {
                            if has("pinned") {
                                element.pinned = true;
                                element.frame = frame;
                            }
                            self.emit(Flow::Object(element));
                        }
                    }
                    other => self.emit(other),
                }
            }
        } else if has("shape") || has("textbox") || has("group") {
            let frame = frame_of(attrs);
            let animation = animation_of(attrs);
            let mut element = if has("group") {
                self.free.push(Vec::new());
                self.segs(&div.children);
                let children = self.free.pop().unwrap_or_default();
                Self::element(ElementKind::Group { children })
            } else {
                let flow = self.captured(&div.children);
                let body = Self::body_of(flow);
                if has("shape") {
                    let shape = attrs.get("kind").and_then(enum_from::<ShapeKind>).unwrap_or(ShapeKind::Rect);
                    Self::element(ElementKind::Shape {
                        shape,
                        fill: attrs.get("fill").and_then(color_from),
                        stroke: attrs.get("stroke").and_then(color_from),
                        stroke_width: number(attrs, "sw").unwrap_or(0.0).clamp(0.0, 200.0),
                        body,
                    })
                } else {
                    Self::element(ElementKind::Text { body })
                }
            };
            element.frame = frame;
            element.animation = animation;
            self.emit_free(element);
        } else {
            // an unknown div (Pandoc's custom ones): what is in it is read as if it stood alone
            self.segs(&div.children);
        }
    }
}

/// The lines of a block up to a reveal.js `Note:` line, and the notes after it.
fn split_reveal_notes(lines: &[String]) -> (usize, Option<String>) {
    let mut fence: Option<(char, usize)> = None;
    let mut in_comment = false;
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if let Some((marker, len)) = fence {
            let count = trimmed.chars().take_while(|c| *c == marker).count();
            if count >= len && trimmed.trim().chars().all(|c| c == marker) {
                fence = None;
            }
            continue;
        }
        if in_comment {
            in_comment = comment_after(line, true);
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = trimmed.chars().next().unwrap_or('`');
            fence = Some((marker, trimmed.chars().take_while(|c| *c == marker).count()));
            continue;
        }
        if comment_after(line, false) {
            in_comment = true;
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let rest = lower
            .strip_prefix("notes:")
            .map(|_| &line["notes:".len()..])
            .or_else(|| lower.strip_prefix("note:").map(|_| &line["note:".len()..]));
        if let Some(rest) = rest {
            let mut text = rest.trim().to_string();
            for later in &lines[i + 1..] {
                text.push('\n');
                text.push_str(later);
            }
            return (i, Some(text.trim().to_string()));
        }
    }
    (lines.len(), None)
}

// ==== blocks to slides ====

/// A slide's text, ready to be read.
struct Piece {
    lines: Vec<String>,
    yaml: Pairs,
    section: Option<String>,
}

/// The ATX level of a heading line (`## Title`): 1 to 6.
fn heading_level(line: &str) -> Option<usize> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = line.trim_start_matches(' ');
    let hashes = rest.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) && (rest.len() == hashes || rest[hashes..].starts_with([' ', '\t'])) {
        Some(hashes)
    } else {
        None
    }
}

/// The lines of a block that are not inside a code fence, a comment or a fenced div, with their
/// index.
fn open_lines(lines: &[String]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut in_comment = false;
    let mut depth = 0usize;
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if let Some((marker, len)) = fence {
            let count = trimmed.chars().take_while(|c| *c == marker).count();
            if count >= len && trimmed.trim().chars().all(|c| c == marker) {
                fence = None;
            }
            continue;
        }
        if in_comment {
            in_comment = comment_after(line, true);
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = trimmed.chars().next().unwrap_or('`');
            fence = Some((marker, trimmed.chars().take_while(|c| *c == marker).count()));
            continue;
        }
        match div_fence_kind(line) {
            Some(true) => {
                depth += 1;
                continue;
            }
            Some(false) if depth > 0 => {
                depth -= 1;
                continue;
            }
            _ => {}
        }
        in_comment = comment_after(line, false);
        if depth == 0 {
            out.push(i);
        }
    }
    out
}

/// Pandoc's slide level: the highest heading level that is followed at once by something other
/// than a heading.
fn pandoc_slide_level(lines: &[String]) -> Option<usize> {
    let open = open_lines(lines);
    let mut best: Option<usize> = None;
    for (pos, &i) in open.iter().enumerate() {
        let Some(level) = heading_level(&lines[i]) else {
            continue;
        };
        let next = open[pos + 1..].iter().map(|&j| &lines[j]).find(|l| !l.trim().is_empty());
        if next.is_some_and(|l| heading_level(l).is_none()) {
            best = Some(best.map_or(level, |b| b.min(level)));
        }
    }
    best
}

/// A block cut before each heading of at most `level`; the headings above `level` are not slides
/// but the names of the sections that start with the slide after them.
fn split_at_headings(lines: &[String], level: usize, sections: bool, pieces: &mut Vec<Piece>) {
    let open = open_lines(lines);
    let mut current: Vec<String> = Vec::new();
    let mut section: Option<String> = None;
    let mut pending: Option<String> = None;
    let blank_or_comment = |lines: &[String]| {
        let mut open = false;
        lines.iter().all(|l| {
            let was = open;
            open = comment_after(l, open);
            l.trim().is_empty() || starts_comment(l) || was
        })
    };
    let flush = |current: &mut Vec<String>, section: &mut Option<String>, pieces: &mut Vec<Piece>| {
        if !current.is_empty() && !blank_or_comment(current) {
            pieces.push(Piece {
                lines: core::mem::take(current),
                yaml: Pairs::new(),
                section: section.take(),
            });
        }
    };
    for (i, line) in lines.iter().enumerate() {
        let is_open = open.binary_search(&i).is_ok();
        let heading = if is_open { heading_level(line) } else { None };
        match heading {
            Some(h) if h < level && sections => {
                flush(&mut current, &mut section, pieces);
                let name = line.trim_start().trim_start_matches('#').trim().to_string();
                pending = Some(name);
            }
            Some(h) if h <= level => {
                // leading comments belong to the slide that starts here
                if !current.is_empty() && !blank_or_comment(&current) {
                    flush(&mut current, &mut section, pieces);
                }
                if section.is_none() {
                    section = pending.take();
                }
                current.push(line.clone());
            }
            _ => current.push(line.clone()),
        }
    }
    if section.is_none() {
        section = pending.take();
    }
    flush(&mut current, &mut section, pieces);
}

/// Reads one block into the slide it shows.
fn read_block(piece: &Piece, stats: &mut Stats, index: usize) -> SlideDoc {
    let mut collector = Collector::new(stats);
    for (key, value) in &piece.yaml {
        collector.directive(key, value);
    }
    if let Some(section) = &piece.section {
        collector.directive("section", section);
    }
    let (content, notes) = split_reveal_notes(&piece.lines);
    // Slidev's `::right::` starts the second column
    // (a line inside a code fence or a comment is text)
    let open = open_lines(&piece.lines[..content]);
    let mark = |at: usize, text: &str| open.binary_search(&at).is_ok() && piece.lines[at].trim() == text;
    let right = (0..content).find(|&at| mark(at, "::right::"));
    let (before, after) = match right {
        Some(at) => (&piece.lines[..at], Some((at + 1, &piece.lines[at + 1..content]))),
        None => (&piece.lines[..content], None),
    };
    let (segs, cuts) = split_divs(before);
    collector.stats.div_cuts += cuts.0;
    collector.segs(&segs);
    if let Some((from, after)) = after {
        let after: Vec<String> = after
            .iter()
            .enumerate()
            .filter(|(i, _)| !mark(from + i, "::left::"))
            .map(|(_, l)| l.clone())
            .collect();
        if collector.doc.columns.len() < 2 {
            collector.doc.columns.push(Vec::new());
        }
        collector.col = 1;
        let (segs, cuts) = split_divs(&after);
        collector.stats.div_cuts += cuts.0;
        collector.segs(&segs);
    }
    if let Some(notes) = notes {
        collector.set_note(&notes);
    }
    if let Some((side, element)) = collector.split.take() {
        let flow = core::mem::take(&mut collector.doc.columns[0]);
        let object = vec![Flow::Object(element)];
        collector.doc.columns = match side {
            Side::Right => vec![flow, object],
            Side::Left => vec![object, flow],
        };
    }
    if collector.parts_cut > 0 {
        collector.stats.parts_cut.push((index, collector.parts_cut));
    }
    let mut doc = collector.doc;
    let (notes, cut) = cut_chars(&doc.notes, MAX_NOTE_CHARS);
    doc.notes = notes;
    stats.text_cut += usize::from(cut);
    doc
}

// ==== building the deck ====

/// The placeholder of `role` on slide `index`, made when the layout has none.
pub(crate) fn ensure_placeholder(deck: &mut Deck, index: usize, role: PlaceholderRole) -> usize {
    if let Some(at) = deck.slides[index]
        .elements
        .iter()
        .position(|e| e.placeholder == Some(role) && matches!(e.kind, ElementKind::Text { .. }))
    {
        return at;
    }
    let id = deck.mint();
    let size = deck.size;
    // every role is in one of the layouts; a plain text box stands in if one is not
    let element = match LayoutKind::ALL.iter().find_map(|l| l.placeholders(size).into_iter().find(|s| s.role == role)) {
        Some(spec) => spec.element(id),
        None => {
            let body = TextBody {
                paragraphs: vec![Paragraph::default()],
                size: FREE_TEXT_SIZE,
                ..TextBody::default()
            };
            let mut element = Element::new(id, Frame::new(0.0, 0.0, 400.0, 300.0), ElementKind::Text { body });
            element.placeholder = Some(role);
            element
        }
    };
    let slide = &mut deck.slides[index];
    let at = slide.elements.iter().take_while(|e| e.placeholder.is_some()).count();
    slide.elements.insert(at, element);
    at
}

/// The alignment `layout` gives the text of `role` in this deck: its template's, else the code's.
pub(crate) fn align_in(deck: &Deck, layout: LayoutKind, role: PlaceholderRole) -> Align {
    deck.layout_specs(layout).iter().find(|s| s.role == role).map_or(Align::Left, |s| s.align)
}

pub(crate) fn mint_all(deck: &mut Deck, element: &mut Element) {
    element.id = deck.mint();
    if let ElementKind::Group { children } = &mut element.kind {
        for child in children {
            mint_all(deck, child);
        }
    }
}

/// Gives the slide the text of `paras` in the placeholder of `role`.
pub(crate) fn fill(deck: &mut Deck, index: usize, role: PlaceholderRole, paras: Vec<Para>, stats: &mut Stats) {
    if paras.is_empty() {
        return;
    }
    let layout = deck.slides[index].layout;
    let default_align = align_in(deck, layout, role);
    let at = ensure_placeholder(deck, index, role);
    let mut budget = MAX_TEXT_CHARS.max(stats.longest_text);
    let mut paragraphs = Vec::with_capacity(paras.len());
    for para in paras {
        let mut p = para.p;
        p.align = para.align.unwrap_or(default_align);
        let mut kept = Vec::new();
        for mut run in p.runs {
            let count = run.text.chars().count();
            if count > budget {
                let (text, _) = cut_chars(&run.text, budget);
                run.text = text;
                budget = 0;
                stats.text_cut += 1;
            } else {
                budget -= count;
            }
            if !run.text.is_empty() {
                kept.push(run);
            }
        }
        if budget == 0 {
            // a cut can leave a blank at the end: a text read back from the file has none
            if let Some(last) = kept.last_mut() {
                last.text = last.text.trim_end().to_string();
            }
            kept.retain(|r| !r.text.is_empty());
        }
        p.runs = kept;
        paragraphs.push(p);
    }
    if let Some(body) = deck.slides[index].elements[at].body_mut() {
        body.paragraphs = paragraphs;
    }
}

/// Gives slide `at`, which has `layout`, the text of a document: the title, then for each column its
/// heading and its body. Returns the objects of the columns, each with its anchor set.
pub(crate) fn fill_doc(
    deck: &mut Deck,
    at: usize,
    layout: LayoutKind,
    title: Vec<Para>,
    columns: Vec<Vec<Flow>>,
    stats: &mut Stats,
) -> Vec<Element> {
    let specs = deck.layout_specs(layout);
    let has_role = |role: PlaceholderRole| specs.iter().any(|s| s.role == role);
    fill(deck, at, PlaceholderRole::Title, title, stats);
    let mut objects: Vec<Element> = Vec::new();
    for (c, flow) in columns.into_iter().enumerate() {
        let body_role = if c == 0 { main_role(layout) } else { PlaceholderRole::Body2 };
        let heading_role = if c == 0 { PlaceholderRole::Heading } else { PlaceholderRole::Heading2 };
        let mut heading: Vec<Para> = Vec::new();
        let mut body: Vec<Para> = Vec::new();
        for (i, item) in flow.into_iter().enumerate() {
            match item {
                Flow::Heading(paras) if i == 0 && has_role(heading_role) => heading = paras,
                Flow::Heading(paras) => {
                    stats.plain += 1;
                    body.extend(paras);
                }
                Flow::Para(p) => body.push(p),
                Flow::Object(mut element) => {
                    element.anchor = Some(Anchor {
                        role: body_role,
                        after_paragraph: body.iter().filter(|p| p.p.runs.iter().any(|r| !r.text.is_empty())).count(),
                    });
                    objects.push(element);
                }
            }
        }
        fill(deck, at, heading_role, heading, stats);
        fill(deck, at, body_role, body, stats);
    }
    objects
}

/// Builds the slide a document shows and returns its index.
fn build_slide(deck: &mut Deck, doc: SlideDoc, first: bool, stats: &mut Stats) -> usize {
    let hints = hints_of(&doc, first);
    let layout = doc.layout.unwrap_or_else(|| infer_layout(&hints));
    let at = deck.slides.len();
    deck.add_slide(at, layout);
    {
        let slide = &mut deck.slides[at];
        slide.section = doc.section;
        slide.hidden = doc.hidden;
        if let Some(transition) = doc.transition {
            slide.transition = transition;
        }
        slide.background = doc.background;
        slide.background_image = doc.background_image.map(|(media, fit)| crate::model::BackgroundImage { media, fit });
        slide.notes = doc.notes;
    }
    let objects = fill_doc(deck, at, layout, doc.title, doc.columns, stats);
    for mut element in objects.into_iter().chain(doc.free) {
        mint_all(deck, &mut element);
        deck.slides[at].elements.push(element);
    }
    deck.place_objects(at);
    at
}

// ==== the file ====

/// The first slide a Pandoc title block or a front matter with an author or a date makes.
fn title_slide(front: &Pairs, title: &str) -> Option<SlideDoc> {
    let value = |key: &str| {
        front
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let lines: Vec<String> = ["subtitle", "author", "date"].iter().filter_map(|k| value(k)).collect();
    if lines.is_empty() || title.is_empty() {
        return None;
    }
    let mut doc = SlideDoc::empty();
    doc.layout = Some(LayoutKind::TitleSlide);
    doc.title = vec![Para::new(Paragraph {
        runs: vec![Run::plain(title)],
        ..Paragraph::default()
    })];
    doc.columns[0] = lines
        .iter()
        .map(|l| {
            Flow::Para(Para::new(Paragraph {
                runs: vec![Run::plain(l)],
                ..Paragraph::default()
            }))
        })
        .collect();
    Some(doc)
}

/// Peels a Pandoc title block (`% title`, `% author`, `% date`) off the start of a text.
fn pandoc_title_block(text: &str) -> (Pairs, &str) {
    if !text.starts_with("% ") && !text.starts_with("%\n") {
        return (Pairs::new(), text);
    }
    let mut pairs = Pairs::new();
    let mut consumed = 0;
    for (n, line) in text.split_inclusive('\n').enumerate() {
        if !line.starts_with('%') || n >= 3 {
            break;
        }
        let key = ["title", "author", "date"][n];
        let value = line[1..].trim();
        if !value.is_empty() {
            pairs.push((key.to_string(), value.to_string()));
        }
        consumed += line.len();
    }
    (pairs, &text[consumed..])
}

fn front_value<'a>(front: &'a Pairs, key: &str) -> Option<&'a str> {
    front
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
        .filter(|v| !v.is_empty())
}

/// What the front matter says for the slides, read once: Marp's `backgroundColor` and Slidev's
/// `transition` are the defaults of every slide (the first value), Slidev's `layout` and
/// `background` are those of the first slide (the second).
fn front_defaults(front: &Pairs, stats: &mut Stats) -> (SlideDoc, SlideDoc) {
    let mut every = Collector::new(stats);
    for (key, value) in front {
        if matches!(key_of(key).as_str(), "backgroundcolor" | "transition") {
            every.directive(key, value);
        }
    }
    let every = every.doc;
    let mut first = Collector::new(stats);
    for (key, value) in front {
        if matches!(key_of(key).as_str(), "layout" | "background") {
            first.directive(key, value);
        }
    }
    (every, first.doc)
}

/// Gives a slide the defaults it has no value of its own for.
fn apply_defaults(doc: &mut SlideDoc, defaults: &SlideDoc) {
    if doc.background.is_none() && doc.background_image.is_none() {
        doc.background = defaults.background;
        doc.background_image.clone_from(&defaults.background_image);
    }
    if doc.transition.is_none() {
        doc.transition = defaults.transition;
    }
    if doc.layout.is_none() {
        doc.layout = defaults.layout;
    }
}

/// Reads a Markdown text as a deck. See the module's text of `markdown.rs` for the form; nothing
/// that is in the text makes this fail.
#[must_use]
pub fn import(text: &str, options: &ImportOptions) -> Import {
    let mut stats = Stats::default();
    let mut diagnostics: Vec<Diag> = Vec::new();
    let (head, whole) = markdown_head(text);
    if let Some(whole) = whole {
        diagnostics.push(Diag::FileCut { read: head.len(), whole });
    }
    let (title_block, head) = pandoc_title_block(head);
    let scanned = scan(head);
    if scanned.front_cut {
        diagnostics.push(Diag::FrontMatterCut);
    }
    let mut front = scanned.front.clone().unwrap_or_default();
    for (key, value) in title_block {
        if !front.iter().any(|(k, _)| k == &key) {
            front.push((key, value));
        }
    }

    // the blocks, and how they come to be: separators, or a heading level
    let divider = front_value(&front, "headingDivider").and_then(|v| v.parse::<usize>().ok()).filter(|n| (1..=6).contains(n));
    let mut pieces: Vec<Piece> = Vec::new();
    let blocks: Vec<Block> = scanned.blocks;
    let level = divider.or_else(|| {
        if scanned.has_separators {
            None
        } else {
            blocks.first().and_then(|b| pandoc_slide_level(&b.lines))
        }
    });
    for block in blocks {
        match level {
            Some(level) => {
                let before = pieces.len();
                split_at_headings(&block.lines, level, divider.is_none(), &mut pieces);
                if let Some(first) = pieces.get_mut(before) {
                    first.yaml = block.yaml;
                } else if !block.lines.iter().all(|l| l.trim().is_empty()) {
                    pieces.push(Piece {
                        lines: block.lines,
                        yaml: block.yaml,
                        section: None,
                    });
                }
            }
            None => pieces.push(Piece {
                lines: block.lines,
                yaml: block.yaml,
                section: None,
            }),
        }
    }
    let found = pieces.len();
    if found > MAX_SLIDES {
        pieces.truncate(MAX_SLIDES);
        diagnostics.push(Diag::SlidesCut { kept: MAX_SLIDES, found });
    }

    // the deck
    let size = front_value(&front, "size").and_then(size_from).unwrap_or_default();
    let mut deck = Deck::new(&options.id, "", options.theme.clone(), size);
    deck.slides.clear();
    let mut docs: Vec<SlideDoc> = Vec::new();
    for (index, piece) in pieces.iter().enumerate() {
        docs.push(read_block(piece, &mut stats, index));
    }
    let (every, first) = front_defaults(&front, &mut stats);
    if let Some(doc) = docs.first_mut() {
        apply_defaults(doc, &first);
    }
    let first_title = docs
        .first()
        .map(|d| d.title.iter().map(|p| p.p.runs.iter().map(|r| r.text.as_str()).collect::<String>()).collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let title_text = front_value(&front, "title").map_or(first_title, str::to_string);
    if let Some(doc) = title_slide(&front, &title_text) {
        docs.insert(0, doc);
    }
    if docs.is_empty() {
        docs.push(SlideDoc::empty());
    }
    for doc in &mut docs {
        apply_defaults(doc, &every);
    }
    for (n, doc) in docs.into_iter().enumerate() {
        build_slide(&mut deck, doc, n == 0, &mut stats);
    }
    let (title, cut) = cut_chars(
        if title_text.trim().is_empty() { options.default_title.as_str() } else { title_text.trim() },
        MAX_DECK_TITLE_CHARS,
    );
    stats.text_cut += usize::from(cut);
    deck.title = title;
    deck.version = deck.required_version();

    // the report
    let tally = stats.tally;
    if tally.level_cut > 0 {
        diagnostics.push(Diag::ListLevelCut(tally.level_cut));
    }
    if tally.rows_cut + tally.cells_cut > 0 {
        diagnostics.push(Diag::TableCut { rows: tally.rows_cut, cells: tally.cells_cut });
    }
    if stats.div_cuts > 0 {
        diagnostics.push(Diag::DivDepthCut(stats.div_cuts));
    }
    for (slide, left_out) in &stats.parts_cut {
        diagnostics.push(Diag::PartsCut { slide: *slide, left_out: *left_out });
    }
    if stats.text_cut > 0 {
        diagnostics.push(Diag::TextCut(stats.text_cut));
    }
    if stats.refused > 0 {
        diagnostics.push(Diag::MediaRefused(stats.refused));
    }
    if stats.remote > 0 {
        diagnostics.push(Diag::MediaRemote(stats.remote));
    }
    if stats.ignored > 0 {
        diagnostics.push(Diag::DirectiveIgnored(stats.ignored));
    }
    let template = front_value(&front, "template").or_else(|| front_value(&front, "theme")).map(str::to_string);
    let lang = front_value(&front, "lang").map(str::to_string);
    Import {
        deck,
        template,
        lang,
        media: stats.media,
        report: ImportReport {
            plain_parts: stats.plain + tally.plain,
            diagnostics,
        },
    }
}

#[cfg(test)]
#[path = "md_import_test.rs"]
mod md_import_test;
