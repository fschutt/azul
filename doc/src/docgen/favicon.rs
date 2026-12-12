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
//! The orb of the blog has the colors of the liturgical year instead of one color. The wedges are blended
//! into each other, and the middle is blue. The SVG draws them as slices of 4 degrees. One function
//! (`Cycle::color`) gives the color of a slice and of a pixel of the PNG, so both look the same. The blog
//! orb has no arrow. It would hide the blue middle, and its white would vanish on the white wedges.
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
/// They are drawn 8 and 7 degrees wide, so that they stay visible after the blur. Ordinary Time pays for
/// it, with 54 and 159 degrees. The days from Ash Wednesday to Pentecost move with the date of Easter, by
/// up to 35 days from year to year. The drawing shows a late Easter, like 20 April 2025.
static CYCLE: [(f64, f64, &str); 8] = [
    (0.0, 25.0, "#6600b3"),
    (25.0, 43.0, "#ffffff"),
    (43.0, 97.0, "#006000"),
    (97.0, 136.0, "#800080"),
    (136.0, 144.0, "#000000"),
    (144.0, 194.0, "#ffffff"),
    (194.0, 201.0, "#cc0000"),
    (201.0, 360.0, "#006000"),
];
/// The width of the blend across the border of two wedges, in degrees: a smoothstep from 7 degrees before
/// the border to 7 degrees behind it. A narrow wedge keeps about 70 percent of its color in its middle.
static BLEND: f64 = 14.0;
/// The blue weight of the middle falls from 1 at the center to 0 at this fraction of `RADIUS`.
static BLUE_REACH: f64 = 0.45;
/// The SVG draws the wheel as slices of this many degrees, and a slice runs this many degrees under the next.
static SLICE: f64 = 4.0;
static OVERLAP: f64 = 0.6;
/// The radius of the slices: a little inside the outer edge of the gold, so the gold covers their ends.
static SLICE_RADIUS: f64 = 13.0;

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

/// An angle in degrees as the equal angle from -180 up to 180.
fn wrap(degrees: f64) -> f64 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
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

/// The weight of the blue at `radius`, a fraction of `RADIUS`: 1 at the center, 0 from `BLUE_REACH` on.
fn blue_weight(radius: f64) -> f64 {
    1.0 - smoothstep(0.0, BLUE_REACH, radius)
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

    /// The color of the wedges in the direction `angle` (degrees, clockwise from 12 o'clock), blended
    /// across the borders. Each wedge has the weight of a smooth step up at its start and a smooth step
    /// down at its end, each `BLEND` degrees wide and centered on the border. The color is the weighted
    /// mean. Next to a border two wedges share the weight. The wheel closes at 360 degrees.
    fn wedge_color(&self, angle: f64) -> Rgb {
        let half = BLEND / 2.0;
        let mut sum = [0.0; 3];
        let mut weight = 0.0;
        for &(from, to, color) in &self.wedges {
            let a = from + wrap(angle - from);
            let w = smoothstep(from - half, from + half, a) * (1.0 - smoothstep(to - half, to + half, a));
            sum = [sum[0] + color[0] * w, sum[1] + color[1] * w, sum[2] + color[2] * w];
            weight += w;
        }
        [sum[0] / weight, sum[1] / weight, sum[2] / weight]
    }

    /// The color at `angle` (degrees, clockwise from 12 o'clock) and `radius` (a fraction of `RADIUS`): the
    /// blended wedges, pulled toward the blue of the logo near the center. The SVG and the PNG both use this.
    fn color(&self, angle: f64, radius: f64) -> Rgb {
        mix(self.wedge_color(angle), self.blue, blue_weight(radius))
    }
}

/// The point on the circle of the slices at `angle` degrees clockwise from 12 o'clock.
fn polar(angle: f64) -> (f64, f64) {
    let (s, c) = angle.to_radians().sin_cos();
    (CENTER + SLICE_RADIUS * s, CENTER - SLICE_RADIUS * c)
}

/// The wheel as pie slices, drawn in the order of the angle. Neighbor slices of the same color are one
/// path. Each path runs a little under the next one, so there is no seam between them.
fn slices(cycle: &Cycle) -> String {
    let steps = (360.0 / SLICE).round() as usize;
    let colors: Vec<String> = (0..steps)
        .map(|i| hex_text(cycle.color((i as f64 + 0.5) * SLICE, 1.0)))
        .collect();
    let mut out = String::new();
    let mut start = 0;
    while start < steps {
        let mut end = start + 1;
        while end < steps && colors[end] == colors[start] {
            end += 1;
        }
        let from = start as f64 * SLICE;
        let to = end as f64 * SLICE + if end < steps { OVERLAP } else { 0.0 };
        let (x0, y0) = polar(from);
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
            colors[start],
            r = num(SLICE_RADIUS),
        ));
        start = end;
    }
    out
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

/// The SVG of the orb of the blog: the slices of the liturgical wheel, the blue middle with a gradient
/// that falls like `blue_weight`, the dome, the rim, the cap of light, the gold edge and the shadow.
pub fn blog_svg() -> String {
    let cycle = Cycle::new();
    let [cx, cy, r] = DISC_GRADIENT;
    // the blue is a circle that ends where the weight reaches 0, with five stops along the smooth step
    let reach = (BLUE_REACH * RADIUS * 100.0).round() / 100.0;
    let blue_stops: String = (0..=4_i32)
        .map(|k| {
            let t = f64::from(k) / 4.0;
            format!(
                "<stop offset=\"{}\" stop-color=\"{}\" stop-opacity=\"{}\"/>",
                num(t),
                hex_text(cycle.blue),
                num(blue_weight(t * BLUE_REACH))
            )
        })
        .collect();
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {VIEW} {VIEW}\">\n\
         <defs>\n\
         <radialGradient id=\"blue\">{blue_stops}</radialGradient>\n\
         <radialGradient id=\"dome\" cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\" gradientTransform=\"{disc}\" gradientUnits=\"userSpaceOnUse\">{dome}</radialGradient>\n\
         {shared}\
         </defs>\n\
         {shadow}\
         <g transform=\"{group}\">\n\
         {slices}\n\
         {blue_shape}\
         {dome_shape}\
         {rim_shape}\
         {gloss}\
         {ring}\
         </g>\n\
         </svg>\n",
        disc = matrix_text(&DISC_MATRIX),
        dome = stops_text(&DOME_STOPS, "#000"),
        shared = shared_defs(),
        shadow = shadow_shape(),
        group = matrix_text(&GROUP),
        slices = slices(&cycle),
        blue_shape = circle(reach, "blue"),
        dome_shape = circle(RADIUS, "dome"),
        rim_shape = circle(RADIUS, "rim"),
        gloss = gloss_shape(),
        ring = ring_shape(),
    )
}

// ---- the PNG ---------------------------------------------------------------------------------------

/// What fills the disc.
enum Face {
    /// The radial gradient of the two tones of a product, and the white arrow.
    Product { hi: Rgb, lo: Rgb, arrow: Vec<(f64, f64)> },
    /// The liturgical wheel of the blog, on the dome of the disc, with no arrow.
    Cycle(Cycle),
}

/// What is drawn: the color and the opacity of one point of the icon.
struct Scene {
    face: Face,
    group_inverse: Matrix,
    disc_inverse: Matrix,
    edge_inverse: Matrix,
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
        Scene::new(Face::Product {
            hi: hex(&tones.hi),
            lo: hex(&tones.lo),
            arrow: ARROW_CORNERS
                .iter()
                .map(|c| apply(&ARROW_OUTER, apply(&ARROW_INNER, *c)))
                .collect(),
        })
    }

    fn blog() -> Scene {
        Scene::new(Face::Cycle(Cycle::new()))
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
    /// Inside, the layers come in the order of the SVG: the face, the rim, the arrow, the cap of light. The
    /// gold edge lies over their ends.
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
            Face::Cycle(cycle) => {
                let angle = (q.0 - CENTER).atan2(CENTER - q.1).to_degrees().rem_euclid(360.0);
                mix(cycle.color(angle, d / RADIUS), BLACK, ramp(&DOME_STOPS, self.disc_t(q)))
            }
        };
        color = mix(color, BLACK, rim_alpha(q));
        if let Face::Product { arrow, .. } = &self.face {
            if inside(arrow, q) {
                color = WHITE;
            }
        }
        (mix(color, WHITE, gloss_alpha(q)), 1.0)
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
