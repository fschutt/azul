//! The hero picture of ShareDot Pages (`/pages`), drawn by hand and the same on every build.
//!
//! The story: a developer (Developer, Wordpress.sdt) publishes a page file, through Sync, to the
//! Storage Mesh (encrypted). From there a link leads to the Proxy, which serves the page to users.
//! An administrator (Admin, Workspace) points the domain at the Proxy, by the gold dashed arrow.
//! Developer, Storage Mesh and Proxy are each a small group of three orbs of different size. The
//! Storage Mesh group sits in a dashed ring that hugs it.
//!
//! Everything that wobbles takes its numbers from `Rng::new(<name of the element>)`: FNV-1a over the
//! name, then xorshift32. There is no clock and no random source, so two builds give the same bytes.
//! The path coordinates are whole tenths of a unit and are written relative to the pen, so the
//! output does not depend on how a float is printed. The file `doc/sharedot_hero_inline.svg` holds
//! the picture as the approved generator drew it. A test keeps this module byte for byte on it.
//!
//! The colors of the orbs come from `flora.css`: the stops of the disc from [`orb::tones`], the
//! bounce of the well on the lower rim from `--site-accent-<name>-glow`. The colors and the text
//! sizes of the picture are rules of `flora.css` under `.pages-hero-svg`.

use super::orb;

static FLORA_CSS: &str = include_str!("../../templates/flora.css");

/// The size of the picture in units. The text is at least 13 units, so it reads at the width of a
/// phone.
pub const VIEW_W: i32 = 300;
pub const VIEW_H: i32 = 244;

type P = (f64, f64);

// ---- the numbers of the drawing --------------------------------------------------------------------

/// The accents of the orbs, in the order of their gradients: the name in `flora.css` and the letter
/// that the orb of the accent has in its id.
static ACCENTS: [(&str, &str); 4] = [("green", "g"), ("pink", "p"), ("red", "r"), ("black", "k")];

// The mark of `templates/logo.svg`, viewBox 0 0 26.458 26.458.
const LOGO_C: f64 = 13.229;
const LOGO_R: f64 = 12.434;
const LOGO_RIM: f64 = 1.1815;
const LOGO_SIZE: f64 = 26.458;
/// The white A of the logo, its two transforms applied. The shadow is the same shape 1.37 lower.
static LOGO_A: [P; 6] = [(12.79, 4.35), (5.13, 19.26), (10.55, 19.28), (13.01, 14.51), (15.78, 19.29), (21.34, 19.27)];
const LOGO_SHADOW_DY: f64 = 1.37;

/// People: name, head centre x, head centre y, head radius. The first two are the people of the
/// products, the last two are the users.
static PEOPLE: [(&str, f64, f64, f64); 4] = [
    ("developer", 17.0, 56.0, 5.2),
    ("administrator", 76.0, 152.0, 4.0),
    ("user-1", 262.0, 189.0, 3.3),
    ("user-2", 280.0, 198.0, 2.7),
];

/// One orb: its name, its accent, the centre and the diameter.
#[derive(Clone, Copy)]
struct Orb {
    name: &'static str,
    accent: &'static str,
    cx: f64,
    cy: f64,
    d: f64,
}

/// The nine orbs of the three groups, as laid out before the seed moves them a little. The first of a
/// group is the product itself, the biggest, and drawn in front.
static BASE_ORBS: [(&str, &str, f64, f64, f64); 9] = [
    ("code-1", "green", 62.0, 36.0, 44.0),
    ("code-2", "green", 79.8, 69.6, 28.0),
    ("code-3", "green", 51.5, 68.3, 20.0),
    ("store-1", "pink", 216.0, 58.0, 28.0),
    ("store-2", "pink", 200.0, 78.5, 20.0),
    ("store-3", "pink", 222.1, 80.7, 15.0),
    ("proxy-1", "black", 190.0, 186.0, 32.0),
    ("proxy-2", "black", 210.1, 206.9, 23.0),
    ("proxy-3", "black", 187.2, 212.4, 17.0),
];
/// Workspace is one orb, with the administrator, a good way to the right of the Developer group.
static SINGLE_ORBS: [(&str, &str, f64, f64, f64); 1] = [("workspace", "green", 112.0, 148.0, 30.0)];
/// The Sync orbs sit on the arrows: name, diameter.
static SYNC: [(&str, f64); 2] = [("sync-1", 14.0), ("sync-2", 12.0)];
/// The dashed ring round a group: name, room between the ring and the orbs it hugs.
static RINGS: [(&str, f64); 1] = [("store", 5.0)];

/// Where an arrow starts or ends: an orb, a ring or a point.
#[derive(Clone, Copy)]
enum End {
    Orb(&'static str),
    Ring(&'static str),
    At(f64, f64),
}

/// One arrow: name, from, to, bend (how many chord lengths the control point of the curve is off the
/// middle of the chord, > 0 bulges to the right of the way), gold and dashed, the Sync orb on it.
struct Arrow {
    name: &'static str,
    from: End,
    to: End,
    bend: f64,
    gold: bool,
    sync: Option<&'static str>,
}

static ARROWS: [Arrow; 4] = [
    Arrow { name: "publish", from: End::Orb("code-1"), to: End::Ring("store"), bend: -0.10, gold: false, sync: Some("sync-1") },
    Arrow { name: "serve", from: End::Ring("store"), to: End::Orb("proxy-1"), bend: 0.16, gold: false, sync: Some("sync-2") },
    Arrow { name: "visit", from: End::Orb("proxy-1"), to: End::At(246.0, 190.0), bend: -0.12, gold: false, sync: None },
    Arrow { name: "domain", from: End::Orb("workspace"), to: End::Orb("proxy-1"), bend: -0.15, gold: true, sync: None },
];

/// Labels: x, y, class, text. The ones on the Sync orbs and the two over the ring are placed by [`svg`].
static LABELS: [(f64, f64, &str, &str); 6] = [
    (58.0, 100.0, "pg-role", "Developer"),
    (58.0, 116.0, "pg-prog", "Wordpress.sdt"),
    (195.0, 236.0, "pg-role", "Proxy"),
    (271.0, 226.0, "pg-role", "Users"),
    (94.0, 184.0, "pg-role", "Admin"),
    (94.0, 200.0, "pg-prog", "Workspace"),
];

/// The tiny labels of the Sync orbs: orb, its lines of text, and whether they stand above the orb.
static TAGS: [(&str, &[&str], bool); 2] = [("sync-1", &["Sync"], true), ("sync-2", &["Sync", "via link"], false)];
/// The two lines over a ring: ring, first line (a role), second line (a program line).
static RING_LABELS: [(&str, &str, &str); 1] = [("store", "Storage Mesh", "encrypted")];

/// The description of the picture, the same as its `<title>`.
static ALT: &str = "A developer publishes a page file to encrypted storage with Sync. A proxy serves it to users via a link. \
                    An administrator points the domain at the proxy with Workspace.";

// ---- the seed, the generator of numbers, smooth noise ------------------------------------------------

/// FNV-1a, 32 bit, over the UTF-8 bytes of the name of an element.
pub fn seed_of(name: &str) -> u32 {
    let mut h: u32 = 0x811C_9DC5;
    for b in name.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    h
}

/// xorshift32, seeded by the name of an element.
pub struct Rng {
    s: u32,
}

impl Rng {
    pub fn new(name: &str) -> Rng {
        let seed = seed_of(name);
        let mut r = Rng { s: if seed == 0 { 0x9E37_79B9 } else { seed } };
        r.u();
        r.u();
        r
    }

    pub fn u(&mut self) -> u32 {
        let mut x = self.s;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.s = x;
        x
    }

    /// In [0, 1).
    pub fn f(&mut self) -> f64 {
        f64::from(self.u()) / 4294967296.0
    }

    /// In [lo, hi).
    pub fn r(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.f()
    }

    /// `k` values in [-1, 1).
    pub fn knots(&mut self, k: usize) -> Vec<f64> {
        let mut out = Vec::with_capacity(k);
        for _ in 0..k {
            out.push(self.f() * 2.0 - 1.0);
        }
        out
    }
}

/// Smooth noise: the knots `k` in [-1, 1] joined with a smoothstep, `t` in [0, 1].
pub fn vnoise(k: &[f64], t: f64) -> f64 {
    let x = t * (k.len() - 1) as f64;
    let mut i = x as usize;
    if i >= k.len() - 1 {
        i = k.len() - 2;
    }
    let f = x - i as f64;
    let s = f * f * (3.0 - 2.0 * f);
    k[i] * (1.0 - s) + k[i + 1] * s
}

// ---- the path builder: whole tenths, relative commands ---------------------------------------------

/// One decimal, no trailing zero (for the attributes that are not paths).
pub fn n(x: f64) -> String {
    let s = format!("{x:.1}");
    let s = match s.strip_suffix(".0") {
        Some(short) => short.to_string(),
        None => s,
    };
    if s == "-0" {
        "0".to_string()
    } else {
        s
    }
}

fn pt(p: P) -> String {
    format!("{} {}", n(p.0), n(p.1))
}

/// A coordinate as a whole number of tenths, rounded half away from zero.
pub fn tenths(x: f64) -> i64 {
    if x >= 0.0 {
        (x * 10.0 + 0.5) as i64
    } else {
        -((-x * 10.0 + 0.5) as i64)
    }
}

/// A number of tenths as the shortest text: 15 is 1.5, -4 is -.4, 30 is 3.
pub fn num(v: i64) -> String {
    if v == 0 {
        return "0".to_string();
    }
    let sign = if v < 0 { "-" } else { "" };
    let (w, f) = (v.abs() / 10, v.abs() % 10);
    if f == 0 {
        format!("{sign}{w}")
    } else if w == 0 {
        format!("{sign}.{f}")
    } else {
        format!("{sign}{w}.{f}")
    }
}

/// The `d` of a path, as short as it goes: relative commands, a command letter only when the command
/// changes, no space where a minus sign or a second decimal point says where the number ends.
pub struct Path {
    d: String,
    cur: (i64, i64),
    start: (i64, i64),
    cmd: &'static str,
    tok: String,
}

impl Path {
    pub fn new() -> Path {
        Path { d: String::new(), cur: (0, 0), start: (0, 0), cmd: "", tok: String::new() }
    }

    fn emit(&mut self, cmd: &'static str, vals: &[i64]) {
        let mut s = String::new();
        let mut tok = if cmd == self.cmd { self.tok.clone() } else { String::new() };
        for &v in vals {
            let t = num(v);
            if !tok.is_empty() && !t.starts_with('-') && !(t.starts_with('.') && tok.contains('.')) {
                s.push(' ');
            }
            s.push_str(&t);
            tok = t;
        }
        if cmd != self.cmd {
            self.d.push_str(cmd);
        }
        self.d.push_str(&s);
        self.cmd = cmd;
        self.tok = tok;
    }

    pub fn move_to(&mut self, p: P) {
        let (x, y) = (tenths(p.0), tenths(p.1));
        self.emit("M", &[x, y]);
        self.cur = (x, y);
        self.start = (x, y);
    }

    pub fn quad(&mut self, c: P, e: P) {
        let (cx, cy, ex, ey) = (tenths(c.0), tenths(c.1), tenths(e.0), tenths(e.1));
        let cur = self.cur;
        self.emit("q", &[cx - cur.0, cy - cur.1, ex - cur.0, ey - cur.1]);
        self.cur = (ex, ey);
    }

    pub fn line_to(&mut self, p: P) {
        let (x, y) = (tenths(p.0), tenths(p.1));
        let cur = self.cur;
        self.emit("l", &[x - cur.0, y - cur.1]);
        self.cur = (x, y);
    }

    pub fn close(&mut self) {
        self.d.push('z');
        self.cmd = "z";
        self.tok = String::new();
        self.cur = self.start;
    }

    /// The curve through the points `p[1..]`, the pen being at `p[0]`: quadratic curves with the
    /// points as control points and the midpoints between them as ends, then a line to the last point.
    pub fn chain(&mut self, p: &[P]) {
        for i in 1..p.len() - 1 {
            self.quad(p[i], mid(p[i], p[i + 1]));
        }
        self.line_to(p[p.len() - 1]);
    }

    pub fn text(self) -> String {
        self.d
    }
}

impl Default for Path {
    fn default() -> Path {
        Path::new()
    }
}

fn add(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}

fn mul(a: P, k: f64) -> P {
    (a.0 * k, a.1 * k)
}

fn mid(a: P, b: P) -> P {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
}

fn length(a: P) -> f64 {
    (a.0 * a.0 + a.1 * a.1).sqrt()
}

fn unit(a: P) -> P {
    let d = length(a);
    if d == 0.0 {
        (1.0, 0.0)
    } else {
        (a.0 / d, a.1 / d)
    }
}

fn perp(a: P) -> P {
    (-a.1, a.0)
}

/// A pen stroke along the points `p`, `w[i]` wide at `p[i]`, as a closed outline with round ends. The
/// sides are quadratic curves through the midpoints of the sample points.
pub fn ribbon(p: &[P], w: &[f64]) -> String {
    let m = p.len();
    let tan: Vec<P> = (0..m).map(|i| unit(sub(p[(i + 1).min(m - 1)], p[i.saturating_sub(1)]))).collect();
    let left: Vec<P> = (0..m).map(|i| add(p[i], mul(perp(tan[i]), w[i] / 2.0))).collect();
    let mut right: Vec<P> = (0..m).map(|i| sub(p[i], mul(perp(tan[i]), w[i] / 2.0))).collect();
    let mut d = Path::new();
    d.move_to(left[0]);
    d.chain(&left);
    d.quad(add(p[m - 1], mul(tan[m - 1], w[m - 1] * 0.8)), right[m - 1]);
    right.reverse();
    d.chain(&right);
    d.quad(sub(p[0], mul(tan[0], w[0] * 0.8)), left[0]);
    d.close();
    d.text()
}

/// The width of the pen at `count` points of a stroke: `w0` with a little variation, thinner where
/// the pen comes down and where it lifts.
fn pen(r: &mut Rng, w0: f64, count: usize, taper_in: f64, taper_out: f64) -> Vec<f64> {
    let k = r.knots(4);
    let mut w = Vec::with_capacity(count);
    for i in 0..count {
        let t = if count > 1 { i as f64 / (count - 1) as f64 } else { 0.0 };
        let mut v = 0.86 + 0.18 * vnoise(&k, t);
        if t < taper_in {
            v *= 0.62 + 0.38 * (t / taper_in);
        }
        if t > 1.0 - taper_out {
            v *= 1.0 - 0.34 * ((t - (1.0 - taper_out)) / taper_out);
        }
        w.push(w0 * v);
    }
    w
}

// ---- the hand-drawn pieces ---------------------------------------------------------------------------

fn curve_pt(a: P, c: P, b: P, t: f64) -> P {
    let u = 1.0 - t;
    (u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0, u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1)
}

/// The points of a hand-drawn line from `a` to `b` (a curve of the whiteboard, bent by `bend`, shaken
/// by smooth noise that is zero at the ends), `step` apart, and the unit direction it arrives in.
fn wobbled(r: &mut Rng, a: P, b: P, bend: f64, amp: f64, step: f64) -> (Vec<P>, P) {
    let chord = sub(b, a);
    let ln = length(chord);
    let c = add(mid(a, b), mul(unit(perp(chord)), bend * ln));
    let nrm = unit(perp(chord));
    let k = r.knots(5);
    let count = (((ln / step + 0.5) as i64) + 1).max(5) as usize;
    let mut pts = Vec::with_capacity(count);
    for i in 0..count {
        let t = i as f64 / (count - 1) as f64;
        let q = curve_pt(a, c, b, t);
        let env = 4.0 * t * (1.0 - t);
        pts.push(add(q, mul(nrm, amp * vnoise(&k, t) * env)));
    }
    // the hand misses the point a little
    let dx = r.r(-0.55, 0.55);
    let dy = r.r(-0.55, 0.55);
    pts[0] = add(pts[0], (dx, dy));
    let dx = r.r(-0.7, 0.7);
    let dy = r.r(-0.7, 0.7);
    let last = pts.len() - 1;
    pts[last] = add(pts[last], (dx, dy));
    (pts, unit(sub(b, c)))
}

/// Two short strokes for the head of an arrow, with no triangle. Each starts at a barb and ends at
/// the tip, a little over it.
fn head_strokes(r: &mut Rng, tip: P, d: P, w0: f64) -> String {
    let nrm = perp(d);
    let mut out = String::new();
    for sign in [1.0, -1.0] {
        let back = r.r(7.0, 9.8);
        let side = r.r(3.6, 5.1);
        let barb = add(sub(tip, mul(d, back)), mul(nrm, sign * side));
        let over = r.r(0.15, 1.1);
        let end = add(tip, mul(d, over));
        let bow = mul(nrm, sign * r.r(-0.4, 0.7));
        let pts = [barb, add(mid(barb, end), bow), end];
        let w = pen(r, w0 * 0.95, 3, 0.3, 0.3);
        out.push_str(&ribbon(&pts, &w));
    }
    out
}

/// The point on the circle `(c, r)` in the direction of `toward`, `gap` outside it.
fn rim(c: P, r: f64, toward: P, gap: f64) -> P {
    let d = unit(sub(toward, c));
    add(c, mul(d, r + gap))
}

/// A line through points, measured by arc length.
struct Along<'a> {
    pts: &'a [P],
    cum: Vec<f64>,
}

impl<'a> Along<'a> {
    fn new(pts: &'a [P]) -> Along<'a> {
        let mut cum = vec![0.0];
        for i in 1..pts.len() {
            let last = cum[cum.len() - 1];
            cum.push(last + length(sub(pts[i], pts[i - 1])));
        }
        Along { pts, cum }
    }

    fn total(&self) -> f64 {
        self.cum[self.cum.len() - 1]
    }

    /// The point at arc length `s`.
    fn at(&self, s: f64) -> P {
        let mut i = 1;
        while i < self.cum.len() - 1 && self.cum[i] < s {
            i += 1;
        }
        let f = if self.cum[i] > self.cum[i - 1] { (s - self.cum[i - 1]) / (self.cum[i] - self.cum[i - 1]) } else { 0.0 };
        add(self.pts[i - 1], mul(sub(self.pts[i], self.pts[i - 1]), f))
    }
}

/// A solid arrow: its path and the points of its shaft.
fn arrow(name: &str, a: P, b: P, bend: f64, w0: f64) -> (String, Vec<P>) {
    let mut r = Rng::new(&format!("arrow:{name}"));
    let amp = r.r(0.85, 1.5);
    let (pts, d) = wobbled(&mut r, a, b, bend, amp, 11.0);
    let w = pen(&mut r, w0, pts.len(), 0.14, 0.22);
    let mut out = ribbon(&pts, &w);
    out.push_str(&head_strokes(&mut r, pts[pts.len() - 1], d, w0));
    (out, pts)
}

/// The same arrow with its shaft cut into dashes of different length.
fn dashed_arrow(name: &str, a: P, b: P, bend: f64, w0: f64) -> (String, Vec<P>) {
    let mut r = Rng::new(&format!("arrow:{name}"));
    let amp = r.r(0.8, 1.3);
    let (dense, d) = wobbled(&mut r, a, b, bend, amp, 2.0);
    let line = Along::new(&dense);
    let total = line.total();
    let mut out = String::new();
    let mut s = 0.0;
    while s < total - 5.0 {
        let e = total.min(s + r.r(5.0, 7.8));
        let scale = r.r(0.9, 1.15);
        let w = pen(&mut r, w0 * scale, 3, 0.3, 0.3);
        out.push_str(&ribbon(&[line.at(s), line.at((s + e) / 2.0), line.at(e)], &w));
        s = e + r.r(3.3, 4.7);
    }
    out.push_str(&head_strokes(&mut r, dense[dense.len() - 1], d, w0));
    (out, dense)
}

/// 24 points of the unit circle, 15 degrees apart.
fn unit_circle24() -> Vec<P> {
    static QUARTER: [P; 6] = [(1.0, 0.0), (0.9659, 0.2588), (0.8660, 0.5), (0.7071, 0.7071), (0.5, 0.8660), (0.2588, 0.9659)];
    let mut out = Vec::with_capacity(24);
    for k in 0..4 {
        for &(x, y) in &QUARTER {
            let (mut x, mut y) = (x, y);
            for _ in 0..k {
                let t = -y;
                y = x;
                x = t;
            }
            out.push((x, y));
        }
    }
    out
}

/// A dashed ring drawn by hand: a faint fill, and dashes of different length on a circle that is not
/// quite round. The path of the fill and the path of the dashes.
fn ring(name: &str, cx: f64, cy: f64, rad: f64, w0: f64) -> (String, String) {
    let mut r = Rng::new(&format!("ring:{name}"));
    let mut k = r.knots(6);
    k.push(k[0]); // the noise is the same where the ring closes
    let circle = unit_circle24();
    let mut pts: Vec<P> = Vec::with_capacity(25);
    for i in 0..25 {
        let c = circle[i % 24];
        let rr = rad * (1.0 + 0.025 * vnoise(&k, i as f64 / 24.0));
        pts.push((cx + c.0 * rr, cy + c.1 * rr));
    }
    let mut f = Path::new();
    let q: Vec<P> = pts[0..24].iter().step_by(2).copied().collect();
    f.move_to(mid(q[q.len() - 1], q[0]));
    for i in 0..q.len() {
        f.quad(q[i], mid(q[i], q[(i + 1) % q.len()]));
    }
    f.close();
    let line = Along::new(&pts);
    let total = line.total();
    let mut dashes = String::new();
    let mut s = r.r(0.0, 5.0);
    while s < total - 3.0 {
        let e = total.min(s + r.r(7.0, 11.0));
        let scale = r.r(0.9, 1.15);
        let w = pen(&mut r, w0 * scale, 3, 0.3, 0.3);
        dashes.push_str(&ribbon(&[line.at(s), line.at((s + e) / 2.0), line.at(e)], &w));
        s = e + r.r(4.0, 5.8);
    }
    (f.text(), dashes)
}

/// The eight points of a circle, each at 45 degrees from the one before.
static CIRCLE8: [P; 8] = [
    (1.0, 0.0),
    (0.7071, 0.7071),
    (0.0, 1.0),
    (-0.7071, 0.7071),
    (-1.0, 0.0),
    (-0.7071, -0.7071),
    (0.0, -1.0),
    (0.7071, -0.7071),
];
/// The shoulders of a person, in head radii from the centre of the head.
static SHOULDERS: [P; 8] = [(-2.45, 3.7), (-2.3, 2.6), (-1.6, 1.95), (-0.55, 1.62), (0.55, 1.62), (1.6, 1.95), (2.3, 2.6), (2.45, 3.7)];

/// A head and shoulders, in two strokes. The circle is drawn round more than once, as a hand does. The
/// pen is a little thinner for a smaller person.
fn person(name: &str, cx: f64, cy: f64, hr: f64) -> String {
    let w0 = 0.8 + 0.06 * hr;
    let mut r = Rng::new(&format!("person:{name}"));
    let first = (r.f() * 8.0) as usize;
    let k = r.knots(4);
    let steps = if hr >= 3.5 { 10 } else { 9 }; // the small ones are drawn with fewer points
    let mut pts: Vec<P> = Vec::with_capacity(steps);
    for i in 0..steps {
        let c = CIRCLE8[(first + i) % 8];
        let rad = hr * (1.0 + 0.07 * vnoise(&k, i as f64 / (steps as f64 - 1.0))) * (1.0 + if i >= 8 { 0.03 } else { 0.0 });
        pts.push((cx + c.0 * rad, cy + c.1 * rad));
    }
    let w = pen(&mut r, w0, pts.len(), 0.1, 0.18);
    let mut out = ribbon(&pts, &w);
    let mut sh: Vec<P> = Vec::new();
    for (j, &(x, y)) in SHOULDERS.iter().enumerate() {
        if hr < 3.5 && (j == 1 || j == 6) {
            continue;
        }
        let dx = r.r(-0.08, 0.08);
        let dy = r.r(-0.08, 0.08);
        sh.push((cx + (x + dx) * hr, cy + (y + dy) * hr));
    }
    let w = pen(&mut r, w0, sh.len(), 0.12, 0.18);
    out.push_str(&ribbon(&sh, &w));
    out
}

// ---- the groups of orbs ------------------------------------------------------------------------------

/// The nine orbs of the three groups. The first of a group is moved by up to 1.5 units. Each of the
/// other two keeps its direction from the first (turned by up to .06 rad), is up to 5 % bigger or
/// smaller, and sits 0.8 to 3 units of air away from the first. All of it by the seed of the name of
/// the group.
fn cluster_orbs() -> Vec<Orb> {
    let mut rngs: Vec<(&str, Rng)> = Vec::new();
    let mut mains: Vec<(&str, P, f64, P)> = Vec::new();
    let mut out = Vec::new();
    for &(name, accent, cx, cy, d) in &BASE_ORBS {
        let group = name.split('-').next().unwrap_or(name);
        let at = match rngs.iter().position(|(g, _)| *g == group) {
            Some(at) => at,
            None => {
                rngs.push((group, Rng::new(&format!("cluster:{group}"))));
                rngs.len() - 1
            }
        };
        let r = &mut rngs[at].1;
        if name.ends_with("-1") {
            let dx = r.r(-1.5, 1.5);
            let dy = r.r(-1.5, 1.5);
            let c = (cx + dx, cy + dy);
            mains.push((group, c, d / 2.0, (cx, cy)));
            out.push(Orb { name, accent, cx: c.0, cy: c.1, d });
            continue;
        }
        let (_, c, mr, base) = *mains.iter().find(|m| m.0 == group).expect("the first orb of a group comes first");
        let dd = d * r.r(0.95, 1.05);
        let mut u = unit(sub((cx, cy), base));
        let t = r.r(-0.06, 0.06);
        u = unit((u.0 - t * u.1, u.1 + t * u.0));
        let air = r.r(0.8, 3.0);
        let p = add(c, mul(u, mr + dd / 2.0 + air));
        out.push(Orb { name, accent, cx: p.0, cy: p.1, d: dd });
    }
    out
}

/// The smallest circle round the circles `(cx, cy, r)`, found by stepping towards the farthest of
/// them 120 times.
fn enclose(circles: &[(f64, f64, f64)]) -> (f64, f64, f64) {
    let count = circles.len() as f64;
    let mut cx = circles.iter().fold(0.0, |s, c| s + c.0) / count;
    let mut cy = circles.iter().fold(0.0, |s, c| s + c.1) / count;
    for i in 1..=120 {
        let mut far = circles[0];
        let mut far_d = length(sub((far.0, far.1), (cx, cy))) + far.2;
        for c in &circles[1..] {
            let d = length(sub((c.0, c.1), (cx, cy))) + c.2;
            if d > far_d {
                far = *c;
                far_d = d;
            }
        }
        let u = unit(sub((far.0, far.1), (cx, cy)));
        let (px, py) = (far.0 + u.0 * far.2, far.1 + u.1 * far.2);
        cx += (px - cx) / (i as f64 + 1.0);
        cy += (py - cy) / (i as f64 + 1.0);
    }
    let mut rad = length(sub((circles[0].0, circles[0].1), (cx, cy))) + circles[0].2;
    for c in &circles[1..] {
        rad = rad.max(length(sub((c.0, c.1), (cx, cy))) + c.2);
    }
    (cx, cy, rad)
}

// ---- the orbs ----------------------------------------------------------------------------------------

/// The glow of an accent in `flora.css`, `--site-accent-<name>-glow: #rrggbb`.
fn glow(accent: &str) -> [u8; 3] {
    let key = format!("--site-accent-{accent}-glow: #");
    let at = FLORA_CSS.find(&key).unwrap_or_else(|| panic!("flora.css has no glow for the accent `{accent}`")) + key.len();
    let hex = &FLORA_CSS[at..at + 6];
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).expect("a hex color");
    [byte(0), byte(2), byte(4)]
}

/// `color-mix(in srgb, glow 70%, white)`, the bounce of the well on the lower rim.
fn edge_color(accent: &str) -> String {
    let g = glow(accent);
    let c = |v: u8| (0.7 * f64::from(v) + 0.3 * 255.0 + 0.5) as u32;
    format!("#{:02x}{:02x}{:02x}", c(g[0]), c(g[1]), c(g[2]))
}

fn glyph_path(dy: f64) -> String {
    let points: Vec<String> = LOGO_A.iter().map(|&(x, y)| pt((x, y + dy))).collect();
    format!("M{}Z", points.join("L"))
}

/// `.fl-orb-gloss`: left 11 %, right 11 %, top 4 %, height 46 % of the stone. The corners are 50 % 50 %
/// 44 % 44 % over 62 % 62 % 38 % 38 %.
fn gloss_path() -> String {
    let s = LOGO_SIZE;
    let (x0, x1, y0, y1) = (0.11 * s, 0.89 * s, 0.04 * s, 0.50 * s);
    let (w, h) = (x1 - x0, y1 - y0);
    let (rt, vt, rb, vb) = (0.5 * w, 0.62 * h, 0.44 * w, 0.38 * h);
    format!(
        "M{} {}A{} {} 0 0 1 {} {}A{} {} 0 0 1 {} {}L{} {}A{} {} 0 0 1 {} {}A{} {} 0 0 1 {} {}Z",
        n(x0 + rt),
        n(y0),
        n(rt),
        n(vt),
        n(x1),
        n(y0 + vt),
        n(rb),
        n(vb),
        n(x1 - rb),
        n(y1),
        n(x0 + rb),
        n(y1),
        n(rb),
        n(vb),
        n(x0),
        n(y0 + vt),
        n(rt),
        n(vt),
        n(x0 + rt),
        n(y0)
    )
}

fn defs() -> String {
    let mut o = String::new();
    // the gold rim of the logo, the gloss, the shadow of the A
    o.push_str(
        "<linearGradient id=\"au\" x1=\"3.9\" y1=\"8\" x2=\"21.8\" y2=\"18.8\" gradientTransform=\"matrix(1.2604 0 0 1.2604 -3.4 -3.4)\" \
         gradientUnits=\"userSpaceOnUse\"><stop stop-color=\"#bf953f\"/><stop offset=\".26\" stop-color=\"#fcf6ba\" stop-opacity=\".9\"/>\
         <stop offset=\".49\" stop-color=\"#b38728\"/><stop offset=\".75\" stop-color=\"#fbf5b7\"/><stop offset=\"1\" stop-color=\"#aa771c\"/></linearGradient>",
    );
    o.push_str(
        "<linearGradient id=\"gl\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop stop-color=\"#fff\" stop-opacity=\".62\"/>\
         <stop offset=\".52\" stop-color=\"#fff\" stop-opacity=\".22\"/><stop offset=\"1\" stop-color=\"#fff\" stop-opacity=\".03\"/></linearGradient>",
    );
    o.push_str("<filter id=\"bl\" x=\"-.2\" y=\"-.2\" width=\"1.4\" height=\"1.4\"><feGaussianBlur stdDeviation=\"1.3\"/></filter>");
    let mut first_id = String::new();
    for (accent, l) in ACCENTS {
        let tones = orb::tones(FLORA_CSS, accent).unwrap_or_else(|| panic!("flora.css has no color for the accent `{accent}`"));
        let (hi, lo) = (tones.hi, tones.lo);
        if first_id.is_empty() {
            o.push_str(&format!(
                "<radialGradient id=\"d{l}\" cx=\"7.1\" cy=\"6.2\" r=\"10.3\" gradientTransform=\"matrix(1.9882 1.4077 -1.6338 2.3076 3.6 -19.8)\" \
                 gradientUnits=\"userSpaceOnUse\"><stop stop-color=\"{hi}\"/><stop offset=\"1\" stop-color=\"{lo}\"/></radialGradient>"
            ));
            first_id = format!("d{l}");
        } else {
            o.push_str(&format!(
                "<radialGradient id=\"d{l}\" href=\"#{first_id}\"><stop stop-color=\"{hi}\"/><stop offset=\"1\" stop-color=\"{lo}\"/></radialGradient>"
            ));
        }
        let ec = edge_color(accent);
        o.push_str(&format!(
            "<radialGradient id=\"e{l}\" r=\"1\" gradientTransform=\"translate(13.2 28.1) scale(20.1 11.6)\" \
             gradientUnits=\"userSpaceOnUse\"><stop stop-color=\"{ec}\"/><stop offset=\".58\" stop-color=\"{ec}\" stop-opacity=\"0\"/></radialGradient>"
        ));
    }
    // the top layers every orb shares: the shadow of the A, the A, the gloss
    o.push_str(&format!(
        "<g id=\"tp\"><path d=\"{}\" fill-opacity=\".33\" filter=\"url(#bl)\"/><path d=\"{}\" fill=\"#fff\"/><path d=\"{}\" fill=\"url(#gl)\"/></g>",
        glyph_path(LOGO_SHADOW_DY),
        glyph_path(0.0),
        gloss_path()
    ));
    let c = n(LOGO_C);
    for (_, l) in ACCENTS {
        o.push_str(&format!(
            "<g id=\"o{l}\"><circle cx=\"{c}\" cy=\"{c}\" r=\"{}\" fill=\"url(#d{l})\" stroke=\"url(#au)\" stroke-width=\"{}\"/>\
             <use href=\"#tp\"/><circle cx=\"{c}\" cy=\"{c}\" r=\"{c}\" fill=\"url(#e{l})\"/></g>",
            n(LOGO_R),
            n(LOGO_RIM)
        ));
    }
    o
}

fn orb_use(accent: &str, cx: f64, cy: f64, d: f64) -> String {
    let k = format!("{:.3}", d / LOGO_SIZE);
    let k = k.strip_prefix('0').unwrap_or(&k);
    let letter = ACCENTS.iter().find(|a| a.0 == accent).map(|a| a.1).unwrap_or_else(|| panic!("no accent `{accent}`"));
    format!("<use href=\"#o{letter}\" transform=\"translate({} {})scale({k})\"/>", n(cx - d / 2.0), n(cy - d / 2.0))
}

fn text(x: f64, y: f64, class: &str, s: &str, start: bool) -> String {
    let anchor = if start { "" } else { " text-anchor=\"middle\"" };
    format!("<text class=\"{class}\" x=\"{}\" y=\"{}\"{anchor}>{s}</text>", n(x), n(y))
}

// ---- the document ------------------------------------------------------------------------------------

/// The picture as an inline `<svg>`, the one of `doc/sharedot_hero_inline.svg`. It ends with a
/// newline. The Sync orbs sit in the middle of their arrows.
pub fn svg() -> String {
    let mut orbs = cluster_orbs();
    for &(name, accent, cx, cy, d) in &SINGLE_ORBS {
        orbs.push(Orb { name, accent, cx, cy, d });
    }
    // (centre x, centre y, radius) of every orb and ring an arrow can name
    let mut shape: Vec<(String, P, f64)> = orbs.iter().map(|o| (format!("orb:{}", o.name), (o.cx, o.cy), o.d / 2.0)).collect();
    let mut rings: Vec<(&str, f64, f64, f64)> = Vec::new();
    for &(name, room) in &RINGS {
        let prefix = format!("{name}-");
        let inside: Vec<(f64, f64, f64)> = orbs.iter().filter(|o| o.name.starts_with(&prefix)).map(|o| (o.cx, o.cy, o.d / 2.0)).collect();
        let (cx, cy, rad) = enclose(&inside);
        rings.push((name, cx, cy, rad + room));
        shape.push((format!("ring:{name}"), (cx, cy), rad + room));
    }
    let find = |end: End| -> (P, f64) {
        match end {
            End::At(x, y) => ((x, y), 0.0),
            End::Orb(name) | End::Ring(name) => {
                let key = match end {
                    End::Ring(_) => format!("ring:{name}"),
                    _ => format!("orb:{name}"),
                };
                let s = shape.iter().find(|s| s.0 == key).unwrap_or_else(|| panic!("no shape `{key}`"));
                (s.1, s.2)
            }
        }
    };
    let mut body = String::new();
    let mut sync_orbs: Vec<Orb> = Vec::new();
    for arrow_spec in &ARROWS {
        let (c1, r1) = find(arrow_spec.from);
        let (c2, r2) = find(arrow_spec.to);
        let a = rim(c1, r1, c2, 4.0);
        let b = if r2 != 0.0 { rim(c2, r2, c1, 5.0) } else { c2 };
        let (d, shaft) = if arrow_spec.gold {
            let (d, shaft) = dashed_arrow(arrow_spec.name, a, b, arrow_spec.bend, 1.4);
            body.push_str(&format!("<path class=\"pg-gold\" d=\"{d}\"/>"));
            (d, shaft)
        } else {
            let (d, shaft) = arrow(arrow_spec.name, a, b, arrow_spec.bend, 1.5);
            body.push_str(&format!("<path class=\"pg-ink\" d=\"{d}\"/>"));
            (d, shaft)
        };
        let _ = d;
        if let Some(sync) = arrow_spec.sync {
            let mut r = Rng::new(&format!("sync:{sync}"));
            let line = Along::new(&shaft);
            let p = line.at(line.total() * r.r(0.46, 0.54));
            let size = SYNC.iter().find(|s| s.0 == sync).map(|s| s.1).unwrap_or_else(|| panic!("no sync orb `{sync}`"));
            sync_orbs.push(Orb { name: sync, accent: "red", cx: p.0, cy: p.1, d: size });
        }
    }
    for &(name, cx, cy, rad) in &rings {
        let (fill, dashes) = ring(name, cx, cy, rad, 1.2);
        body.push_str(&format!("<path class=\"pg-rf\" d=\"{fill}\"/><path class=\"pg-rd\" d=\"{dashes}\"/>"));
    }
    for &(name, cx, cy, hr) in &PEOPLE {
        body.push_str(&format!("<path class=\"pg-ink\" d=\"{}\"/>", person(name, cx, cy, hr)));
    }
    // the small orbs first: the big one is in front
    let mut by_size = orbs.clone();
    by_size.sort_by(|a, b| a.d.partial_cmp(&b.d).unwrap_or(std::cmp::Ordering::Equal));
    for o in &by_size {
        body.push_str(&orb_use(o.accent, o.cx, o.cy, o.d));
    }
    for o in &sync_orbs {
        body.push_str(&orb_use(o.accent, o.cx, o.cy, o.d));
    }
    let mut labels: Vec<(f64, f64, &str, &str, bool)> = Vec::new();
    for &(x, y, class, s) in &LABELS {
        labels.push((x, y, class, s, false));
    }
    for &(name, first, second) in &RING_LABELS {
        let &(_, cx, cy, rad) = rings.iter().find(|rg| rg.0 == name).expect("the ring of a label");
        let base = cy - rad * 1.03 - 7.0; // the second line stands on the ring
        labels.push((cx, base - 15.0, "pg-role", first, false));
        labels.push((cx, base, "pg-prog", second, false));
    }
    for &(name, lines, above) in &TAGS {
        let o = sync_orbs.iter().find(|o| o.name == name).expect("the Sync orb of a label");
        if above {
            labels.push((o.cx, o.cy - o.d / 2.0 - 4.0, "pg-tag", lines[0], false));
        } else {
            let first = o.cy + 4.5 - 7.5 * (lines.len() - 1) as f64;
            for (i, line) in lines.iter().enumerate() {
                labels.push((o.cx + o.d / 2.0 + 5.0, first + 15.0 * i as f64, "pg-tag", line, true));
            }
        }
    }
    for (x, y, class, s, start) in labels {
        body.push_str(&text(x, y, class, s, start));
    }
    format!(
        "<svg class=\"pages-hero-svg\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {VIEW_W} {VIEW_H}\" role=\"img\" \
         aria-label=\"{ALT}\"><title>{ALT}</title><defs>{}</defs>{body}</svg>\n",
        defs()
    )
}

#[cfg(test)]
#[path = "sharedot_hero_test.rs"]
mod sharedot_hero_test;
