//! Where the call's tiles stand: the stage's area, a box for every tile, this side's own small tile in the corner, and the
//! tile that counts the people there was no room for. Pure: no azul types, all in logical px, unit-tested.
//!
//! - One picture takes the whole area; more share it in the grid that makes them largest, the last row centred.
//! - With a stage (a shared screen, a pinned person, the speaker view) the others stand in a filmstrip: a column at the right of a
//!   wide area, a row under the stage of a tall one.
//! - This side's own camera is the picture while nobody else is here, a small tile in the corner beside one other person, the last
//!   tile of the grid with more, and the last place of the filmstrip when there is one. The person can choose the corner or the grid;
//!   in the corner it never lies over a name, a raised hand or a microphone's sign: with no such corner it is in the grid.

/// The gap between two tiles.
pub(crate) const GAP: f32 = 8.0;
/// The narrowest a tile of the grid gets on a desktop before the rest is counted in one tile.
pub(crate) const MIN_TILE_W: f32 = 168.0;
/// The most tiles a phone shows.
pub(crate) const PHONE_TILES: usize = 8;
/// The most tiles the grid is ever cut in.
pub(crate) const MAX_TILES: usize = 49;
/// The widest and the narrowest shape of a camera's tile on a desktop.
const WIDEST: f32 = 16.0 / 9.0;
const NARROWEST: f32 = 4.0 / 3.0;
/// The part of a tile's width its name (and the raised hand beside it) takes at most, and the height of its row; the size of the
/// signs' corner. `ui_call` keeps the names to it.
pub(crate) const NAME_PART: f32 = 0.6;
const NAME_H: f32 = 48.0;
const SIGNS: f32 = 60.0;
/// The room the small own tile keeps to the area's edges.
const CORNER: f32 = 12.0;

/// A box in the window.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub(crate) const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn right(self) -> f32 {
        self.x + self.w
    }

    fn bottom(self) -> f32 {
        self.y + self.h
    }
}

/// What is to be placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wanted {
    /// A picture stands on the stage.
    pub stage: bool,
    /// The tiles besides the stage and this side's own camera.
    pub tiles: usize,
    /// This side's own camera has a tile.
    pub me: bool,
    /// The person chose the corner (`true`) or the grid for it.
    pub corner: Option<bool>,
    pub phone: bool,
}

/// Where everything stands.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Plan {
    pub stage: Option<Rect>,
    /// The first tiles, in order: as many as there is room for.
    pub tiles: Vec<Rect>,
    /// The tile "and N others", and N.
    pub more: Option<(Rect, usize)>,
    pub me: Option<Rect>,
    /// This side's own tile lies over the others in the corner.
    pub me_floats: bool,
}

/// `v` as a size: never negative, never no number.
fn size(v: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        0.0
    }
}

/// The largest tile of a camera in a cell of `w` x `h`.
fn fit(w: f32, h: f32) -> (f32, f32) {
    let (w, h) = (size(w), size(h));
    let tile_w = w.min(h * WIDEST);
    (tile_w, h.min(tile_w / NARROWEST))
}

/// The columns that make `n` tiles largest in an area of `w` x `h`, and the tile's size.
fn best_grid(w: f32, h: f32, n: usize) -> (usize, f32, f32) {
    let mut best = (1, 0.0, 0.0);
    for cols in 1..=n.max(1) {
        let rows = n.max(1).div_ceil(cols);
        let cell_w = (w - GAP * (cols as f32 - 1.0)) / cols as f32;
        let cell_h = (h - GAP * (rows as f32 - 1.0)) / rows as f32;
        let (tw, th) = fit(cell_w, cell_h);
        if tw * th > best.1 * best.2 {
            best = (cols, tw, th);
        }
    }
    best
}

/// `n` tiles on a desktop: the grid that makes them largest, every row centred.
fn desktop_grid(area: Rect, n: usize) -> Vec<Rect> {
    let (cols, tw, th) = best_grid(area.w, area.h, n);
    let rows = n.div_ceil(cols);
    let used_h = rows as f32 * th + GAP * (rows as f32 - 1.0);
    let top = area.y + (area.h - used_h) / 2.0;
    (0..n)
        .map(|i| {
            let (row, col) = (i / cols, i % cols);
            let in_row = if row + 1 == rows { n - row * cols } else { cols };
            let used_w = in_row as f32 * tw + GAP * (in_row as f32 - 1.0);
            let left = area.x + (area.w - used_w) / 2.0;
            Rect::new(left + col as f32 * (tw + GAP), top + row as f32 * (th + GAP), tw, th)
        })
        .collect()
}

/// `n` tiles on a phone: they fill the area; two stand one over the other, more in two columns (a phone on its side: in rows of
/// two), the last row as wide as the others.
fn phone_grid(area: Rect, n: usize) -> Vec<Rect> {
    let tall = area.h >= area.w;
    let cols = match (n, tall) {
        (0 | 1, _) => 1,
        (2, true) => 1,
        (_, true) => 2,
        (2 | 3, false) => n,
        (_, false) => n.div_ceil(2),
    };
    let rows = n.div_ceil(cols).max(1);
    let th = size((area.h - GAP * (rows as f32 - 1.0)) / rows as f32);
    (0..n)
        .map(|i| {
            let (row, col) = (i / cols, i % cols);
            let in_row = if row + 1 == rows { n - row * cols } else { cols } as f32;
            let tw = size((area.w - GAP * (in_row - 1.0)) / in_row);
            Rect::new(area.x + col as f32 * (tw + GAP), area.y + row as f32 * (th + GAP), tw, th)
        })
        .collect()
}

/// How many tiles of `n` the grid shows: all, or as many as stay [`MIN_TILE_W`] wide.
fn room_for(area: Rect, n: usize, phone: bool) -> usize {
    if phone {
        return n.min(PHONE_TILES);
    }
    let mut shown = n.min(MAX_TILES);
    while shown > 4 && best_grid(area.w, area.h, shown).1 < MIN_TILE_W {
        shown -= 1;
    }
    shown
}

/// `rects` for `wanted` tiles: the last one counts the rest when there are more tiles than boxes.
fn with_more(mut rects: Vec<Rect>, wanted: usize) -> (Vec<Rect>, Option<(Rect, usize)>) {
    if rects.len() >= wanted {
        return (rects, None);
    }
    match rects.pop() {
        Some(last) => {
            let left = wanted - rects.len();
            (rects, Some((last, left)))
        }
        None => (rects, None),
    }
}

/// The size of this side's own small tile.
fn own_size(area: Rect, phone: bool) -> (f32, f32) {
    if phone {
        let w = (area.w * 0.27).clamp(84.0, 132.0);
        (w, w * 4.0 / 3.0)
    } else {
        let w = (area.w * 0.19).clamp(148.0, 256.0);
        (w, w / WIDEST)
    }
}

/// The places of the filmstrip along a line of `len`, each `each` long: how many fit. A hair more counts as fitting: `each` was
/// made to fit exactly, and rounding must not cost the last place.
fn places(len: f32, each: f32) -> usize {
    ((len + GAP) / (each + GAP) + 0.001).floor().max(1.0) as usize
}

/// The filmstrip's boxes and the stage's: the strip is a column of 16:9 tiles at the right of a wide area, a row under a tall one.
fn with_strip(area: Rect, count: usize, phone: bool) -> (Rect, Vec<Rect>) {
    if count == 0 {
        return (area, Vec::new());
    }
    if area.w >= area.h {
        let widest = (area.w * 0.19).clamp(if phone { 96.0 } else { 148.0 }, 256.0);
        // narrower tiles before anyone is only counted
        let all = (area.h - GAP * (count as f32 - 1.0)) / count as f32 * WIDEST;
        let w = widest.min(all.max(if phone { 96.0 } else { 160.0 }));
        let h = w / WIDEST;
        let shown = places(area.h, h).min(count);
        let used = shown as f32 * h + GAP * (shown as f32 - 1.0);
        let top = area.y + size((area.h - used) / 2.0);
        let x = area.right() - w;
        let strip = (0..shown).map(|i| Rect::new(x, top + i as f32 * (h + GAP), w, h)).collect();
        (Rect::new(area.x, area.y, size(area.w - w - GAP), area.h), strip)
    } else {
        let w = (area.w - 3.0 * GAP) / 4.0;
        let h = (w * 4.0 / 3.0).min(area.h * 0.25);
        let shown = count.min(4);
        let used = shown as f32 * w + GAP * (shown as f32 - 1.0);
        let left = area.x + size((area.w - used) / 2.0);
        let y = area.bottom() - h;
        let strip = (0..shown).map(|i| Rect::new(left + i as f32 * (w + GAP), y, w, h)).collect();
        (Rect::new(area.x, area.y, area.w, size(area.h - h - GAP)), strip)
    }
}

/// Whether two boxes share a place.
fn meet(a: Rect, b: Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// The corner of `area` where a tile of `w` x `h` lies over no name, no raised hand, no microphone's sign and not over the count of
/// the others: the lower right one first.
fn free_corner(area: Rect, (w, h): (f32, f32), tiles: &[Rect], more: Option<Rect>) -> Option<Rect> {
    let (left, right) = (area.x + CORNER, area.right() - w - CORNER);
    let (top, bottom) = (area.y + CORNER, area.bottom() - h - CORNER);
    if right < left || bottom < top {
        return None;
    }
    [(right, bottom), (right, top), (left, bottom), (left, top)]
        .into_iter()
        .map(|(x, y)| Rect::new(x, y, w, h))
        .find(|own| {
            more.is_none_or(|r| !meet(*own, r))
                && tiles.iter().all(|t| {
                    let name = Rect::new(t.x, t.bottom() - NAME_H, t.w * NAME_PART, NAME_H);
                    let signs = Rect::new(t.right() - SIGNS, t.y, SIGNS, SIGNS);
                    !meet(*own, name) && !meet(*own, signs)
                })
        })
}

/// Places `wanted` in `area`.
pub(crate) fn place(area: Rect, wanted: Wanted) -> Plan {
    let area = Rect::new(area.x, area.y, size(area.w), size(area.h));
    if wanted.stage {
        let count = wanted.tiles + usize::from(wanted.me);
        let (stage, mut strip) = with_strip(area, count, wanted.phone);
        // this side's own tile is the strip's last place, whoever else finds one
        let me = if wanted.me { strip.pop() } else { None };
        let (tiles, more) = with_more(strip, wanted.tiles);
        return Plan { stage: Some(stage), tiles, more, me, me_floats: false };
    }
    if wanted.tiles == 0 {
        let me = wanted.me.then(|| if wanted.phone { area } else { desktop_grid(area, 1)[0] });
        return Plan { me, ..Plan::default() };
    }
    let grid = |n: usize| {
        let shown = room_for(area, n, wanted.phone);
        if wanted.phone {
            phone_grid(area, shown)
        } else {
            desktop_grid(area, shown)
        }
    };
    let rects = grid(wanted.tiles);
    let floats = wanted.me && wanted.corner.unwrap_or(wanted.tiles == 1);
    let (tiles, more) = with_more(rects, wanted.tiles);
    let corner = if floats { free_corner(area, own_size(area, wanted.phone), &tiles, more.map(|(r, _)| r)) } else { None };
    match corner {
        Some(me) => Plan { stage: None, tiles, more, me: Some(me), me_floats: true },
        None if wanted.me => {
            let mut rects = grid(wanted.tiles + 1);
            let me = rects.pop();
            let (tiles, more) = with_more(rects, wanted.tiles);
            Plan { stage: None, tiles, more, me, me_floats: false }
        }
        None => Plan { stage: None, tiles, more, me: None, me_floats: false },
    }
}

#[cfg(test)]
#[path = "call_layout_test.rs"]
mod call_layout_test;
