//! Points, lines, and the perspective in which a camera sees a square.

/// A pixel, inside the picture or beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// No point further than this from the picture's corner belongs to a code in it. It keeps every product of two
/// coordinates far inside an i64, and every walk between two points short.
const FAR: i32 = 1 << 14;

impl Point {
    /// The pixel at (`x`, `y`); `None` when it is far beyond the picture, or no place at all.
    fn at(x: f64, y: f64) -> Option<Self> {
        let near = |v: f64| {
            let v = v.round();
            #[allow(clippy::cast_possible_truncation)] // within FAR
            (v.is_finite() && v.abs() <= f64::from(FAR)).then_some(v as i32)
        };
        Some(Self { x: near(x)?, y: near(y)? })
    }

    pub fn minus(self, other: Self) -> Self {
        Self { x: self.x - other.x, y: self.y - other.y }
    }

    /// Twice the area between the two vectors: which side of the line along `along` this one is on.
    pub fn side_of(self, along: Self) -> i64 {
        i64::from(self.y) * i64::from(along.x) - i64::from(self.x) * i64::from(along.y)
    }

    /// How far this vector goes along the other.
    pub fn along(self, other: Self) -> i64 {
        i64::from(self.x) * i64::from(other.x) + i64::from(self.y) * i64::from(other.y)
    }
}

/// How a rectangle lies in the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Perspective(pub [f64; 8]);

impl Perspective {
    /// The one that puts the corners (0, 0), (w, 0), (w, h), (0, h) onto `corners`. `None` for corners that go round the
    /// wrong way or lie on one line.
    pub fn onto(corners: &[Point; 4], w: f64, h: f64) -> Option<Self> {
        let [(x0, y0), (x1, y1), (x2, y2), (x3, y3)] = corners.map(|p| (f64::from(p.x), f64::from(p.y)));
        let area = x2 * y3 - x3 * y2 + (x3 - x2) * y1 + x1 * (y2 - y3);
        let (wden, hden) = (w * area, h * area);
        if wden < f64::EPSILON || hden < f64::EPSILON {
            return None;
        }
        Some(Self([
            (x1 * (x2 * y3 - x3 * y2) + x0 * (-x2 * y3 + x3 * y2 + (x2 - x3) * y1) + x1 * (x3 - x2) * y0) / wden,
            -(x0 * (x2 * y3 + x1 * (y2 - y3) - x2 * y1) - x1 * x3 * y2 + x2 * x3 * y1 + (x1 * x3 - x2 * x3) * y0) / hden,
            x0,
            (y0 * (x1 * (y3 - y2) - x2 * y3 + x3 * y2) + y1 * (x2 * y3 - x3 * y2) + x0 * y1 * (y2 - y3)) / wden,
            (x0 * (y1 * y3 - y2 * y3) + x1 * y2 * y3 - x2 * y1 * y3 + y0 * (x3 * y2 - x1 * y2 + (x2 - x3) * y1)) / hden,
            y0,
            (x1 * (y3 - y2) + x0 * (y2 - y3) + (x2 - x3) * y1 + (x3 - x2) * y0) / wden,
            (-x2 * y3 + x1 * y3 + x3 * y2 + x0 * (y1 - y2) - x3 * y1 + (x2 - x1) * y0) / hden,
        ]))
    }

    /// Where (`u`, `v`) of the rectangle is in the picture.
    pub fn map(&self, u: f64, v: f64) -> Option<Point> {
        let c = &self.0;
        let den = c[6] * u + c[7] * v + 1.0;
        Point::at((c[0] * u + c[1] * v + c[2]) / den, (c[3] * u + c[4] * v + c[5]) / den)
    }

    /// Where the picture's `p` is in the rectangle; not a number where the rectangle has no such place.
    pub fn unmap(&self, p: Point) -> (f64, f64) {
        let c = &self.0;
        let (x, y) = (f64::from(p.x), f64::from(p.y));
        let den = -c[0] * c[7] * y + c[1] * c[6] * y + (c[3] * c[7] - c[4] * c[6]) * x + c[0] * c[4] - c[1] * c[3];
        let u = -(c[1] * (y - c[5]) - c[2] * c[7] * y + (c[5] * c[7] - c[4]) * x + c[2] * c[4]) / den;
        let v = (c[0] * (y - c[5]) - c[2] * c[6] * y + (c[5] * c[6] - c[3]) * x + c[2] * c[3]) / den;
        (u, v)
    }
}

/// Where the line through `p` meets the line through `q`.
pub fn meet(p: [Point; 2], q: [Point; 2]) -> Option<Point> {
    let line = |[from, to]: [Point; 2]| {
        let (a, b) = (f64::from(from.y - to.y), f64::from(to.x - from.x));
        (a, b, a * f64::from(to.x) + b * f64::from(to.y))
    };
    let ((a, b, e), (c, d, f)) = (line(p), line(q));
    let det = a * d - b * c;
    if det == 0.0 {
        return None;
    }
    // Towards 0, as whole numbers divide in the original.
    Point::at(((d * e - b * f) / det).trunc(), ((-c * e + a * f) / det).trunc())
}

/// The pixels of the straight line from one point to another, both ends included (Bresenham).
pub fn walk(from: Point, to: Point) -> impl Iterator<Item = Point> {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let along_x = dx.abs() > dy.abs();
    let (long, short) = if along_x { (dx, dy) } else { (dy, dx) };
    let (long_step, short_step) = (if long < 0 { -1 } else { 1 }, if short < 0 { -1 } else { 1 });
    let (long, short) = (long.abs(), short.abs());
    let mut at = from;
    let mut owed = short;
    (0..=long).map(move |_| {
        let here = at;
        owed += short;
        let turn = owed >= long;
        if turn {
            owed -= long;
        }
        let (dominant, other) = if along_x { (&mut at.x, &mut at.y) } else { (&mut at.y, &mut at.x) };
        *dominant += long_step;
        if turn {
            *other += short_step;
        }
        here
    })
}

#[cfg(test)]
#[path = "geometry_test.rs"]
mod geometry_test;
