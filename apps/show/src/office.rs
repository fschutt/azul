//! The edge to PowerPoint: AzShow's [`Deck`] and the neutral `azoffice::pptx::Deck`, both ways.
//!
//! `azoffice` reads and writes the `.pptx` file. This module only maps. A slide unit is half a point: the slide is 1080 units tall, which
//! is 540 points or 7.5 inches. One unit is 6,350 EMU, so a 16:9 deck is exactly PowerPoint's wide size. The mapping uses no azul types
//! and is tested without a window.

use std::collections::HashMap;

use azoffice::{
    docx::{sniff_image, Image},
    pptx as p,
};

use crate::{
    limits,
    model::{
        Align, Background, Color, Deck, Element, ElementKind, Frame, ImageFit, LayoutKind, Paragraph, PlaceholderRole, Run, ShapeKind, Slide, SlideSize,
        TextBody, Theme, Transition, TransitionKind, VAlign, SLIDE_HEIGHT,
    },
};

/// EMU in a slide unit (a half point).
const EMU: f32 = 6_350.0;
/// The hundredths of a point in a slide unit.
const CENTIPOINTS: f32 = 50.0;

fn rgb(c: Color) -> [u8; 3] {
    [c.r, c.g, c.b]
}

fn unrgb(c: [u8; 3]) -> Color {
    Color::rgb(c[0], c[1], c[2])
}

fn emu(units: f32) -> i64 {
    (f64::from(units) * f64::from(EMU)).round() as i64
}

/// The first family of a CSS font list (`"EB Garamond", Georgia, serif`) as a font name PowerPoint knows; the generic families have
/// a name of their own.
fn typeface(css: &str) -> Option<String> {
    let first = css.split(',').map(|f| f.trim().trim_matches(|c| c == '"' || c == '\'')).find(|f| !f.is_empty())?;
    Some(
        match first.to_ascii_lowercase().as_str() {
            "sans-serif" | "system-ui" => "Arial",
            "serif" => "Times New Roman",
            "monospace" => "Courier New",
            _ => first,
        }
        .to_string(),
    )
}

fn align_out(a: Align) -> p::Align {
    match a {
        Align::Left => p::Align::Left,
        Align::Center => p::Align::Center,
        Align::Right => p::Align::Right,
        Align::Justify => p::Align::Justify,
    }
}

fn align_in(a: p::Align) -> Align {
    match a {
        p::Align::Left => Align::Left,
        p::Align::Center => Align::Center,
        p::Align::Right => Align::Right,
        p::Align::Justify => Align::Justify,
    }
}

fn valign_out(v: VAlign) -> p::VAlign {
    match v {
        VAlign::Top => p::VAlign::Top,
        VAlign::Middle => p::VAlign::Middle,
        VAlign::Bottom => p::VAlign::Bottom,
    }
}

fn valign_in(v: p::VAlign) -> VAlign {
    match v {
        p::VAlign::Top => VAlign::Top,
        p::VAlign::Middle => VAlign::Middle,
        p::VAlign::Bottom => VAlign::Bottom,
    }
}

/// What the writer needs while it maps a deck: the theme's inks and fonts, and the pictures collected so far.
struct Out<'a> {
    deck: &'a Deck,
    media: &'a dyn Fn(&str) -> Option<Vec<u8>>,
    images: Vec<Image>,
    index_of: HashMap<String, usize>,
}

impl Out<'_> {
    /// The index of the picture `key` in the file's pictures, `None` when the app has no such picture or the format is none of PNG, JPEG, GIF.
    fn picture(&mut self, key: &str) -> Option<usize> {
        if let Some(i) = self.index_of.get(key) {
            return Some(*i);
        }
        let bytes = (self.media)(key)?;
        let (format, _, _) = sniff_image(&bytes)?;
        self.images.push(Image { bytes, format });
        self.index_of.insert(key.to_string(), self.images.len() - 1);
        Some(self.images.len() - 1)
    }

    fn text(&self, body: &TextBody, heading: bool) -> p::TextBody {
        let colors = &self.deck.theme.colors;
        let fonts = &self.deck.theme.fonts;
        let ink = body.color.unwrap_or(if heading { colors.title } else { colors.text });
        let font = body.font.as_deref().and_then(typeface).or_else(|| typeface(if heading { &fonts.heading } else { &fonts.body }));
        let size = (body.size.max(0.0) * CENTIPOINTS).round() as u32;
        p::TextBody {
            valign: valign_out(body.valign),
            paragraphs: body
                .paragraphs
                .iter()
                .map(|para| p::Paragraph {
                    align: align_out(para.align),
                    bullet: para.bullet,
                    level: para.level,
                    runs: para
                        .runs
                        .iter()
                        .map(|r| p::Run {
                            text: r.text.clone(),
                            bold: r.bold,
                            italic: r.italic,
                            underline: r.underline,
                            strike: r.strike,
                            size,
                            color: Some(rgb(ink)),
                            font: font.clone(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    fn shape(&mut self, e: &Element, roles: &mut Vec<PlaceholderRole>) -> Option<p::Shape> {
        let f = e.frame;
        let at = |kind: p::ShapeKind| p::Shape { x: emu(f.x), y: emu(f.y), w: emu(f.w), h: emu(f.h), rotation: f.rotation, kind, role: None };
        match &e.kind {
            ElementKind::Text { body } => {
                let heading = e.placeholder.is_some_and(PlaceholderRole::is_heading);
                let mut shape = at(p::ShapeKind::Text(self.text(body, heading)));
                // one placeholder of each role: a second body is a plain text box (a slide's placeholder numbers are its own)
                shape.role = e.placeholder.and_then(|role| {
                    let mapped = match role {
                        PlaceholderRole::Title => p::Role::Title,
                        PlaceholderRole::Subtitle => p::Role::Subtitle,
                        _ => p::Role::Body,
                    };
                    let first = !roles.iter().any(|r| match (r, role) {
                        (PlaceholderRole::Title, PlaceholderRole::Title) | (PlaceholderRole::Subtitle, PlaceholderRole::Subtitle) => true,
                        (PlaceholderRole::Body | PlaceholderRole::Body2 | PlaceholderRole::Heading | PlaceholderRole::Heading2, PlaceholderRole::Body | PlaceholderRole::Body2 | PlaceholderRole::Heading | PlaceholderRole::Heading2) => {
                            mapped == p::Role::Body
                        }
                        _ => false,
                    });
                    roles.push(role);
                    first.then_some(mapped)
                });
                Some(shape)
            }
            ElementKind::Shape { shape, fill, stroke, stroke_width, body } => {
                let preset = match shape {
                    ShapeKind::Rect => p::Preset::Rect,
                    ShapeKind::RoundRect => p::Preset::RoundRect,
                    ShapeKind::Ellipse => p::Preset::Ellipse,
                    ShapeKind::Triangle => p::Preset::Triangle,
                    ShapeKind::Line => p::Preset::Line,
                    ShapeKind::Arrow => p::Preset::Arrow,
                    ShapeKind::Diamond => p::Preset::Diamond,
                    ShapeKind::Chevron => p::Preset::Chevron,
                    ShapeKind::LineArrow => p::Preset::LineArrow,
                };
                Some(at(p::ShapeKind::Geometry {
                    preset,
                    fill: fill.map(rgb),
                    stroke: stroke.map(rgb),
                    stroke_emu: emu(*stroke_width),
                    text: self.text(body, false),
                }))
            }
            ElementKind::Image { media, .. } => {
                let image = self.picture(media)?;
                Some(at(p::ShapeKind::Picture { image, alt: String::new() }))
            }
            ElementKind::Table { rows, header } => Some(at(p::ShapeKind::Table { rows: rows.clone(), header: *header })),
            // a chart has no engine in the app yet: its title is what the file keeps
            ElementKind::Chart { title, .. } => Some(at(p::ShapeKind::Text(self.text(&TextBody::plain(title, 36.0), false)))),
            // a video and a block of another document have no place in a PowerPoint file
            ElementKind::Video { .. } | ElementKind::Embed { .. } => None,
            ElementKind::Group { children } => {
                let kids = children.iter().filter_map(|c| self.shape(c, roles)).collect();
                Some(at(p::ShapeKind::Group(kids)))
            }
        }
    }
}

/// The deck as a PowerPoint model. `media` gives a picture's bytes by its key.
#[must_use]
pub fn to_office(deck: &Deck, modified_unix: u64, media: &dyn Fn(&str) -> Option<Vec<u8>>) -> p::Deck {
    let mut out = Out { deck, media, images: Vec::new(), index_of: HashMap::new() };
    let slides = deck
        .slides
        .iter()
        .map(|slide| {
            let mut roles = Vec::new();
            let shapes = slide.elements.iter().filter_map(|e| out.shape(e, &mut roles)).collect();
            let background = match slide.background {
                Some(Background::Solid { color }) => color,
                Some(Background::Gradient { from, .. }) => from,
                None => deck.theme.colors.background,
            };
            p::Slide {
                shapes,
                notes: slide.notes.clone(),
                background: Some(rgb(background)),
                hidden: slide.hidden,
                transition: match slide.transition.kind {
                    TransitionKind::Fade => Some(p::TransitionKind::Fade),
                    TransitionKind::Push => Some(p::TransitionKind::Push),
                    TransitionKind::Wipe => Some(p::TransitionKind::Wipe),
                    TransitionKind::None | TransitionKind::Morph => None,
                }
                .map(|kind| p::Transition { kind, duration_ms: slide.transition.duration_ms }),
            }
        })
        .collect();
    p::Deck { title: azul_appkit::own_version::without_mark(&deck.title).to_string(), width: emu(deck.size.width()), height: emu(deck.size.height()), slides, images: out.images, modified_unix }
}

/// A deck read from a PowerPoint file: the deck (ids minted, pictures named by their `media/<name>` keys) and the pictures.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub deck: Deck,
    /// The pictures: media key and file bytes.
    pub media: Vec<(String, Vec<u8>)>,
    /// Slides past the deck limit that were left out.
    pub slides_cut: usize,
}

/// The size of the deck: wide for anything at least 3 : 2, standard below.
fn size_of(width: i64, height: i64) -> SlideSize {
    if width.saturating_mul(2) >= height.saturating_mul(3) {
        SlideSize::Wide
    } else {
        SlideSize::Standard
    }
}

/// The most common value of `values`, the first of equals; `None` for none.
fn most_common<T: PartialEq + Clone>(values: impl Iterator<Item = T>) -> Option<T> {
    let mut counts: Vec<(T, usize)> = Vec::new();
    for v in values {
        match counts.iter_mut().find(|(x, _)| *x == v) {
            Some((_, n)) => *n += 1,
            None => counts.push((v, 1)),
        }
    }
    counts.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(std::cmp::Ordering::Greater)).map(|(v, _)| v)
}

/// Maps a PowerPoint model to a deck with the id `id`, the pictures keyed `media/<n>.<ext>` by `mint_name`.
#[must_use]
pub fn from_office(deck_in: &p::Deck, id: &str, mint_name: &mut dyn FnMut() -> String) -> Imported {
    let size = size_of(deck_in.width, deck_in.height);
    let sx = size.width() / deck_in.width.max(1) as f32;
    let sy = SLIDE_HEIGHT / deck_in.height.max(1) as f32;
    let title = match limits::clean_title(&deck_in.title) {
        limits::Title::Kept(t) | limits::Title::Cut(t) => t,
        limits::Title::Blank => String::from("Presentation"),
    };
    let mut deck = Deck::new(id, &title, Theme::office(), size);
    deck.slides.clear();
    let media_keys: Vec<(String, Vec<u8>)> = deck_in
        .images
        .iter()
        .map(|image| (format!("media/{}.{}", mint_name(), image.format.extension()), image.bytes.clone()))
        .collect();
    let slides_cut = deck_in.slides.len().saturating_sub(limits::MAX_SLIDES);
    for slide_in in deck_in.slides.iter().take(limits::MAX_SLIDES) {
        let slide_id = deck.mint();
        let mut elements = Vec::new();
        for shape in &slide_in.shapes {
            if let Some(e) = element_of(&mut deck, shape, (sx, sy), &media_keys) {
                elements.push(e);
            }
        }
        let has = |role: PlaceholderRole| elements.iter().any(|e| e.placeholder == Some(role));
        let layout = if has(PlaceholderRole::Title) && has(PlaceholderRole::Subtitle) {
            LayoutKind::TitleSlide
        } else if has(PlaceholderRole::Title) && has(PlaceholderRole::Body) {
            LayoutKind::TitleAndContent
        } else if has(PlaceholderRole::Title) {
            LayoutKind::TitleOnly
        } else {
            LayoutKind::Blank
        };
        let transition = slide_in.transition.map_or_else(Transition::default, |t| Transition {
            kind: match t.kind {
                p::TransitionKind::Fade => TransitionKind::Fade,
                p::TransitionKind::Push => TransitionKind::Push,
                p::TransitionKind::Wipe => TransitionKind::Wipe,
            },
            duration_ms: t.duration_ms,
        });
        deck.slides.push(Slide {
            id: slide_id,
            layout,
            elements,
            background: slide_in.background.map(|c| Background::Solid { color: unrgb(c) }).filter(|b| *b != Background::Solid { color: deck.theme.colors.background }),
            background_image: None,
            notes: slide_in.notes.chars().take(limits::MAX_NOTES_CHARS).collect(),
            transition,
            hidden: slide_in.hidden,
            section: None,
        });
    }
    if deck.slides.is_empty() {
        deck.add_slide(0, LayoutKind::TitleSlide);
    }
    let used: Vec<String> = crate::storage::media_of(&deck);
    let media = media_keys.into_iter().filter(|(key, _)| used.contains(key)).collect();
    Imported { deck, media, slides_cut }
}

fn frame_of(shape: &p::Shape, (sx, sy): (f32, f32)) -> Frame {
    let f = |v: i64, scale: f32| limits::frame_value(v as f32 * scale);
    Frame { x: f(shape.x, sx), y: f(shape.y, sy), w: f(shape.w, sx).max(0.0), h: f(shape.h, sy).max(0.0), rotation: limits::frame_value(shape.rotation) }
}

fn body_of(text: &p::TextBody, role: Option<PlaceholderRole>) -> TextBody {
    let runs = || text.paragraphs.iter().flat_map(|para| para.runs.iter());
    let default_size = match role {
        Some(PlaceholderRole::Title) => 60.0,
        Some(PlaceholderRole::Subtitle) => 40.0,
        _ => 36.0,
    };
    let size = most_common(runs().map(|r| r.size).filter(|s| *s > 0)).map_or(default_size, |s| (s as f32 / CENTIPOINTS).clamp(8.0, 400.0));
    let color = most_common(runs().filter_map(|r| r.color)).map(unrgb);
    let font = most_common(runs().filter_map(|r| r.font.clone()));
    TextBody {
        paragraphs: text
            .paragraphs
            .iter()
            .map(|para| Paragraph {
                runs: para
                    .runs
                    .iter()
                    .filter(|r| !r.text.is_empty())
                    .map(|r| Run { text: r.text.clone(), bold: r.bold, italic: r.italic, underline: r.underline, strike: r.strike })
                    .collect(),
                align: align_in(para.align),
                bullet: para.bullet,
                level: para.level.min(8),
            })
            .collect(),
        size,
        color,
        font,
        valign: valign_in(text.valign),
        prompt: String::new(),
    }
}

fn element_of(deck: &mut Deck, shape: &p::Shape, scale: (f32, f32), media: &[(String, Vec<u8>)]) -> Option<Element> {
    let frame = frame_of(shape, scale);
    let id = deck.mint();
    let role = shape.role.map(|r| match r {
        p::Role::Title => PlaceholderRole::Title,
        p::Role::Subtitle => PlaceholderRole::Subtitle,
        p::Role::Body => PlaceholderRole::Body,
    });
    let kind = match &shape.kind {
        p::ShapeKind::Text(text) => ElementKind::Text { body: body_of(text, role) },
        p::ShapeKind::Geometry { preset, fill, stroke, stroke_emu, text } => {
            let kind = match preset {
                p::Preset::RoundRect => ShapeKind::RoundRect,
                p::Preset::Ellipse => ShapeKind::Ellipse,
                p::Preset::Triangle => ShapeKind::Triangle,
                p::Preset::Line => ShapeKind::Line,
                p::Preset::Arrow => ShapeKind::Arrow,
                p::Preset::Diamond => ShapeKind::Diamond,
                p::Preset::Chevron => ShapeKind::Chevron,
                p::Preset::LineArrow => ShapeKind::LineArrow,
                p::Preset::Rect | p::Preset::Other(_) => ShapeKind::Rect,
            };
            ElementKind::Shape { shape: kind, fill: fill.map(unrgb), stroke: stroke.map(unrgb), stroke_width: (*stroke_emu as f32 / EMU).clamp(0.0, 200.0), body: body_of(text, None) }
        }
        p::ShapeKind::Picture { image, .. } => {
            let (key, _) = media.get(*image)?;
            ElementKind::Image { media: key.clone(), fit: ImageFit::Stretch }
        }
        p::ShapeKind::Table { rows, header } => ElementKind::Table { rows: rows.clone(), header: *header },
        p::ShapeKind::Group(children) => {
            let kids: Vec<Element> = children.iter().filter_map(|c| element_of(deck, c, scale, media)).collect();
            ElementKind::Group { children: kids }
        }
    };
    let mut element = Element::new(id, frame, kind);
    element.placeholder = role;
    Some(element)
}

#[cfg(test)]
#[path = "office_test.rs"]
mod office_test;
