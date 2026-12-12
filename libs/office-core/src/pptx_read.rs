//! PowerPoint files read into the small deck model of [`crate::pptx`].
//!
//! The package is checked first ([`crate::package::open`]). Then the viewer's parser resolves what a presentation spreads over its masters,
//! layouts, groups and themes into shapes. Each shape has a place, a fill, an outline and runs. This module maps them: text boxes and
//! placeholders, geometric shapes with text inside, pictures, tables of text, the notes, the background color, the hidden flag and the
//! three transitions both programs have. Charts, media, animations and the master itself are not read. [`crate::report`] counts
//! them from the package, so the person is told.

use pptx_model::{Bullet, Fill, Presentation, SlideElement, TextBody as ModelBody, TextRun};

use crate::{
    docx::{sniff_image, Image},
    package::{self, Kind as PackageKind, Limits, Refusal},
    pptx::{
        transition_in, Align, Deck, Paragraph, Preset, Role, Run, Shape, ShapeKind, Slide, TextBody, VAlign,
    },
    report::{self, Feature, Report},
};

/// A PowerPoint file read: the deck and what the file has that the deck does not.
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    pub deck: Deck,
    pub report: Report,
}

/// The most bytes of one picture taken from a file.
const PICTURE_BYTES: u64 = 32 << 20;

/// What the file has that the deck keeps, and so is not reported: the look of the master is applied to every slide.
static KEPT: [Feature; 1] = [Feature::Masters];

/// Reads the PowerPoint file at `bytes` under `limits`.
///
/// # Errors
/// A [`Refusal`] when the file is no PowerPoint package, is over a limit, or cannot be read at all.
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Read, Refusal> {
    let package = package::open(bytes, limits)?.expect(PackageKind::Pptx)?;
    let report = report::pptx(bytes, &package, &KEPT);
    // see `docx_read::read`: a panic is a refusal where the build unwinds
    let model = std::panic::catch_unwind(|| pptx_parser::parse_pptx_model_native(bytes))
        .map_err(|_| Refusal::Unreadable("the reader stopped on this file".to_string()))?
        .map_err(Refusal::Unreadable)?;
    Ok(Read { deck: convert(&model, bytes), report })
}

/// `#RRGGBB`, `RRGGBB` or `RRGGBBAA` as a colour.
fn color_of(text: &str) -> Option<[u8; 3]> {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() < 6 || !hex.is_char_boundary(6) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

fn solid(fill: Option<&Fill>) -> Option<[u8; 3]> {
    match fill {
        Some(Fill::Solid { color }) => color_of(color),
        Some(Fill::Gradient { stops, .. }) => stops.first().and_then(|s| color_of(&s.color)),
        _ => None,
    }
}

fn align_of(text: &str) -> Align {
    match text {
        "ctr" | "center" => Align::Center,
        "r" | "right" => Align::Right,
        "just" | "justify" | "both" | "dist" => Align::Justify,
        _ => Align::Left,
    }
}

fn valign_of(text: &str) -> VAlign {
    match text {
        "ctr" | "middle" | "center" => VAlign::Middle,
        "b" | "bottom" => VAlign::Bottom,
        _ => VAlign::Top,
    }
}

fn role_of(placeholder: Option<&str>) -> Option<Result<Role, ()>> {
    // `Err` is a placeholder the deck has no use for: the date, the footer, the slide number
    match placeholder? {
        "title" | "ctrTitle" => Some(Ok(Role::Title)),
        "subTitle" => Some(Ok(Role::Subtitle)),
        "dt" | "ftr" | "sldNum" | "hdr" => Some(Err(())),
        _ => Some(Ok(Role::Body)),
    }
}

fn text_of(body: &ModelBody, role: Option<Role>) -> TextBody {
    let paragraphs = body
        .paragraphs
        .iter()
        .map(|p| {
            let bullet = match &p.bullet {
                Bullet::Char { .. } | Bullet::AutoNum { .. } | Bullet::Blip { .. } => true,
                Bullet::Inherit => role == Some(Role::Body),
                Bullet::None => false,
            };
            let mut runs: Vec<Run> = Vec::new();
            for run in &p.runs {
                match run {
                    TextRun::Text(d) if !d.text.is_empty() => runs.push(Run {
                        text: d.text.clone(),
                        bold: d.bold.or(p.def_bold).or(body.default_bold).unwrap_or(false),
                        italic: d.italic.or(p.def_italic).or(body.default_italic).unwrap_or(false),
                        underline: d.underline,
                        strike: d.strikethrough,
                        size: d.font_size.or(p.def_font_size).or(body.default_font_size).map_or(0, |pt| (pt.clamp(1.0, 4000.0) * 100.0).round() as u32),
                        color: d.color.as_deref().or(p.def_color.as_deref()).and_then(color_of),
                        font: d.font_family.clone().or_else(|| p.def_font_family.clone()).filter(|f| !f.is_empty()),
                    }),
                    TextRun::Break { .. } => {
                        if let Some(last) = runs.last_mut() {
                            last.text.push('\n');
                        }
                    }
                    _ => {}
                }
            }
            Paragraph { runs, align: align_of(&p.alignment), bullet, level: u8::try_from(p.lvl.min(8)).unwrap_or(0) }
        })
        .collect();
    TextBody { paragraphs, valign: valign_of(&body.vertical_anchor) }
}

fn preset_of(name: &str, arrow_end: bool) -> Preset {
    match name {
        "rect" => Preset::Rect,
        "roundRect" => Preset::RoundRect,
        "ellipse" => Preset::Ellipse,
        "triangle" | "rtTriangle" => Preset::Triangle,
        "line" | "straightConnector1" | "bentConnector2" | "bentConnector3" | "curvedConnector3" => {
            if arrow_end {
                Preset::LineArrow
            } else {
                Preset::Line
            }
        }
        "rightArrow" => Preset::Arrow,
        "diamond" => Preset::Diamond,
        "chevron" | "homePlate" => Preset::Chevron,
        other => Preset::Other(other.to_string()),
    }
}

fn convert(model: &Presentation, bytes: &[u8]) -> Deck {
    let mut deck = Deck { width: model.slide_width.max(1), height: model.slide_height.max(1), ..Deck::default() };
    for slide_in in &model.slides {
        let mut slide = Slide { notes: slide_in.notes.clone().unwrap_or_default(), hidden: slide_in.hidden, background: solid(slide_in.background.as_ref()), ..Slide::default() };
        slide.transition = slide_in.part_name.as_deref().and_then(|name| package::read_part(bytes, name, 8 << 20)).and_then(|xml| transition_in(&xml));
        for element in &slide_in.elements {
            match element {
                SlideElement::Shape(sp) => {
                    let role = match role_of(sp.placeholder_type.as_deref()) {
                        Some(Err(())) => continue,
                        Some(Ok(role)) => Some(role),
                        None => None,
                    };
                    let text = sp.text_body.as_ref().map(|b| text_of(b, role)).unwrap_or_default();
                    let fill = solid(sp.fill.as_ref());
                    let stroke = sp.stroke.as_ref().and_then(|s| color_of(&s.color));
                    let arrow_end = sp.stroke.as_ref().is_some_and(|s| s.tail_end.is_some() || s.head_end.is_some());
                    let plain_box = sp.geometry == "rect" && fill.is_none() && stroke.is_none();
                    let kind = if plain_box || (role.is_some() && fill.is_none() && stroke.is_none()) {
                        ShapeKind::Text(text)
                    } else {
                        ShapeKind::Geometry {
                            preset: preset_of(&sp.geometry, arrow_end),
                            fill,
                            stroke,
                            stroke_emu: sp.stroke.as_ref().map_or(0, |s| s.width.max(0)),
                            text,
                        }
                    };
                    let mut shape = Shape::new(sp.x, sp.y, sp.width, sp.height, kind);
                    shape.rotation = sp.rotation as f32;
                    shape.role = role;
                    slide.shapes.push(shape);
                }
                SlideElement::Picture(pic) => {
                    let Some(file) = package::read_part(bytes, &pic.image_path, PICTURE_BYTES) else {
                        continue;
                    };
                    let Some((format, _, _)) = sniff_image(&file) else {
                        continue;
                    };
                    deck.images.push(Image { bytes: file, format });
                    let mut shape = Shape::new(pic.x, pic.y, pic.width, pic.height, ShapeKind::Picture { image: deck.images.len() - 1, alt: String::new() });
                    shape.rotation = pic.rotation as f32;
                    slide.shapes.push(shape);
                }
                SlideElement::Table(table) => {
                    let rows: Vec<Vec<String>> = table
                        .rows
                        .iter()
                        .map(|row| {
                            let mut cells = Vec::new();
                            for cell in &row.cells {
                                if cell.h_merge || cell.v_merge {
                                    cells.push(String::new());
                                    continue;
                                }
                                let text = cell.text_body.as_ref().map(|b| text_of(b, None).text()).unwrap_or_default();
                                cells.push(text);
                            }
                            cells
                        })
                        .collect();
                    if !rows.is_empty() {
                        slide.shapes.push(Shape::new(table.x, table.y, table.width, table.height, ShapeKind::Table { rows, header: false }));
                    }
                }
                SlideElement::Chart(_) | SlideElement::Media(_) => {}
            }
        }
        deck.slides.push(slide);
    }
    deck
}

#[cfg(test)]
#[path = "pptx_read_test.rs"]
mod pptx_read_test;
