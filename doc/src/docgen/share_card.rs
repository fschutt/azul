//! The picture that a chat or a social network shows under a link to a page: 1200 by 630 pixels, drawn when the site is
//! built.
//!
//! A card has the band of the product as its ground, the orb of the product, the title and the first words of the page and,
//! when the page shows a picture of a window, that picture on the right. The text is laid out and drawn by the engine
//! ([`autodoc::render_xml`]) in the font of the site; the orb is the icon of the product (`favicon.rs`).
//! Which pages have a card of their own and which words stand on it is the business of `page_meta.rs`.

use std::{fs, path::Path};

use azul_core::resources::{NamedFont, TextAntialiasing};
use image::{imageops, RgbaImage};

use super::{
    example_block::esc,
    favicon, orb,
    widgets::{images::encode_png, render::Shot},
};
use crate::{
    reftest::autodoc::{self, PaintOptions},
    settings::ToolSettings,
};

/// The size of a card, the one the large card of every network has.
pub const WIDTH: u32 = 1200;
pub const HEIGHT: u32 = 630;

/// The name the snippet of a card calls the font of the site by.
const FACE: &str = "Azlin Card";
/// The font of the site, below `doc/`.
const FACE_FILE: &str = "fonts/CalmetUI-Regular.ttf";

/// The margin on the left, and the side of the orb.
const LEFT: u32 = 72;
const ORB: u32 = 96;
/// Where the picture of the page starts, and how tall it is. A wider one runs out of the card on the right.
const PICTURE_LEFT: u32 = 650;
const PICTURE_TOP: u32 = 84;
const PICTURE_HEIGHT: u32 = 462;
/// The radius of the two corners of the picture that are inside the card.
const CORNER: u32 = 14;

/// What stands on a card.
pub struct Card<'a> {
    /// The name beside the orb: `Azul` for the framework, `Azlin` for everything else.
    pub brand: &'a str,
    pub title: &'a str,
    pub text: &'a str,
    /// The address as a reader would type it, without `https://`.
    pub address: &'a str,
    /// The name of the color set of the product, or `None` for the blog, which has an orb of its own.
    pub accent: Option<&'a str>,
    /// A picture of the page, if it has one.
    pub picture: Option<&'a RgbaImage>,
}

/// The fonts that every card is drawn with. Made once for a run.
pub struct Painter {
    fonts: azul_layout::FontContext,
    face: NamedFont,
    settings: ToolSettings,
}

/// The size of the title in px: a long title is set smaller, so that it takes three lines at the most.
fn title_size(title: &str, narrow: bool) -> u32 {
    let size = match title.chars().count() {
        0..=16 => 76,
        17..=30 => 62,
        _ => 48,
    };
    if narrow { size - 8 } else { size }
}

/// The colors of the band of an accent in light mode, as `flora.css` names them: the stops of a gradient from the top.
fn band<'a>(css: &'a str, accent: &str) -> Option<&'a str> {
    let name = format!("--site-accent-{accent}-band:");
    let rest = &css[css.find(&name)? + name.len()..];
    Some(rest[..rest.find(';')?].trim())
}

/// The snippet of a card without its pictures.
fn snippet(card: &Card<'_>, band: &str) -> String {
    let narrow = card.picture.is_some();
    let width = if narrow { PICTURE_LEFT - LEFT - 48 } else { WIDTH - 2 * LEFT };
    format!(
        "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body style=\"margin: 0; padding: 0; width: {WIDTH}px; height: {HEIGHT}px; \
         position: relative; overflow: hidden; background: linear-gradient(180deg, {band}); font-family: '{FACE}', serif; color: #F6F0E2;\">\n\
         <div style=\"position: absolute; left: {name_left}px; top: 88px; font-size: 40px; line-height: 48px;\">{brand}</div>\n\
         <div style=\"position: absolute; left: {LEFT}px; top: 206px; width: {width}px;\">\n\
         <div style=\"font-size: {size}px; line-height: {title_line}px;\">{title}</div>\n\
         <div style=\"margin-top: 20px; font-size: 29px; line-height: 40px; color: #DED5C0;\">{text}</div>\n\
         </div>\n\
         <div style=\"position: absolute; left: {LEFT}px; top: 552px; font-size: 24px; line-height: 32px; color: #C6BCA4;\">{address}</div>\n\
         </body></html>",
        brand = esc(card.brand),
        name_left = LEFT + ORB + 22,
        size = title_size(card.title, narrow),
        title_line = title_size(card.title, narrow) * 11 / 10,
        title = esc(card.title),
        text = esc(card.text),
        address = esc(card.address),
    )
}

/// `picture` at the height of the place it gets, with its two left corners rounded.
fn placed(picture: &RgbaImage) -> RgbaImage {
    let (w, h) = picture.dimensions();
    let width = (u64::from(w) * u64::from(PICTURE_HEIGHT) / u64::from(h.max(1))).clamp(1, 4000) as u32;
    let mut out = imageops::resize(picture, width, PICTURE_HEIGHT, imageops::FilterType::Triangle);
    let r = i64::from(CORNER);
    for y in 0..PICTURE_HEIGHT {
        let from_edge = i64::from(y.min(PICTURE_HEIGHT - 1 - y));
        for x in 0..CORNER.min(width) {
            let (dx, dy) = (r - i64::from(x), r - from_edge);
            if from_edge < r && dx * dx + dy * dy > r * r {
                out.get_pixel_mut(x, y).0[3] = 0;
            }
        }
    }
    out
}

impl Painter {
    /// Loads the fonts (once for a run: it takes a moment). `doc_dir` is `doc/` of the checkout.
    ///
    /// # Errors
    /// The font of the site cannot be read.
    pub fn new(doc_dir: &Path, settings: &ToolSettings) -> Result<Self, String> {
        let file = doc_dir.join(FACE_FILE);
        let bytes = fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(Self {
            fonts: autodoc::init_screenshot_font_context()?,
            face: NamedFont::new(FACE.into(), bytes.into()),
            settings: settings.clone(),
        })
    }

    /// The PNG file of a card.
    ///
    /// # Errors
    /// The accent is not in `flora.css`, or the engine or the encoder fails.
    pub fn draw(&self, card: &Card<'_>) -> Result<Vec<u8>, String> {
        let accent = card.accent.unwrap_or("blue");
        let css = crate::live_templates::template!("flora.css");
        let band = band(&css, accent).ok_or_else(|| format!("flora.css has no band for the accent `{accent}`"))?;
        let paint = PaintOptions { faces: std::slice::from_ref(&self.face), dpi_factor: 1.0, text_aa: TextAntialiasing::grayscale() };
        let mut out = autodoc::render_xml(&self.fonts, &snippet(card, band), WIDTH, HEIGHT, &paint, &self.settings)?;
        let orb = match card.accent {
            Some(accent) => favicon::pixels(&orb::accent_tones(accent), favicon::glow_of(accent), ORB),
            None => favicon::blog_pixels(ORB),
        };
        let orb = RgbaImage::from_raw(ORB, ORB, orb).ok_or("the orb has the wrong size")?;
        imageops::overlay(&mut out, &orb, i64::from(LEFT), 64);
        if let Some(picture) = card.picture {
            imageops::overlay(&mut out, &placed(picture), i64::from(PICTURE_LEFT), i64::from(PICTURE_TOP));
        }
        let (width, height) = out.dimensions();
        encode_png(&Shot { width, height, rgba: out.into_raw(), ground: [0; 3] }, 256)
    }
}

#[cfg(test)]
#[path = "share_card_test.rs"]
mod share_card_test;
