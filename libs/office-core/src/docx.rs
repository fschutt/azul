//! A Word document as the small model AzWriter edits, and the writer that makes the `.docx` file from it.
//!
//! The model mirrors what the editor's `RichTextDoc` holds: headings, paragraphs, runs with their formats, lists, check items, quotes,
//! code, rules, pictures, page breaks and tables of text. It holds nothing more. The app maps between the two in a few lines, and every
//! feature of the model has a place in the file. Word features the model has no place for are named by `crate::report`.
//!
//! The writer is ours. It writes a zip of a few small parts. The elements of each part stand in the order the schema asks for, because
//! Word is strict about it and LibreOffice is not. It writes styles for headings, quotes, code blocks and the table grid, and the
//! numbering for bullets, numbers and check items.

use std::fmt::Write as _;
use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

/// A Word document.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Document {
    /// The title (the file's property, not a block).
    pub title: String,
    /// The blocks, in order.
    pub blocks: Vec<Block>,
    /// The pictures the blocks refer to by index.
    pub images: Vec<Image>,
    /// Seconds since 1970-01-01 UTC the file is stamped with; 0 leaves the dates out.
    pub modified_unix: u64,
}

/// A picture's file as it is stored in the package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// The file's bytes (PNG, JPEG or GIF).
    pub bytes: Vec<u8>,
    /// Which of the three.
    pub format: ImageFormat,
}

/// The picture formats Word shows everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
}

impl ImageFormat {
    /// The part's extension.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Gif => "gif",
        }
    }

    /// The MIME type.
    #[must_use]
    pub const fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
        }
    }
}

/// The format and the size in pixels of a PNG, JPEG or GIF file; `None` for anything else or a file too short to say.
#[must_use]
pub fn sniff_image(bytes: &[u8]) -> Option<(ImageFormat, u32, u32)> {
    if bytes.len() >= 24 && bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
        return Some((ImageFormat::Png, w, h));
    }
    if bytes.len() >= 10 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        let w = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
        let h = u32::from(u16::from_le_bytes([bytes[8], bytes[9]]));
        return Some((ImageFormat::Gif, w, h));
    }
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2;
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = bytes[i + 1];
            if marker == 0xFF {
                i += 1;
                continue;
            }
            // a start-of-frame marker holds the size (C4, C8 and CC are no frames)
            if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                let h = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
                let w = u32::from(u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]));
                return Some((ImageFormat::Jpeg, w, h));
            }
            let len = usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]));
            i += 2 + len.max(2);
        }
    }
    None
}

/// Horizontal alignment of a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// One block of the body.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// What the block is.
    pub kind: Kind,
    /// Its text, in runs (empty for a rule, a picture, a page break and a table).
    pub runs: Vec<Run>,
    /// Alignment.
    pub align: Align,
    /// 0 is the writer's own text, 1 a quote, 2 a quote in a quote.
    pub quote_depth: u8,
}

impl Block {
    /// A block of `kind` with `runs`, left aligned, not quoted.
    #[must_use]
    pub fn new(kind: Kind, runs: Vec<Run>) -> Self {
        Self { kind, runs, align: Align::Left, quote_depth: 0 }
    }

    /// A paragraph of one plain run.
    #[must_use]
    pub fn paragraph(text: &str) -> Self {
        Self::new(Kind::Paragraph, vec![Run::plain(text)])
    }

    /// The block's text, runs joined.
    #[must_use]
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

/// What a block is.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Paragraph,
    /// A heading of level 1 to 6.
    Heading(u8),
    /// A bullet at an indent level (0 is the top).
    Bullet(u8),
    /// A numbered item at an indent level.
    Numbered(u8),
    /// A check item.
    Check { indent: u8, checked: bool },
    /// A code block (its runs hold the code, lines split by `\n`).
    Code,
    /// A horizontal rule.
    Rule,
    /// A picture: `index` into [`Document::images`], its alternative text and its size in pixels at 96 per inch.
    Image { index: usize, alt: String, width_px: u32, height_px: u32 },
    /// A picture by its name alone (`media/image2.png` of the file the document came from, or a path): whoever writes the file has its bytes
    /// or has not. Without them its words are written.
    Linked { src: String, alt: String },
    /// The next block starts a new page.
    PageBreak,
    /// A table of text.
    Table(Table),
}

/// A table of text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Table {
    /// The rows, each a list of cell texts.
    pub rows: Vec<Vec<String>>,
    /// The first row is the header row.
    pub header: bool,
}

/// A stretch of text with one set of formats.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// Inline code (a monospace look).
    pub code: bool,
    /// The run is (part of) a link to this address.
    pub link: Option<String>,
    /// A font family of its own.
    pub family: Option<String>,
    /// A size of its own in half points (22 is 11 pt); 0 is the document's.
    pub half_points: u16,
    /// A text colour of its own.
    pub color: Option<[u8; 3]>,
    /// A highlight behind the text.
    pub highlight: Option<[u8; 3]>,
}

impl Run {
    /// A run of `text` with no format.
    #[must_use]
    pub fn plain(text: &str) -> Self {
        Self { text: text.to_string(), ..Self::default() }
    }

    /// Whether `other` has the same formats (its text may differ): the two can be one run.
    #[must_use]
    pub fn same_look(&self, other: &Self) -> bool {
        self.bold == other.bold
            && self.italic == other.italic
            && self.underline == other.underline
            && self.strike == other.strike
            && self.code == other.code
            && self.link == other.link
            && self.family == other.family
            && self.half_points == other.half_points
            && self.color == other.color
            && self.highlight == other.highlight
    }
}

/// The page: A4 with one inch of margin, as the app prints it. Twips (a twentieth of a point).
const PAGE_W: u32 = 11_906;
const PAGE_H: u32 = 16_838;
const MARGIN: u32 = 1_440;
const TEXT_W: u32 = PAGE_W - 2 * MARGIN;
/// The widest a picture is placed: the text width in EMU (914 400 per inch, 1440 twips per inch).
const TEXT_W_EMU: u64 = (TEXT_W as u64) * 635;

const NS_W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// `text` as XML character data or attribute value: markup escaped, the characters XML 1.0 forbids dropped.
pub(crate) fn esc(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
}

fn hex(rgb: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

/// What the writer keeps while it walks the blocks: the relationships (links, pictures), the numbers, the picture ids.
#[derive(Default)]
struct Ctx {
    /// External targets of hyperlinks: relationship id `rId{10 + index}`.
    links: Vec<String>,
    /// `w:num` ids of the numbered lists, from 4 on (each restarts at 1).
    numbered_lists: u32,
    /// The picture ids in the drawing parts.
    drawings: u32,
}

impl Ctx {
    fn link_id(&mut self, url: &str) -> String {
        let at = self.links.iter().position(|l| l == url).unwrap_or_else(|| {
            self.links.push(url.to_string());
            self.links.len() - 1
        });
        format!("rId{}", 10 + at)
    }
}

fn run_xml(out: &mut String, run: &Run, ctx: &mut Ctx, force_bold: bool) {
    if run.text.is_empty() {
        return;
    }
    let link = run.link.as_deref().filter(|l| !l.is_empty()).map(|l| ctx.link_id(l));
    if let Some(id) = &link {
        let _ = write!(out, "<w:hyperlink r:id=\"{id}\" w:history=\"1\">");
    }
    out.push_str("<w:r>");
    // rPr in the schema's order: rStyle, rFonts, b, i, strike, color, sz, szCs, u, shd
    let bold = run.bold || force_bold;
    let styled = link.is_some() || run.code || run.family.is_some() || bold || run.italic || run.strike || run.color.is_some() || run.half_points > 0 || run.underline || run.highlight.is_some();
    if styled {
        out.push_str("<w:rPr>");
        if link.is_some() {
            out.push_str("<w:rStyle w:val=\"Hyperlink\"/>");
        } else if run.code {
            out.push_str("<w:rStyle w:val=\"CodeChar\"/>");
        }
        if let Some(family) = run.family.as_deref().filter(|f| !f.is_empty()) {
            let mut name = String::new();
            esc(family, &mut name);
            let _ = write!(out, "<w:rFonts w:ascii=\"{name}\" w:hAnsi=\"{name}\" w:cs=\"{name}\"/>");
        }
        if bold {
            out.push_str("<w:b/><w:bCs/>");
        }
        if run.italic {
            out.push_str("<w:i/><w:iCs/>");
        }
        if run.strike {
            out.push_str("<w:strike/>");
        }
        if let Some(c) = run.color {
            let _ = write!(out, "<w:color w:val=\"{}\"/>", hex(c));
        }
        if run.half_points > 0 {
            let _ = write!(out, "<w:sz w:val=\"{0}\"/><w:szCs w:val=\"{0}\"/>", run.half_points);
        }
        if run.underline && link.is_none() {
            out.push_str("<w:u w:val=\"single\"/>");
        }
        if let Some(c) = run.highlight {
            let _ = write!(out, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(c));
        }
        out.push_str("</w:rPr>");
    }
    // a line break and a tab are elements, not characters, in a run
    let mut first = true;
    for line in run.text.split('\n') {
        if !first {
            out.push_str("<w:br/>");
        }
        first = false;
        let mut tabs = line.split('\t');
        if let Some(head) = tabs.next() {
            text_xml(out, head);
        }
        for rest in tabs {
            out.push_str("<w:tab/>");
            text_xml(out, rest);
        }
    }
    out.push_str("</w:r>");
    if link.is_some() {
        out.push_str("</w:hyperlink>");
    }
}

fn text_xml(out: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    out.push_str("<w:t xml:space=\"preserve\">");
    esc(text.trim_end_matches('\r'), out);
    out.push_str("</w:t>");
}

/// What a paragraph's properties say, in the order the schema asks for.
#[derive(Default)]
struct Ppr<'a> {
    style: Option<&'a str>,
    keep_next: bool,
    num: Option<(u32, u8)>,
    rule: bool,
    left_twips: u32,
    jc: Option<&'a str>,
}

fn ppr_xml(out: &mut String, p: &Ppr<'_>) {
    if p.style.is_none() && !p.keep_next && p.num.is_none() && !p.rule && p.left_twips == 0 && p.jc.is_none() {
        return;
    }
    out.push_str("<w:pPr>");
    if let Some(style) = p.style {
        let _ = write!(out, "<w:pStyle w:val=\"{style}\"/>");
    }
    if p.keep_next {
        out.push_str("<w:keepNext/>");
    }
    if let Some((id, level)) = p.num {
        let _ = write!(out, "<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{id}\"/></w:numPr>");
    }
    if p.rule {
        out.push_str("<w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"808080\"/></w:pBdr>");
    }
    if p.left_twips > 0 {
        let _ = write!(out, "<w:ind w:left=\"{}\"/>", p.left_twips);
    }
    if let Some(jc) = p.jc {
        let _ = write!(out, "<w:jc w:val=\"{jc}\"/>");
    }
    out.push_str("</w:pPr>");
}

fn jc_of(align: Align) -> Option<&'static str> {
    match align {
        Align::Left => None,
        Align::Center => Some("center"),
        Align::Right => Some("right"),
        Align::Justify => Some("both"),
    }
}

fn paragraph_xml(out: &mut String, p: &Ppr<'_>, runs: &[Run], ctx: &mut Ctx, bold: bool) {
    out.push_str("<w:p>");
    ppr_xml(out, p);
    for run in runs {
        run_xml(out, run, ctx, bold);
    }
    out.push_str("</w:p>");
}

/// The size of a picture on the page in EMU: its pixels at 96 per inch, scaled down to the text width.
fn picture_emu(width_px: u32, height_px: u32) -> (u64, u64) {
    let w = u64::from(width_px.max(1)) * 9_525;
    let h = u64::from(height_px.max(1)) * 9_525;
    if w > TEXT_W_EMU {
        (TEXT_W_EMU, (h * TEXT_W_EMU / w).max(1))
    } else {
        (w, h)
    }
}

/// The `<w:drawing>` of a picture in the line: the relationship `rel` names its file, `id` is its number among the drawings.
pub(crate) fn drawing_xml(rel: &str, id: u32, alt: &str, width_px: u32, height_px: u32) -> String {
    let (cx, cy) = picture_emu(width_px, height_px);
    let mut descr = String::new();
    esc(alt, &mut descr);
    format!(
        "<w:drawing><wp:inline xmlns:wp=\"{NS_WP}\" distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{cx}\" cy=\"{cy}\"/>\
         <wp:docPr id=\"{id}\" name=\"Picture {id}\" descr=\"{descr}\"/>\
         <wp:cNvGraphicFramePr><a:graphicFrameLocks xmlns:a=\"{NS_A}\" noChangeAspect=\"1\"/></wp:cNvGraphicFramePr>\
         <a:graphic xmlns:a=\"{NS_A}\"><a:graphicData uri=\"{NS_PIC}\"><pic:pic xmlns:pic=\"{NS_PIC}\">\
         <pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"image{id}\" descr=\"{descr}\"/><pic:cNvPicPr/></pic:nvPicPr>\
         <pic:blipFill><a:blip xmlns:r=\"{NS_R}\" r:embed=\"{rel}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
         <pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr>\
         </pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>"
    )
}

fn picture_xml(out: &mut String, ctx: &mut Ctx, index: usize, alt: &str, width_px: u32, height_px: u32, jc: Option<&str>) {
    ctx.drawings += 1;
    out.push_str("<w:p>");
    ppr_xml(out, &Ppr { jc, ..Ppr::default() });
    let _ = write!(out, "<w:r>{}</w:r></w:p>", drawing_xml(&format!("rId{}", 100 + index), ctx.drawings, alt, width_px, height_px));
}

fn table_xml(out: &mut String, table: &Table, ctx: &mut Ctx) {
    let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let width = TEXT_W / u32::try_from(columns).unwrap_or(1).max(1);
    out.push_str("<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"0\" w:type=\"auto\"/><w:tblLook w:val=\"04A0\" w:firstRow=\"1\" w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" w:noHBand=\"0\" w:noVBand=\"1\"/></w:tblPr><w:tblGrid>");
    for _ in 0..columns {
        let _ = write!(out, "<w:gridCol w:w=\"{width}\"/>");
    }
    out.push_str("</w:tblGrid>");
    for (r, row) in table.rows.iter().enumerate() {
        out.push_str("<w:tr>");
        let head = table.header && r == 0;
        if head {
            out.push_str("<w:trPr><w:tblHeader/></w:trPr>");
        }
        for c in 0..columns {
            let cell = row.get(c).map_or("", String::as_str);
            let _ = write!(out, "<w:tc><w:tcPr><w:tcW w:w=\"{width}\" w:type=\"dxa\"/></w:tcPr>");
            let runs = [Run::plain(cell)];
            let shown: &[Run] = if cell.is_empty() { &[] } else { &runs };
            paragraph_xml(out, &Ppr::default(), shown, ctx, head);
            out.push_str("</w:tc>");
        }
        out.push_str("</w:tr>");
    }
    out.push_str("</w:tbl>");
}

fn document_xml(doc: &Document, ctx: &mut Ctx) -> String {
    let mut out = String::with_capacity(4096 + doc.blocks.len() * 200);
    out.push_str(XML_HEAD);
    let _ = write!(out, "<w:document xmlns:w=\"{NS_W}\" xmlns:r=\"{NS_R}\" xmlns:wp=\"{NS_WP}\" xmlns:a=\"{NS_A}\" xmlns:pic=\"{NS_PIC}\"><w:body>");
    // the numbered list the previous block belongs to: a new number list starts at a numbered item after a block that is no list item
    let mut in_list = false;
    let mut current_number_list = 0u32;
    let mut after_table = false;
    for block in &doc.blocks {
        let is_list = matches!(block.kind, Kind::Bullet(_) | Kind::Numbered(_) | Kind::Check { .. });
        if after_table && matches!(block.kind, Kind::Table(_)) {
            out.push_str("<w:p/>");
        }
        after_table = false;
        let quote_left = u32::from(block.quote_depth.min(8)) * 720;
        let jc = jc_of(block.align);
        match &block.kind {
            Kind::Paragraph => {
                let style = (block.quote_depth > 0).then_some("Quote");
                let p = Ppr { style, left_twips: if style.is_some() { quote_left } else { 0 }, jc, ..Ppr::default() };
                paragraph_xml(&mut out, &p, &block.runs, ctx, false);
            }
            Kind::Heading(level) => {
                let style = match (*level).clamp(1, 6) {
                    1 => "Heading1",
                    2 => "Heading2",
                    3 => "Heading3",
                    4 => "Heading4",
                    5 => "Heading5",
                    _ => "Heading6",
                };
                paragraph_xml(&mut out, &Ppr { style: Some(style), jc, ..Ppr::default() }, &block.runs, ctx, false);
            }
            Kind::Bullet(level) | Kind::Check { indent: level, .. } | Kind::Numbered(level) => {
                let level = (*level).min(8);
                let id = match &block.kind {
                    Kind::Bullet(_) => 1,
                    Kind::Check { checked: false, .. } => 2,
                    Kind::Check { checked: true, .. } => 3,
                    _ => {
                        if !in_list || current_number_list == 0 {
                            ctx.numbered_lists += 1;
                            current_number_list = 3 + ctx.numbered_lists;
                        }
                        current_number_list
                    }
                };
                let p = Ppr { style: Some("ListParagraph"), num: Some((id, level)), jc, ..Ppr::default() };
                paragraph_xml(&mut out, &p, &block.runs, ctx, false);
            }
            Kind::Code => {
                paragraph_xml(&mut out, &Ppr { style: Some("CodeBlock"), left_twips: quote_left, ..Ppr::default() }, &block.runs, ctx, false);
            }
            Kind::Rule => {
                out.push_str("<w:p>");
                ppr_xml(&mut out, &Ppr { rule: true, ..Ppr::default() });
                out.push_str("</w:p>");
            }
            Kind::Image { index, alt, width_px, height_px } => {
                if doc.images.get(*index).is_some() {
                    picture_xml(&mut out, ctx, *index, alt, *width_px, *height_px, jc);
                } else if !alt.is_empty() {
                    paragraph_xml(&mut out, &Ppr::default(), &[Run::plain(alt)], ctx, false);
                }
            }
            Kind::Linked { src, alt } => paragraph_xml(&mut out, &Ppr::default(), &[Run::plain(if alt.is_empty() { src } else { alt })], ctx, false),
            Kind::PageBreak => out.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>"),
            Kind::Table(table) => {
                table_xml(&mut out, table, ctx);
                after_table = true;
            }
        }
        if is_list {
            in_list = true;
        } else {
            in_list = false;
            current_number_list = 0;
        }
    }
    // a table cannot be the last thing in a body: Word wants a paragraph after it
    if after_table || doc.blocks.is_empty() {
        out.push_str("<w:p/>");
    }
    let _ = write!(
        out,
        "<w:sectPr><w:pgSz w:w=\"{PAGE_W}\" w:h=\"{PAGE_H}\"/><w:pgMar w:top=\"{MARGIN}\" w:right=\"{MARGIN}\" w:bottom=\"{MARGIN}\" w:left=\"{MARGIN}\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>"
    );
    out
}

fn styles_xml() -> String {
    let mut s = String::from(XML_HEAD);
    let _ = write!(s, "<w:styles xmlns:w=\"{NS_W}\">");
    s.push_str("<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"Calibri\" w:cs=\"Calibri\"/><w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/><w:lang w:val=\"en-US\" w:eastAsia=\"en-US\" w:bidi=\"ar-SA\"/></w:rPr></w:rPrDefault>");
    s.push_str("<w:pPrDefault><w:pPr><w:spacing w:after=\"120\" w:line=\"264\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>");
    s.push_str("<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>");
    s.push_str("<w:style w:type=\"character\" w:default=\"1\" w:styleId=\"DefaultParagraphFont\"><w:name w:val=\"Default Paragraph Font\"/><w:uiPriority w:val=\"1\"/><w:semiHidden/><w:unhideWhenUsed/></w:style>");
    s.push_str("<w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:uiPriority w:val=\"99\"/><w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>");
    s.push_str("<w:style w:type=\"numbering\" w:default=\"1\" w:styleId=\"NoList\"><w:name w:val=\"No List\"/><w:uiPriority w:val=\"99\"/><w:semiHidden/><w:unhideWhenUsed/></w:style>");
    // headings: half points 36, 30, 26, 24, 22, 22
    for (level, size) in [(1, 36), (2, 30), (3, 26), (4, 24), (5, 22), (6, 22)] {
        let _ = write!(
            s,
            "<w:style w:type=\"paragraph\" w:styleId=\"Heading{level}\"><w:name w:val=\"heading {level}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:uiPriority w:val=\"9\"/><w:qFormat/>\
             <w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"{before}\" w:after=\"80\"/><w:outlineLvl w:val=\"{outline}\"/></w:pPr>\
             <w:rPr><w:b/><w:bCs/><w:color w:val=\"262626\"/><w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/></w:rPr></w:style>",
            before = if level == 1 { 360 } else { 240 },
            outline = level - 1,
        );
    }
    s.push_str("<w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/><w:basedOn w:val=\"Normal\"/><w:uiPriority w:val=\"34\"/><w:qFormat/><w:pPr><w:spacing w:after=\"60\"/><w:contextualSpacing/></w:pPr></w:style>");
    s.push_str("<w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:uiPriority w:val=\"29\"/><w:qFormat/><w:pPr><w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"10\" w:color=\"A6A6A6\"/></w:pBdr><w:ind w:left=\"720\"/></w:pPr><w:rPr><w:i/><w:iCs/><w:color w:val=\"404040\"/></w:rPr></w:style>");
    s.push_str("<w:style w:type=\"paragraph\" w:styleId=\"CodeBlock\"><w:name w:val=\"Code Block\"/><w:basedOn w:val=\"Normal\"/><w:uiPriority w:val=\"99\"/><w:qFormat/><w:pPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F2F2F2\"/><w:spacing w:before=\"60\" w:after=\"120\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/></w:rPr></w:style>");
    s.push_str("<w:style w:type=\"character\" w:styleId=\"CodeChar\"><w:name w:val=\"Code Char\"/><w:basedOn w:val=\"DefaultParagraphFont\"/><w:uiPriority w:val=\"99\"/><w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F2F2F2\"/></w:rPr></w:style>");
    s.push_str("<w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:basedOn w:val=\"DefaultParagraphFont\"/><w:uiPriority w:val=\"99\"/><w:unhideWhenUsed/><w:rPr><w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/></w:rPr></w:style>");
    s.push_str("<w:style w:type=\"table\" w:styleId=\"TableGrid\"><w:name w:val=\"Table Grid\"/><w:basedOn w:val=\"TableNormal\"/><w:uiPriority w:val=\"39\"/><w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:tblPr><w:tblBorders>");
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        let _ = write!(s, "<w:{side} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"auto\"/>");
    }
    s.push_str("</w:tblBorders></w:tblPr></w:style></w:styles>");
    s
}

/// The style `id` of the files we write, as an element: for a file that has no such style.
pub(crate) fn own_style(id: &str) -> String {
    let all = styles_xml();
    let key = format!("w:styleId=\"{id}\"");
    let Some(at) = all.find(&key) else { return String::new() };
    let start = all[..at].rfind("<w:style ").unwrap_or(at);
    let end = all[at..].find("</w:style>").map_or(all.len(), |e| at + e + "</w:style>".len());
    all[start..end].to_string()
}

/// The list `number` of the files we write (0 bullets, 1 numbers, 2 open check boxes, 3 checked ones), as an `<w:abstractNum>`.
pub(crate) fn own_list(number: u32) -> String {
    let all = numbering_xml(0);
    let key = format!("<w:abstractNum w:abstractNumId=\"{number}\"");
    let Some(start) = all.find(&key) else { return String::new() };
    let end = all[start..].find("</w:abstractNum>").map_or(all.len(), |e| start + e + "</w:abstractNum>".len());
    all[start..end].to_string()
}

/// One abstract numbering with nine levels.
fn abstract_num(out: &mut String, id: u32, level_text: impl Fn(u32) -> (&'static str, String, Option<&'static str>)) {
    let _ = write!(out, "<w:abstractNum w:abstractNumId=\"{id}\"><w:multiLevelType w:val=\"hybridMultilevel\"/>");
    for level in 0..9u32 {
        let (format, text, font) = level_text(level);
        let _ = write!(
            out,
            "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{format}\"/><w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{left}\" w:hanging=\"360\"/></w:pPr>",
            left = 720 * (level + 1),
        );
        if let Some(font) = font {
            let _ = write!(out, "<w:rPr><w:rFonts w:ascii=\"{font}\" w:hAnsi=\"{font}\" w:hint=\"default\"/></w:rPr>");
        }
        out.push_str("</w:lvl>");
    }
    out.push_str("</w:abstractNum>");
}

fn numbering_xml(numbered_lists: u32) -> String {
    let mut s = String::from(XML_HEAD);
    let _ = write!(s, "<w:numbering xmlns:w=\"{NS_W}\">");
    // 0: bullets, 1: numbers, 2: open check box, 3: checked box
    abstract_num(&mut s, 0, |l| ("bullet", ["\u{2022}", "\u{25E6}", "\u{25AA}"][(l % 3) as usize].to_string(), Some("Calibri")));
    abstract_num(&mut s, 1, |l| {
        let format = ["decimal", "lowerLetter", "lowerRoman"][(l % 3) as usize];
        (format, format!("%{}.", l + 1), None)
    });
    abstract_num(&mut s, 2, |_| ("bullet", "\u{2610}".to_string(), Some("Segoe UI Symbol")));
    abstract_num(&mut s, 3, |_| ("bullet", "\u{2611}".to_string(), Some("Segoe UI Symbol")));
    for (num, abstract_id) in [(1, 0), (2, 2), (3, 3)] {
        let _ = write!(s, "<w:num w:numId=\"{num}\"><w:abstractNumId w:val=\"{abstract_id}\"/></w:num>");
    }
    for n in 1..=numbered_lists {
        let _ = write!(s, "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"1\"/>", 3 + n);
        for level in 0..9 {
            let _ = write!(s, "<w:lvlOverride w:ilvl=\"{level}\"><w:startOverride w:val=\"1\"/></w:lvlOverride>");
        }
        s.push_str("</w:num>");
    }
    s.push_str("</w:numbering>");
    s
}

fn settings_xml() -> String {
    format!("{XML_HEAD}<w:settings xmlns:w=\"{NS_W}\"><w:zoom w:percent=\"100\"/><w:defaultTabStop w:val=\"720\"/><w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>")
}

/// `YYYY-MM-DDTHH:MM:SSZ` of seconds since the epoch (the proleptic Gregorian calendar, days from civil).
pub(crate) fn w3cdtf(unix: u64) -> String {
    let days = i64::try_from(unix / 86_400).unwrap_or(0);
    let rest = unix % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

fn core_xml(doc: &Document) -> String {
    let mut s = String::from(XML_HEAD);
    s.push_str("<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:dcmitype=\"http://purl.org/dc/dcmitype/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">");
    s.push_str("<dc:title>");
    esc(&doc.title, &mut s);
    s.push_str("</dc:title><dc:creator>AzWriter</dc:creator>");
    if doc.modified_unix > 0 {
        let t = w3cdtf(doc.modified_unix);
        let _ = write!(s, "<dcterms:created xsi:type=\"dcterms:W3CDTF\">{t}</dcterms:created><dcterms:modified xsi:type=\"dcterms:W3CDTF\">{t}</dcterms:modified>");
    }
    s.push_str("</cp:coreProperties>");
    s
}

fn content_types_xml(formats: &[ImageFormat]) -> String {
    let mut s = String::from(XML_HEAD);
    s.push_str("<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>");
    for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Gif] {
        if formats.contains(&format) {
            let _ = write!(s, "<Default Extension=\"{}\" ContentType=\"{}\"/>", format.extension(), format.mime());
        }
    }
    s.push_str("<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>");
    s.push_str("<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>");
    s.push_str("<Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>");
    s.push_str("<Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/>");
    s.push_str("<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>");
    s.push_str("<Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/></Types>");
    s
}

/// The `.docx` file of `doc`.
///
/// # Errors
/// The zip writer's error text; writing into memory fails only when the document is beyond what a zip holds.
pub fn write(doc: &Document) -> Result<Vec<u8>, String> {
    let mut ctx = Ctx::default();
    let body = document_xml(doc, &mut ctx);
    let mut formats: Vec<ImageFormat> = Vec::new();
    for image in &doc.images {
        if !formats.contains(&image.format) {
            formats.push(image.format);
        }
    }
    let mut rels = String::from(XML_HEAD);
    rels.push_str("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    rels.push_str("<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>");
    rels.push_str("<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering\" Target=\"numbering.xml\"/>");
    rels.push_str("<Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings\" Target=\"settings.xml\"/>");
    for (i, url) in ctx.links.iter().enumerate() {
        let mut target = String::new();
        esc(url, &mut target);
        let _ = write!(rels, "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"{target}\" TargetMode=\"External\"/>", 10 + i);
    }
    for (i, image) in doc.images.iter().enumerate() {
        let _ = write!(rels, "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/image{}.{}\"/>", 100 + i, i + 1, image.format.extension());
    }
    rels.push_str("</Relationships>");
    let root_rels = format!(
        "{XML_HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
         <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
         <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
         <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/></Relationships>"
    );
    let app = format!("{XML_HEAD}<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Application>AzWriter</Application></Properties>");

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut put = |name: &str, bytes: &[u8]| -> Result<(), String> {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(name, options).map_err(|e| e.to_string())?;
        zip.write_all(bytes).map_err(|e| e.to_string())
    };
    put("[Content_Types].xml", content_types_xml(&formats).as_bytes())?;
    put("_rels/.rels", root_rels.as_bytes())?;
    put("docProps/core.xml", core_xml(doc).as_bytes())?;
    put("docProps/app.xml", app.as_bytes())?;
    put("word/document.xml", body.as_bytes())?;
    put("word/_rels/document.xml.rels", rels.as_bytes())?;
    put("word/styles.xml", styles_xml().as_bytes())?;
    put("word/numbering.xml", numbering_xml(ctx.numbered_lists).as_bytes())?;
    put("word/settings.xml", settings_xml().as_bytes())?;
    for (i, image) in doc.images.iter().enumerate() {
        put(&format!("word/media/image{}.{}", i + 1, image.format.extension()), &image.bytes)?;
    }
    let cursor = zip.finish().map_err(|e| e.to_string())?;
    Ok(cursor.into_inner())
}

#[cfg(test)]
#[path = "docx_test.rs"]
mod docx_test;
