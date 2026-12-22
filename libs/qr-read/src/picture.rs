//! The picture in black and white, its connected black patches, and the purse all work on it is paid from.

use core::cell::Cell;

use crate::geometry::Point;

/// What each pixel may cost, in looks at a pixel. An ordinary picture with a code in it takes 5 to 15; one that is made to
/// keep the reader busy ends here, some hundred milliseconds of a phone for 1280 x 720.
const LOOKS_A_PIXEL: u64 = 64;

/// How many patches are told apart at a time: a pixel's byte holds its patch's number above the four marks.
const PATCHES: usize = 251;

const WHITE: u8 = 0;
const BLACK: u8 = 1;
/// The ring of a corner mark that was taken.
pub const TAKEN: u8 = 2;
/// The small mark in the fourth corner of a code.
pub const FOURTH: u8 = 3;
/// The ring of a corner mark while its corners are looked for.
pub const LOOKED_AT: u8 = 4;
/// The first patch's number.
const FIRST_PATCH: u8 = 5;

/// A patch of black pixels that hang together, by its number and its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patch {
    pub mark: u8,
    pub pixels: usize,
}

/// A patch the picture remembers: a pixel of it, to find it again when its number is given to another one.
#[derive(Debug, Clone, Copy)]
struct Known {
    patch: Patch,
    from: (usize, usize),
    used: u64,
}

/// One run of pixels of a patch.
#[derive(Debug, Clone, Copy)]
pub struct Run {
    pub left: usize,
    pub right: usize,
    pub y: usize,
}

impl Run {
    /// Its two ends.
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // a picture's side is at most SIDE_MAX
    pub fn ends(self) -> [Point; 2] {
        [self.left, self.right].map(|x| Point { x: x as i32, y: self.y as i32 })
    }
}

#[derive(Clone)]
pub struct Picture {
    width: usize,
    height: usize,
    marks: Vec<u8>,
    known: Vec<Known>,
    clock: u64,
    purse: Cell<u64>,
}

impl Picture {
    /// The picture in black and white: a pixel is black when it is darker than the pixels around it in its row and the one
    /// above, so that a shadow across a code does not matter.
    pub fn new(width: usize, height: usize, luma: &[u8]) -> Self {
        let span = (width / 8).max(1);
        let mut marks = Vec::with_capacity(width * height);
        let mut around = vec![0_usize; width];
        let (mut from_left, mut from_right) = (0_usize, 0_usize);
        for (y, row) in luma.chunks_exact(width).take(height).enumerate() {
            around.fill(0);
            for x in 0..width {
                let (v, u) = if y % 2 == 0 { (width - 1 - x, x) } else { (x, width - 1 - x) };
                from_left = from_left * (span - 1) / span + usize::from(row[v]);
                from_right = from_right * (span - 1) / span + usize::from(row[u]);
                around[v] += from_left;
                around[u] += from_right;
            }
            marks.extend(row.iter().zip(&around).map(|(pixel, around)| {
                if usize::from(*pixel) < around * (100 - 5) / (200 * span) {
                    BLACK
                } else {
                    WHITE
                }
            }));
        }
        let looks = LOOKS_A_PIXEL * marks.len() as u64;
        Self { width, height, marks, known: Vec::new(), clock: 0, purse: Cell::new(looks) }
    }

    pub const fn width(&self) -> usize {
        self.width
    }

    pub const fn height(&self) -> usize {
        self.height
    }

    /// Pays for `looks` pixels. `false`: the purse is empty, whoever asks gives up.
    pub fn pay(&self, looks: usize) -> bool {
        let left = self.purse.get().saturating_sub(looks as u64);
        self.purse.set(left);
        left > 0
    }

    /// A copy to try something on; what is tried costs this one.
    pub fn try_on<T>(&self, what: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if !self.pay(self.marks.len()) {
            return None;
        }
        let mut copy = self.clone();
        let result = what(&mut copy);
        self.purse.set(copy.purse.get());
        result
    }

    /// The mark of a pixel; a place beside the picture is white.
    pub fn mark(&self, x: usize, y: usize) -> u8 {
        if x < self.width {
            self.marks.get(y * self.width + x).copied().unwrap_or(WHITE)
        } else {
            WHITE
        }
    }

    pub fn is_black(&self, x: usize, y: usize) -> bool {
        self.mark(x, y) != WHITE
    }

    /// Whether the pixel is black, `None` beside the picture.
    pub fn black_at(&self, p: Point) -> Option<bool> {
        let (x, y) = (usize::try_from(p.x).ok()?, usize::try_from(p.y).ok()?);
        (x < self.width && y < self.height).then(|| self.is_black(x, y))
    }

    /// The mark of the picture's pixel nearest to `p`.
    pub fn mark_near(&self, p: Point) -> u8 {
        let within = |v: i32, side: usize| usize::try_from(v).unwrap_or(0).min(side - 1);
        self.mark(within(p.x, self.width), within(p.y, self.height))
    }

    /// The patch the pixel is in; `None` for a white pixel and for one that a corner mark has taken.
    pub fn patch(&mut self, x: usize, y: usize) -> Option<Patch> {
        self.clock += 1;
        let clock = self.clock;
        match self.mark(x, y) {
            BLACK => {
                let number = if self.known.len() < PATCHES {
                    self.known.len()
                } else {
                    // The one that was not asked for the longest is black again, its number is free.
                    let (number, old) = self.known.iter().enumerate().min_by_key(|(_, k)| k.used).map(|(i, k)| (i, *k))?;
                    // (Unless a corner mark took it: then nobody asks for it again.)
                    if self.mark(old.from.0, old.from.1) == old.patch.mark {
                        self.fill(old.from, BLACK, |_| ());
                    }
                    number
                };
                let mark = u8::try_from(number).ok()?.checked_add(FIRST_PATCH)?;
                let mut pixels = 0;
                self.fill((x, y), mark, |run| pixels += run.right - run.left + 1);
                let known = Known { patch: Patch { mark, pixels }, from: (x, y), used: clock };
                match self.known.get_mut(number) {
                    Some(old) => *old = known,
                    None => self.known.push(known),
                }
                Some(known.patch)
            }
            mark => {
                let known = self.known.get_mut(usize::from(mark.checked_sub(FIRST_PATCH)?))?;
                known.used = clock;
                Some(known.patch)
            }
        }
    }

    /// Gives the pixels that hang together with this one another mark, and shows each run of them. A white pixel, and one
    /// that has the mark already, stay as they are.
    pub fn fill(&mut self, (x, y): (usize, usize), to: u8, mut each: impl FnMut(Run)) {
        let from = self.mark(x, y);
        if from == WHITE || from == to || to == WHITE {
            return;
        }
        let mut seeds = vec![(x, y)];
        while let Some((x, y)) = seeds.pop() {
            if self.mark(x, y) != from {
                continue;
            }
            let row = &mut self.marks[y * self.width..(y + 1) * self.width];
            let left = row[..x].iter().rposition(|m| *m != from).map_or(0, |i| i + 1);
            let right = row[x..].iter().position(|m| *m != from).map_or(self.width, |i| x + i) - 1;
            row[left..=right].fill(to);
            if !self.pay(3 * (right - left + 1)) {
                return;
            }
            each(Run { left, right, y });
            for beside in [y.checked_sub(1), Some(y + 1).filter(|y| *y < self.height)].into_iter().flatten() {
                let mut in_run = false;
                for x in left..=right {
                    let same = self.mark(x, beside) == from;
                    if same && !in_run {
                        seeds.push((x, beside));
                    }
                    in_run = same;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "picture_test.rs"]
mod picture_test;
