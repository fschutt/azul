//! The corner marks of QR codes ("stones"): a black square in a white ring in a black ring. A line through one crosses black,
//! white, black, white, black in the lengths 1 : 1 : 3 : 1 : 1, at any angle.

use crate::{
    geometry::{Perspective, Point},
    picture::{Picture, Run, LOOKED_AT, TAKEN},
    STONES_MAX,
};

/// One corner mark: its corners, its middle, and how it lies in the picture.
#[derive(Debug, Clone)]
pub struct Stone {
    pub corners: [Point; 4],
    pub center: Point,
    pub lies: Perspective,
}

impl Stone {
    pub fn with_corners(corners: [Point; 4]) -> Option<Self> {
        let lies = Perspective::onto(&corners, 7.0, 7.0)?;
        Some(Self { corners, center: lies.map(3.5, 3.5)?, lies })
    }

    /// The pixels of one of its modules: it has seven by seven, and half the product of its diagonals is its area.
    pub fn module(&self) -> i64 {
        let [first, second, third, last] = self.corners;
        third.minus(first).side_of(last.minus(second)).abs() / (2 * 7 * 7)
    }

    /// How many modules `p` lies to the right of the mark's middle and below it, counted with the mark's own edges. The view `lies` also
    /// says how modules get smaller further away, but it has that from the few pixels of one mark: with one corner a pixel off, a place at
    /// the other end of the code seems half as far again as it is. This count knows no depth, and is off by as much as the edges are.
    pub fn straight(&self, p: Point) -> (f64, f64) {
        // Two edges of seven modules each.
        const MODULES: f64 = 14.0;
        let [first, second, third, last] = self.corners;
        let both = |a: Point, b: Point| Point { x: a.x + b.x, y: a.y + b.y };
        let (right, down) = (both(second.minus(first), third.minus(last)), both(last.minus(first), third.minus(second)));
        let away = p.minus(self.center);
        let area = |a: Point, b: Point| f64::from(a.x) * f64::from(b.y) - f64::from(a.y) * f64::from(b.x);
        let whole = area(right, down);
        (MODULES * area(away, down) / whole, MODULES * area(right, away) / whole)
    }
}

/// All corner marks of the picture, from top to bottom; [`STONES_MAX`] at most.
pub fn find(picture: &mut Picture) -> Vec<Stone> {
    let mut stones = Vec::new();
    for y in 0..picture.height() {
        if !picture.pay(picture.width()) {
            break;
        }
        let mut line = Line::new(picture.mark(0, y));
        // One white pixel more, for a mark that touches the edge.
        for x in 1..=picture.width() {
            let Some(crossing) = line.next(picture.mark(x, y)) else {
                continue;
            };
            if is_stone(picture, crossing, y) {
                stones.extend(take(picture, crossing.right, y));
            }
            if stones.len() >= STONES_MAX {
                return stones;
            }
        }
    }
    stones
}

/// Where a line crossed something like a corner mark: a pixel of the ring's left side, of the square, of the ring's right side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Crossing {
    left: usize,
    stone: usize,
    right: usize,
}

/// The last five runs of one colour on a line.
struct Line {
    runs: [usize; 5],
    seen: usize,
    mark: u8,
    run: usize,
    at: usize,
}

impl Line {
    fn new(first: u8) -> Self {
        Self { runs: [0; 5], seen: 0, mark: first, run: 1, at: 0 }
    }

    /// The next pixel; a crossing when it ended one.
    fn next(&mut self, mark: u8) -> Option<Crossing> {
        self.at += 1;
        if self.mark == mark {
            self.run += 1;
            return None;
        }
        self.mark = mark;
        self.runs.rotate_left(1);
        self.runs[4] = self.run;
        self.run = 1;
        self.seen += 1;
        let ended = mark == 0 && self.seen >= 5 && self.is_like_a_stone();
        ended.then(|| Crossing {
            left: self.at - self.runs.iter().sum::<usize>(),
            stone: self.at - self.runs[2..].iter().sum::<usize>(),
            right: self.at - self.runs[4],
        })
    }

    fn is_like_a_stone(&self) -> bool {
        let [a, b, _, c, d] = self.runs;
        let one = (a + b + c + d) / 4;
        let off = one * 3 / 4;
        self.runs.iter().zip([1, 1, 3, 1, 1]).all(|(run, share)| (share * one - off..=share * one + off).contains(run))
    }
}

/// The ring hangs together, the square does not hang on it, neither is taken, and the square has about 37.5 percent of the
/// ring's pixels.
fn is_stone(picture: &mut Picture, crossing: Crossing, y: usize) -> bool {
    let (Some(ring), Some(stone)) = (picture.patch(crossing.right, y), picture.patch(crossing.stone, y)) else {
        return false;
    };
    let share = stone.pixels * 100 / ring.pixels.max(1);
    picture.mark(crossing.left, y) == picture.mark(crossing.right, y) && ring.mark != stone.mark && (11..70).contains(&share)
}

/// Takes the ring at (`x`, `y`), so that no other line finds it again, and measures it.
fn take(picture: &mut Picture, x: usize, y: usize) -> Option<Stone> {
    let start = Run { left: x, right: x, y }.ends()[0];
    // The pixel that is furthest away is a corner.
    let (mut corner, mut furthest) = (start, -1);
    picture.fill((x, y), LOOKED_AT, |run| {
        for end in run.ends() {
            let from_start = end.minus(start);
            let distance = from_start.along(from_start);
            if distance > furthest {
                (corner, furthest) = (end, distance);
            }
        }
    });
    // The opposite one lies furthest the other way, the two others furthest to the sides of that line.
    let line = corner.minus(start);
    let how_far = |p: Point| {
        let (along, aside) = (p.along(line), p.side_of(line));
        [along, aside, -along, -aside]
    };
    let mut corners = [start; 4];
    let mut best = how_far(start);
    picture.fill((x, y), TAKEN, |run| {
        for end in run.ends() {
            for (i, far) in how_far(end).into_iter().enumerate() {
                if far > best[i] {
                    (best[i], corners[i]) = (far, end);
                }
            }
        }
    });
    Stone::with_corners(corners)
}

#[cfg(test)]
#[path = "stones_test.rs"]
mod stones_test;
