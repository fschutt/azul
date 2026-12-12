//! A PowerPoint deck as the small model AzShow edits, and the writer that makes the `.pptx` file from it.
//!
//! The model is what a slide of AzShow holds. Shapes have a place on the slide: text boxes and placeholders, geometric shapes with text
//! inside, pictures, tables of text and groups. A slide also has speaker notes, a background color and a hidden flag. Places are in EMU,
//! as in the file: 914,400 to the inch and 12,700 to the point. The app maps them to its own slide units.
//!
//! The writer is ours. It writes one master, one layout and one theme that every slide uses, the slides with every shape at an explicit
//! position, and the notes pages.

use std::fmt::Write as _;
use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use crate::docx::{Image, ImageFormat};

/// EMU of a 16:9 slide (13.333 x 7.5 inches), PowerPoint's wide size.
pub const WIDE: (i64, i64) = (12_192_000, 6_858_000);
/// EMU of a 4:3 slide (10 x 7.5 inches).
pub const STANDARD: (i64, i64) = (9_144_000, 6_858_000);

/// A deck.
#[derive(Debug, Clone, PartialEq)]
pub struct Deck {
    pub title: String,
    /// The slide size in EMU.
    pub width: i64,
    pub height: i64,
    pub slides: Vec<Slide>,
    /// The pictures the shapes name by index.
    pub images: Vec<Image>,
    /// Seconds since 1970-01-01 UTC the file is stamped with; 0 leaves the dates out.
    pub modified_unix: u64,
}

impl Default for Deck {
    fn default() -> Self {
        Self { title: String::new(), width: WIDE.0, height: WIDE.1, slides: Vec::new(), images: Vec::new(), modified_unix: 0 }
    }
}

/// One slide.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Slide {
    /// The shapes in z-order, the first at the back.
    pub shapes: Vec<Shape>,
    /// The speaker notes, paragraphs split by `\n`.
    pub notes: String,
    /// A solid background colour of its own.
    pub background: Option<[u8; 3]>,
    /// The slide is skipped by the show.
    pub hidden: bool,
    /// How the show enters the slide.
    pub transition: Option<Transition>,
}

/// The transitions both PowerPoint and AzShow have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionKind {
    Fade,
    Push,
    Wipe,
}

/// How the show enters a slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transition {
    pub kind: TransitionKind,
    pub duration_ms: u32,
}

impl Transition {
    /// The `<p:transition>` element: the file knows three speeds, fast up to half a second, medium up to nine tenths.
    fn xml(self) -> String {
        let speed = match self.duration_ms {
            0..=500 => "fast",
            501..=900 => "med",
            _ => "slow",
        };
        let kind = match self.kind {
            TransitionKind::Fade => "<p:fade/>",
            TransitionKind::Push => "<p:push dir=\"l\"/>",
            TransitionKind::Wipe => "<p:wipe dir=\"l\"/>",
        };
        format!("<p:transition spd=\"{speed}\">{kind}</p:transition>")
    }
}

/// The transition a slide's XML names (`<p:fade/>`, `<p:push`, `<p:wipe`), `None` for no transition or one AzShow has no look for.
#[must_use]
pub fn transition_in(slide_xml: &[u8]) -> Option<Transition> {
    use crate::package::count_marker;
    if count_marker(slide_xml, b"<p:transition") == 0 {
        return None;
    }
    let duration_ms = if count_marker(slide_xml, b"spd=\"slow\"") > 0 {
        1_000
    } else if count_marker(slide_xml, b"spd=\"med\"") > 0 {
        750
    } else {
        500
    };
    let kind = if count_marker(slide_xml, b"<p:fade") > 0 {
        TransitionKind::Fade
    } else if count_marker(slide_xml, b"<p:push") > 0 {
        TransitionKind::Push
    } else if count_marker(slide_xml, b"<p:wipe") > 0 {
        TransitionKind::Wipe
    } else {
        return None;
    };
    Some(Transition { kind, duration_ms })
}

/// What a text placeholder is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Title,
    Subtitle,
    Body,
}

/// One thing on a slide.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// Left, top, width and height in EMU.
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    /// Clockwise degrees about the centre.
    pub rotation: f32,
    pub kind: ShapeKind,
    /// The shape is a placeholder of this role.
    pub role: Option<Role>,
}

impl Shape {
    /// A shape of `kind` at the given place, not rotated, no placeholder.
    #[must_use]
    pub const fn new(x: i64, y: i64, w: i64, h: i64, kind: ShapeKind) -> Self {
        Self { x, y, w, h, rotation: 0.0, kind, role: None }
    }
}

/// A geometry the file names by a preset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preset {
    Rect,
    RoundRect,
    Ellipse,
    Triangle,
    Line,
    /// A block arrow pointing right.
    Arrow,
    Diamond,
    Chevron,
    /// A line with an arrowhead at its end.
    LineArrow,
    /// Any other preset of the file, by its name (a reader keeps it; the writer draws it as is).
    Other(String),
}

impl Preset {
    /// The `prst` name in the file.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Rect => "rect",
            Self::RoundRect => "roundRect",
            Self::Ellipse => "ellipse",
            Self::Triangle => "triangle",
            Self::Line | Self::LineArrow => "line",
            Self::Arrow => "rightArrow",
            Self::Diamond => "diamond",
            Self::Chevron => "chevron",
            Self::Other(name) => name,
        }
    }
}

/// What a shape is.
#[derive(Debug, Clone, PartialEq)]
pub enum ShapeKind {
    /// A text box or a text placeholder.
    Text(TextBody),
    /// A geometry with an optional fill, an outline and text inside.
    Geometry { preset: Preset, fill: Option<[u8; 3]>, stroke: Option<[u8; 3]>, stroke_emu: i64, text: TextBody },
    /// A picture: `image` is an index into [`Deck::images`].
    Picture { image: usize, alt: String },
    /// A table of text; the first row is the header when `header`.
    Table { rows: Vec<Vec<String>>, header: bool },
    /// Shapes that move together; their places are on the slide, not inside the group.
    Group(Vec<Shape>),
}

/// Vertical anchor of text in its shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// Horizontal alignment of a paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// The text of a shape.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextBody {
    pub paragraphs: Vec<Paragraph>,
    pub valign: VAlign,
}

impl TextBody {
    /// The text, paragraphs joined by `\n`.
    #[must_use]
    pub fn text(&self) -> String {
        self.paragraphs.iter().map(Paragraph::text).collect::<Vec<_>>().join("\n")
    }
}

/// A paragraph: runs, an alignment, and a bullet at a level.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Paragraph {
    pub runs: Vec<Run>,
    pub align: Align,
    pub bullet: bool,
    pub level: u8,
}

impl Paragraph {
    /// A paragraph of one plain run.
    #[must_use]
    pub fn plain(text: &str) -> Self {
        Self { runs: if text.is_empty() { Vec::new() } else { vec![Run::plain(text)] }, ..Self::default() }
    }

    /// The paragraph's text.
    #[must_use]
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

/// A run of text in one format.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// The size in hundredths of a point (1800 is 18 pt); 0 is the deck's.
    pub size: u32,
    pub color: Option<[u8; 3]>,
    pub font: Option<String>,
}

impl Run {
    /// A run of `text` with no format.
    #[must_use]
    pub fn plain(text: &str) -> Self {
        Self { text: text.to_string(), ..Self::default() }
    }
}

const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn esc(text: &str, out: &mut String) {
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

fn solid(out: &mut String, rgb: [u8; 3]) {
    let _ = write!(out, "<a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>", hex(rgb));
}

/// What the slide writer keeps while it walks the shapes.
struct SlideCtx<'a> {
    /// The next shape id (1 is the slide's own group).
    next_id: u32,
    /// `(rId, image index)` of the pictures this slide uses.
    pictures: Vec<(String, usize)>,
    images: &'a [Image],
}

impl SlideCtx<'_> {
    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    /// The relationship id of picture `index` on this slide.
    fn picture(&mut self, index: usize) -> String {
        if let Some((id, _)) = self.pictures.iter().find(|(_, i)| *i == index) {
            return id.clone();
        }
        let id = format!("rId{}", 10 + self.pictures.len());
        self.pictures.push((id.clone(), index));
        id
    }
}

fn xfrm(out: &mut String, s: &Shape, tag: &str) {
    let rot = (f64::from(s.rotation).rem_euclid(360.0) * 60_000.0).round() as i64;
    if rot == 0 {
        let _ = write!(out, "<{tag}><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></{tag}>", s.x, s.y, s.w.max(0), s.h.max(0));
    } else {
        let _ = write!(out, "<{tag} rot=\"{rot}\"><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></{tag}>", s.x, s.y, s.w.max(0), s.h.max(0));
    }
}

fn run_xml(out: &mut String, run: &Run) {
    if run.text.is_empty() {
        return;
    }
    out.push_str("<a:r><a:rPr lang=\"en-US\"");
    if run.size > 0 {
        let _ = write!(out, " sz=\"{}\"", run.size.min(400_000));
    }
    if run.bold {
        out.push_str(" b=\"1\"");
    }
    if run.italic {
        out.push_str(" i=\"1\"");
    }
    if run.underline {
        out.push_str(" u=\"sng\"");
    }
    if run.strike {
        out.push_str(" strike=\"sngStrike\"");
    }
    out.push_str(" dirty=\"0\"");
    if run.color.is_none() && run.font.is_none() {
        out.push_str("/>");
    } else {
        out.push('>');
        if let Some(c) = run.color {
            solid(out, c);
        }
        if let Some(font) = run.font.as_deref().filter(|f| !f.is_empty()) {
            out.push_str("<a:latin typeface=\"");
            esc(font, out);
            out.push_str("\"/>");
        }
        out.push_str("</a:rPr>");
    }
    out.push_str("<a:t>");
    esc(&run.text, out);
    out.push_str("</a:t></a:r>");
}

fn text_body_xml(out: &mut String, tag: &str, body: &TextBody) {
    let anchor = match body.valign {
        VAlign::Top => "t",
        VAlign::Middle => "ctr",
        VAlign::Bottom => "b",
    };
    let _ = write!(out, "<{tag}><a:bodyPr wrap=\"square\" rtlCol=\"0\" anchor=\"{anchor}\"><a:normAutofit/></a:bodyPr><a:lstStyle/>");
    if body.paragraphs.is_empty() {
        out.push_str("<a:p><a:endParaRPr lang=\"en-US\"/></a:p>");
    }
    for p in &body.paragraphs {
        out.push_str("<a:p>");
        let algn = match p.align {
            Align::Left => "l",
            Align::Center => "ctr",
            Align::Right => "r",
            Align::Justify => "just",
        };
        let level = p.level.min(8);
        // a bullet hangs: the text starts a quarter inch in from the bullet, and each level is a half inch further
        let mar = 342_900 + 342_900 * i64::from(level);
        if p.bullet {
            let _ = write!(out, "<a:pPr marL=\"{mar}\" indent=\"-342900\" algn=\"{algn}\"");
            if level > 0 {
                let _ = write!(out, " lvl=\"{level}\"");
            }
            out.push_str("><a:buFont typeface=\"Arial\"/><a:buChar char=\"&#8226;\"/></a:pPr>");
        } else {
            let _ = write!(out, "<a:pPr marL=\"0\" indent=\"0\" algn=\"{algn}\"><a:buNone/></a:pPr>");
        }
        for run in &p.runs {
            run_xml(out, run);
        }
        out.push_str("<a:endParaRPr lang=\"en-US\" dirty=\"0\"/></a:p>");
    }
    let _ = write!(out, "</{tag}>");
}

fn shape_xml(out: &mut String, s: &Shape, ctx: &mut SlideCtx<'_>) {
    let id = ctx.id();
    match &s.kind {
        ShapeKind::Text(body) => {
            let placeholder = match s.role {
                Some(Role::Title) => "<p:ph type=\"title\"/>",
                Some(Role::Subtitle) => "<p:ph type=\"subTitle\" idx=\"1\"/>",
                Some(Role::Body) => "<p:ph idx=\"1\"/>",
                None => "",
            };
            let box_attr = if s.role.is_some() { "" } else { " txBox=\"1\"" };
            let _ = write!(out, "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Text {id}\"/><p:cNvSpPr{box_attr}/><p:nvPr>{placeholder}</p:nvPr></p:nvSpPr><p:spPr>");
            xfrm(out, s, "a:xfrm");
            out.push_str("<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></p:spPr>");
            text_body_xml(out, "p:txBody", body);
            out.push_str("</p:sp>");
        }
        ShapeKind::Geometry { preset, fill, stroke, stroke_emu, text } => {
            let is_line = matches!(preset, Preset::Line | Preset::LineArrow);
            let _ = write!(out, "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Shape {id}\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>");
            xfrm(out, s, "a:xfrm");
            let mut name = String::new();
            esc(preset.name(), &mut name);
            let _ = write!(out, "<a:prstGeom prst=\"{name}\"><a:avLst/></a:prstGeom>");
            match fill.filter(|_| !is_line) {
                Some(c) => solid(out, c),
                None => out.push_str("<a:noFill/>"),
            }
            match stroke {
                Some(c) => {
                    let _ = write!(out, "<a:ln w=\"{}\">", (*stroke_emu).clamp(0, 2_000_000).max(if is_line { 12_700 } else { 0 }));
                    solid(out, *c);
                    if matches!(preset, Preset::LineArrow) {
                        out.push_str("<a:tailEnd type=\"triangle\"/>");
                    }
                    out.push_str("</a:ln>");
                }
                None => out.push_str("<a:ln><a:noFill/></a:ln>"),
            }
            out.push_str("</p:spPr>");
            text_body_xml(out, "p:txBody", text);
            out.push_str("</p:sp>");
        }
        ShapeKind::Picture { image, alt } => {
            if ctx.images.get(*image).is_none() {
                return;
            }
            let rid = ctx.picture(*image);
            let mut descr = String::new();
            esc(alt, &mut descr);
            let _ = write!(
                out,
                "<p:pic><p:nvPicPr><p:cNvPr id=\"{id}\" name=\"Picture {id}\" descr=\"{descr}\"/><p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr>\
                 <p:blipFill><a:blip r:embed=\"{rid}\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>"
            );
            xfrm(out, s, "a:xfrm");
            out.push_str("<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic>");
        }
        ShapeKind::Table { rows, header } => {
            let columns = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
            let nrows = rows.len().max(1);
            let col_w = s.w.max(1) / i64::try_from(columns).unwrap_or(1);
            let row_h = (s.h.max(1) / i64::try_from(nrows).unwrap_or(1)).max(100_000);
            let _ = write!(out, "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"{id}\" name=\"Table {id}\"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp=\"1\"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>");
            xfrm(out, s, "p:xfrm");
            let _ = write!(out, "<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr{}/><a:tblGrid>", if *header { " firstRow=\"1\"" } else { "" });
            for _ in 0..columns {
                let _ = write!(out, "<a:gridCol w=\"{col_w}\"/>");
            }
            out.push_str("</a:tblGrid>");
            for (r, row) in rows.iter().enumerate() {
                let _ = write!(out, "<a:tr h=\"{row_h}\">");
                for c in 0..columns {
                    let cell = row.get(c).map_or("", String::as_str);
                    let head = *header && r == 0;
                    out.push_str("<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p>");
                    if !cell.is_empty() {
                        run_xml(out, &Run { text: cell.to_string(), bold: head, size: 1800, ..Run::default() });
                    }
                    out.push_str("<a:endParaRPr lang=\"en-US\" sz=\"1800\" dirty=\"0\"/></a:p></a:txBody><a:tcPr>");
                    for side in ["lnL", "lnR", "lnT", "lnB"] {
                        let _ = write!(out, "<a:{side} w=\"9525\"><a:solidFill><a:srgbClr val=\"808080\"/></a:solidFill></a:{side}>");
                    }
                    if head {
                        solid(out, [0xE7, 0xE6, 0xE6]);
                    }
                    out.push_str("</a:tcPr></a:tc>");
                }
                out.push_str("</a:tr>");
            }
            out.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
        }
        ShapeKind::Group(children) => {
            let _ = write!(out, "<p:grpSp><p:nvGrpSpPr><p:cNvPr id=\"{id}\" name=\"Group {id}\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/><a:chOff x=\"{x}\" y=\"{y}\"/><a:chExt cx=\"{w}\" cy=\"{h}\"/></a:xfrm></p:grpSpPr>", x = s.x, y = s.y, w = s.w.max(0), h = s.h.max(0));
            for child in children {
                shape_xml(out, child, ctx);
            }
            out.push_str("</p:grpSp>");
        }
    }
}

const GROUP_HEAD: &str = "<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>";

/// The slide part and the pictures it names (relationship id, image index).
fn slide_xml(slide: &Slide, images: &[Image]) -> (String, Vec<(String, usize)>) {
    let mut ctx = SlideCtx { next_id: 1, pictures: Vec::new(), images };
    let mut out = String::from(XML_HEAD);
    let show = if slide.hidden { " show=\"0\"" } else { "" };
    let _ = write!(out, "<p:sld xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\"{show}><p:cSld>");
    if let Some(c) = slide.background {
        out.push_str("<p:bg><p:bgPr>");
        solid(&mut out, c);
        out.push_str("<a:effectLst/></p:bgPr></p:bg>");
    }
    let _ = write!(out, "<p:spTree>{GROUP_HEAD}");
    for shape in &slide.shapes {
        shape_xml(&mut out, shape, &mut ctx);
    }
    out.push_str("</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>");
    if let Some(t) = slide.transition {
        out.push_str(&t.xml());
    }
    out.push_str("</p:sld>");
    (out, ctx.pictures)
}

fn notes_xml(notes: &str) -> String {
    let mut out = String::from(XML_HEAD);
    let _ = write!(
        out,
        "<p:notes xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\"><p:cSld><p:spTree>{GROUP_HEAD}\
         <p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide Image Placeholder 1\"/><p:cNvSpPr><a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"sldImg\"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp>\
         <p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes Placeholder 2\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>"
    );
    for line in notes.split('\n') {
        out.push_str("<a:p>");
        if !line.is_empty() {
            out.push_str("<a:r><a:rPr lang=\"en-US\" dirty=\"0\"/><a:t>");
            esc(line.trim_end_matches('\r'), &mut out);
            out.push_str("</a:t></a:r>");
        }
        out.push_str("</a:p>");
    }
    out.push_str("</p:txBody></p:sp></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>");
    out
}

fn theme_xml(name: &str) -> String {
    let mut s = String::from(XML_HEAD);
    let _ = write!(s, "<a:theme xmlns:a=\"{NS_A}\" name=\"{name}\"><a:themeElements><a:clrScheme name=\"{name}\">");
    s.push_str("<a:dk1><a:sysClr val=\"windowText\" lastClr=\"000000\"/></a:dk1><a:lt1><a:sysClr val=\"window\" lastClr=\"FFFFFF\"/></a:lt1>");
    for (tag, rgb) in [
        ("dk2", "44546A"), ("lt2", "E7E6E6"), ("accent1", "4472C4"), ("accent2", "ED7D31"), ("accent3", "A5A5A5"),
        ("accent4", "FFC000"), ("accent5", "5B9BD5"), ("accent6", "70AD47"), ("hlink", "0563C1"), ("folHlink", "954F72"),
    ] {
        let _ = write!(s, "<a:{tag}><a:srgbClr val=\"{rgb}\"/></a:{tag}>");
    }
    s.push_str("</a:clrScheme><a:fontScheme name=\"");
    s.push_str(name);
    s.push_str("\"><a:majorFont><a:latin typeface=\"Calibri Light\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:majorFont><a:minorFont><a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:minorFont></a:fontScheme><a:fmtScheme name=\"");
    s.push_str(name);
    s.push_str("\"><a:fillStyleLst>");
    for _ in 0..3 {
        s.push_str("<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>");
    }
    s.push_str("</a:fillStyleLst><a:lnStyleLst>");
    for w in [6_350, 12_700, 19_050] {
        let _ = write!(s, "<a:ln w=\"{w}\" cap=\"flat\" cmpd=\"sng\" algn=\"ctr\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:prstDash val=\"solid\"/></a:ln>");
    }
    s.push_str("</a:lnStyleLst><a:effectStyleLst>");
    for _ in 0..3 {
        s.push_str("<a:effectStyle><a:effectLst/></a:effectStyle>");
    }
    s.push_str("</a:effectStyleLst><a:bgFillStyleLst>");
    for _ in 0..3 {
        s.push_str("<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>");
    }
    s.push_str("</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>");
    s
}

fn placeholder_sp(id: u32, name: &str, ph: &str, (x, y, w, h): (i64, i64, i64, i64), prompt: &str) -> String {
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr>{ph}</p:nvPr></p:nvSpPr>\
         <p:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr>\
         <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\"/><a:t>{prompt}</a:t></a:r></a:p></p:txBody></p:sp>"
    )
}

fn master_xml(width: i64, height: i64) -> String {
    let mut s = String::from(XML_HEAD);
    let margin = width / 20;
    let _ = write!(s, "<p:sldMaster xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\"><p:cSld><p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg><p:spTree>{GROUP_HEAD}");
    s.push_str(&placeholder_sp(2, "Title Placeholder 1", "<p:ph type=\"title\"/>", (margin, height / 14, width - 2 * margin, height / 5), "Click to edit the title"));
    s.push_str(&placeholder_sp(3, "Text Placeholder 2", "<p:ph type=\"body\" idx=\"1\"/>", (margin, height / 4, width - 2 * margin, height * 3 / 5), "Click to edit the text"));
    s.push_str("</p:spTree></p:cSld><p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>");
    s.push_str("<p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst><p:txStyles>");
    s.push_str("<p:titleStyle><a:lvl1pPr algn=\"l\" defTabSz=\"914400\" rtl=\"0\" eaLnBrk=\"1\" latinLnBrk=\"0\" hangingPunct=\"1\"><a:lnSpc><a:spcPct val=\"90000\"/></a:lnSpc><a:spcBef><a:spcPct val=\"0\"/></a:spcBef><a:buNone/><a:defRPr sz=\"4400\" kern=\"1200\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mj-lt\"/><a:ea typeface=\"+mj-ea\"/><a:cs typeface=\"+mj-cs\"/></a:defRPr></a:lvl1pPr></p:titleStyle>");
    s.push_str("<p:bodyStyle>");
    for level in 1..=9 {
        let mar = 228_600 + 457_200 * (level - 1);
        let _ = write!(s, "<a:lvl{level}pPr marL=\"{mar}\" indent=\"-228600\" algn=\"l\" defTabSz=\"914400\" rtl=\"0\" eaLnBrk=\"1\" latinLnBrk=\"0\" hangingPunct=\"1\"><a:lnSpc><a:spcPct val=\"90000\"/></a:lnSpc><a:spcBef><a:spcPts val=\"1000\"/></a:spcBef><a:buFont typeface=\"Arial\"/><a:buChar char=\"&#8226;\"/><a:defRPr sz=\"{sz}\" kern=\"1200\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mn-lt\"/><a:ea typeface=\"+mn-ea\"/><a:cs typeface=\"+mn-cs\"/></a:defRPr></a:lvl{level}pPr>", sz = if level <= 2 { 2800 } else { 2400 });
    }
    s.push_str("</p:bodyStyle><p:otherStyle><a:defPPr><a:defRPr lang=\"en-US\"/></a:defPPr>");
    for level in 1..=9 {
        let mar = 457_200 * (level - 1);
        let _ = write!(s, "<a:lvl{level}pPr marL=\"{mar}\" algn=\"l\" defTabSz=\"914400\" rtl=\"0\" eaLnBrk=\"1\" latinLnBrk=\"0\" hangingPunct=\"1\"><a:defRPr sz=\"1800\" kern=\"1200\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mn-lt\"/><a:ea typeface=\"+mn-ea\"/><a:cs typeface=\"+mn-cs\"/></a:defRPr></a:lvl{level}pPr>");
    }
    s.push_str("</p:otherStyle></p:txStyles></p:sldMaster>");
    s
}

fn layout_xml() -> String {
    let mut s = String::from(XML_HEAD);
    let _ = write!(s, "<p:sldLayout xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\" type=\"obj\" preserve=\"1\"><p:cSld name=\"Title and Content\"><p:spTree>{GROUP_HEAD}");
    s.push_str("<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Title 1\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"title\"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\"/><a:t>Click to edit the title</a:t></a:r></a:p></p:txBody></p:sp>");
    s.push_str("<p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Content Placeholder 2\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr lvl=\"0\"/><a:r><a:rPr lang=\"en-US\"/><a:t>Click to edit the text</a:t></a:r></a:p></p:txBody></p:sp>");
    s.push_str("</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>");
    s
}

fn notes_master_xml() -> String {
    let mut s = String::from(XML_HEAD);
    let _ = write!(s, "<p:notesMaster xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\"><p:cSld><p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg><p:spTree>{GROUP_HEAD}");
    s.push_str("<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide Image Placeholder 1\"/><p:cNvSpPr><a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"sldImg\" idx=\"2\"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"685800\" y=\"1143000\"/><a:ext cx=\"5486400\" cy=\"3086100\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/><a:ln w=\"12700\"><a:solidFill><a:prstClr val=\"black\"/></a:solidFill></a:ln></p:spPr></p:sp>");
    s.push_str("<p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes Placeholder 2\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"body\" sz=\"quarter\" idx=\"3\"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"685800\" y=\"4400550\"/><a:ext cx=\"5486400\" cy=\"3600450\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr vert=\"horz\" lIns=\"91440\" tIns=\"45720\" rIns=\"91440\" bIns=\"45720\" rtlCol=\"0\"/><a:lstStyle/><a:p><a:pPr lvl=\"0\"/><a:r><a:rPr lang=\"en-US\"/><a:t>Click to edit the notes</a:t></a:r></a:p></p:txBody></p:sp>");
    s.push_str("</p:spTree></p:cSld><p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>");
    s.push_str("<p:notesStyle><a:lvl1pPr marL=\"0\" algn=\"l\" defTabSz=\"914400\" rtl=\"0\" eaLnBrk=\"1\" latinLnBrk=\"0\" hangingPunct=\"1\"><a:defRPr sz=\"1200\" kern=\"1200\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mn-lt\"/><a:ea typeface=\"+mn-ea\"/><a:cs typeface=\"+mn-cs\"/></a:defRPr></a:lvl1pPr></p:notesStyle></p:notesMaster>");
    s
}

fn rels(items: &[(String, &str, String)]) -> String {
    let mut s = String::from(XML_HEAD);
    s.push_str("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    for (id, kind, target) in items {
        let mut t = String::new();
        esc(target, &mut t);
        let _ = write!(s, "<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{t}\"/>");
    }
    s.push_str("</Relationships>");
    s
}

fn content_types_xml(deck: &Deck, notes: &[usize]) -> String {
    let mut s = String::from(XML_HEAD);
    s.push_str("<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>");
    let mut formats: Vec<ImageFormat> = Vec::new();
    for image in &deck.images {
        if !formats.contains(&image.format) {
            formats.push(image.format);
        }
    }
    for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Gif] {
        if formats.contains(&format) {
            let _ = write!(s, "<Default Extension=\"{}\" ContentType=\"{}\"/>", format.extension(), format.mime());
        }
    }
    let ov = |s: &mut String, part: &str, kind: &str| {
        let _ = write!(s, "<Override PartName=\"{part}\" ContentType=\"application/vnd.openxmlformats-officedocument.{kind}+xml\"/>");
    };
    ov(&mut s, "/ppt/presentation.xml", "presentationml.presentation.main");
    ov(&mut s, "/ppt/slideMasters/slideMaster1.xml", "presentationml.slideMaster");
    ov(&mut s, "/ppt/slideLayouts/slideLayout1.xml", "presentationml.slideLayout");
    ov(&mut s, "/ppt/theme/theme1.xml", "theme");
    for i in 1..=deck.slides.len() {
        ov(&mut s, &format!("/ppt/slides/slide{i}.xml"), "presentationml.slide");
    }
    if !notes.is_empty() {
        ov(&mut s, "/ppt/notesMasters/notesMaster1.xml", "presentationml.notesMaster");
        ov(&mut s, "/ppt/theme/theme2.xml", "theme");
        for i in notes {
            ov(&mut s, &format!("/ppt/notesSlides/notesSlide{i}.xml"), "presentationml.notesSlide");
        }
    }
    s.push_str("<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>");
    s.push_str("<Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/></Types>");
    s
}

fn core_xml(deck: &Deck) -> String {
    let mut s = String::from(XML_HEAD);
    s.push_str("<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:dcmitype=\"http://purl.org/dc/dcmitype/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><dc:title>");
    esc(&deck.title, &mut s);
    s.push_str("</dc:title><dc:creator>AzShow</dc:creator>");
    if deck.modified_unix > 0 {
        let t = crate::docx::w3cdtf(deck.modified_unix);
        let _ = write!(s, "<dcterms:created xsi:type=\"dcterms:W3CDTF\">{t}</dcterms:created><dcterms:modified xsi:type=\"dcterms:W3CDTF\">{t}</dcterms:modified>");
    }
    s.push_str("</cp:coreProperties>");
    s
}

/// The `.pptx` file of `deck`.
///
/// # Errors
/// The zip writer's error text; writing into memory fails only when the deck is beyond what a zip holds.
pub fn write(deck: &Deck) -> Result<Vec<u8>, String> {
    let width = deck.width.clamp(914_400, 51_206_400);
    let height = deck.height.clamp(914_400, 51_206_400);
    let notes_slides: Vec<usize> = deck.slides.iter().enumerate().filter(|(_, s)| !s.notes.trim().is_empty()).map(|(i, _)| i + 1).collect();

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut put = |name: &str, bytes: &[u8]| -> Result<(), String> {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(name, options).map_err(|e| e.to_string())?;
        zip.write_all(bytes).map_err(|e| e.to_string())
    };
    put("[Content_Types].xml", content_types_xml(deck, &notes_slides).as_bytes())?;
    put(
        "_rels/.rels",
        rels(&[
            ("rId1".into(), &format!("{REL}/officeDocument")[..], "ppt/presentation.xml".into()),
            ("rId2".into(), "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties", "docProps/core.xml".into()),
            ("rId3".into(), &format!("{REL}/extended-properties")[..], "docProps/app.xml".into()),
        ])
        .as_bytes(),
    )?;
    put("docProps/core.xml", core_xml(deck).as_bytes())?;
    put(
        "docProps/app.xml",
        format!("{XML_HEAD}<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Application>AzShow</Application><Slides>{}</Slides></Properties>", deck.slides.len()).as_bytes(),
    )?;

    // presentation.xml and its relationships: master rId1, slides rId2.., the notes master after them
    let mut pres_rels: Vec<(String, &str, String)> = vec![("rId1".into(), "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster", "slideMasters/slideMaster1.xml".into())];
    for i in 1..=deck.slides.len() {
        pres_rels.push((format!("rId{}", i + 1), "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide", format!("slides/slide{i}.xml")));
    }
    let notes_master_rid = format!("rId{}", deck.slides.len() + 2);
    if !notes_slides.is_empty() {
        pres_rels.push((notes_master_rid.clone(), "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesMaster", "notesMasters/notesMaster1.xml".into()));
    }
    let mut pres = String::from(XML_HEAD);
    let _ = write!(pres, "<p:presentation xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\" saveSubsetFonts=\"1\"><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>");
    if !notes_slides.is_empty() {
        let _ = write!(pres, "<p:notesMasterIdLst><p:notesMasterId r:id=\"{notes_master_rid}\"/></p:notesMasterIdLst>");
    }
    if !deck.slides.is_empty() {
        pres.push_str("<p:sldIdLst>");
        for i in 1..=deck.slides.len() {
            let _ = write!(pres, "<p:sldId id=\"{}\" r:id=\"rId{}\"/>", 255 + i, i + 1);
        }
        pres.push_str("</p:sldIdLst>");
    }
    let _ = write!(pres, "<p:sldSz cx=\"{width}\" cy=\"{height}\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/></p:presentation>");
    put("ppt/presentation.xml", pres.as_bytes())?;
    put("ppt/_rels/presentation.xml.rels", rels(&pres_rels).as_bytes())?;
    put("ppt/theme/theme1.xml", theme_xml("AzShow").as_bytes())?;
    put("ppt/slideMasters/slideMaster1.xml", master_xml(width, height).as_bytes())?;
    put(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        rels(&[
            ("rId1".into(), &format!("{REL}/slideLayout")[..], "../slideLayouts/slideLayout1.xml".into()),
            ("rId2".into(), &format!("{REL}/theme")[..], "../theme/theme1.xml".into()),
        ])
        .as_bytes(),
    )?;
    put("ppt/slideLayouts/slideLayout1.xml", layout_xml().as_bytes())?;
    put("ppt/slideLayouts/_rels/slideLayout1.xml.rels", rels(&[("rId1".into(), &format!("{REL}/slideMaster")[..], "../slideMasters/slideMaster1.xml".into())]).as_bytes())?;

    for (i, slide) in deck.slides.iter().enumerate() {
        let n = i + 1;
        let (xml, pictures) = slide_xml(slide, &deck.images);
        put(&format!("ppt/slides/slide{n}.xml"), xml.as_bytes())?;
        let mut items: Vec<(String, &str, String)> = vec![("rId1".into(), "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout", "../slideLayouts/slideLayout1.xml".into())];
        for (rid, index) in &pictures {
            if let Some(image) = deck.images.get(*index) {
                items.push((rid.clone(), "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image", format!("../media/image{}.{}", index + 1, image.format.extension())));
            }
        }
        if notes_slides.contains(&n) {
            items.push(("rId2".into(), "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide", format!("../notesSlides/notesSlide{n}.xml")));
        }
        put(&format!("ppt/slides/_rels/slide{n}.xml.rels"), rels(&items).as_bytes())?;
    }
    if !notes_slides.is_empty() {
        put("ppt/notesMasters/notesMaster1.xml", notes_master_xml().as_bytes())?;
        put("ppt/notesMasters/_rels/notesMaster1.xml.rels", rels(&[("rId1".into(), &format!("{REL}/theme")[..], "../theme/theme2.xml".into())]).as_bytes())?;
        put("ppt/theme/theme2.xml", theme_xml("AzShow notes").as_bytes())?;
        for n in &notes_slides {
            put(&format!("ppt/notesSlides/notesSlide{n}.xml"), notes_xml(&deck.slides[n - 1].notes).as_bytes())?;
            put(
                &format!("ppt/notesSlides/_rels/notesSlide{n}.xml.rels"),
                rels(&[
                    ("rId1".into(), &format!("{REL}/notesMaster")[..], "../notesMasters/notesMaster1.xml".into()),
                    ("rId2".into(), &format!("{REL}/slide")[..], format!("../slides/slide{n}.xml")),
                ])
                .as_bytes(),
            )?;
        }
    }
    for (i, image) in deck.images.iter().enumerate() {
        put(&format!("ppt/media/image{}.{}", i + 1, image.format.extension()), &image.bytes)?;
    }
    let cursor = zip.finish().map_err(|e| e.to_string())?;
    Ok(cursor.into_inner())
}

#[cfg(test)]
#[path = "pptx_test.rs"]
mod pptx_test;
