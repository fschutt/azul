//! A deck written as a Markdown file: the front matter, then a block per slide made from the
//! slide's structure (`structure::parts`), with the layout, the directives, the text, the objects
//! where they are anchored, what is free in fenced divs, and the notes. See `markdown.rs` for the
//! form; `md_import.rs` reads exactly what is written here.

use crate::{
    markdown::{hints_of, Export, ExportOptions, ExportReport, Flow, Para, SlideDoc},
    md_dialect::{enum_name, fit_name, layout_name, size_name, transition_name},
    md_import::{is_known_key, FREE_TEXT_SIZE},
    md_scan::is_slide_key,
    md_text::{
        cell_markdown, destination, escape_inline, escape_line_start, heading_markdown, inline_markdown,
        looks_like_key_value, notes_escape, number, yaml_value,
    },
    model::{
        Align, Background, Deck, Element, ElementKind, ImageFit, LayoutKind, Paragraph, PlaceholderRole,
        Slide, SlideSize, Transition, TransitionKind,
    },
    structure::{infer_layout, parts, Part, TextPart},
};

/// What the writer collects across the deck.
#[derive(Default)]
struct Writer {
    media: Vec<String>,
    overrides: usize,
}

impl Writer {
    fn note_media(&mut self, key: &str) {
        if !key.is_empty() && !self.media.iter().any(|m| m == key) {
            self.media.push(key.to_string());
        }
    }
}

// ==== the slide as a document ====

/// What the layout says of the alignment of a role.
fn spec_align(layout: LayoutKind, size: SlideSize, role: PlaceholderRole) -> Align {
    layout
        .placeholders(size)
        .into_iter()
        .find(|s| s.role == role)
        .map_or(Align::Left, |s| s.align)
}

/// Whether the text of a placeholder is not what its layout makes it: a size, an ink, a font or
/// a vertical alignment of its own.
fn has_override(layout: LayoutKind, size: SlideSize, element: &Element) -> bool {
    let (Some(role), Some(body)) = (element.placeholder, element.body()) else {
        return false;
    };
    if body.is_empty() {
        return false;
    }
    match layout.placeholders(size).into_iter().find(|s| s.role == role) {
        Some(spec) => {
            (body.size - spec.size).abs() > f32::EPSILON
                || body.color.is_some()
                || body.font.is_some()
                || body.valign != spec.valign
        }
        None => body.color.is_some() || body.font.is_some(),
    }
}

/// Whether the text of a free shape or text box has a size, ink or font of its own.
fn free_override(element: &Element) -> bool {
    element
        .body()
        .is_some_and(|b| (b.size - FREE_TEXT_SIZE).abs() > f32::EPSILON || b.color.is_some() || b.font.is_some())
}

fn count_free_overrides(element: &Element) -> usize {
    let own = usize::from(free_override(element));
    match &element.kind {
        ElementKind::Group { children } => own + children.iter().map(count_free_overrides).sum::<usize>(),
        _ => own,
    }
}

/// The slide `index` of `deck` as the document the file shows.
fn doc_of_slide(deck: &Deck, index: usize, writer: &mut Writer) -> SlideDoc {
    doc_of_parts(deck, index, parts(&deck.slides[index]), writer)
}

/// The parts of a slide with the blank lines of its texts between them, as the person made them (a text of blank lines alone has none).
fn with_blank_lines(slide: &Slide, list: Vec<Part>) -> Vec<Part> {
    let mut out = Vec::with_capacity(list.len());
    let mut shown: Vec<(u64, usize)> = Vec::new();
    let last: Vec<bool> = list
        .iter()
        .enumerate()
        .map(|(n, part)| matches!(part, Part::Text(t) if !list[n + 1..].iter().any(|p| matches!(p, Part::Text(o) if o.element == t.element))))
        .collect();
    for (part, last) in list.into_iter().zip(last) {
        let Part::Text(text) = &part else {
            out.push(part);
            continue;
        };
        let paragraphs = slide.element(text.element).and_then(Element::body).map_or(&[][..], |b| b.paragraphs.as_slice());
        let blank = |index: usize| paragraphs.get(index).map(|p| Part::Text(TextPart { index, paragraph: p.clone(), ..text.clone() }));
        let from = shown.iter().find(|(id, _)| *id == text.element).map_or(0, |(_, next)| *next);
        let at = text.index;
        let after = if last { at + 1..paragraphs.len() } else { 0..0 };
        let before: Vec<Part> = (from..at).filter_map(blank).collect();
        let behind: Vec<Part> = after.filter_map(blank).collect();
        shown.retain(|(id, _)| *id != text.element);
        shown.push((text.element, at + 1));
        out.extend(before);
        out.push(part);
        out.extend(behind);
    }
    out
}

fn doc_of_parts(deck: &Deck, index: usize, list: Vec<Part>, writer: &mut Writer) -> SlideDoc {
    let slide = &deck.slides[index];
    let mut doc = SlideDoc::empty();
    // a column heading needs the columns around it: a heading outside them is the slide's title
    let second = list.iter().any(|p| match p {
        Part::Text(t) => matches!(t.role, PlaceholderRole::Heading | PlaceholderRole::Heading2 | PlaceholderRole::Body2),
        Part::Object(o) => matches!(o.anchor.role, PlaceholderRole::Heading2 | PlaceholderRole::Body2),
        Part::Free(_) => false,
    });
    if second {
        doc.columns.push(Vec::new());
    }
    let align_of = |role: PlaceholderRole, align: Align| {
        (align != spec_align(slide.layout, deck.size, role)).then_some(align)
    };
    let mut last_heading: Option<(usize, PlaceholderRole)> = None;
    for part in &list {
        match part {
            Part::Text(t) => {
                let para = Para {
                    p: t.paragraph.clone(),
                    align: align_of(t.role, t.paragraph.align),
                };
                let column = usize::from(matches!(t.role, PlaceholderRole::Heading2 | PlaceholderRole::Body2));
                match t.role {
                    PlaceholderRole::Title => doc.title.push(para),
                    PlaceholderRole::Heading | PlaceholderRole::Heading2 => {
                        match (last_heading, doc.columns[column].last_mut()) {
                            (Some((c, role)), Some(Flow::Heading(paras))) if c == column && role == t.role => {
                                paras.push(para);
                            }
                            _ => doc.columns[column].push(Flow::Heading(vec![para])),
                        }
                        last_heading = Some((column, t.role));
                        continue;
                    }
                    _ => doc.columns[column].push(Flow::Para(para)),
                }
                last_heading = None;
            }
            Part::Object(o) => {
                if let Some(element) = slide.element(o.element) {
                    let mut element = element.clone();
                    element.anchor = None;
                    let column = usize::from(matches!(o.anchor.role, PlaceholderRole::Heading2 | PlaceholderRole::Body2));
                    doc.columns[column].push(Flow::Object(element));
                }
                last_heading = None;
            }
            Part::Free(f) => {
                if let Some(element) = slide.element(f.element) {
                    writer.overrides += count_free_overrides(element);
                    doc.free.push(element.clone());
                }
            }
        }
    }
    for element in &slide.elements {
        if element.placeholder.is_some() && has_override(slide.layout, deck.size, element) {
            writer.overrides += 1;
        }
    }
    doc.section = slide.section.clone();
    doc.hidden = slide.hidden;
    doc.transition = (slide.transition != Transition::default()).then_some(slide.transition);
    doc.background = slide.background;
    doc.background_image = slide.background_image.as_ref().map(|b| (b.media.clone(), b.fit));
    doc.notes = slide.notes.clone();
    let inferred = infer_layout(&hints_of(&doc, index == 0));
    doc.layout = (inferred != slide.layout).then_some(slide.layout);
    doc
}

// ==== writing ====

fn paragraph_text(p: &Paragraph) -> String {
    escape_line_start(&inline_markdown(&p.runs))
}

/// The text of a paragraph as a line that reads back as that text: a line that would be read as a
/// note (reveal.js) or as a directive's YAML gets its colon escaped.
fn plain_line(p: &Paragraph) -> String {
    let text = paragraph_text(p);
    let lower = text.to_ascii_lowercase();
    let note = lower.starts_with("note:") || lower.starts_with("notes:");
    let directive = looks_like_key_value(&text) && text.split(':').next().is_some_and(|k| is_slide_key(k) || is_known_key(k));
    if note || directive {
        if let Some(at) = text.find(':') {
            return format!("{}\\{}", &text[..at], &text[at..]);
        }
    }
    text
}

fn has_text(p: &Paragraph) -> bool {
    p.runs.iter().any(|r| !r.text.trim().is_empty())
}

fn align_comment(align: Option<Align>) -> String {
    match align {
        Some(Align::Left) => String::from("<!-- align: left -->\n"),
        Some(Align::Center) => String::from("<!-- align: center -->\n"),
        Some(Align::Right) => String::from("<!-- align: right -->\n"),
        Some(Align::Justify) => String::from("<!-- align: justify -->\n"),
        None => String::new(),
    }
}

/// The paragraphs of a heading or title on one line, a line break between them as `<br>`.
fn heading_line(paras: &[Para]) -> String {
    paras
        .iter()
        .filter(|p| has_text(&p.p))
        .map(|p| heading_markdown(&p.p.runs))
        .collect::<Vec<_>>()
        .join("<br>")
}

/// The attributes of a fenced div as `{.class x=1 y=2}`.
fn attrs(class: &str, pairs: &[(&str, String)]) -> String {
    let mut out = format!("{{.{class}");
    for (key, value) in pairs {
        out.push(' ');
        out.push_str(key);
        out.push('=');
        out.push_str(value);
    }
    out.push('}');
    out
}

fn frame_pairs(element: &Element) -> Vec<(&'static str, String)> {
    let f = element.frame;
    let mut out = vec![("x", number(f.x)), ("y", number(f.y)), ("w", number(f.w)), ("h", number(f.h))];
    if f.rotation != 0.0 {
        out.push(("rot", number(f.rotation)));
    }
    out
}

fn animation_pair(element: &Element) -> Option<(&'static str, String)> {
    element
        .animation
        .map(|a| ("anim", format!("{},{},{}", enum_name(&a.effect), a.order, a.duration_ms)))
}

fn div(open: &str, inner: &str) -> String {
    if inner.is_empty() {
        format!("::: {open}\n:::")
    } else {
        format!("::: {open}\n\n{inner}\n\n:::")
    }
}

/// A table as a GFM pipe table; a table without a header gets a row of empty cells (GFM has no
/// headless table).
fn table_lines(rows: &[Vec<String>], header: bool) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let row_line = |row: &[String]| {
        let cells: Vec<String> = (0..columns)
            .map(|c| row.get(c).map_or_else(String::new, |t| cell_markdown(t)))
            .collect();
        format!("| {} |", cells.join(" | "))
    };
    let mut lines = Vec::with_capacity(rows.len() + 2);
    let mut body: &[Vec<String>] = rows;
    if header {
        if let Some((first, rest)) = rows.split_first() {
            lines.push(row_line(first));
            body = rest;
        }
    } else {
        lines.push(row_line(&[]));
    }
    lines.push(format!("| {} |", vec!["---"; columns].join(" | ")));
    for row in body {
        lines.push(row_line(row));
    }
    lines.join("\n")
}

/// The Markdown of one object without its wrapper; empty when the object has no form (an empty
/// table).
fn object_text(element: &Element, writer: &mut Writer) -> String {
    match &element.kind {
        ElementKind::Image { media, .. } => {
            writer.note_media(media);
            format!("![]({})", destination(media))
        }
        ElementKind::Video { media } => {
            writer.note_media(media);
            format!("![video]({})", destination(media))
        }
        ElementKind::Chart { chart, title } => {
            let mut text = format!("```chart\nkind: {}", enum_name(chart));
            if !title.is_empty() {
                text.push_str("\ntitle: ");
                text.push_str(&yaml_value(title));
            }
            text.push_str("\n```");
            text
        }
        ElementKind::Table { rows, header } => {
            if rows.is_empty() {
                String::new()
            } else {
                table_lines(rows, *header)
            }
        }
        ElementKind::Embed { app, key } => {
            format!("[{}]({})", escape_inline(key), destination(&format!("azlin:{app}/{key}")))
        }
        ElementKind::Text { body } => {
            // a block of code
            let text = body.text();
            let mut longest = 0usize;
            let mut run = 0usize;
            for c in text.chars() {
                if c == '`' {
                    run += 1;
                    longest = longest.max(run);
                } else {
                    run = 0;
                }
            }
            let fence = "`".repeat(longest.max(2) + 1);
            format!("{fence}\n{text}\n{fence}")
        }
        ElementKind::Shape { .. } | ElementKind::Group { .. } => String::new(),
    }
}

/// An object in the text: its plain form, wrapped in a div when it is pinned, animated or fitted.
fn write_object(element: &Element, writer: &mut Writer, free: bool) -> Option<String> {
    let inner = object_text(element, writer);
    if inner.is_empty() {
        return None;
    }
    let fit = match &element.kind {
        ElementKind::Image { fit, .. } if *fit != ImageFit::Contain => Some(("fit", fit_name(*fit).to_string())),
        _ => None,
    };
    if free {
        let mut pairs = frame_pairs(element);
        pairs.extend(animation_pair(element));
        pairs.extend(fit);
        return Some(div(&attrs("free", &pairs), &inner));
    }
    if element.pinned {
        let mut pairs = frame_pairs(element);
        pairs.extend(animation_pair(element));
        pairs.extend(fit);
        return Some(div(&attrs("pinned", &pairs), &inner));
    }
    let mut pairs: Vec<(&str, String)> = Vec::new();
    pairs.extend(animation_pair(element));
    pairs.extend(fit);
    if pairs.is_empty() {
        Some(inner)
    } else {
        Some(div(&attrs("object", &pairs), &inner))
    }
}

/// The paragraphs of a shape's or text box's text, as chunks.
fn body_chunks(paragraphs: &[Paragraph]) -> String {
    let mut chunks: Vec<String> = Vec::new();
    let mut list: Vec<String> = Vec::new();
    let mut previous: Option<usize> = None;
    for p in paragraphs.iter().filter(|p| has_text(p)) {
        if p.bullet {
            let level = previous.map_or(0, |l| usize::from(p.level).min(l + 1));
            previous = Some(level);
            list.push(format!("{}- {}", "  ".repeat(level), paragraph_text(p)));
        } else {
            if !list.is_empty() {
                chunks.push(list.join("\n"));
                list.clear();
            }
            previous = None;
            chunks.push(plain_line(p));
        }
    }
    if !list.is_empty() {
        chunks.push(list.join("\n"));
    }
    chunks.join("\n\n")
}

fn write_free(element: &Element, writer: &mut Writer) -> Option<String> {
    let mut pairs = frame_pairs(element);
    match &element.kind {
        ElementKind::Shape {
            shape,
            fill,
            stroke,
            stroke_width,
            body,
        } => {
            let mut all = vec![("kind", enum_name(shape))];
            all.extend(pairs);
            if let Some(fill) = fill {
                all.push(("fill", fill.hex()));
            }
            if let Some(stroke) = stroke {
                all.push(("stroke", stroke.hex()));
            }
            if *stroke_width != 0.0 {
                all.push(("sw", number(*stroke_width)));
            }
            all.extend(animation_pair(element));
            Some(div(&attrs("shape", &all), &body_chunks(&body.paragraphs)))
        }
        ElementKind::Text { body } => {
            pairs.extend(animation_pair(element));
            Some(div(&attrs("textbox", &pairs), &body_chunks(&body.paragraphs)))
        }
        ElementKind::Group { children } => {
            pairs.extend(animation_pair(element));
            let inner: Vec<String> = children.iter().filter_map(|c| write_free(c, writer)).collect();
            Some(div(&attrs("group", &pairs), &inner.join("\n\n")))
        }
        _ => write_object(element, writer, true),
    }
}

/// The chunks of one column's flow.
fn write_flow(flow: &[Flow], writer: &mut Writer, chunks: &mut Vec<String>) {
    let mut list: Vec<String> = Vec::new();
    let mut previous: Option<usize> = None;
    let flush = |list: &mut Vec<String>, chunks: &mut Vec<String>| {
        if !list.is_empty() {
            chunks.push(list.join("\n"));
            list.clear();
        }
    };
    for item in flow {
        match item {
            Flow::Para(para) if para.p.bullet => {
                if !has_text(&para.p) {
                    continue;
                }
                // a list never skips a level: the first item is at the first, a deeper one one deeper at most
                let level = previous.map_or(0, |l| usize::from(para.p.level).min(l + 1));
                previous = Some(level);
                list.push(format!("{}- {}", "  ".repeat(level), paragraph_text(&para.p)));
            }
            Flow::Para(para) => {
                flush(&mut list, chunks);
                previous = None;
                if has_text(&para.p) {
                    chunks.push(format!("{}{}", align_comment(para.align), plain_line(&para.p)));
                }
            }
            Flow::Heading(paras) => {
                flush(&mut list, chunks);
                previous = None;
                let line = heading_line(paras);
                if !line.is_empty() {
                    chunks.push(format!("{}## {line}", align_comment(paras.first().and_then(|p| p.align))));
                }
            }
            Flow::Object(element) => {
                flush(&mut list, chunks);
                previous = None;
                if let Some(text) = write_object(element, writer, false) {
                    chunks.push(text);
                }
            }
        }
    }
    flush(&mut list, chunks);
}

/// The directives of a slide as `(key, value)`: what the block's comment lines and the flow view's
/// directive lines say.
fn directive_pairs(doc: &SlideDoc, writer: &mut Writer) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    let mut line = |key: &str, value: String| lines.push((key.to_string(), value));
    if let Some(layout) = doc.layout {
        line("layout", layout_name(layout).to_string());
    }
    if let Some(section) = &doc.section {
        line("section", yaml_value(&section.replace("-->", "-- >")));
    }
    if doc.hidden {
        line("hidden", String::from("true"));
    }
    if let Some(Transition { kind, duration_ms }) = doc.transition {
        if kind == TransitionKind::None {
            line("transition", format!("none {duration_ms}"));
        } else {
            line("transition", format!("{} {duration_ms}", transition_name(kind)));
        }
    }
    match doc.background {
        Some(Background::Solid { color }) => line("background", color.hex()),
        Some(Background::Gradient { from, to }) => line("background", format!("{} {}", from.hex(), to.hex())),
        None => {}
    }
    if let Some((media, fit)) = &doc.background_image {
        writer.note_media(media);
        line("background", format!("{} {}", media.replace(' ', "%20"), fit_name(*fit)));
    }
    lines
}

fn directive_lines(doc: &SlideDoc, writer: &mut Writer) -> Vec<String> {
    directive_pairs(doc, writer).into_iter().map(|(key, value)| format!("<!-- {key}: {value} -->")).collect()
}

/// The slide `index` as the document the Markdown file and the flow view show.
pub(crate) fn slide_doc_of(deck: &Deck, index: usize) -> SlideDoc {
    doc_of_slide(deck, index, &mut Writer::default())
}

/// [`slide_doc_of`] with the blank lines of the texts, which a Markdown file does not have.
pub(crate) fn slide_doc_with_blank_lines(deck: &Deck, index: usize) -> SlideDoc {
    let slide = &deck.slides[index];
    doc_of_parts(deck, index, with_blank_lines(slide, parts(slide)), &mut Writer::default())
}

/// The directives of a slide document as `(key, value)`.
pub(crate) fn directives_of(doc: &SlideDoc) -> Vec<(String, String)> {
    directive_pairs(doc, &mut Writer::default())
}

fn notes_chunk(notes: &str) -> Option<String> {
    let notes = notes.trim_matches(['\n', '\r']);
    if notes.trim().is_empty() {
        return None;
    }
    let first = notes.lines().next().unwrap_or("");
    let text = notes_escape(notes);
    // a first line that looks like a directive gets a blank line before it: it is a note
    if looks_like_key_value(first) {
        Some(format!("<!--\n\n{text}\n-->"))
    } else {
        Some(format!("<!--\n{text}\n-->"))
    }
}

/// One slide's block of the file.
fn write_block(doc: &SlideDoc, fallback_layout: LayoutKind, writer: &mut Writer) -> String {
    let mut chunks: Vec<String> = Vec::new();
    let directives = directive_lines(doc, writer);
    if !directives.is_empty() {
        chunks.push(directives.join("\n"));
    }
    let title = heading_line(&doc.title);
    if !title.is_empty() {
        chunks.push(format!("{}# {title}", align_comment(doc.title.first().and_then(|p| p.align))));
    }
    if doc.columns.len() > 1 {
        let mut parts: Vec<String> = Vec::new();
        for flow in &doc.columns {
            let mut inner = Vec::new();
            write_flow(flow, writer, &mut inner);
            parts.push(div("column", &inner.join("\n\n")));
        }
        chunks.push(div("columns", &parts.join("\n\n")));
    } else if let Some(flow) = doc.columns.first() {
        write_flow(flow, writer, &mut chunks);
    }
    for element in &doc.free {
        if let Some(text) = write_free(element, writer) {
            chunks.push(text);
        }
    }
    if let Some(notes) = notes_chunk(&doc.notes) {
        chunks.push(notes);
    }
    if chunks.is_empty() {
        // an empty slide is a block with a directive: a blank block at the end of the file is no slide
        chunks.push(format!("<!-- layout: {} -->", layout_name(fallback_layout)));
    }
    chunks.join("\n\n")
}

/// Writes the deck as a Markdown file (see `markdown.rs`): the text, the media keys it names, and
/// how many texts have an override of their own that stays in the deck file only.
#[must_use]
pub fn export(deck: &Deck, options: &ExportOptions) -> Export {
    let mut writer = Writer::default();
    let mut text = String::from("---\n");
    text.push_str(&format!("title: {}\n", yaml_value(azul_appkit::own_version::without_mark(&deck.title))));
    text.push_str(&format!("size: {}\n", size_name(deck.size)));
    if let Some(template) = options.template.as_deref().filter(|t| !t.trim().is_empty()) {
        text.push_str(&format!("template: {}\n", yaml_value(template)));
    }
    if let Some(lang) = options.lang.as_deref().filter(|t| !t.trim().is_empty()) {
        text.push_str(&format!("lang: {}\n", yaml_value(lang)));
    }
    text.push_str("---\n");
    for index in 0..deck.slides.len() {
        let doc = doc_of_slide(deck, index, &mut writer);
        let block = write_block(&doc, deck.slides[index].layout, &mut writer);
        if index > 0 {
            text.push_str("\n---\n");
        }
        text.push('\n');
        text.push_str(&block);
        text.push('\n');
    }
    Export {
        markdown: text,
        media: writer.media,
        report: ExportReport {
            text_overrides: writer.overrides,
        },
    }
}

#[cfg(test)]
#[path = "md_export_test.rs"]
mod md_export_test;
