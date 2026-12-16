//! The favicon of a product: the orb of the nav strip, in its socket, in the color of the product.
//!
//! A page carries the icon of the product it belongs to (`docgen::site_map`). The apps belong to the
//! Workspace. A page that belongs to no product carries the one `favicon.ico`: the orb of the logo ([`ico`]).
//!
//! For each product three files are written below `/favicons/`: an SVG (`<id>.svg`) and two PNG files,
//! 32 px for the tab and 180 px for the home screen of a phone (`<id>-32.png`, `<id>-180.png`). The blog
//! belongs to no product. It has the same three files under the id `blog`, with an orb of its own.
//!
//! Every icon is the orb as the nav strip shows it (`.fl-orb` in `flora.css`), in the light colors of the page: the
//! well it sits in, with the shade of its top lip, the light of its far wall and its border; the gold collar; the stone
//! with the logo; the cap of light; and the glow of the well on the foot of the stone. The socket of the page is 60 px
//! wide and fills the view box of the logo, so a pixel of the page is `LOGO_SIZE / 60` units. A shadow lies below the
//! socket. The disc of a product takes the tones of the product ([`orb::accent_tones`]), and the glow its light edge
//! (`--site-accent-<accent>-glow`).
//!
//! The orb of the blog is the blue of the logo over the wheel of the liturgical year. The blue ends a little inside the
//! gold edge, so a band of the year runs round the rim, and six streaks curl in from that band: three long ones and three
//! short ones between them. Through a streak shows a run of seasons. The edge of the blue is blurred. In the nav strip the
//! streaks turn once in `--fl-orb-turn` and the year stays where it is ([`wheel_defs`], [`wheel_disc`]). The icon is a
//! still of it, with the two stops of the logo and the colors of the year a little lighter, so that it reads at 16 px.
//!
//! The PNG files are drawn here from the same numbers, with no renderer. Each layer of the SVG is composited again in
//! each sample, six by six in each pixel. The blurred edge of the blue is the normal curve of its distance to the
//! shape, which is what a Gaussian blur makes of an edge. The output depends on nothing but the numbers, so two builds
//! write the same bytes.

use super::{
    apps,
    orb::{self, Tones, LOGO_C, LOGO_R, LOGO_RIM, LOGO_SIZE},
    site_map::SiteMap,
};

/// The sizes of the PNG files, in pixels: the tab, and the home screen of a phone.
pub static SIZES: [u32; 2] = [32, 180];

/// The sizes in `favicon.ico`: the ones a browser asks for.
pub static ICO_SIZES: [u32; 3] = [16, 32, 48];

/// The folder of the icons below the root of the site.
pub static DIR: &str = "/favicons";

/// The id of the orb of the blog. The blog belongs to no product, so the orb has files of its own.
pub static BLOG_ID: &str = "blog";

/// The accent whose glow the orb of the blog and `favicon.ico` take: the blue of the logo.
static LOGO_ACCENT: &str = "blue";

/// An SVG matrix as `matrix(a b c d e f)` has it: `x' = a x + c y + e`, `y' = b x + d y + f`.
type Matrix = [f64; 6];

/// A color: red, green and blue from 0 to 255.
type Rgb = [f64; 3];

/// Where the gold edge ends: `LOGO_R + LOGO_RIM / 2`. The logo paints the stroke under the fill of the disc, so only its
/// outer half shows, from `LOGO_R` to `OUTER`.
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

/// The drop of the arrow, which the icon draws with no filter: a copy of the arrow in black, this many units lower and
/// with this opacity. The logo of the nav strip blurs its own.
static ARROW_DROP: f64 = 0.9;
static ARROW_DROP_ALPHA: f64 = 0.28;

/// The outer matrix of the arrow moved down by `ARROW_DROP`: it places the drop of the arrow.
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

/// Where the socket sits in the icon: 0.9 times as large and 0.5 units up, so that the shadow has room below it. The
/// last two numbers are `LOGO_C * (1 - 0.9)` and the same minus 0.5. The socket is drawn in the units of the logo, and
/// the shadow in the units of the icon.
static GROUP: Matrix = [0.9, 0.0, 0.0, 0.9, 1.3229, 0.8229];

/// The shadow below the socket, in the units of the icon: a circle `cx, cy, r` with a radial gradient. It lies 0.9
/// units lower than the socket, so it shows below it and a little at its sides. The stops are (offset, opacity) of
/// `SHADOW_COLOR`: the page casts `0 5px 12px rgba(48, 45, 38, 0.32)` from the well.
static SHADOW: [f64; 3] = [13.229, 13.629, 12.6];
static SHADOW_STOPS: [(f64, f64); 2] = [(0.8, 0.32), (1.0, 0.0)];
static SHADOW_COLOR: &str = "#302d26";

/// The cap of light, `.fl-orb-gloss` of the page, as fractions of the side of the stone, which is the view box of the
/// logo: the sides 11 % in, the top 4 % down, the height 46 %. The corners are `border-radius: 50% 50% 44% 44% / 62% 62% 38% 38%`:
/// the horizontal radius of the top and of the bottom corners as fractions of the width, then the vertical
/// radius of the top and of the bottom corners as fractions of the height.
pub(super) static GLOSS_BOX: [f64; 3] = [0.11, 0.04, 0.46];
pub(super) static GLOSS_ROUND: [f64; 4] = [0.5, 0.62, 0.44, 0.38];
/// The gradient of the cap from the top to the bottom: (offset, opacity) of white, from the page.
static GLOSS_STOPS: [(f64, f64); 3] = [(0.0, 0.62), (0.52, 0.22), (1.0, 0.03)];

// ---- the socket ------------------------------------------------------------------------------------

/// The socket of the page is this many pixels wide (`.fl-orb`). In the icon it fills the view box of the logo.
static SOCKET_PX: f64 = 60.0;
/// The collar and the stone sit this many pixels inside the socket (`.fl-orb-collar`, `.fl-orb-stone`).
static COLLAR_INSET: f64 = 5.0;
static STONE_INSET: f64 = 7.0;

/// The well, `.fl-orb-well`: a gradient from `--fl-pT` at its top to `--fl-rT` at 82 % of its height, and a border
/// of 1 px in `--fl-bd3`. These are the colors of the light page.
static WELL_TOP: &str = "#e4e1da";
static WELL_FOOT: &str = "#faf9f5";
static WELL_FOOT_AT: f64 = 0.82;
static WELL_BORDER: &str = "#9c9890";
static WELL_BORDER_PX: f64 = 1.0;

/// A radial gradient of the page, `radial-gradient(ellipse W% H% at X% Y%, color 0%, transparent R%)`, over a square
/// box: its center and its two radii as fractions of the side of the box, where it ends (`R`), and its opacity at the
/// center.
struct Ellipse {
    at: (f64, f64),
    size: (f64, f64),
    reach: f64,
    alpha: f64,
}

/// The shade the top lip of the well casts into it: `.fl-orb-well-shadow`, in `--fl-recess`.
static RECESS: Ellipse = Ellipse { at: (0.5, -0.16), size: (1.24, 0.8), reach: 0.62, alpha: 0.55 };
static RECESS_COLOR: &str = "#1c1a15";
/// The light the far wall of the well sends back up: `.fl-orb-well-bounce`, in `--fl-bounce`.
static BOUNCE: Ellipse = Ellipse { at: (0.5, 1.14), size: (0.94, 0.54), reach: 0.58, alpha: 0.9 };
static BOUNCE_COLOR: &str = "#ffffff";
/// The light of the well on the foot of the stone, `.fl-orb-edge`, over the box of the stone. Its color is the glow
/// of the product with white mixed in ([`glow_of`]).
static GLOW: Ellipse = Ellipse { at: (0.5, 1.06), size: (0.76, 0.44), reach: 0.58, alpha: 1.0 };
/// `color-mix(in srgb, var(--fl-glow) 70%, white)`: the share of white.
static GLOW_WHITE: f64 = 0.3;

impl Ellipse {
    /// The center and the two radii, over a box that starts at the origin and is `side` wide and high.
    fn geometry(&self, side: f64) -> (f64, f64, f64, f64) {
        (self.at.0 * side, self.at.1 * side, self.size.0 * side, self.size.1 * side)
    }

    /// The opacity at the point `q`: the gradient falls in a straight line from the center to `reach`.
    fn alpha(&self, q: (f64, f64), side: f64) -> f64 {
        let (cx, cy, rx, ry) = self.geometry(side);
        let t = (((q.0 - cx) / rx).powi(2) + ((q.1 - cy) / ry).powi(2)).sqrt();
        self.alpha * (1.0 - t / self.reach).max(0.0)
    }

    /// The gradient as SVG: a circle of the horizontal radius, squeezed to the vertical one about its center.
    fn gradient(&self, id: &str, color: &str, side: f64) -> String {
        let (cx, cy, rx, ry) = self.geometry(side);
        let k = ry / rx;
        format!(
            "<radialGradient id=\"{id}\" cx=\"{}\" cy=\"{}\" r=\"{}\" gradientUnits=\"userSpaceOnUse\" gradientTransform=\"matrix(1 0 0 {} 0 {})\">\
             <stop offset=\"0\" stop-color=\"{color}\" stop-opacity=\"{}\"/><stop offset=\"{}\" stop-color=\"{color}\" stop-opacity=\"0\"/></radialGradient>",
            num4(cx),
            num4(cy),
            num4(rx),
            num4(k),
            num4(cy * (1.0 - k)),
            self.alpha,
            self.reach,
        )
    }
}

/// A shadow of the page that a disc of the socket casts, `box-shadow: 0 <drop>px <blur>px rgba(0, 0, 0, <alpha>)`: the
/// radius of the disc, the drop and the blur in pixels of the page, and the opacity.
struct Cast {
    radius: f64,
    drop: f64,
    blur: f64,
    alpha: f64,
}

/// The collar casts `0 1px 2px rgba(0, 0, 0, 0.4)` on the well, the stone `0 1px 3px rgba(0, 0, 0, 0.45)` on the collar.
static COLLAR_CAST: Cast = Cast { radius: 25.0, drop: 1.0, blur: 2.0, alpha: 0.4 };
static STONE_CAST: Cast = Cast { radius: 23.0, drop: 1.0, blur: 3.0, alpha: 0.45 };

impl Cast {
    /// The circle of the shadow in the units of the logo: `drop` lower than the disc, as far out as the blur reaches.
    fn circle(&self) -> (f64, f64, f64) {
        (LOGO_C, LOGO_C + px(self.drop), px(self.radius + self.blur))
    }

    /// (offset, opacity): full up to the start of the blur, half at the edge of the disc, nothing where the blur ends.
    fn stops(&self) -> [(f64, f64); 3] {
        let end = self.radius + self.blur;
        [((self.radius - self.blur) / end, self.alpha), (self.radius / end, self.alpha / 2.0), (1.0, 0.0)]
    }

    fn alpha_at(&self, q: (f64, f64)) -> f64 {
        let (x, y, r) = self.circle();
        ramp(&self.stops(), dist(q, (x, y)) / r)
    }

    fn gradient(&self, id: &str) -> String {
        let (x, y, r) = self.circle();
        format!(
            "<radialGradient id=\"{id}\" cx=\"{}\" cy=\"{}\" r=\"{}\" gradientUnits=\"userSpaceOnUse\">{}</radialGradient>",
            num4(x),
            num4(y),
            num4(r),
            stops_text(&self.stops(), "#000")
        )
    }

    fn shape(&self, id: &str) -> String {
        let (x, y, r) = self.circle();
        format!("<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"url(#{id})\"/>\n", num4(x), num4(y), num4(r))
    }
}

/// The collar, `.fl-orb-collar`: a disc of metal, `conic-gradient(from 208deg, ...)` with these stops (offset, color).
static COLLAR_FROM: f64 = 208.0;
static COLLAR_STOPS: [(f64, &str); 8] = [
    (0.0, "#8b8058"),
    (0.15, "#efebd3"),
    (0.31, "#a2925f"),
    (0.49, "#55503d"),
    (0.68, "#c6b279"),
    (0.8, "#efebd3"),
    (0.92, "#7a7052"),
    (1.0, "#8b8058"),
];
/// SVG has no conic gradient: the collar is this many wedges, each in the color of its middle. The PNG draws the same
/// wedges.
static COLLAR_WEDGES: u32 = 72;

/// A length of the page, in pixels, in the units of the logo.
fn px(pixels: f64) -> f64 {
    pixels * LOGO_SIZE / SOCKET_PX
}

/// The radius of the collar and of the stone in the units of the logo. The well is the whole socket: `LOGO_C`.
fn collar_r() -> f64 {
    px(SOCKET_PX / 2.0 - COLLAR_INSET)
}
fn stone_r() -> f64 {
    px(SOCKET_PX / 2.0 - STONE_INSET)
}

/// The stone holds the logo: the view box of the logo, scaled into the stone about its center.
fn stone_matrix() -> Matrix {
    let k = 1.0 - 2.0 * STONE_INSET / SOCKET_PX;
    let t = LOGO_C * (1.0 - k);
    [k, 0.0, 0.0, k, t, t]
}

/// The color of the collar in the direction `angle` (degrees, clockwise from 12 o'clock), as the page has it.
fn collar_color(angle: f64) -> Rgb {
    color_ramp(&COLLAR_STOPS, (angle - COLLAR_FROM).rem_euclid(360.0) / 360.0)
}

/// The color of the wedge of the collar that the direction `angle` lies in.
fn collar_wedge_color(angle: f64) -> Rgb {
    let step = 360.0 / f64::from(COLLAR_WEDGES);
    collar_color(((angle.rem_euclid(360.0) / step).floor() + 0.5) * step)
}

/// The glow of the well on the foot of the stone for an accent: `color-mix(in srgb, var(--fl-glow) 70%, white)`, where
/// `--fl-glow` is `--site-accent-<accent>-glow` of `flora.css`.
pub fn glow_of(accent: &str) -> [f64; 3] {
    let [r, g, b] = orb::token(orb::FLORA, &format!("{accent}-glow"))
        .unwrap_or_else(|| panic!("flora.css has no glow for the accent `{accent}`"));
    mix([f64::from(r), f64::from(g), f64::from(b)], WHITE, GLOW_WHITE)
}

// ---- the orb of the blog -----------------------------------------------------------------------------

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
/// The colors are the traditional ones, strong: violet, green, purple, black and red. The white seasons, Christmas
/// and Easter, are gold, the light gold of the buttons and of the strip of the site (`--fl-gold-t` in `flora.css`),
/// so the edge of the orb and the wheel are of one family.
static CYCLE: [(f64, f64, &str); 8] = [
    (0.0, 25.0, "#7a1fd6"),
    (25.0, 43.0, "#dcc17c"),
    (43.0, 97.0, "#0b8a2b"),
    (97.0, 136.0, "#9b1b9b"),
    (136.0, 144.0, "#000000"),
    (144.0, 194.0, "#dcc17c"),
    (194.0, 201.0, "#e01010"),
    (201.0, 360.0, "#0b8a2b"),
];
/// The spin blur: the wheel is drawn this many times, the sharp one and the copies that blur it.
static SPIN_COPIES: usize = 30;
/// Each copy is turned clockwise from the sharp wheel by a multiple of this many degrees: 0, 1, 2 and so on times it.
/// The copies reach 58 degrees, so the border of two wedges is a ramp that wide.
static SPIN_STEP: f64 = 2.0;
/// A wedge runs this many degrees under the next one, so there is no seam between them.
static OVERLAP: f64 = 0.6;
/// The radius of the wedges: a little inside the outer edge of the gold, so the gold covers their ends.
static SLICE_RADIUS: f64 = 13.0;

/// How the orb of the blog is drawn.
struct Look {
    /// How far the colors of the year move to white.
    lift: f64,
    /// The stops of the blue, (offset, color), on the gradient of the disc of the logo.
    blue: &'static [(f64, &'static str)],
    /// True when the streaks turn: the class `fl-orb-swirl` of `flora.css` turns them.
    turning: bool,
}

/// The blue of the nav strip, lit like the logo: light at the top left, deep at the bottom right, and dark enough under
/// the white arrow.
static NAV_BLUE: [(f64, &str); 4] = [(0.0, "#3a95f0"), (0.35, "#0b5bbd"), (0.75, "#021a5c"), (1.0, "#00052e")];
/// The blue of the icon: the two stops of the logo.
static ICON_BLUE: [(f64, &str); 2] = [(0.0, "#0071d3"), (1.0, "#000741")];
/// The nav strip: the colors as they are, the streaks turning.
static NAV: Look = Look { lift: 0.0, blue: &NAV_BLUE, turning: true };
/// The icon: still, with the colors of the year 30 % of the way to white, so that they read at 16 px.
static ICON: Look = Look { lift: 0.3, blue: &ICON_BLUE, turning: false };

/// The blue ends at this radius, so a band of the year runs round the rim.
static SWIRL_EDGE: f64 = 11.3;
/// The blur of the edge of the blue: the standard deviation of the Gaussian, in the units of the logo.
static SWIRL_BLUR: f64 = 1.2;

/// A streak starts at the radius `STREAK_START`, in the direction `from` (degrees, clockwise from 12 o'clock), `wide`
/// units wide, and curls `bend` degrees clockwise inwards to the radius `inner`, `thin` units wide there. Each one is
/// drawn three times, 120 degrees apart.
struct Streak {
    from: f64,
    bend: f64,
    inner: f64,
    wide: f64,
    thin: f64,
}
/// The three long streaks and the three short ones between them.
static STREAKS: [Streak; 2] = [
    Streak { from: 0.0, bend: 110.0, inner: 5.0, wide: 5.2, thin: 0.9 },
    Streak { from: 60.0, bend: 80.0, inner: 8.0, wide: 3.2, thin: 0.6 },
];
static STREAK_START: f64 = 12.2;
/// A streak is drawn as this many straight pieces, each as wide as its start.
static STREAK_STEPS: usize = 12;
/// The curl grows towards the inner end: at the fraction `t` of a streak the angle is `from + bend * t^STREAK_CURL`.
static STREAK_CURL: f64 = 1.3;

/// A straight piece of a streak: its two ends and its width.
type Piece = ((f64, f64), (f64, f64), f64);

/// Every piece of every streak, in the units of the logo.
fn streak_pieces() -> Vec<Piece> {
    let mut out = Vec::new();
    for streak in &STREAKS {
        for turn in [0.0, 120.0, 240.0] {
            let point = |k: usize| {
                let t = k as f64 / STREAK_STEPS as f64;
                let angle = streak.from + turn + streak.bend * t.powf(STREAK_CURL);
                let radius = STREAK_START - (STREAK_START - streak.inner) * t;
                (polar_at(angle, radius), streak.wide + (streak.thin - streak.wide) * t)
            };
            for k in 0..STREAK_STEPS {
                let ((a, width), (b, _)) = (point(k), point(k + 1));
                out.push((a, b, width));
            }
        }
    }
    out
}

/// How much the blue covers the wheel at the point `s` of the logo: about 1 deep inside the shape of the blue, about 0
/// outside it, and between them the normal curve of the signed distance to its edge. The shape is the disc of
/// `SWIRL_EDGE` less the streaks. The SVG blurs that shape with a Gaussian of `SWIRL_BLUR`; the logistic curve here is
/// the normal curve within a hundredth.
fn swirl_weight(pieces: &[Piece], s: (f64, f64)) -> f64 {
    let disc = dist(s, (LOGO_C, LOGO_C)) - SWIRL_EDGE;
    if disc > 6.0 * SWIRL_BLUR {
        return 0.0;
    }
    let streak = pieces.iter().map(|(a, b, w)| segment_distance(s, *a, *b) - w / 2.0).fold(f64::MAX, f64::min);
    let signed = disc.max(-streak);
    1.0 / (1.0 + (1.702 * signed / SWIRL_BLUR).exp())
}

/// The turn of each copy of the wheel, in degrees, in the order they are drawn: the sharp wheel (0), then the copies,
/// each one a step further clockwise than the one before. No copy is turned the other way.
fn spin_offsets() -> Vec<f64> {
    (0..SPIN_COPIES).map(|k| k as f64 * SPIN_STEP).collect()
}

/// A color moved `lift` of the way to white. Black stays black: the Triduum is no gray.
fn lighter(c: Rgb, lift: f64) -> Rgb {
    if c == BLACK {
        c
    } else {
        mix(c, WHITE, lift)
    }
}

/// The liturgical wheel with its colors read out of [`CYCLE`].
struct Cycle {
    wedges: Vec<(f64, f64, Rgb)>,
}

impl Cycle {
    /// The wheel with each color moved `lift` of the way to white.
    fn new(lift: f64) -> Cycle {
        Cycle { wedges: CYCLE.iter().map(|(from, to, color)| (*from, *to, lighter(hex(color), lift))).collect() }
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
}

/// The point at `angle` degrees clockwise from 12 o'clock and `radius` units from the center of the logo.
fn polar_at(angle: f64, radius: f64) -> (f64, f64) {
    let (s, c) = angle.to_radians().sin_cos();
    (LOGO_C + radius * s, LOGO_C - radius * c)
}

/// The point on the circle of the wedges at `angle` degrees clockwise from 12 o'clock.
fn polar(angle: f64) -> (f64, f64) {
    polar_at(angle, SLICE_RADIUS)
}

/// The sharp wheel as shapes: a disc in the color of the first wedge, and the other wedges over it as pie slices, in the
/// order of the angle. The disc takes the seam at 12 o'clock, where the last wedge ends and the first begins. Each
/// slice runs a little under the next one, so there is no seam between them either.
fn wedge_copy(cycle: &Cycle) -> String {
    let mut out = format!(
        "<circle cx=\"{LOGO_C}\" cy=\"{LOGO_C}\" r=\"{}\" fill=\"{}\"/>",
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
            num(LOGO_C),
            num(LOGO_C),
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

/// The wheel is the group with this id in `<defs>`, and each layer of the blur is a `<use>` of it.
static WHEEL_ID: &str = "wheel";

/// The wheel of the blog and its spin blur, in the units of the logo: the sharp wheel, then each copy turned clockwise
/// about the center of the disc, with the opacity 1/2, 1/3, 1/4 and so on. The copy `k` has the opacity `1 / (k + 1)`, so
/// that the layers make the mean of all copies, and each one weighs the same.
fn wheel_shapes() -> String {
    let mut out = format!("<use href=\"#{WHEEL_ID}\"/>\n");
    for (k, turn) in spin_offsets().iter().enumerate().skip(1) {
        out.push_str(&format!(
            "<use href=\"#{WHEEL_ID}\" opacity=\"{}\" transform=\"rotate({} {LOGO_C} {LOGO_C})\"/>\n",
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

/// The gradient of the blue, with the id `blue`: the geometry of the disc of the logo, the stops of `look`.
fn blue_gradient(look: &Look) -> String {
    let [cx, cy, r] = DISC_GRADIENT;
    let stops: String = look.blue.iter().map(|(offset, color)| format!("<stop offset=\"{offset}\" stop-color=\"{color}\"/>")).collect();
    format!(
        "<radialGradient id=\"blue\" cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\" gradientTransform=\"{}\" gradientUnits=\"userSpaceOnUse\">{stops}</radialGradient>",
        matrix_text(&DISC_MATRIX)
    )
}

/// The mask of the blue, with the id `swirl`, and its blur, with the id `soft`: a white disc of `SWIRL_EDGE` less the
/// streaks in black, blurred. In the nav strip the group of the streaks has the class that turns it.
fn swirl_defs(look: &Look) -> String {
    let pieces: String = streak_pieces()
        .iter()
        .map(|(a, b, w)| {
            format!(
                "<path d=\"M{} {}L{} {}\" stroke-width=\"{}\"/>",
                num(a.0),
                num(a.1),
                num(b.0),
                num(b.1),
                num(*w)
            )
        })
        .collect();
    let class = if look.turning { " class=\"fl-orb-swirl\"" } else { "" };
    format!(
        "<filter id=\"soft\" filterUnits=\"userSpaceOnUse\" x=\"-4\" y=\"-4\" width=\"{reach}\" height=\"{reach}\"><feGaussianBlur stdDeviation=\"{SWIRL_BLUR}\"/></filter>\n\
         <mask id=\"swirl\" maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" width=\"{LOGO_SIZE}\" height=\"{LOGO_SIZE}\"><g{class}><g filter=\"url(#soft)\">\
         <circle cx=\"{LOGO_C}\" cy=\"{LOGO_C}\" r=\"{SWIRL_EDGE}\" fill=\"#fff\"/><g stroke=\"#000\" stroke-linecap=\"round\">{pieces}</g></g></g></mask>",
        reach = num(LOGO_SIZE + 8.0),
    )
}

/// What the disc of the blog needs in the `<defs>`, drawn as `look`: the blue (`blue`), the wheel (`wheel`), the mask
/// of the blue (`swirl`) and its blur (`soft`).
fn defs_of(look: &Look) -> String {
    format!("{}\n{}\n{}", blue_gradient(look), wheel_group(&Cycle::new(look.lift)), swirl_defs(look))
}

/// What the nav strip of the blog needs in the `<defs>` of the logo ([`orb::blog_mark`]): the colors as they are, the
/// blue lit like the logo, the streaks turning.
pub fn wheel_defs() -> String {
    defs_of(&NAV)
}

/// The gold edge as the logo shows it: the outer half of its stroke. The logo paints the stroke under the fill of the
/// disc, so only the half outside the disc is seen. This ring is that half, over the wheel, which lies under it up to
/// `SLICE_RADIUS`.
fn outer_edge_shape() -> String {
    format!(
        "<circle cx=\"{LOGO_C}\" cy=\"{LOGO_C}\" r=\"{}\" fill=\"none\" stroke=\"url(#b)\" stroke-width=\"{}\"/>",
        num(LOGO_R + LOGO_RIM / 4.0),
        num(LOGO_RIM / 2.0)
    )
}

/// The disc of the orb of the blog in the units of the logo, in the order they lie on each other: the wheel and its
/// blur steps, the blue through its mask, and the gold edge over their ends. The logo of the nav strip puts these in
/// the place of its blue disc. They use what [`wheel_defs`] defines and the gradient `b` (the gold of the logo).
pub fn wheel_disc() -> String {
    format!(
        "{}<circle cx=\"{LOGO_C}\" cy=\"{LOGO_C}\" r=\"{LOGO_R}\" fill=\"url(#blue)\" mask=\"url(#swirl)\"/>\n{}\n",
        wheel_shapes(),
        outer_edge_shape()
    )
}

static BLACK: Rgb = [0.0, 0.0, 0.0];
static WHITE: Rgb = [255.0, 255.0, 255.0];

// ---- small helpers ---------------------------------------------------------------------------------

fn matrix_text(m: &Matrix) -> String {
    format!("matrix({} {} {} {} {} {})", m[0], m[1], m[2], m[3], m[4], m[5])
}

/// A matrix with numbers of four decimals at most.
fn matrix_short(m: &Matrix) -> String {
    format!("matrix({} {} {} {} {} {})", num4(m[0]), num4(m[1]), num4(m[2]), num4(m[3]), num4(m[4]), num4(m[5]))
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

/// A number with four decimals at most, no zeros at the end.
fn num4(v: f64) -> String {
    let text = format!("{v:.4}");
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

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// The distance of the point `p` from the segment from `a` to `b`.
fn segment_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx * dx + dy * dy;
    let t = if length == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length).clamp(0.0, 1.0) };
    dist(p, (a.0 + t * dx, a.1 + t * dy))
}

/// The direction of the point `q` from the center of the logo, in degrees clockwise from 12 o'clock.
fn angle_of(q: (f64, f64)) -> f64 {
    (q.0 - LOGO_C).atan2(LOGO_C - q.1).to_degrees().rem_euclid(360.0)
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

/// The color of a gradient with the color `stops` (offset, `#rrggbb`) at `t`: linear between the stops, flat outside.
fn color_ramp(stops: &[(f64, &str)], t: f64) -> Rgb {
    if t <= stops[0].0 {
        return hex(stops[0].1);
    }
    for pair in stops.windows(2) {
        let ((o0, c0), (o1, c1)) = (pair[0], pair[1]);
        if t <= o1 {
            return mix(hex(c0), hex(c1), (t - o0) / (o1 - o0));
        }
    }
    hex(stops[stops.len() - 1].1)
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
    ramp(&SHADOW_STOPS, dist(p, (x, y)) / r)
}

/// The cap of light: its width, the top of it and its height, in the units of the logo.
fn gloss_box() -> (f64, f64, f64) {
    let [side, top, height] = GLOSS_BOX;
    (LOGO_SIZE * (1.0 - 2.0 * side), LOGO_SIZE * top, LOGO_SIZE * height)
}

/// The opacity of the white cap at the point `q` of the logo. The shape is the one of the page: two
/// elliptic corners at the top, two smaller ones at the bottom, with a short flat piece between them.
fn gloss_alpha(q: (f64, f64)) -> f64 {
    let (w, top, h) = gloss_box();
    let [top_x, top_y, bottom_x, bottom_y] = GLOSS_ROUND;
    let (u, v) = (q.0 - LOGO_C, q.1 - top);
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
    let (left, right) = (LOGO_C - w / 2.0, LOGO_C + w / 2.0);
    let (side, bottom) = (top + top_y * h, top + h);
    let (rx, ry, bx, by) = (top_x * w, top_y * h, bottom_x * w, bottom_y * h);
    let n = num;
    format!(
        "M{} {}A{} {} 0 0 1 {} {}A{} {} 0 0 1 {} {}A{} {} 0 0 1 {} {}L{} {}A{} {} 0 0 1 {} {}z",
        n(left),
        n(side),
        n(rx),
        n(ry),
        n(LOGO_C),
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

// ---- the SVG ---------------------------------------------------------------------------------------

/// The stops of a gradient of one color: (offset, opacity) as `<stop>` tags.
fn stops_text(stops: &[(f64, f64)], color: &str) -> String {
    stops
        .iter()
        .map(|(offset, opacity)| {
            format!(
                "<stop offset=\"{}\" stop-color=\"{color}\" stop-opacity=\"{}\"/>",
                num4(*offset),
                num4(*opacity)
            )
        })
        .collect()
}

/// The gradients of every icon: the gold edge, the shadow, the cap of light, the well, the shade of its lip, the light of
/// its far wall, the shadows of the collar and of the stone, and the glow on the foot of the stone in `glow`.
fn shared_defs(glow: Rgb) -> String {
    let [x1, y1, x2, y2] = EDGE_LINE;
    let edge: String = EDGE_STOPS
        .iter()
        .map(|(offset, color)| format!("<stop offset=\"{offset}\" stop-color=\"{color}\"/>"))
        .collect();
    format!(
        "<linearGradient id=\"b\" x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\" gradientTransform=\"{edge_matrix}\" gradientUnits=\"userSpaceOnUse\">{edge}</linearGradient>\n\
         <radialGradient id=\"shadow\">{shadow}</radialGradient>\n\
         <linearGradient id=\"gloss\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\">{gloss}</linearGradient>\n\
         <linearGradient id=\"well\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"{WELL_TOP}\"/><stop offset=\"{WELL_FOOT_AT}\" stop-color=\"{WELL_FOOT}\"/></linearGradient>\n\
         {recess}\n{bounce}\n{collar_cast}\n{stone_cast}\n{glow}\n",
        edge_matrix = matrix_text(&EDGE_MATRIX),
        shadow = stops_text(&SHADOW_STOPS, SHADOW_COLOR),
        gloss = stops_text(&GLOSS_STOPS, "#fff"),
        recess = RECESS.gradient("recess", RECESS_COLOR, LOGO_SIZE),
        bounce = BOUNCE.gradient("bounce", BOUNCE_COLOR, LOGO_SIZE),
        collar_cast = COLLAR_CAST.gradient("collar-cast"),
        stone_cast = STONE_CAST.gradient("stone-cast"),
        glow = GLOW.gradient("glow", &hex_text(glow), LOGO_SIZE),
    )
}

/// The shadow below the socket: a circle in the units of the icon.
fn shadow_shape() -> String {
    let [x, y, r] = SHADOW;
    format!("<circle cx=\"{x}\" cy=\"{y}\" r=\"{r}\" fill=\"url(#shadow)\"/>\n")
}

/// The wedges of the collar.
fn collar_shapes() -> String {
    let r = collar_r();
    let step = 360.0 / f64::from(COLLAR_WEDGES);
    let mut out = String::new();
    for i in 0..COLLAR_WEDGES {
        let from = f64::from(i) * step;
        let (x0, y0) = polar_at(from, r);
        let (x1, y1) = polar_at(from + step + OVERLAP, r);
        out.push_str(&format!(
            "<path d=\"M{c} {c}L{} {}A{r} {r} 0 0 1 {} {}z\" fill=\"{}\"/>",
            num(x0),
            num(y0),
            num(x1),
            num(y1),
            hex_text(collar_wedge_color(from)),
            c = num(LOGO_C),
            r = num(r),
        ));
    }
    out.push('\n');
    out
}

/// The socket in the units of the logo, below the stone: the well, the shade of its lip, the light of its far wall and
/// its border; the shadow of the collar and the collar; the shadow of the stone.
fn socket_shapes() -> String {
    let well = |fill: &str| format!("<circle cx=\"{LOGO_C}\" cy=\"{LOGO_C}\" r=\"{LOGO_C}\" fill=\"url(#{fill})\"/>\n");
    format!(
        "{}{}{}<circle cx=\"{LOGO_C}\" cy=\"{LOGO_C}\" r=\"{}\" fill=\"none\" stroke=\"{WELL_BORDER}\" stroke-width=\"{}\"/>\n{}{}{}",
        well("well"),
        well("recess"),
        well("bounce"),
        num4(LOGO_C - px(WELL_BORDER_PX) / 2.0),
        num4(px(WELL_BORDER_PX)),
        COLLAR_CAST.shape("collar-cast"),
        collar_shapes(),
        STONE_CAST.shape("stone-cast"),
    )
}

/// The cap of light.
fn gloss_shape() -> String {
    format!("<path d=\"{}\" fill=\"url(#gloss)\"/>\n", gloss_path())
}

/// The arrow of the logo with its drop: a copy of the arrow in black with a low opacity, a little lower, then the white
/// arrow. The file has no filter to blur the drop.
fn arrow_shapes() -> String {
    format!(
        "<g transform=\"{dropped}\"><path transform=\"{inner}\" d=\"{ARROW_PATH}\" fill=\"#000\" fill-opacity=\"{ARROW_DROP_ALPHA}\"/></g>\n\
         <g transform=\"{outer}\"><path transform=\"{inner}\" d=\"{ARROW_PATH}\" fill=\"#fff\"/></g>\n",
        dropped = matrix_text(&arrow_drop_matrix()),
        outer = matrix_text(&ARROW_OUTER),
        inner = matrix_text(&ARROW_INNER),
    )
}

/// An icon: the shadow, the socket, and in the stone the face of the logo (`face`, with what it needs in `face_defs`),
/// the arrow and its drop, the cap of light and the glow `glow` on the foot of the stone.
fn icon_svg(face_defs: &str, face: &str, glow: Rgb) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {LOGO_SIZE} {LOGO_SIZE}\">\n\
         <defs>\n\
         {face_defs}\n\
         {shared}\
         </defs>\n\
         {shadow}\
         <g transform=\"{group}\">\n\
         {socket}\
         <g transform=\"{stone}\">\n\
         {face}\
         {arrow}\
         {gloss}\
         <circle cx=\"{LOGO_C}\" cy=\"{LOGO_C}\" r=\"{LOGO_C}\" fill=\"url(#glow)\"/>\n\
         </g>\n\
         </g>\n\
         </svg>\n",
        shared = shared_defs(glow),
        shadow = shadow_shape(),
        group = matrix_text(&GROUP),
        socket = socket_shapes(),
        stone = matrix_short(&stone_matrix()),
        arrow = arrow_shapes(),
        gloss = gloss_shape(),
    )
}

/// The SVG of the icon of a product: the disc in `tones`, the glow in `glow`.
pub fn svg(tones: &Tones, glow: [f64; 3]) -> String {
    let [cx, cy, r] = DISC_GRADIENT;
    let defs = format!(
        "<radialGradient id=\"a\" cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\" gradientTransform=\"{}\" gradientUnits=\"userSpaceOnUse\">\
         <stop offset=\"0\" stop-color=\"{}\"/><stop offset=\"1\" stop-color=\"{}\"/></radialGradient>",
        matrix_text(&DISC_MATRIX),
        tones.hi,
        tones.lo
    );
    let face = format!("<circle cx=\"{LOGO_C}\" cy=\"{LOGO_C}\" r=\"{LOGO_R}\" fill=\"url(#a)\"/>\n{}\n", outer_edge_shape());
    icon_svg(&defs, &face, glow)
}

/// The SVG of the orb of the blog: a still of the orb of the nav strip, drawn as [`ICON`].
pub fn blog_svg() -> String {
    icon_svg(&defs_of(&ICON), &wheel_disc(), glow_of(LOGO_ACCENT))
}

// ---- the PNG ---------------------------------------------------------------------------------------

/// What fills the disc of the logo.
enum Face {
    /// The radial gradient of the two tones of a product.
    Product { hi: Rgb, lo: Rgb },
    /// The blue of the logo over the spun wheel of the year, through the swirl.
    Blog { cycle: Cycle, pieces: Vec<Piece> },
}

/// What is drawn: the color and the opacity of one point of the icon.
struct Scene {
    face: Face,
    glow: Rgb,
    arrow: Vec<(f64, f64)>,
    dropped: Vec<(f64, f64)>,
    group_inverse: Matrix,
    stone_inverse: Matrix,
    disc_inverse: Matrix,
    edge_inverse: Matrix,
}

/// The corners of the arrow of the logo, placed by its two matrices (the outer one `outer`).
fn arrow_polygon(outer: &Matrix) -> Vec<(f64, f64)> {
    ARROW_CORNERS.iter().map(|c| apply(outer, apply(&ARROW_INNER, *c))).collect()
}

impl Scene {
    fn new(face: Face, glow: Rgb) -> Scene {
        Scene {
            face,
            glow,
            arrow: arrow_polygon(&ARROW_OUTER),
            dropped: arrow_polygon(&arrow_drop_matrix()),
            group_inverse: invert(&GROUP),
            stone_inverse: invert(&stone_matrix()),
            disc_inverse: invert(&DISC_MATRIX),
            edge_inverse: invert(&EDGE_MATRIX),
        }
    }

    fn product(tones: &Tones, glow: Rgb) -> Scene {
        Scene::new(Face::Product { hi: hex(&tones.hi), lo: hex(&tones.lo) }, glow)
    }

    fn blog() -> Scene {
        Scene::new(Face::Blog { cycle: Cycle::new(ICON.lift), pieces: streak_pieces() }, glow_of(LOGO_ACCENT))
    }

    fn edge_color(&self, s: (f64, f64)) -> Rgb {
        let [x1, y1, x2, y2] = EDGE_LINE;
        let (x, y) = apply(&self.edge_inverse, s);
        let (dx, dy) = (x2 - x1, y2 - y1);
        color_ramp(&EDGE_STOPS, ((x - x1) * dx + (y - y1) * dy) / (dx * dx + dy * dy))
    }

    /// Where the point `s` of the logo lies on the gradient of the disc: 0 at its lit center, 1 at its end.
    fn disc_t(&self, s: (f64, f64)) -> f64 {
        let (x, y) = apply(&self.disc_inverse, s);
        let [cx, cy, r] = DISC_GRADIENT;
        (((x - cx).powi(2) + (y - cy).powi(2)).sqrt() / r).clamp(0.0, 1.0)
    }

    /// The color of the logo at the point `s` of its view box: the disc, the gold edge over it, the drop of the arrow
    /// and the arrow. `None` outside the gold edge, where the logo is clear.
    fn face_color(&self, s: (f64, f64)) -> Option<Rgb> {
        let d = dist(s, (LOGO_C, LOGO_C));
        if d > OUTER {
            return None;
        }
        let mut color = if d >= LOGO_R {
            self.edge_color(s)
        } else {
            match &self.face {
                Face::Product { hi, lo } => mix(*hi, *lo, self.disc_t(s)),
                Face::Blog { cycle, pieces } => mix(
                    cycle.wedge_color(angle_of(s)),
                    color_ramp(ICON.blue, self.disc_t(s)),
                    swirl_weight(pieces, s),
                ),
            }
        };
        if inside(&self.dropped, s) {
            color = mix(color, BLACK, ARROW_DROP_ALPHA);
        }
        if inside(&self.arrow, s) {
            color = WHITE;
        }
        Some(color)
    }

    /// The color and the opacity at the point `p` of the icon. Outside the well there is only the shadow. Inside, the
    /// layers come in the order of the SVG: the well, the shade of its lip, the light of its far wall, its border, the
    /// shadow of the collar, the collar, the shadow of the stone; in the stone the face of the logo, the cap of light
    /// and the glow.
    fn sample(&self, p: (f64, f64)) -> (Rgb, f64) {
        let q = apply(&self.group_inverse, p);
        let d = dist(q, (LOGO_C, LOGO_C));
        if d > LOGO_C {
            return (hex(SHADOW_COLOR), shadow_alpha(p));
        }
        let mut color = mix(hex(WELL_TOP), hex(WELL_FOOT), (q.1 / (WELL_FOOT_AT * LOGO_SIZE)).clamp(0.0, 1.0));
        color = mix(color, hex(RECESS_COLOR), RECESS.alpha(q, LOGO_SIZE));
        color = mix(color, hex(BOUNCE_COLOR), BOUNCE.alpha(q, LOGO_SIZE));
        if d > LOGO_C - px(WELL_BORDER_PX) {
            color = hex(WELL_BORDER);
        }
        color = mix(color, BLACK, COLLAR_CAST.alpha_at(q));
        if d <= collar_r() {
            color = collar_wedge_color(angle_of(q));
        }
        color = mix(color, BLACK, STONE_CAST.alpha_at(q));
        if d <= stone_r() {
            let s = apply(&self.stone_inverse, q);
            if let Some(face) = self.face_color(s) {
                color = face;
            }
            color = mix(color, WHITE, gloss_alpha(s));
            color = mix(color, self.glow, GLOW.alpha(s, LOGO_SIZE));
        }
        (color, 1.0)
    }
}

/// The samples of a pixel on each side: six by six.
static SAMPLES: u32 = 6;

/// The pixels of the scene, `size` by `size`, as RGBA bytes with straight alpha. The samples of a pixel
/// are averaged with their opacity, so the shadow and the edge of the socket come out right.
fn render(scene: &Scene, size: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    let scale = LOGO_SIZE / f64::from(size);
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
pub fn pixels(tones: &Tones, glow: [f64; 3], size: u32) -> Vec<u8> {
    render(&Scene::product(tones, glow), size)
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

/// The PNG file of the icon of a product, `size` by `size`.
pub fn png(tones: &Tones, glow: [f64; 3], size: u32) -> Result<Vec<u8>, String> {
    encode(&pixels(tones, glow, size), size)
}

/// The PNG file of the orb of the blog, `size` by `size`.
pub fn blog_png(size: u32) -> Result<Vec<u8>, String> {
    encode(&blog_pixels(size), size)
}

/// `favicon.ico`, the icon of the pages of no product: the orb of the logo (the blue accent) at each of `ICO_SIZES`,
/// each one stored as a PNG file inside the icon, which every browser reads.
pub fn ico() -> Result<Vec<u8>, String> {
    let scene = Scene::product(&orb::accent_tones(LOGO_ACCENT), glow_of(LOGO_ACCENT));
    let images = ICO_SIZES
        .iter()
        .map(|size| encode(&render(&scene, *size), *size).map(|bytes| (*size, bytes)))
        .collect::<Result<Vec<(u32, Vec<u8>)>, String>>()?;
    // the header: reserved, the type 1 (an icon), the number of images
    let mut out = vec![0, 0, 1, 0];
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    // one entry of 16 bytes per image: width, height, no palette, reserved, one plane, 32 bits, its length and where it starts
    let mut at = 6 + 16 * images.len();
    for (size, bytes) in &images {
        out.extend_from_slice(&[*size as u8, *size as u8, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(at as u32).to_le_bytes());
        at += bytes.len();
    }
    for (_, bytes) in &images {
        out.extend_from_slice(bytes);
    }
    Ok(out)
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
        let glow = glow_of(&product.accent);
        out.push((svg_path(&product.id), svg(&tones, glow).into_bytes()));
        for size in SIZES {
            out.push((png_path(&product.id, size), png(&tones, glow, size)?));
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
