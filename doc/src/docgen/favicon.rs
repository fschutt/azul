//! The favicon of a product: the Azlin orb in the color of the product.
//!
//! A page carries the icon of the product it belongs to (`docgen::site_map`). The apps belong to the
//! Workspace. A page that belongs to no product keeps the one `favicon.ico`.
//!
//! For each product three files are written below `/favicons/`: an SVG (`<id>.svg`) and two PNG files,
//! 32 px for the tab and 180 px for the home screen of a phone (`<id>-32.png`, `<id>-180.png`). The SVG
//! has the shapes of the logo (`templates/logo.svg`): the disc, its gold edge and the white arrow. It has no
//! blur and no shadow, so it stays small and clear at 16 px. Its disc takes the tones of the product
//! ([`orb::accent_tones`]), the same ones that color the orb in the strip.
//!
//! The PNG files are drawn here from the same numbers, with no renderer: a disc with a radial
//! gradient, a ring with a linear gradient and a polygon, sampled six times by six in each pixel. The
//! output depends on nothing but the numbers, so two builds write the same bytes.

use super::{
    apps,
    orb::{self, Tones},
    site_map::SiteMap,
};

/// The sizes of the PNG files, in pixels: the tab, and the home screen of a phone.
pub static SIZES: [u32; 2] = [32, 180];

/// The folder of the icons below the root of the site.
pub static DIR: &str = "/favicons";

/// An SVG matrix as `matrix(a b c d e f)` has it: `x' = a x + c y + e`, `y' = b x + d y + f`.
type Matrix = [f64; 6];

/// The side of the square the logo is drawn in.
static VIEW: f64 = 26.458;
/// The center and the radius of the disc, and the width of its gold edge.
static CENTER: f64 = 13.229;
static RADIUS: f64 = 12.434;
static EDGE: f64 = 1.1815;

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

/// The SVG of the icon with the disc in `tones`.
pub fn svg(tones: &Tones) -> String {
    let [cx, cy, r] = DISC_GRADIENT;
    let [x1, y1, x2, y2] = EDGE_LINE;
    let stops: String = EDGE_STOPS
        .iter()
        .map(|(offset, color)| format!("<stop offset=\"{offset}\" stop-color=\"{color}\"/>"))
        .collect();
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {VIEW} {VIEW}\">\n\
         <defs>\n\
         <radialGradient id=\"a\" cx=\"{cx}\" cy=\"{cy}\" r=\"{r}\" gradientTransform=\"{disc}\" gradientUnits=\"userSpaceOnUse\">\
         <stop offset=\"0\" stop-color=\"{hi}\"/><stop offset=\"1\" stop-color=\"{lo}\"/></radialGradient>\n\
         <linearGradient id=\"b\" x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\" gradientTransform=\"{edge}\" gradientUnits=\"userSpaceOnUse\">{stops}</linearGradient>\n\
         </defs>\n\
         <circle cx=\"{CENTER}\" cy=\"{CENTER}\" r=\"{RADIUS}\" fill=\"url(#a)\" stroke=\"url(#b)\" stroke-width=\"{EDGE}\"/>\n\
         <g transform=\"{outer}\"><path transform=\"{inner}\" d=\"{ARROW_PATH}\" fill=\"#fff\"/></g>\n\
         </svg>\n",
        disc = matrix_text(&DISC_MATRIX),
        edge = matrix_text(&EDGE_MATRIX),
        outer = matrix_text(&ARROW_OUTER),
        inner = matrix_text(&ARROW_INNER),
        hi = tones.hi,
        lo = tones.lo,
    )
}

type Rgb = [f64; 3];

fn hex(color: &str) -> Rgb {
    let byte = |i: usize| f64::from(u8::from_str_radix(&color[i..i + 2], 16).unwrap_or(0));
    [byte(1), byte(3), byte(5)]
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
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

/// What is drawn: the color of one point of the logo, or `None` outside the icon.
struct Scene {
    hi: Rgb,
    lo: Rgb,
    disc_inverse: Matrix,
    edge_inverse: Matrix,
    edge_from: (f64, f64),
    edge_to: (f64, f64),
    arrow: Vec<(f64, f64)>,
}

impl Scene {
    fn new(tones: &Tones) -> Scene {
        let [x1, y1, x2, y2] = EDGE_LINE;
        Scene {
            hi: hex(&tones.hi),
            lo: hex(&tones.lo),
            disc_inverse: invert(&DISC_MATRIX),
            edge_inverse: invert(&EDGE_MATRIX),
            edge_from: (x1, y1),
            edge_to: (x2, y2),
            arrow: ARROW_CORNERS
                .iter()
                .map(|c| apply(&ARROW_OUTER, apply(&ARROW_INNER, *c)))
                .collect(),
        }
    }

    fn edge_color(&self, p: (f64, f64)) -> Rgb {
        let (x, y) = apply(&self.edge_inverse, p);
        let (dx, dy) = (self.edge_to.0 - self.edge_from.0, self.edge_to.1 - self.edge_from.1);
        let t = (((x - self.edge_from.0) * dx + (y - self.edge_from.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        let at = EDGE_STOPS.iter().position(|(o, _)| *o >= t).unwrap_or(EDGE_STOPS.len() - 1).max(1);
        let ((o0, c0), (o1, c1)) = (EDGE_STOPS[at - 1], EDGE_STOPS[at]);
        mix(hex(c0), hex(c1), ((t - o0) / (o1 - o0)).clamp(0.0, 1.0))
    }

    fn disc_color(&self, p: (f64, f64)) -> Rgb {
        let (x, y) = apply(&self.disc_inverse, p);
        let [cx, cy, r] = DISC_GRADIENT;
        let t = (((x - cx).powi(2) + (y - cy).powi(2)).sqrt() / r).clamp(0.0, 1.0);
        mix(self.hi, self.lo, t)
    }

    fn color(&self, p: (f64, f64)) -> Option<Rgb> {
        let d = ((p.0 - CENTER).powi(2) + (p.1 - CENTER).powi(2)).sqrt();
        if d > RADIUS + EDGE / 2.0 {
            return None;
        }
        if inside(&self.arrow, p) {
            return Some([255.0, 255.0, 255.0]);
        }
        Some(if d >= RADIUS - EDGE / 2.0 { self.edge_color(p) } else { self.disc_color(p) })
    }
}

/// The samples of a pixel on each side: six by six.
static SAMPLES: u32 = 6;

/// The pixels of the icon, `size` by `size`, as RGBA bytes with straight alpha.
pub fn pixels(tones: &Tones, size: u32) -> Vec<u8> {
    let scene = Scene::new(tones);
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
                    if let Some(c) = scene.color(p) {
                        sum = [sum[0] + c[0], sum[1] + c[1], sum[2] + c[2]];
                        covered += 1.0;
                    }
                }
            }
            if covered == 0.0 {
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

/// The PNG file of the icon, `size` by `size`.
pub fn png(tones: &Tones, size: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, size, size);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        encoder.set_filter(png::Filter::Sub);
        let mut writer = encoder.write_header().map_err(|e| format!("png header: {e}"))?;
        writer
            .write_image_data(&pixels(tones, size))
            .map_err(|e| format!("png data: {e}"))?;
        writer.finish().map_err(|e| format!("png end: {e}"))?;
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

/// Every file of the icons as (path from the root of the site, bytes): three for each product of the site map.
pub fn files(map: &SiteMap) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = Vec::new();
    for product in &map.products {
        let tones = orb::accent_tones(&product.accent);
        out.push((svg_path(&product.id), svg(&tones).into_bytes()));
        for size in SIZES {
            out.push((png_path(&product.id, size), png(&tones, size)?));
        }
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
/// the page belongs to no product: the lines every page had before the products had their own.
pub fn links_or(page_id: &str, default: &str) -> String {
    match product_of(&apps::site_map(), page_id) {
        Some(product) => links_for_product(&product),
        None => default.to_string(),
    }
}

#[cfg(test)]
#[path = "favicon_test.rs"]
mod favicon_test;
