//! The favicon of a product: the Azlin orb in the color of the product.
//!
//! A page carries the icon of the product it belongs to (`docgen::site_map`). The apps belong to the
//! Workspace. A page that belongs to no product keeps the one `favicon.ico`.
//!
//! For each product three files are written below `/favicons/`: an SVG (`<id>.svg`) and two PNG files,
//! 32 px for the tab and 180 px for the home screen of a phone (`<id>-32.png`, `<id>-180.png`). The blog
//! belongs to no product. It has the same three files under the id `blog`, with an orb of its own.
//!
//! The SVG has the shapes of the logo (`templates/logo.svg`): the disc, its gold edge and the white arrow.
//! Its disc takes the tones of the product ([`orb::accent_tones`]), the same ones that color the orb in the
//! strip.
//!
//! A favicon cannot use the CSS of the page. So the gloss of the page (`.fl-orb-gloss` in `flora.css`) is
//! drawn inside the file, with the numbers of that recipe. Three layers lie on the disc. A soft shadow
//! lies below it. A dark rim runs inside the gold edge. A cap of light sits at the top left. The gold edge
//! is drawn last, over their ends. Each layer is a gradient on a circle or a path. The SVG has no filter, so
//! every renderer draws it the same way, and it stays clear at 16 px. The drawing is a little smaller than the
//! viewBox, to leave room for the shadow.
//!
//! The orb of the blog is the blue disc of the logo with the colors of the liturgical year only at its edge. The
//! disc is built in layers, in this order: the wheel, copies of the wheel that blur it, the blue middle, the dome,
//! the rim, the cap of light, the gold edge, and the arrow with its drop. The wheel is the drawing of the church year,
//! with hard edges and the gold of the site where the white seasons are. A copy of it turned clockwise by a few degrees,
//! laid over it with the opacity 1/2, then 1/3 and so on, makes the mean of the copies. That is a trailing spin blur:
//! the border of two wedges becomes a ramp that is many degrees wide, and the narrow wedges (the Triduum, Pentecost)
//! are only a tint. No copy is turned the other way. The blue covers the wheel up to the last fifth of the radius, so the
//! wheel shows only as a ring at the edge and it is not obvious what the icon stands for. One function (`Cycle::color`)
//! gives the color of a point for the PNG, with the same copies, so both files look the same. The wheel is drawn once, in
//! `<defs>`, and each copy is a `<use>` of it, so a copy costs a few bytes. The nav strip of the blog draws the same wheel
//! inside the logo (`orb::blog_mark`): [`wheel_defs`] and [`wheel_disc`] give its parts.
//!
//! The PNG files are drawn here from the same numbers, with no renderer. Each layer of the SVG is
//! composited again in each sample, six by six in each pixel. The shadow outside the disc has an alpha
//! between 0 and 255. The output depends on nothing but the numbers, so two builds write the same bytes.

use super::{
    apps,
    orb::{self, Tones},
    site_map::SiteMap,
};

/// The sizes of the PNG files, in pixels: the tab, and the home screen of a phone.
pub static SIZES: [u32; 2] = [32, 180];

/// The folder of the icons below the root of the site.
pub static DIR: &str = "/favicons";

/// The id of the orb of the blog. The blog belongs to no product, so the orb has files of its own.
pub static BLOG_ID: &str = "blog";

/// An SVG matrix as `matrix(a b c d e f)` has it: `x' = a x + c y + e`, `y' = b x + d y + f`.
type Matrix = [f64; 6];

/// A color: red, green and blue from 0 to 255.
type Rgb = [f64; 3];

/// The side of the square the logo is drawn in.
static VIEW: f64 = 26.458;
/// The center and the radius of the disc, and the width of its gold edge.
static CENTER: f64 = 13.229;
static RADIUS: f64 = 12.434;
static EDGE: f64 = 1.1815;
/// Where the gold edge starts and where it ends: `RADIUS - EDGE / 2` and `RADIUS + EDGE / 2`.
static INNER: f64 = 11.84325;
static OUTER: f64 = 13.02475;

/// The radial gradient of the disc: `cx, cy, r` and its matrix.
static DISC_GRADIENT: [f64; 3] = [7.0852, 6.1995, 10.268];
static DISC_MATRIX: Matrix = [1.9882, 1.4077, -1.6338, 2.3076, 3.6338, -19.845];

/// The linear gradient of the edge: `x1, y1, x2, y2` and its matrix, then its stops.
static EDGE_LINE: [f64; 4] = [3.8576, 7.9598, 21.816, 18.835];
static EDGE_MATRIX: Matrix = [1.2604, 0.0, 0.0, 1.2604, -3.4443, -3.4443];
static EDGE_STOPS: [(f64, &str); 5] = [
    (0.0, "#bf953f"),
    (0.2598, "#fcf6ba"),
    (0.49454, "#b38728"),
    (0.75112, "#fbf5b7"),
    (1.0, "#aa771c"),
];

/// The arrow: the path of the logo, and the two matrices that place it.
static ARROW_PATH: &str = "m-99.242 110.58-4.4863 8.7261 3.1723 0.01379 1.4449-2.7965 1.6185 2.798 3.2565-0.00718z";
static ARROW_OUTER: Matrix = [1.2604, 0.0, 0.0, 1.2604, -3.5158, -344.46];
static ARROW_INNER: Matrix = [1.3553, 0.0, 0.0, 1.3553, 147.44, 126.88];

/// The outer matrix of the arrow moved down by `ARROW_DROP`: it places the drop of the arrow of the blog.
fn arrow_drop_matrix() -> Matrix {
    let mut m = ARROW_OUTER;
    m[5] += ARROW_DROP;
    m
}
/// The corners of [`ARROW_PATH`], before the two matrices.
static ARROW_CORNERS: [(f64, f64); 6] = [
    (-99.242, 110.58),
    (-103.7283, 119.3061),
    (-100.556, 119.31989),
    (-99.1111, 116.52339),
    (-97.4926, 119.32139),
    (-94.2361, 119.31421),
];

/// Where the logo sits in the icon: 0.9 times as large and 0.5 units up, so that the shadow has room
/// below it. The last two numbers are `CENTER * (1 - 0.9)` and the same minus 0.5. The numbers of the logo
/// above are in the units of the logo. The shadow is in the units of the icon.
static GROUP: Matrix = [0.9, 0.0, 0.0, 0.9, 1.3229, 0.8229];

/// The shadow below the disc, in the units of the icon: a circle `cx, cy, r` with a radial gradient. It
/// lies 0.9 units lower than the disc, so it shows below it and a little at its sides. The stops are
/// (offset, opacity) of black. The page casts `0 1px 3px rgba(0, 0, 0, 0.45)` from the stone.
static SHADOW: [f64; 3] = [13.229, 13.629, 12.6];
static SHADOW_STOPS: [(f64, f64); 2] = [(0.8, 0.42), (1.0, 0.0)];

/// The rim inside the gold edge: a circle `cx, cy, r` of the gradient, in the units of the logo, and its
/// stops (offset, opacity) of black. The page darkens the stone with `inset 0 -4px 7px rgba(0, 0, 0, 0.45)`.
/// That is strong at the bottom and weak at the top. A gradient whose center lies 2.06 units up does the
/// same. The 2.06 are the 4 px of the 46 px stone, scaled to the disc. The 0.42 is the 0.45 of the page,
/// a little less.
static RIM: [f64; 3] = [13.229, 11.169, 11.84325];
static RIM_STOPS: [(f64, f64); 2] = [(0.74, 0.0), (1.0, 0.42)];

/// The dome of the blog orb: a black layer on the gradient of the disc, from nothing at the lit end to
/// 25 percent at the dark end. The orb of a product gets its dome from the two tones of its disc.
static DOME_STOPS: [(f64, f64); 2] = [(0.0, 0.0), (1.0, 0.25)];

/// The cap of light, `.fl-orb-gloss` of the page, as fractions of the diameter of the disc: the sides
/// 11 % in, the top 4 % down, the height 46 %. The corners are `border-radius: 50% 50% 44% 44% / 62% 62% 38% 38%`:
/// the horizontal radius of the top and of the bottom corners as fractions of the width, then the vertical
/// radius of the top and of the bottom corners as fractions of the height.
static GLOSS_BOX: [f64; 3] = [0.11, 0.04, 0.46];
static GLOSS_ROUND: [f64; 4] = [0.5, 0.62, 0.44, 0.38];
/// The gradient of the cap from the top to the bottom: (offset, opacity) of white, from the page.
static GLOSS_STOPS: [(f64, f64); 3] = [(0.0, 0.62), (0.52, 0.22), (1.0, 0.03)];
/// The cap is turned by this angle about the center of the disc, so that it sits at the top left. It is
/// the angle of SVG `rotate`, and a negative angle turns counterclockwise. The stone of the page is lit
/// from the upper left too: `--fl-gem` has its light at 30 % 12 %.
static GLOSS_TILT: f64 = -20.0;

/// The wheel of the liturgical year, clockwise from 12 o'clock: (from, to, color), in degrees.
///
/// The arcs are the drawing of the owner. The first day of Advent is at 0 degrees. One degree is about
/// one day, as 360 degrees stand for 365 days. The calendar fits the drawing. Advent is 4 weeks, about 25
/// days. Christmas time to the Baptism of the Lord is about 18 days. Lent is 40 days of fasting, drawn as
/// 39 degrees. Easter time is 50 days, drawn as 50 degrees. The Triduum is 3 days and Pentecost is 1 day.
/// They are drawn 8 and 7 degrees wide, so that they show as a tint after the spin blur. Ordinary Time pays for
/// it, with 54 and 159 degrees. The days from Ash Wednesday to Pentecost move with the date of Easter, by
/// up to 35 days from year to year. The drawing shows a late Easter, like 20 April 2025.
///
/// The white seasons, Christmas and Easter, are gold, the light gold of the buttons and of the strip of the site
/// (`--fl-gold-t` in `flora.css`), so the edge of the orb and the wheel are of one family.
static CYCLE: [(f64, f64, &str); 8] = [
    (0.0, 25.0, "#6600b3"),
    (25.0, 43.0, "#dcc17c"),
    (43.0, 97.0, "#006000"),
    (97.0, 136.0, "#800080"),
    (136.0, 144.0, "#000000"),
    (144.0, 194.0, "#dcc17c"),
    (194.0, 201.0, "#cc0000"),
    (201.0, 360.0, "#006000"),
];
/// The spin blur: the wheel is drawn this many times, the sharp one and the copies that blur it.
static SPIN_COPIES: usize = 30;
/// Each copy is turned clockwise from the sharp wheel by a multiple of this many degrees: 0, 1, 2 and so on times it.
/// The copies reach 58 degrees, so the border of two wedges is a ramp that wide.
static SPIN_STEP: f64 = 2.0;
/// The blue of the middle is 1 up to this fraction of `RADIUS`, and falls to 0 at `BLUE_REACH`. The blue covers the
/// wheel almost all the way: only the last quarter of the radius shows the colors of the year, and the gold edge
/// lies over its end.
static BLUE_CORE: f64 = 0.72;
static BLUE_REACH: f64 = 0.95;
/// A wedge runs this many degrees under the next one, so there is no seam between them.
static OVERLAP: f64 = 0.6;
/// The radius of the wedges: a little inside the outer edge of the gold, so the gold covers their ends.
static SLICE_RADIUS: f64 = 13.0;

/// The drop of the arrow in the favicon, which has no filter: a copy of the arrow in black, this many units lower and
/// with this opacity. The logo blurs its own (the nav strip draws the logo).
static ARROW_DROP: f64 = 0.9;
static ARROW_DROP_ALPHA: f64 = 0.28;

static BLACK: Rgb = [0.0, 0.0, 0.0];
static WHITE: Rgb = [255.0, 255.0, 255.0];

// ---- small helpers ---------------------------------------------------------------------------------

fn matrix_text(m: &Matrix) -> String {
    format!("matrix({} {} {} {} {} {})", m[0], m[1], m[2], m[3], m[4], m[5])
}

fn apply(m: &Matrix, (x, y): (f64, f64)) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn invert(m: &Matrix) -> Matrix {
    let det = m[0] * m[3] - m[1] * m[2];
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    [a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])]
}

/// A number as the SVG writes it: two decimals at most, no zeros at the end.
fn num(v: f64) -> String {
    let text = format!("{v:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn hex(color: &str) -> Rgb {
    let byte = |i: usize| f64::from(u8::from_str_radix(&color[i..i + 2], 16).unwrap_or(0));
    [byte(1), byte(3), byte(5)]
}

/// A color as `#rrggbb`.
fn hex_text(c: Rgb) -> String {
    let byte = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", byte(c[0]), byte(c[1]), byte(c[2]))
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// 0 up to `from`, 1 from `to`, a smooth S in between.
fn smoothstep(from: f64, to: f64, x: f64) -> f64 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The point `p` turned by `degrees` about the origin as SVG `rotate` does (clockwise on the screen).
fn rotate(p: (f64, f64), degrees: f64) -> (f64, f64) {
    let (s, c) = degrees.to_radians().sin_cos();
    (p.0 * c - p.1 * s, p.0 * s + p.1 * c)
}

/// The value of a gradient with `stops` (offset, value) at `t`: linear between the stops, flat outside.
fn ramp(stops: &[(f64, f64)], t: f64) -> f64 {
    if t <= stops[0].0 {
        return stops[0].1;
    }
    for pair in stops.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if t <= b.0 {
            return a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0);
        }
    }
    stops[stops.len() - 1].1
}

/// True when `p` is inside the polygon `corners` (even-odd).
fn inside(corners: &[(f64, f64)], p: (f64, f64)) -> bool {
    let mut odd = false;
    let mut j = corners.len() - 1;
    for i in 0..corners.len() {
        let (a, b) = (corners[i], corners[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            odd = !odd;
        }
        j = i;
    }
    odd
}

// ---- the layers ------------------------------------------------------------------------------------

/// The opacity of the shadow at the point `p` of the icon (the units of the icon).
fn shadow_alpha(p: (f64, f64)) -> f64 {
    let [x, y, r] = SHADOW;
    ramp(&SHADOW_STOPS, ((p.0 - x).powi(2) + (p.1 - y).powi(2)).sqrt() / r)
}

/// The opacity of the dark rim at the point `q` of the logo (the units of the logo).
fn rim_alpha(q: (f64, f64)) -> f64 {
    let [x, y, r] = RIM;
    ramp(&RIM_STOPS, ((q.0 - x).powi(2) + (q.1 - y).powi(2)).sqrt() / r)
}

/// The cap of light before it is turned: its width, the top of it and its height, in the units of the logo.
fn gloss_box() -> (f64, f64, f64) {
    let [side, top, height] = GLOSS_BOX;
    let diameter = 2.0 * INNER;
    (diameter * (1.0 - 2.0 * side), CENTER - INNER + diameter * top, diameter * height)
}

/// The opacity of the white cap at the point `q` of the logo. The shape is the one of the page: two
/// elliptic corners at the top, two smaller ones at the bottom, with a short flat piece between them.
fn gloss_alpha(q: (f64, f64)) -> f64 {
    let (w, top, h) = gloss_box();
    let [top_x, top_y, bottom_x, bottom_y] = GLOSS_ROUND;
    let (u, y) = rotate((q.0 - CENTER, q.1 - CENTER), -GLOSS_TILT);
    let v = y + CENTER - top;
    if !(0.0..=h).contains(&v) {
        return 0.0;
    }
    let corner = top_y * h;
    let half = if v <= corner {
        let s = (corner - v) / corner;
        top_x * w * (1.0 - s * s).max(0.0).sqrt()
    } else {
        let s = (v - corner) / (bottom_y * h);
        (0.5 - bottom_x) * w + bottom_x * w * (1.0 - s * s).max(0.0).sqrt()
    };
    if u.abs() > half {
        return 0.0;
    }
    ramp(&GLOSS_STOPS, v / h)
}

/// The path of the cap, with the same arcs that `gloss_alpha` tests.
fn gloss_path() -> String {
    let (w, top, h) = gloss_box();
    let [top_x, top_y, bottom_x, bottom_y] = GLOSS_ROUND;
    let (left, right) = (CENTER - w / 2.0, CENTER + w / 2.0);
    let (side, bottom) = (top + top_y * h, top + h);
    let (rx, ry, bx, by) = (top_x * w, top_y * h, bottom_x * w, bottom_y * h);
    let n = num;
    format!(
        "M{} {}A{} {} 0 0 1 {} {}A{} {} 0 0 1 {} {}A{} {} 0 0 1 {} {}L{} {}A{} {} 0 0 1 {} {}z",
        n(left),
        n(side),
        n(rx),
        n(ry),
        n(CENTER),
        n(top),
        n(rx),
        n(ry),
        n(right),
        n(side),
        n(bx),
        n(by),
        n(right - bx),
        n(bottom),
        n(left + bx),
        n(bottom),
        n(bx),
        n(by),
        n(left),
        n(side),
    )
}

// ---- the wheel of the blog ---------------------------------------------------------------------------

/// The weight of the blue at `radius`, a fraction of `RADIUS`: 1 up to `BLUE_CORE`, 0 from `BLUE_REACH` on.
fn blue_weight(radius: f64) -> f64 {
    1.0 - smoothstep(BLUE_CORE, BLUE_REACH, radius)
}

/// The turn of each copy of the wheel, in degrees, in the order they are drawn: the sharp wheel (0), then the copies,
/// each one a step further clockwise than the one before. No copy is turned the other way.
fn spin_offsets() -> Vec<f64> {
    (0..SPIN_COPIES).map(|k| k as f64 * SPIN_STEP).collect()
}

/// The liturgical wheel with its colors read out of [`CYCLE`].
struct Cycle {
    wedges: Vec<(f64, f64, Rgb)>,
    blue: Rgb,
}

impl Cycle {
    fn new() -> Cycle {
        Cycle {
            wedges: CYCLE.iter().map(|(from, to, color)| (*from, *to, hex(color))).collect(),
            blue: hex(&orb::accent_tones("blue").hi),
        }
    }

    /// The color of the wedge that the direction `angle` (degrees, clockwise from 12 o'clock) lies in. The
    /// wedges have hard edges: a wedge starts at its `from` and ends before its `to`.
    fn sharp_color(&self, angle: f64) -> Rgb {
        let angle = angle.rem_euclid(360.0);
        let found = self.wedges.iter().find(|(from, to, _)| angle >= *from && angle < *to);
        found.unwrap_or(&self.wedges[self.wedges.len() - 1]).2
    }

    /// The color of the spun wheel in the direction `angle`: the mean of the sharp wheel and its copies. A copy turned
    /// clockwise by `turn` degrees shows in the direction `angle` what the sharp wheel shows at `angle - turn`, so a
    /// color trails behind the border it started at. The SVG lays the copies over each other with the opacity 1/2, 1/3
    /// and so on, which makes the same mean.
    fn wedge_color(&self, angle: f64) -> Rgb {
        let turns = spin_offsets();
        let mut sum = [0.0; 3];
        for turn in &turns {
            let c = self.sharp_color(angle - turn);
            sum = [sum[0] + c[0], sum[1] + c[1], sum[2] + c[2]];
        }
        let n = turns.len() as f64;
        [sum[0] / n, sum[1] / n, sum[2] / n]
    }

    /// The color at `angle` (degrees, clockwise from 12 o'clock) and `radius` (a fraction of `RADIUS`): the spun
    /// wheel at the edge, and the blue of the logo from the middle out to `BLUE_CORE`. The PNG uses this, and the SVG
    /// draws the same colors with its layers.
    fn color(&self, angle: f64, radius: f64) -> Rgb {
        mix(self.wedge_color(angle), self.blue, blue_weight(radius))
    }
}

/// The point on the circle of the wedges at `angle` degrees clockwise from 12 o'clock.
fn polar(angle: f64) -> (f64, f64) {
    let (s, c) = angle.to_radians().sin_cos();
    (CENTER + SLICE_RADIUS * s, CENTER - SLICE_RADIUS * c)
}

/// The sharp wheel as shapes: a disc in the color of the first wedge, and the other wedges over it as pie slices, in the
/// order of the angle. The disc takes the seam at 12 o'clock, where the last wedge ends and the first begins. Each
/// slice runs a little under the next one, so there is no seam between them either.
fn wedge_copy(cycle: &Cycle) -> String {
    let mut out = format!(
        "<circle cx=\"{CENTER}\" cy=\"{CENTER}\" r=\"{}\" fill=\"{}\"/>",
        num(SLICE_RADIUS),
        hex_text(cycle.wedges[0].2)
    );
    let last = cycle.wedges.len() - 1;
    for (i, (from, to, color)) in cycle.wedges.iter().enumerate().skip(1) {
        let to = if i < last { to + OVERLAP } else { *to };
        let (x0, y0) = polar(*from);
        let (x1, y1) = polar(to);
        out.push_str(&format!(
            "<path d=\"M{} {}L{} {}A{r} {r} 0 {} 1 {} {}z\" fill=\"{}\"/>",
            num(CENTER),
            num(CENTER),
            num(x0),
            num(y0),
            u8::from(to - from > 180.0),
            num(x1),
            num(y1),
            hex_text(*color),
            r = num(SLICE_RADIUS),
        ));
    }
    out
}

/// A number with four decimals at most, no zeros at the end: for the opacity of a copy.
fn num4(v: f64) -> String {
    let text = format!("{v:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The wheel is the group with this id in `<defs>`, and each layer of the blur is a `<use>` of it.
static WHEEL_ID: &str = "wheel";

/// The wheel of the blog and its spin blur, in the units of the logo: the sharp wheel, then each copy turned clockwise
/// about the center of the disc, with the opacity 1/2, 1/3, 1/4 and so on. The copy `k` has the opacity `1 / (k + 1)`, so
/// that the layers make the mean of all copies, and each one weighs the same. The copies are `<use>` of the group in
/// [`wheel_group`].
fn wheel_shapes() -> String {
    let mut out = format!("<use href=\"#{WHEEL_ID}\"/>\n");
    for (k, turn) in spin_offsets().iter().enumerate().skip(1) {
        out.push_str(&format!(
            "<use href=\"#{WHEEL_ID}\" opacity=\"{}\" transform=\"rotate({} {CENTER} {CENTER})\"/>\n",
            num4(1.0 / (k as f64 + 1.0)),
            num(*turn)
        ));
    }
    out
}

/// The sharp wheel as a group with the id of [`WHEEL_ID`], for the `<defs>`.
fn wheel_group(cycle: &Cycle) -> String {
    format!("<g id=\"{WHEEL_ID}\">{}</g>", wedge_copy(cycle))
}

/// The radial gradient of the blue middle: the blue of the logo at the center, with the opacity of `blue_weight` along
/// the radius up to `BLUE_REACH`. The stops are the end of the flat middle and eight steps down along the smooth step.
/// `id` is the id of the gradient.
fn blue_gradient(cycle: &Cycle, id: &str) -> String {
    let mut radii = vec![0.0, BLUE_CORE];
    radii.extend((1..=8_i32).map(|k| BLUE_CORE + (BLUE_REACH - BLUE_CORE) * f64::from(k) / 8.0));
    let stops: String = radii
        .iter()
        .map(|radius| {
            format!(
                "<stop offset=\"{}\" stop-color=\"{}\" stop-opacity=\"{}\"/>",
                num(radius / BLUE_REACH),
                hex_text(cycle.blue),
                num(blue_weight(*radius))
            )
        })
        .collect();
    format!("<radialGradient id=\"{id}\">{stops}</radialGradient>")
}

/// The circle of the blue middle: it ends where the weight of the blue is gone.
fn blue_shape() -> String {
    circle((BLUE_REACH * RADIUS * 100.0).round() / 100.0, "blue")
}

/// What the nav strip of the blog needs in the `<defs>` of the logo: the gradient of the blue middle, with the id `blue`,
/// and the wheel, with the id `wheel`.
pub fn wheel_defs() -> String {
    let cycle = Cycle::new();
    format!("{}\n{}", blue_gradient(&cycle, "blue"), wheel_group(&cycle))
}

/// The gold edge as the logo shows it: the outer half of its stroke. The logo paints the stroke under the fill of the
/// disc, so only the half outside the disc is seen. This ring is that half, over the wheel, which lies under it up to
/// `SLICE_RADIUS`.
fn outer_edge_shape() -> String {
    format!(
        "<circle cx=\"{CENTER}\" cy=\"{CENTER}\" r=\"{}\" fill=\"none\" stroke=\"url(#b)\" stroke-width=\"{}\"/>",
        num(RADIUS + EDGE / 4.0),
        num(EDGE / 2.0)
    )
}

/// The disc of the orb of the blog in the units of the logo, in the order they lie on each other: the wheel and its
/// blur steps, the blue middle, and the gold edge over their ends. The logo of the nav strip puts these in the place
/// of its blue disc. They use what [`wheel_defs`] defines and the gradient `b` (the gold of the logo).
pub fn wheel_disc() -> String {
    format!("{}{}{}", wheel_shapes(), blue_shape(), outer_edge_shape())
}

// ---- the SVG ---------------------------------------------------------------------------------------

/// The stops of a gradient of one color: (offset, opacity) as `<stop>` tags.
fn stops_text(stops: &[(f64, f64)], color: &str) -> String {
    stops
        .iter()
        .map(|(offset, opacity)| {
            format!(
                "<stop offset=\"{}\" stop-color=\"{color}\" stop-opacity=\"{}\"/>",
                num(*offset),
                num(*opacity)
            )
        })
        .collect()
}

/// The gradients both icons share: the gold edge, the shadow, the rim and the cap of light.
fn shared_defs() -> String {
    let [x1, y1, x2, y2] = EDGE_LINE;
    let [rim_x, rim_y, rim_r] = RIM;
    let edge: String = EDGE_STOPS
        .iter()
        .map(|(offset, color)| format!("<stop offset=\"{offset}\" stop-color=\"{color}\"/>"))
        .collect();
    format!(
        "<linearGradient id=\"b\" x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\" gradientTransform=\"{edge_matrix}\" gradientUnits=\"userSpaceOnUse\">{edge}</linearGradient>\n\
         <radialGradient id=\"shadow\">{shadow}</radialGradient>\n\
         <radialGradient id=\"rim\" cx=\"{rim_x}\" cy=\"{rim_y}\" r=\"{rim_r}\" gradientUnits=\"userSpaceOnUse\">{rim}</radialGradient>\n\
         <linearGradient id=\"gloss\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\">{gloss}</linearGradient>\n",
        edge_matrix = matrix_text(&EDGE_MATRIX),
        shadow = stops_text(&SHADOW_STOPS, "#000"),
        rim = stops_text(&RIM_STOPS, "#000"),
        gloss = stops_text(&GLOSS_STOPS, "#fff"),
    )
}

/// The shadow: a circle in the units of the icon.
fn shadow_shape() -> String {
    let [x, y, r] = SHADOW;
    format!("<circle cx=\"{x}\" cy=\"{y}\" r=\"{r}\" fill=\"url(#shadow)\"/>\n")
}

/// A circle of radius `r` about the center of the disc, filled with the gradient `fill`.
fn circle(r: f64, fill: &str) -> String {
    format!("<circle cx=\"{CENTER}\" cy=\"{CENTER}\" r=\"{r}\" fill=\"url(#{fill})\"/>\n")
}

/// The gold edge, drawn last, so that it covers the ends of the layers below it.
fn ring_shape() -> String {
    format!("<circle cx=\"{CENTER}\" cy=\"{CENTER}\" r=\"{RADIUS}\" fill=\"none\" stroke=\"url(#b)\" stroke-width=\"{EDGE}\"/>\n")
}

/// The cap of light, turned about the center of the disc.
fn gloss_shape() -> String {
    format!(
        "<path transform=\"rotate({GLOSS_TILT} {CENTER} {CENTER})\" d=\"{}\" fill=\"url(#gloss)\"/>\n",
        gloss_path()
    )
}

/// The SVG of the icon with the disc in `tones`.
pub fn svg(tones: &Tones) -> String {
    let [cx, cy, r] = DISC_GRADIENT;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {VIEW} {VIEW}\">\n\
         <defs>\n\
         <radialGradient id=\"a\" cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\" gradientTransform=\"{disc}\" gradientUnits=\"userSpaceOnUse\">\
         <stop offset=\"0\" stop-color=\"{hi}\"/><stop offset=\"1\" stop-color=\"{lo}\"/></radialGradient>\n\
         {shared}\
         </defs>\n\
         {shadow}\
         <g transform=\"{group}\">\n\
         {disc_shape}\
         {rim_shape}\
         <g transform=\"{outer}\"><path transform=\"{inner}\" d=\"{ARROW_PATH}\" fill=\"#fff\"/></g>\n\
         {gloss}\
         {ring}\
         </g>\n\
         </svg>\n",
        disc = matrix_text(&DISC_MATRIX),
        shared = shared_defs(),
        shadow = shadow_shape(),
        group = matrix_text(&GROUP),
        disc_shape = circle(RADIUS, "a"),
        rim_shape = circle(RADIUS, "rim"),
        outer = matrix_text(&ARROW_OUTER),
        inner = matrix_text(&ARROW_INNER),
        gloss = gloss_shape(),
        ring = ring_shape(),
        hi = tones.hi,
        lo = tones.lo,
    )
}

/// The arrow of the logo with its drop, as the last shapes of the SVG of the blog. The drop is a copy of the arrow in
/// black with a low opacity, a little lower: the file has no filter to blur it.
fn arrow_shapes() -> String {
    format!(
        "<g transform=\"{dropped}\"><path transform=\"{inner}\" d=\"{ARROW_PATH}\" fill=\"#000\" fill-opacity=\"{ARROW_DROP_ALPHA}\"/></g>\n\
         <g transform=\"{outer}\"><path transform=\"{inner}\" d=\"{ARROW_PATH}\" fill=\"#fff\"/></g>\n",
        dropped = matrix_text(&arrow_drop_matrix()),
        outer = matrix_text(&ARROW_OUTER),
        inner = matrix_text(&ARROW_INNER),
    )
}

/// The SVG of the orb of the blog. The layers lie in this order: the shadow of the disc, the sharp wheel and its blur
/// steps, the blue middle, the dome, the rim, the cap of light, the gold edge, and last the drop of the arrow and the
/// white arrow of the logo. The file holds no filter and no address.
pub fn blog_svg() -> String {
    let [cx, cy, r] = DISC_GRADIENT;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {VIEW} {VIEW}\">\n\
         <defs>\n\
         {wheel_defs}\n\
         <radialGradient id=\"dome\" cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\" gradientTransform=\"{disc}\" gradientUnits=\"userSpaceOnUse\">{dome}</radialGradient>\n\
         {shared}\
         </defs>\n\
         {shadow}\
         <g transform=\"{group}\">\n\
         {wheel}\
         {blue_shape}\
         {dome_shape}\
         {rim_shape}\
         {gloss}\
         {ring}\
         {arrow}\
         </g>\n\
         </svg>\n",
        wheel_defs = wheel_defs(),
        disc = matrix_text(&DISC_MATRIX),
        dome = stops_text(&DOME_STOPS, "#000"),
        shared = shared_defs(),
        shadow = shadow_shape(),
        group = matrix_text(&GROUP),
        wheel = wheel_shapes(),
        blue_shape = blue_shape(),
        dome_shape = circle(RADIUS, "dome"),
        rim_shape = circle(RADIUS, "rim"),
        gloss = gloss_shape(),
        ring = ring_shape(),
        arrow = arrow_shapes(),
    )
}

// ---- the PNG ---------------------------------------------------------------------------------------

/// What fills the disc.
enum Face {
    /// The radial gradient of the two tones of a product, and the white arrow.
    Product { hi: Rgb, lo: Rgb, arrow: Vec<(f64, f64)> },
    /// The blue disc of the blog with the spun liturgical wheel at its edge, on the dome of the disc, and the white
    /// arrow and its drop on top.
    Cycle { cycle: Cycle, arrow: Vec<(f64, f64)>, dropped: Vec<(f64, f64)> },
}

/// What is drawn: the color and the opacity of one point of the icon.
struct Scene {
    face: Face,
    group_inverse: Matrix,
    disc_inverse: Matrix,
    edge_inverse: Matrix,
}

/// The corners of the arrow of the logo, placed by its two matrices (the outer one `outer`).
fn arrow_polygon(outer: &Matrix) -> Vec<(f64, f64)> {
    ARROW_CORNERS.iter().map(|c| apply(outer, apply(&ARROW_INNER, *c))).collect()
}

impl Scene {
    fn new(face: Face) -> Scene {
        Scene {
            face,
            group_inverse: invert(&GROUP),
            disc_inverse: invert(&DISC_MATRIX),
            edge_inverse: invert(&EDGE_MATRIX),
        }
    }

    fn product(tones: &Tones) -> Scene {
        Scene::new(Face::Product { hi: hex(&tones.hi), lo: hex(&tones.lo), arrow: arrow_polygon(&ARROW_OUTER) })
    }

    fn blog() -> Scene {
        Scene::new(Face::Cycle {
            cycle: Cycle::new(),
            arrow: arrow_polygon(&ARROW_OUTER),
            dropped: arrow_polygon(&arrow_drop_matrix()),
        })
    }

    fn edge_color(&self, q: (f64, f64)) -> Rgb {
        let [x1, y1, x2, y2] = EDGE_LINE;
        let (x, y) = apply(&self.edge_inverse, q);
        let (dx, dy) = (x2 - x1, y2 - y1);
        let t = (((x - x1) * dx + (y - y1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        let at = EDGE_STOPS.iter().position(|(o, _)| *o >= t).unwrap_or(EDGE_STOPS.len() - 1).max(1);
        let ((o0, c0), (o1, c1)) = (EDGE_STOPS[at - 1], EDGE_STOPS[at]);
        mix(hex(c0), hex(c1), ((t - o0) / (o1 - o0)).clamp(0.0, 1.0))
    }

    /// Where the point `q` of the logo lies on the gradient of the disc: 0 at its lit center, 1 at its end.
    fn disc_t(&self, q: (f64, f64)) -> f64 {
        let (x, y) = apply(&self.disc_inverse, q);
        let [cx, cy, r] = DISC_GRADIENT;
        (((x - cx).powi(2) + (y - cy).powi(2)).sqrt() / r).clamp(0.0, 1.0)
    }

    /// The color and the opacity at the point `p` of the icon. Outside the disc there is only the shadow.
    /// Inside, the layers come in the order of the SVG. The disc of a product: the face, the rim, the arrow, the cap of
    /// light. The disc of the blog: the face, the rim, the cap of light, then the drop of the arrow and the arrow. The
    /// gold edge lies over the ends of the layers of both.
    fn sample(&self, p: (f64, f64)) -> (Rgb, f64) {
        let q = apply(&self.group_inverse, p);
        let d = ((q.0 - CENTER).powi(2) + (q.1 - CENTER).powi(2)).sqrt();
        if d > OUTER {
            return (BLACK, shadow_alpha(p));
        }
        if d >= INNER {
            return (self.edge_color(q), 1.0);
        }
        let mut color = match &self.face {
            Face::Product { hi, lo, .. } => mix(*hi, *lo, self.disc_t(q)),
            Face::Cycle { cycle, .. } => {
                let angle = (q.0 - CENTER).atan2(CENTER - q.1).to_degrees().rem_euclid(360.0);
                mix(cycle.color(angle, d / RADIUS), BLACK, ramp(&DOME_STOPS, self.disc_t(q)))
            }
        };
        color = mix(color, BLACK, rim_alpha(q));
        match &self.face {
            Face::Product { arrow, .. } => {
                if inside(arrow, q) {
                    color = WHITE;
                }
                color = mix(color, WHITE, gloss_alpha(q));
            }
            Face::Cycle { arrow, dropped, .. } => {
                color = mix(color, WHITE, gloss_alpha(q));
                if inside(dropped, q) {
                    color = mix(color, BLACK, ARROW_DROP_ALPHA);
                }
                if inside(arrow, q) {
                    color = WHITE;
                }
            }
        }
        (color, 1.0)
    }
}

/// The samples of a pixel on each side: six by six.
static SAMPLES: u32 = 6;

/// The pixels of the scene, `size` by `size`, as RGBA bytes with straight alpha. The samples of a pixel
/// are averaged with their opacity, so the shadow and the edge of the disc come out right.
fn render(scene: &Scene, size: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    let scale = VIEW / f64::from(size);
    let n = f64::from(SAMPLES);
    for row in 0..size {
        for col in 0..size {
            let mut sum = [0.0; 3];
            let mut covered = 0.0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let p = (
                        (f64::from(col) + (f64::from(sx) + 0.5) / n) * scale,
                        (f64::from(row) + (f64::from(sy) + 0.5) / n) * scale,
                    );
                    let (c, alpha) = scene.sample(p);
                    sum = [sum[0] + c[0] * alpha, sum[1] + c[1] * alpha, sum[2] + c[2] * alpha];
                    covered += alpha;
                }
            }
            if covered <= 0.0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let byte = |v: f64| (v / covered).round().clamp(0.0, 255.0) as u8;
                let alpha = (covered / (n * n) * 255.0).round().clamp(0.0, 255.0) as u8;
                out.extend_from_slice(&[byte(sum[0]), byte(sum[1]), byte(sum[2]), alpha]);
            }
        }
    }
    out
}

/// The pixels of the icon of a product, `size` by `size`, as RGBA bytes with straight alpha.
pub fn pixels(tones: &Tones, size: u32) -> Vec<u8> {
    render(&Scene::product(tones), size)
}

/// The pixels of the orb of the blog, `size` by `size`, as RGBA bytes with straight alpha.
pub fn blog_pixels(size: u32) -> Vec<u8> {
    render(&Scene::blog(), size)
}

/// A PNG file of RGBA bytes, `size` by `size`.
fn encode(rgba: &[u8], size: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, size, size);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        encoder.set_filter(png::Filter::Adaptive);
        let mut writer = encoder.write_header().map_err(|e| format!("png header: {e}"))?;
        writer.write_image_data(rgba).map_err(|e| format!("png data: {e}"))?;
        writer.finish().map_err(|e| format!("png end: {e}"))?;
    }
    Ok(out)
}

/// The PNG file of the icon, `size` by `size`.
pub fn png(tones: &Tones, size: u32) -> Result<Vec<u8>, String> {
    encode(&pixels(tones, size), size)
}

/// The PNG file of the orb of the blog, `size` by `size`.
pub fn blog_png(size: u32) -> Result<Vec<u8>, String> {
    encode(&blog_pixels(size), size)
}

/// The path of the SVG of a product, from the root of the site.
pub fn svg_path(product: &str) -> String {
    format!("{DIR}/{product}.svg")
}

/// The path of the PNG file of a product with the side `size`.
pub fn png_path(product: &str, size: u32) -> String {
    format!("{DIR}/{product}-{size}.png")
}

/// Every file of the icons as (path from the root of the site, bytes): three for each product of the
/// site map, and three for the orb of the blog.
pub fn files(map: &SiteMap) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = Vec::new();
    for product in &map.products {
        let tones = orb::accent_tones(&product.accent);
        out.push((svg_path(&product.id), svg(&tones).into_bytes()));
        for size in SIZES {
            out.push((png_path(&product.id, size), png(&tones, size)?));
        }
    }
    out.push((svg_path(BLOG_ID), blog_svg().into_bytes()));
    for size in SIZES {
        out.push((png_path(BLOG_ID, size), blog_png(size)?));
    }
    Ok(out)
}

/// The tags of the head for the icon of a product: the SVG for the browsers that draw it, the PNG for
/// those that do not, and the PNG for the home screen of a phone.
pub fn links_for_product(product: &str) -> String {
    format!(
        "<link rel=\"icon\" type=\"image/svg+xml\" sizes=\"any\" href=\"{}\">\n\
         <link rel=\"icon\" type=\"image/png\" sizes=\"{}x{}\" href=\"{}\">\n\
         <link rel=\"apple-touch-icon\" sizes=\"{}x{}\" href=\"{}\">",
        svg_path(product),
        SIZES[0],
        SIZES[0],
        png_path(product, SIZES[0]),
        SIZES[1],
        SIZES[1],
        png_path(product, SIZES[1]),
    )
}

/// The id of the product a page belongs to, for its icon: the apps belong to the Workspace (the site
/// map holds them). A page of no product has none.
pub fn product_of(map: &SiteMap, page_id: &str) -> Option<String> {
    map.product_of(page_id).filter(|p| p.is_public()).map(|p| p.id.clone())
}

/// The tags of the icon of the page `page_id` (the id that lights the navigation), or `default` when
/// the page belongs to no product: the lines every page had before the products had their own. The
/// blog belongs to no product either, but it has an orb of its own.
pub fn links_or(page_id: &str, default: &str) -> String {
    if page_id == BLOG_ID {
        return links_for_product(BLOG_ID);
    }
    match product_of(&apps::site_map(), page_id) {
        Some(product) => links_for_product(&product),
        None => default.to_string(),
    }
}

#[cfg(test)]
#[path = "favicon_test.rs"]
mod favicon_test;
