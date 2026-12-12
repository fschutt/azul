//! OpenDocument files (`.odt`, `.odp`) read into the models of the apps, then written as the package of the current kind.
//!
//! LibreOffice, Collabora and many offices of the public sector save OpenDocument. A text document becomes a Word document ([`text`]),
//! a presentation becomes a PowerPoint deck ([`slides`]). Both go through the small models of [`crate::docx`] and [`crate::pptx`], so the
//! readers of the apps need nothing new, and the file is opened as one that was read through a conversion: text, headings, lists,
//! tables, pictures and the common looks stay; page layout, styles of a template, notes of the margin, fields and charts do not.
//!
//! The zip is checked first ([`crate::package::open`] counts what every part inflates to). The XML is parsed with no DTD and a ceiling
//! on its elements, so a file that expands its entities or holds a million of them is refused.

use std::collections::HashMap;

use roxmltree::{Document, Node};

use crate::{
    docx::{sniff_image, Image},
    package::{self, Limits, Refusal},
};

pub mod slides;
pub mod text;

pub(crate) const NS_OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
pub(crate) const NS_TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
pub(crate) const NS_TABLE: &str = "urn:oasis:names:tc:opendocument:xmlns:table:1.0";
pub(crate) const NS_STYLE: &str = "urn:oasis:names:tc:opendocument:xmlns:style:1.0";
pub(crate) const NS_FO: &str = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0";
pub(crate) const NS_DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
pub(crate) const NS_SVG: &str = "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0";
pub(crate) const NS_PRESENTATION: &str = "urn:oasis:names:tc:opendocument:xmlns:presentation:1.0";
pub(crate) const NS_XLINK: &str = "http://www.w3.org/1999/xlink";
pub(crate) const NS_DC: &str = "http://purl.org/dc/elements/1.1/";

/// The most elements of one XML part. A document of a thousand pages has a few hundred thousand.
const MAX_NODES: u32 = 4_000_000;
/// The deepest nesting the walkers follow (lists in lists, spans in spans, groups in groups); what is deeper is left out.
pub(crate) const MAX_DEPTH: usize = 60;

/// What an OpenDocument file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Presentation,
}

/// The kind of the OpenDocument file at `bytes`, from its `mimetype` part; `None` for a spreadsheet, a drawing or anything else.
#[must_use]
pub fn kind(bytes: &[u8]) -> Option<Kind> {
    let mimetype = package::read_part(bytes, "mimetype", 1 << 10)?;
    let mimetype = String::from_utf8_lossy(&mimetype).to_ascii_lowercase();
    if mimetype.contains("opendocument.text") {
        Some(Kind::Text)
    } else if mimetype.contains("opendocument.presentation") {
        Some(Kind::Presentation)
    } else {
        None
    }
}

/// The text of the part `name` of the zip, read up to the XML limit.
pub(crate) fn part(bytes: &[u8], name: &str, limits: &Limits) -> Result<Option<String>, Refusal> {
    let cap = package::part_cap(name, limits);
    let Some(raw) = package::read_part(bytes, name, cap + 1) else { return Ok(None) };
    if raw.len() as u64 > cap {
        return Err(Refusal::PartTooLarge { name: name.to_string(), max: cap });
    }
    String::from_utf8(raw).map(Some).map_err(|_| Refusal::Unreadable(format!("{name} is not UTF-8 text")))
}

/// The most elements one inside the other. The parser takes a stack frame for every level (a file nested a hundred thousand deep ends the
/// process), so what is deeper than any real file is refused before it is parsed. A list in a list in a table is about 30 deep.
const MAX_XML_DEPTH: usize = 128;

/// The deepest nesting of the elements of `text`, counted by the tags alone: comments, CDATA, processing instructions and quoted attribute
/// values are skipped, so a `>` or `<` inside them does not count. It stops as soon as the nesting passes `limit`.
fn nesting_over(text: &str, limit: usize) -> bool {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut at = 0;
    while let Some(found) = bytes[at..].iter().position(|&b| b == b'<') {
        at += found;
        let rest = &bytes[at..];
        if rest.starts_with(b"<!--") {
            at += rest.windows(3).position(|w| w == b"-->").map_or(rest.len(), |end| end + 3);
        } else if rest.starts_with(b"<![CDATA[") {
            at += rest.windows(3).position(|w| w == b"]]>").map_or(rest.len(), |end| end + 3);
        } else if rest.starts_with(b"<?") || rest.starts_with(b"<!") {
            at += rest.iter().position(|&b| b == b'>').map_or(rest.len(), |end| end + 1);
        } else {
            let closing = rest.get(1) == Some(&b'/');
            let mut quote = 0u8;
            let mut end = rest.len();
            let mut self_closing = false;
            for (i, &b) in rest.iter().enumerate().skip(1) {
                if quote != 0 {
                    if b == quote {
                        quote = 0;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = b;
                } else if b == b'>' {
                    self_closing = rest[i - 1] == b'/';
                    end = i + 1;
                    break;
                }
            }
            if closing {
                depth = depth.saturating_sub(1);
            } else if !self_closing {
                depth += 1;
                if depth > limit {
                    return true;
                }
            }
            at += end;
        }
        if at >= bytes.len() {
            break;
        }
    }
    false
}

/// The XML of a part, with no DTD (an entity that expands is a bomb), a ceiling on its elements and on how deep they are nested.
pub(crate) fn parse<'a>(text: &'a str, name: &str) -> Result<Document<'a>, Refusal> {
    if nesting_over(text, MAX_XML_DEPTH) {
        return Err(Refusal::Unreadable(format!("{name}: the elements are nested more than {MAX_XML_DEPTH} deep")));
    }
    // No entity resolver (the default of roxmltree 0.21): an external entity is never fetched.
    let options = roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: MAX_NODES, ..roxmltree::ParsingOptions::default() };
    Document::parse_with_options(text, options).map_err(|e| Refusal::Unreadable(format!("{name}: {e}")))
}

/// The attribute `local` of `node` in the namespace `ns`.
pub(crate) fn attr<'a>(node: Node<'a, '_>, ns: &str, local: &str) -> Option<&'a str> {
    node.attribute((ns, local))
}

/// Whether `node` is the element `local` of the namespace `ns`.
pub(crate) fn is(node: Node<'_, '_>, ns: &str, local: &str) -> bool {
    node.is_element() && node.tag_name().name() == local && node.tag_name().namespace() == Some(ns)
}

/// The children of `node` that are elements.
pub(crate) fn elements<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(|n| n.is_element())
}

/// A length as EMU: `2.5cm`, `10mm`, `1in`, `12pt`, `96px`, `1pc`; `None` for a number with another unit or none.
#[must_use]
pub(crate) fn emu(value: &str) -> Option<i64> {
    let value = value.trim();
    let split = value.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+')).unwrap_or(value.len());
    let number: f64 = value[..split].parse().ok()?;
    let per_unit = match value[split..].trim() {
        "cm" => 360_000.0,
        "mm" => 36_000.0,
        "in" => 914_400.0,
        "pt" => 12_700.0,
        "px" => 9_525.0,
        "pc" => 152_400.0,
        _ => return None,
    };
    let emu = number * per_unit;
    (emu.is_finite() && emu.abs() < 1.0e12).then(|| emu.round() as i64)
}

/// A colour `#rrggbb`; `None` for `transparent` and anything else.
#[must_use]
pub(crate) fn color(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

/// What a style says about a stretch of text. A field that is `None` is not said, and the parent style's counts.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Props {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub color: Option<[u8; 3]>,
    pub highlight: Option<[u8; 3]>,
    pub family: Option<String>,
    /// Half points.
    pub half_points: Option<u16>,
    /// `Some(Align)` as the paragraph properties say it: 0 left, 1 centre, 2 right, 3 justify.
    pub align: Option<u8>,
    pub page_break: Option<bool>,
    /// A solid fill of a shape or a page, `Some(None)` for none.
    pub fill: Option<Option<[u8; 3]>>,
    /// The outline of a shape, `Some(None)` for none.
    pub stroke: Option<Option<[u8; 3]>>,
    pub stroke_width: Option<i64>,
    /// The text sits at the top (0), the middle (1) or the bottom (2) of its shape.
    pub valign: Option<u8>,
    pub hidden: Option<bool>,
}

impl Props {
    /// `self` with what `top` says laid over it.
    pub(crate) fn over(&mut self, top: &Props) {
        macro_rules! lay {
            ($($field:ident),*) => { $(if top.$field.is_some() { self.$field = top.$field.clone(); })* };
        }
        lay!(bold, italic, underline, strike, color, highlight, family, half_points, align, page_break, fill, stroke, stroke_width, valign, hidden);
    }

    fn read(node: Node<'_, '_>) -> Props {
        let mut p = Props::default();
        for child in elements(node) {
            if child.tag_name().namespace() != Some(NS_STYLE) {
                continue;
            }
            match child.tag_name().name() {
                "text-properties" => p.read_text(child),
                "paragraph-properties" => p.read_paragraph(child),
                "graphic-properties" => p.read_graphic(child),
                "drawing-page-properties" => p.read_page(child),
                _ => {}
            }
        }
        p
    }

    fn read_text(&mut self, n: Node<'_, '_>) {
        if let Some(w) = attr(n, NS_FO, "font-weight") {
            self.bold = Some(w == "bold" || w.parse::<u16>().is_ok_and(|n| n >= 600));
        }
        if let Some(s) = attr(n, NS_FO, "font-style") {
            self.italic = Some(s == "italic" || s == "oblique");
        }
        if let Some(u) = attr(n, NS_STYLE, "text-underline-style") {
            self.underline = Some(u != "none");
        }
        if let Some(s) = attr(n, NS_STYLE, "text-line-through-style") {
            self.strike = Some(s != "none");
        }
        if let Some(c) = attr(n, NS_FO, "color").and_then(color) {
            self.color = Some(c);
        }
        if let Some(c) = attr(n, NS_FO, "background-color").and_then(color) {
            self.highlight = Some(c);
        }
        if let Some(f) = attr(n, NS_STYLE, "font-name").or_else(|| attr(n, NS_FO, "font-family")) {
            let f = f.trim().trim_matches('\'').trim_matches('"').trim();
            if !f.is_empty() {
                self.family = Some(f.to_string());
            }
        }
        if let Some(size) = attr(n, NS_FO, "font-size").and_then(emu) {
            // EMU to half points: 12700 EMU are a point
            self.half_points = u16::try_from((size / 6_350).clamp(0, i64::from(u16::MAX))).ok().filter(|h| *h > 0);
        }
    }

    fn read_paragraph(&mut self, n: Node<'_, '_>) {
        if let Some(a) = attr(n, NS_FO, "text-align") {
            self.align = match a {
                "center" => Some(1),
                "end" | "right" => Some(2),
                "justify" => Some(3),
                "start" | "left" => Some(0),
                _ => None,
            };
        }
        if let Some(b) = attr(n, NS_FO, "break-before") {
            self.page_break = Some(b == "page");
        }
    }

    fn read_graphic(&mut self, n: Node<'_, '_>) {
        match attr(n, NS_DRAW, "fill") {
            Some("solid") => self.fill = Some(attr(n, NS_DRAW, "fill-color").and_then(color)),
            Some("none") => self.fill = Some(None),
            _ => {}
        }
        match attr(n, NS_DRAW, "stroke") {
            Some("solid" | "dash") => self.stroke = Some(Some(attr(n, NS_SVG, "stroke-color").and_then(color).unwrap_or([0, 0, 0]))),
            Some("none") => self.stroke = Some(None),
            _ => {}
        }
        if let Some(w) = attr(n, NS_SVG, "stroke-width").and_then(emu) {
            self.stroke_width = Some(w);
        }
        if let Some(v) = attr(n, NS_DRAW, "textarea-vertical-align") {
            self.valign = match v {
                "middle" => Some(1),
                "bottom" => Some(2),
                "top" => Some(0),
                _ => None,
            };
        }
    }

    fn read_page(&mut self, n: Node<'_, '_>) {
        if attr(n, NS_DRAW, "fill") == Some("solid") {
            if let Some(c) = attr(n, NS_DRAW, "fill-color").and_then(color) {
                self.fill = Some(Some(c));
            }
        }
        if let Some(v) = attr(n, NS_PRESENTATION, "visibility") {
            self.hidden = Some(v == "hidden");
        }
    }
}


/// The most pictures one file converts with, and the most bytes of them together.
const MAX_IMAGES: usize = 2_000;
const MAX_IMAGE_BYTES: u64 = 256 << 20;

/// The pictures of a document: each file is read once, and only a PNG, a JPEG or a GIF is taken.
pub(crate) struct Pictures<'a> {
    bytes: &'a [u8],
    limits: &'a Limits,
    pub images: Vec<Image>,
    of: HashMap<String, usize>,
    total: u64,
}

impl<'a> Pictures<'a> {
    pub(crate) fn new(bytes: &'a [u8], limits: &'a Limits) -> Self {
        Self { bytes, limits, images: Vec::new(), of: HashMap::new(), total: 0 }
    }

    /// The index of the picture the zip holds under the address `href` (`Pictures/1000.png`); `None` for an address outside the file, a
    /// picture of another kind (a drawing, a metafile), one that is over a limit, or one that is not there.
    pub(crate) fn get(&mut self, href: &str) -> Option<usize> {
        let href = href.trim_start_matches("./");
        if href.is_empty() || href.contains("://") || href.starts_with('/') || href.contains("..") {
            return None;
        }
        if let Some(index) = self.of.get(href) {
            return Some(*index);
        }
        if self.images.len() >= MAX_IMAGES {
            return None;
        }
        let data = package::read_part(self.bytes, href, self.limits.max_part_bytes)?;
        let (format, ..) = sniff_image(&data)?;
        self.total += data.len() as u64;
        if self.total > MAX_IMAGE_BYTES {
            return None;
        }
        self.images.push(Image { bytes: data, format });
        self.of.insert(href.to_string(), self.images.len() - 1);
        Some(self.images.len() - 1)
    }

    /// The size in pixels at 96 per inch of picture `index` shown at the lengths `width` and `height` (the picture's own size where a
    /// length is missing).
    pub(crate) fn size_px(&self, index: usize, width: Option<&str>, height: Option<&str>) -> Option<(u32, u32)> {
        let (_, own_w, own_h) = sniff_image(&self.images.get(index)?.bytes)?;
        let px = |length: Option<&str>, own: u32| length.and_then(emu).map_or(own, |e| u32::try_from(((e + 4_762) / 9_525).clamp(1, 20_000)).unwrap_or(own));
        Some((px(width, own_w), px(height, own_h)))
    }
}

/// One style of the document.
#[derive(Debug, Clone, Default)]
pub(crate) struct Style {
    display: String,
    parent: Option<String>,
    props: Props,
}

/// A level of a list style: a number or a bullet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ListLevel {
    pub level: u8,
    pub numbered: bool,
}

/// The named and the automatic styles of a document (`styles.xml` and `content.xml`), and its list styles.
#[derive(Debug, Default)]
pub(crate) struct Styles {
    by_name: HashMap<(String, String), Style>,
    defaults: HashMap<String, Props>,
    lists: HashMap<String, Vec<ListLevel>>,
}

impl Styles {
    /// The styles in the `office:styles` and `office:automatic-styles` of `documents`, the later ones over the earlier.
    pub(crate) fn read(documents: &[&Document<'_>]) -> Styles {
        let mut styles = Styles::default();
        for document in documents {
            for group in elements(document.root_element()) {
                if !(is(group, NS_OFFICE, "styles") || is(group, NS_OFFICE, "automatic-styles") || is(group, NS_OFFICE, "master-styles")) {
                    continue;
                }
                for node in elements(group) {
                    if is(node, NS_STYLE, "style") {
                        let (Some(name), family) = (attr(node, NS_STYLE, "name"), attr(node, NS_STYLE, "family").unwrap_or("")) else { continue };
                        let style = Style {
                            display: attr(node, NS_STYLE, "display-name").unwrap_or(name).to_string(),
                            parent: attr(node, NS_STYLE, "parent-style-name").map(str::to_string),
                            props: Props::read(node),
                        };
                        styles.by_name.insert((family.to_string(), name.to_string()), style);
                    } else if is(node, NS_STYLE, "default-style") {
                        if let Some(family) = attr(node, NS_STYLE, "family") {
                            styles.defaults.insert(family.to_string(), Props::read(node));
                        }
                    } else if is(node, NS_TEXT, "list-style") {
                        let Some(name) = attr(node, NS_STYLE, "name") else { continue };
                        let levels = elements(node)
                            .filter(|l| l.tag_name().namespace() == Some(NS_TEXT))
                            .filter_map(|l| {
                                let numbered = match l.tag_name().name() {
                                    "list-level-style-number" => true,
                                    "list-level-style-bullet" | "list-level-style-image" => false,
                                    _ => return None,
                                };
                                let level = attr(l, NS_TEXT, "level")?.parse::<u8>().ok()?;
                                Some(ListLevel { level, numbered })
                            })
                            .collect();
                        styles.lists.insert(name.to_string(), levels);
                    }
                }
            }
        }
        styles
    }

    /// The names of the style and of its parents, the style first (the display names, lower case, with spaces).
    pub(crate) fn chain(&self, family: &str, name: &str) -> Vec<(String, &Style)> {
        let mut out = Vec::new();
        let mut at = Some(name.to_string());
        while let Some(current) = at {
            if out.len() >= 24 {
                break;
            }
            let Some(style) = self.by_name.get(&(family.to_string(), current.clone())) else { break };
            out.push((style.display.replace("_20_", " ").to_ascii_lowercase(), style));
            at = style.parent.clone();
        }
        out
    }

    /// What the style `name` of `family` says, its parents' words under its own, over the document's default for the family.
    pub(crate) fn props(&self, family: &str, name: &str) -> Props {
        let mut props = self.defaults.get(family).cloned().unwrap_or_default();
        for (_, style) in self.chain(family, name).iter().rev() {
            props.over(&style.props);
        }
        props
    }

    /// Whether the style or one of its parents is called one of `names` (the display names, lower case).
    pub(crate) fn called(&self, family: &str, name: &str, names: &[&str]) -> bool {
        self.chain(family, name).iter().any(|(display, _)| names.contains(&display.as_str()))
    }

    /// The level `level` (counted from 0) of the list style `name`: numbered or a bullet. `None` when the style says nothing of it.
    pub(crate) fn list_level(&self, name: &str, level: usize) -> Option<ListLevel> {
        let levels = self.lists.get(name)?;
        let wanted = u8::try_from(level + 1).unwrap_or(u8::MAX);
        levels.iter().find(|l| l.level == wanted).copied()
    }
}

/// The package of the current kind that the OpenDocument file at `bytes` is converted to, and its family.
///
/// # Errors
/// A [`Refusal`] when a part is over a limit or the XML cannot be read.
pub fn convert(bytes: &[u8], kind: Kind, limits: &Limits) -> Result<Vec<u8>, Refusal> {
    match kind {
        Kind::Text => text::convert(bytes, limits),
        Kind::Presentation => slides::convert(bytes, limits),
    }
}

/// The title of the document: the `dc:title` of `meta.xml`.
pub(crate) fn title(bytes: &[u8], limits: &Limits) -> String {
    let Ok(Some(meta)) = part(bytes, "meta.xml", limits) else { return String::new() };
    let Ok(document) = parse(&meta, "meta.xml") else { return String::new() };
    document
        .descendants()
        .find(|n| is(*n, NS_DC, "title"))
        .and_then(|n| n.text())
        .map(|t| t.trim().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "odf_test.rs"]
mod odf_test;
