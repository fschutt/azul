//! The small picture behind the phone's pad: the page in view with its lines and its ink, or the board with its cutouts and arrows. It is
//! drawn here, by hand, from what the window knows (no renderer, no thread: a fraction of a millisecond), as raw pixels, because that is what
//! the phone shows. It shows where things are; nobody reads code from it.
//!
//! The glue asks for one when what it shows is another ([`Key`]) and at most twice a second.

use azul_review_link::{
    frame::{ThumbFormat, Thumbnail},
    limits::{MAX_THUMBNAIL_BYTES, MAX_THUMBNAIL_SIDE},
};

use crate::{
    ink::FrameKey,
    model::Stroke,
    ui::{CHAR_W, CODE_X, LINE_H, PAGE_PAD},
    whiteboard::{Board, ImageSlot},
    whiteboard_geom::{Pt, Rect},
};

/// How long a picture stands at least before the next one, ms.
pub const EVERY_MS: u64 = 500;
/// How many columns of a line are drawn.
const MAX_COLUMNS: usize = 110;

const PAPER: [u8; 3] = [0xfb, 0xfa, 0xf6];
const TEXT: [u8; 3] = [0x4a, 0x4c, 0x55];
const EDGE: [u8; 3] = [0x9a, 0x9c, 0xa6];

/// What a picture was drawn from: another key is another picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Page(FrameKey),
    Board { id: u32, revision: u64 },
}

impl Key {
    /// Both are of one page, or of one board.
    fn is_the_place_of(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Page(a), Self::Page(b)) => a.is_page_of(b),
            (Self::Board { id: a, .. }, Self::Board { id: b, .. }) => a == b,
            _ => false,
        }
    }
}

/// The picture under a pen: a number for the phone to ask by, and what it was drawn from.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    key: Option<Key>,
    id: u32,
    at_ms: u64,
}

/// What is to be done about the picture of what is looked at now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// The picture that was sent stands: its number.
    Same(u32),
    /// Draw one, with this number.
    Draw(u32),
    /// Another one is due, a moment later: the number of the one that stands until then (0: none).
    Later(u32),
}

impl Shown {
    /// What is due for `key` at `now_ms`.
    #[must_use]
    pub fn due(&self, key: &Key, now_ms: u64) -> Due {
        if self.key.as_ref() == Some(key) {
            Due::Same(self.id)
        } else if let Some(shown) = self.key.as_ref().filter(|_| now_ms.saturating_sub(self.at_ms) < EVERY_MS) {
            // the same place with one stroke more: the picture before it does until then
            Due::Later(if shown.is_the_place_of(key) { self.id } else { 0 })
        } else {
            // (0 is the phone's word for no picture)
            Due::Draw(self.id.wrapping_add(1).max(1))
        }
    }

    /// The picture `id` of `key` was sent.
    pub fn sent(&mut self, key: Key, id: u32, now_ms: u64) {
        *self = Self { key: Some(key), id, at_ms: now_ms };
    }

    /// Nobody has the picture (the companion was bound anew): the next one is drawn at once, under a number no phone has seen.
    pub fn forget(&mut self) {
        self.key = None;
    }

    /// The number of the last picture (0: none).
    #[must_use]
    pub fn id(&self) -> u32 {
        self.id
    }
}

/// The pixels of a picture of a surface.
struct Picture {
    w: usize,
    h: usize,
    /// How many of them a unit of the surface is.
    scale: f32,
    origin: Pt,
    rgba: Vec<u8>,
}

impl Picture {
    /// An empty one of the part `of` of a surface: as large as a picture may be, in the shape of it.
    fn of(of: Rect, ground: [u8; 3]) -> Self {
        let (width, height) = (of.w.max(1.0), of.h.max(1.0));
        let most = (MAX_THUMBNAIL_BYTES / 4) as f32;
        let side = f32::from(MAX_THUMBNAIL_SIDE);
        let scale = (most / (width * height)).sqrt().min(side / width).min(side / height);
        let (w, h) = (((width * scale) as usize).max(1), ((height * scale) as usize).max(1));
        let rgba = [ground[0], ground[1], ground[2], 255].repeat(w * h);
        Self { w, h, scale, origin: Pt::new(of.x, of.y), rgba }
    }

    fn mix(&mut self, x: usize, y: usize, colour: [u8; 3], alpha: f32) {
        if x >= self.w || y >= self.h {
            return;
        }
        let at = (y * self.w + x) * 4;
        for (have, new) in self.rgba[at..at + 3].iter_mut().zip(colour) {
            *have = (f32::from(*have) * (1.0 - alpha) + f32::from(new) * alpha).round() as u8;
        }
    }

    /// The pixels from `from` to `to` of a surface's axis, at least one; `None` where they are off the picture.
    fn span(&self, from: f32, to: f32, origin: f32, size: usize) -> Option<(usize, usize)> {
        let (a, b) = ((from - origin) * self.scale, (to - origin) * self.scale);
        if !a.is_finite() || !b.is_finite() || b < 0.0 || a >= size as f32 {
            return None;
        }
        let first = a.max(0.0) as usize;
        Some((first, (b.max(0.0).round() as usize).clamp(first + 1, size.max(first + 1)).min(size)))
    }

    fn fill(&mut self, r: Rect, colour: [u8; 3], alpha: f32) {
        let (Some((x0, x1)), Some((y0, y1))) = (self.span(r.x, r.x + r.w, self.origin.x, self.w), self.span(r.y, r.y + r.h, self.origin.y, self.h)) else {
            return;
        };
        for y in y0..y1 {
            for x in x0..x1 {
                self.mix(x, y, colour, alpha);
            }
        }
    }

    /// A line through `points`, `thick` units wide and at least a pixel: every pixel once, however often the pen went over it.
    fn line(&mut self, points: impl Iterator<Item = Pt>, thick: f32, colour: [u8; 3], alpha: f32) {
        let half = ((thick * self.scale - 1.0) / 2.0).clamp(0.0, 8.0);
        let mut hit = vec![false; self.w * self.h];
        let mut before: Option<(f32, f32)> = None;
        for p in points {
            let at = ((p.x - self.origin.x) * self.scale, (p.y - self.origin.y) * self.scale);
            if !at.0.is_finite() || !at.1.is_finite() {
                continue;
            }
            let from = before.unwrap_or(at);
            before = Some(at);
            // (a step a pixel, and no more steps than the picture is long: a point may be anywhere)
            let steps = ((at.0 - from.0).abs().max((at.1 - from.1).abs()).ceil() as usize).clamp(1, self.w + self.h);
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let (x, y) = (from.0 + (at.0 - from.0) * t, from.1 + (at.1 - from.1) * t);
                let (x0, y0) = ((x - half).max(0.0) as usize, (y - half).max(0.0) as usize);
                if x + half < 0.0 || y + half < 0.0 {
                    continue;
                }
                for yy in y0..=((y + half) as usize).min(self.h.saturating_sub(1)) {
                    for xx in x0..=((x + half) as usize).min(self.w.saturating_sub(1)) {
                        hit[yy * self.w + xx] = true;
                    }
                }
            }
        }
        for (i, _) in hit.iter().enumerate().filter(|(_, hit)| **hit) {
            self.mix(i % self.w, i / self.w, colour, alpha);
        }
    }

    fn done(self, id: u32) -> Thumbnail {
        Thumbnail {
            id,
            width: u16::try_from(self.w).unwrap_or(MAX_THUMBNAIL_SIDE),
            height: u16::try_from(self.h).unwrap_or(MAX_THUMBNAIL_SIDE),
            format: ThumbFormat::Rgba8,
            bytes: self.rgba,
        }
    }
}

/// The page `size` px large with these lines, and the strokes on it. `drawn_y` is where a height of the page is drawn now (lines that were put
/// in push the ones below them down).
#[must_use]
pub fn of_page<'a>(id: u32, size: (f32, f32), lines: &[String], drawn_y: &dyn Fn(f32) -> f32, strokes: impl Iterator<Item = &'a Stroke>) -> Thumbnail {
    let mut picture = Picture::of(Rect { x: 0.0, y: 0.0, w: size.0, h: size.1 }, PAPER);
    for (i, line) in lines.iter().enumerate() {
        let y = drawn_y(PAGE_PAD + i as f32 * LINE_H);
        let mut word: Option<usize> = None;
        for (column, c) in line.chars().take(MAX_COLUMNS).chain(std::iter::once(' ')).enumerate() {
            match (word, c.is_whitespace()) {
                (None, false) => word = Some(column),
                (Some(from), true) => {
                    let x = CODE_X + from as f32 * CHAR_W;
                    picture.fill(Rect { x, y: y + LINE_H * 0.3, w: (column - from) as f32 * CHAR_W, h: LINE_H * 0.4 }, TEXT, 0.55);
                    word = None;
                }
                _ => {}
            }
        }
    }
    for stroke in strokes {
        let c = stroke.semantic.color();
        let (thick, alpha) = if stroke.semantic.is_highlighter() { (14.0, 0.4) } else { (6.0, 0.9) };
        picture.line(stroke.points.iter().map(|p| Pt::new(p.x, drawn_y(p.y))), thick, [c.r, c.g, c.b], alpha);
    }
    picture.done(id)
}

/// The board, the part of it in `area` (the box round its items): the cutouts with their pictures, and the arrows.
#[must_use]
pub fn of_board(id: u32, area: Rect, board: &Board) -> Thumbnail {
    let mut picture = Picture::of(area, PAPER);
    for cutout in board.cutouts() {
        let r = cutout.rect;
        picture.fill(r, [255, 255, 255], 1.0);
        if let ImageSlot::Ready(image) = &cutout.image {
            let (w, h) = (image.width as usize, image.height as usize);
            if let (Some((x0, x1)), Some((y0, y1))) = (picture.span(r.x, r.x + r.w, picture.origin.x, picture.w), picture.span(r.y, r.y + r.h, picture.origin.y, picture.h)) {
                for y in y0..y1 {
                    for x in x0..x1 {
                        // the middle of the pixel, as a part of the cutout
                        let u = ((x as f32 + 0.5) / picture.scale + picture.origin.x - r.x) / r.w.max(1.0);
                        let v = ((y as f32 + 0.5) / picture.scale + picture.origin.y - r.y) / r.h.max(1.0);
                        let from = (((v.clamp(0.0, 1.0) * h as f32) as usize).min(h.saturating_sub(1)) * w + ((u.clamp(0.0, 1.0) * w as f32) as usize).min(w.saturating_sub(1))) * 4;
                        if let Some(&[red, green, blue, alpha]) = image.rgba.get(from..from + 4).and_then(|p| p.first_chunk::<4>()) {
                            // (the colours are multiplied by the alpha already: what is missing is the white under them)
                            let under = 255 - alpha;
                            picture.mix(x, y, [red.saturating_add(under), green.saturating_add(under), blue.saturating_add(under)], 1.0);
                        }
                    }
                }
            }
        }
        let corners = [(r.x, r.y), (r.x + r.w, r.y), (r.x + r.w, r.y + r.h), (r.x, r.y + r.h), (r.x, r.y)];
        picture.line(corners.into_iter().map(|(x, y)| Pt::new(x, y)), 1.0, EDGE, 0.8);
    }
    for (_, placed) in board.placed_arrows() {
        picture.line((0..=16).map(|i| placed.curve.at(i as f32 / 16.0)), 1.0, TEXT, 0.9);
    }
    picture.done(id)
}

#[cfg(test)]
#[path = "companion_thumb_test.rs"]
mod companion_thumb_test;
