//! From corner marks to codes: which three belong together, how many modules lie between them, and how the code lies in the
//! picture.

use crate::{
    decode::Version,
    geometry::{meet, walk, Perspective, Point},
    picture::{Picture, FOURTH},
    stones::Stone,
    CODES_MAX,
};

/// Three corner marks that may belong to one code; the middle one is in the corner between the two others.
pub type Group = [Stone; 3];

/// The groups that look like codes, one mark in one of them only.
pub fn groups(picture: &mut Picture, stones: &[Stone]) -> Vec<Group> {
    let mut used = vec![false; stones.len()];
    let mut groups = Vec::new();
    for corner in 0..stones.len() {
        for (a, b) in neighbours(stones, corner) {
            if used[corner] || groups.len() >= CODES_MAX {
                break;
            }
            if used[a] || used[b] {
                continue;
            }
            let group = [a, corner, b].map(|i| stones[i].clone());
            // Tried on a copy: a wrong group must not mark anything in the picture.
            if picture.try_on(|copy| Place::of(copy, group.clone())).is_some() {
                groups.push(group);
                for i in [a, corner, b] {
                    used[i] = true;
                }
            }
        }
    }
    groups
}

/// The pairs of marks that may lie in the two corners next to `corner`, the ones at the most equal distance first.
fn neighbours(stones: &[Stone], corner: usize) -> Vec<(usize, usize)> {
    /// How much longer one side of a code may look than the other.
    const UNEVEN: f64 = 0.25;
    /// How far beside the straight line a neighbour may lie.
    const ASIDE: f64 = 0.2;

    /// How much shorter the shorter one is: 0 for two that are the same, near 1 for a short one and a long one.
    fn uneven(one: f64, other: f64) -> f64 {
        1.0 - one.min(other) / one.max(other)
    }

    let (mut below, mut beside) = (Vec::new(), Vec::new());
    for (i, other) in stones.iter().enumerate().filter(|(i, _)| *i != corner) {
        let (u, v) = stones[corner].lies.unmap(other.center);
        let (u, v) = ((u - 3.5).abs(), (v - 3.5).abs());
        let (right, down) = stones[corner].straight(other.center);
        if u < ASIDE * v {
            below.push((i, v, down.abs()));
        }
        if v < ASIDE * u {
            beside.push((i, u, right.abs()));
        }
    }
    // The two sides are compared as the mark's view has them and as they are counted straight, and the better answer is taken: the view is
    // right for a code that is seen from the side, the straight count for a code so far away that its marks are a few pixels.
    let mut pairs: Vec<(f64, usize, usize)> = below
        .iter()
        .flat_map(|(a, v, down)| beside.iter().map(move |(b, u, right)| (uneven(*v, *u).min(uneven(*down, *right)), *a, *b)))
        .filter(|(off, ..)| *off < UNEVEN)
        .collect();
    pairs.sort_by(|x, y| x.0.total_cmp(&y.0));
    pairs.into_iter().map(|(_, a, b)| (a, b)).collect()
}

/// Where a code lies in the picture, and how many modules it has.
pub struct Place {
    version: Version,
    lies: Perspective,
}

impl Place {
    /// The place of the code between three marks; `None` when they are not the marks of one code.
    pub fn of(picture: &mut Picture, group: Group) -> Option<Self> {
        let [mut a, mut corner, mut c] = group;
        // The line from A to C, with the corner on its left.
        let from = a.center;
        let mut line = c.center.minus(from);
        if corner.center.minus(from).side_of(line) > 0 {
            core::mem::swap(&mut a, &mut c);
            line = Point { x: -line.x, y: -line.y };
        }
        // Each mark's first corner is the code's top left one.
        for stone in [&mut a, &mut corner, &mut c] {
            *stone = turned(stone, from, line)?;
        }
        let version = version_between(picture, &a, &corner, &c)?;
        let mut fourth = meet([a.corners[0], a.corners[1]], [c.corners[0], c.corners[3]])?;
        if version.0 > 1 {
            fourth = fourth_mark(picture, fourth, &a, &c)?;
            fourth = outermost(picture, fourth, line)?;
        }
        let size = version.modules();
        let across = f64::from(u32::try_from(size - 7).ok()?);
        let first = Perspective::onto(&[corner.corners[0], c.corners[0], fourth, a.corners[0]], across, across)?;
        Some(Self { version, lies: refined(picture, first, version) })
    }
}

/// The mark with its corners counted from the one that is furthest to the left of the line.
fn turned(stone: &Stone, from: Point, line: Point) -> Option<Stone> {
    let mut corners = stone.corners;
    let first = (0..4).min_by_key(|i| corners[*i].minus(from).side_of(line))?;
    corners.rotate_left(first);
    Stone::with_corners(corners)
}

/// The version of the code: the modules between the marks are counted along the two lines of alternating modules.
fn version_between(picture: &Picture, a: &Stone, corner: &Stone, c: &Stone) -> Option<Version> {
    let (to_a, middle, to_c) = (a.lies.map(6.5, 0.5)?, corner.lies.map(6.5, 6.5)?, c.lies.map(0.5, 6.5)?);
    let changes = |to: Point| {
        let marks: Vec<u8> = walk(middle, to).map(|p| picture.mark_near(p)).collect();
        picture.pay(marks.len()).then(|| marks.windows(2).filter(|w| w[0] != w[1]).count())
    };
    let lines = [changes(to_c)?, changes(to_a)?];
    // From mark to mark there are four changes for each version, and four more. A line that strayed into the row beside it has some too many
    // or too few, so one with a multiple of four, eight at least, is believed before it.
    let changes = lines.iter().filter(|n| **n >= 8 && **n % 4 == 0).max().or(lines.iter().max())?;
    let version = (changes + 13).checked_sub(15)? / 4;
    Version::new(version)
}

/// A pixel of the small mark in the code's fourth corner, looked for in a widening spiral around where it should be.
fn fourth_mark(picture: &mut Picture, guess: Point, a: &Stone, c: &Stone) -> Option<Point> {
    /// The spiral covers this many times the area of a module, at most.
    const AREAS: i64 = 100;

    // One module there, as the two marks see it.
    let (u, v) = a.lies.unmap(guess);
    let down = a.lies.map(u, v + 1.0)?.minus(guess);
    let (u, v) = c.lies.unmap(guess);
    let right = c.lies.map(u + 1.0, v)?.minus(guess);
    // Where a module is three pixels wide, a corner that is one pixel off turns the view so far that the module there seems to have half
    // of its pixels. So the modules of the two marks themselves count too.
    let there = [down.side_of(right).abs(), a.module(), c.module()];
    let (least, most) = (*there.iter().min()?, *there.iter().max()?);
    let area = most.checked_mul(AREAS)?;
    let pixels = usize::try_from(least / 2).ok()?..=usize::try_from(most.checked_mul(2)?).ok()?;

    let mut at = guess;
    let mut steps = 1_i64;
    for turn in 0_usize.. {
        if steps * steps >= area || !picture.pay(usize::try_from(steps).ok()?) {
            return None;
        }
        let (dx, dy) = [(1, 0), (0, -1), (-1, 0), (0, 1)][turn % 4];
        for _ in 0..steps {
            if picture.black_at(at) == Some(true) {
                let (x, y) = (usize::try_from(at.x).ok()?, usize::try_from(at.y).ok()?);
                if picture.patch(x, y).is_some_and(|p| pixels.contains(&p.pixels)) {
                    return Some(at);
                }
            }
            at = Point { x: at.x + dx, y: at.y + dy };
        }
        if turn % 2 == 1 {
            steps += 1;
        }
    }
    None
}

/// The corner of the fourth mark's middle that points to the code's inside.
fn outermost(picture: &mut Picture, at: Point, line: Point) -> Option<Point> {
    let (x, y) = (usize::try_from(at.x).ok()?, usize::try_from(at.y).ok()?);
    let (mut best, mut furthest) = (at, at.side_of(line));
    picture.fill((x, y), FOURTH, |run| {
        for end in run.ends() {
            if end.side_of(line) < furthest {
                (best, furthest) = (end, end.side_of(line));
            }
        }
    });
    Some(best)
}

/// The perspective with each of its eight numbers moved a little for as long as the parts every code has fit better.
fn refined(picture: &Picture, mut lies: Perspective, version: Version) -> Perspective {
    let mut best = fit(picture, &lies, version);
    let mut steps = lies.0.map(|v| v * 0.02);
    for _ in 0..5 {
        for (i, step) in steps.iter().enumerate() {
            for step in [-*step, *step] {
                let old = lies.0[i];
                lies.0[i] = old + step;
                let now = fit(picture, &lies, version);
                if now > best {
                    best = now;
                } else {
                    lies.0[i] = old;
                }
            }
        }
        steps = steps.map(|v| v * 0.5);
    }
    lies
}

/// How well the parts every code of this version has are where the perspective says: the more, the better.
fn fit(picture: &Picture, lies: &Perspective, version: Version) -> i32 {
    let look = Look { picture, lies };
    let size = version.side();
    let mut score = 0;
    for i in 0..size - 14 {
        let along = look.cell(i + 7, 6) + look.cell(6, i + 7);
        score += if i % 2 == 0 { -along } else { along };
    }
    for (x, y) in [(3, 3), (size - 4, 3), (3, size - 4)] {
        score += look.cell(x, y) + look.ring(x, y, 1) - look.ring(x, y, 2) + look.ring(x, y, 3);
    }
    let small = |x, y| look.cell(x, y) - look.ring(x, y, 1) + look.ring(x, y, 2);
    let marks: Vec<i32> = version.small_marks().collect();
    let inner = marks.get(1..).unwrap_or_default();
    for m in inner.split_last().map_or(&[][..], |(_, rest)| rest) {
        score += small(6, *m) + small(*m, 6);
    }
    for x in inner {
        score += inner.iter().map(|y| small(*x, *y)).sum::<i32>();
    }
    score
}

struct Look<'a> {
    picture: &'a Picture,
    lies: &'a Perspective,
}

impl Look<'_> {
    /// Nine places in a module: one more for each black one, one less for each white one.
    fn cell(&self, x: i32, y: i32) -> i32 {
        if !self.picture.pay(9) {
            return 0;
        }
        let places = [0.3, 0.5, 0.7];
        let looks = places.iter().flat_map(|v| places.iter().map(move |u| (f64::from(x) + u, f64::from(y) + v)));
        looks
            .filter_map(|(u, v)| self.picture.black_at(self.lies.map(u, v)?))
            .map(|black| if black { 1 } else { -1 })
            .sum()
    }

    /// The modules of a square ring around a module.
    fn ring(&self, x: i32, y: i32, radius: i32) -> i32 {
        (0..radius * 2)
            .map(|i| {
                self.cell(x - radius + i, y - radius)
                    + self.cell(x - radius, y + radius - i)
                    + self.cell(x + radius, y - radius + i)
                    + self.cell(x + radius - i, y + radius)
            })
            .sum()
    }
}

/// The modules of a code, black or white.
pub struct Bits {
    pub version: Version,
    black: Vec<bool>,
}

impl Bits {
    pub fn read(picture: &Picture, place: &Place) -> Self {
        let size = place.version.side();
        let middle = |i: i32| f64::from(i) + 0.5;
        let black = (0..size)
            .flat_map(|y| (0..size).map(move |x| (x, y)))
            .map(|(x, y)| place.lies.map(middle(x), middle(y)).is_some_and(|p| picture.mark_near(p) != 0))
            .collect();
        Self { version: place.version, black }
    }

    pub fn at(&self, y: usize, x: usize) -> bool {
        self.black.get(y * self.version.modules() + x).copied().unwrap_or(false)
    }

    /// The same code seen in a mirror.
    pub fn mirrored(&self) -> Self {
        let size = self.version.modules();
        let black = (0..size * size).map(|i| self.at(i % size, i / size)).collect();
        Self { version: self.version, black }
    }
}
