//! Display P3 colours for the finished site.
//!
//! The stylesheets and the generated pages are written with sRGB hex colours. They are what the site
//! map tests, the orb and the contrast checks read, so they stay as they are. The last pass over the
//! finished tree ([`convert_tree`]) turns every hex colour of a stylesheet, of a `<style>` block and of
//! a `style="..."` attribute into `color(display-p3 r g b)`, with its chroma raised by 30 percent in
//! OKLCH and kept inside the P3 gamut. A colour that has hardly any chroma (the greys) stays what it
//! was. A browser that shows P3 shows the more saturated colour. A browser that does not shows nothing
//! worse than before, because the declarations are the same ones.
//!
//! A `#` inside a `url(...)` (an inline picture), inside a string or a comment, and in a selector (`#face`) is not a colour
//! of the page and is left alone.

use std::collections::HashMap;
use std::path::Path;

/// How much the chroma is raised.
pub const BOOST: f64 = 1.3;

const SRGB_TO_XYZ: [[f64; 3]; 3] = [
    [0.4123907993, 0.3575843394, 0.1804807884],
    [0.2126390059, 0.7151686788, 0.0721923154],
    [0.0193308187, 0.1191947798, 0.9505321522],
];
const XYZ_TO_P3: [[f64; 3]; 3] = [
    [2.4934969119, -0.9313836179, -0.4027107845],
    [-0.8294889696, 1.7626640603, 0.0236246858],
    [0.0358458302, -0.0761723893, 0.9568845240],
];
const XYZ_TO_LMS: [[f64; 3]; 3] = [
    [0.8189330101, 0.3618667424, -0.1288597137],
    [0.0329845436, 0.9293118715, 0.0361456387],
    [0.0482003018, 0.2643662691, 0.6338517070],
];
const LMS_TO_LAB: [[f64; 3]; 3] = [
    [0.2104542553, 0.7936177850, -0.0040720468],
    [1.9779984951, -2.4285922050, 0.4505937099],
    [0.0259040371, 0.7827717662, -0.8086757660],
];

fn mul(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

fn inv3(m: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    [
        [(e * i - f * h) / det, (c * h - b * i) / det, (b * f - c * e) / det],
        [(f * g - d * i) / det, (a * i - c * g) / det, (c * d - a * f) / det],
        [(d * h - e * g) / det, (b * g - a * h) / det, (a * e - b * d) / det],
    ]
}

fn srgb_to_lin(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn lin_to_srgb(c: f64) -> f64 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// The P3 components (0 to 1, encoded) of an sRGB colour with its chroma raised by `boost`.
pub fn p3_of(r: f64, g: f64, b: f64, boost: f64) -> [f64; 3] {
    let lab_to_lms = inv3(&LMS_TO_LAB);
    let lms_to_xyz = inv3(&XYZ_TO_LMS);
    let xyz = mul(&SRGB_TO_XYZ, [srgb_to_lin(r), srgb_to_lin(g), srgb_to_lin(b)]);
    let lms = mul(&XYZ_TO_LMS, xyz);
    let lab = mul(&LMS_TO_LAB, [lms[0].cbrt(), lms[1].cbrt(), lms[2].cbrt()]);
    let (l, a, bb) = (lab[0], lab[1], lab[2]);
    let chroma = a.hypot(bb);
    let hue = bb.atan2(a);
    // the greys keep their chroma, a little colour is raised gradually, the rest by the full factor
    let k = if chroma < 0.012 {
        1.0
    } else if chroma < 0.03 {
        1.0 + (boost - 1.0) * (chroma - 0.012) / 0.018
    } else {
        boost
    };
    let lin = |c: f64| -> [f64; 3] {
        let l3 = mul(&lab_to_lms, [l, c * hue.cos(), c * hue.sin()]);
        mul(&XYZ_TO_P3, mul(&lms_to_xyz, [l3[0].powi(3), l3[1].powi(3), l3[2].powi(3)]))
    };
    let inside = |v: [f64; 3]| v.iter().all(|x| (-1e-4..=1.0 + 1e-4).contains(x));
    let (mut lo, mut hi) = (0.0, chroma * k);
    let mut v = lin(hi);
    if !inside(v) {
        for _ in 0..30 {
            let mid = (lo + hi) / 2.0;
            if inside(lin(mid)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        v = lin(lo);
    }
    [lin_to_srgb(v[0]), lin_to_srgb(v[1]), lin_to_srgb(v[2])]
}

/// `color(display-p3 r g b)` (or `... / a`) for one hex colour of 3, 4, 6 or 8 digits (without the `#`).
fn hex_to_p3(hex: &str, cache: &mut HashMap<String, String>) -> Option<String> {
    if let Some(done) = cache.get(hex) {
        return Some(done.clone());
    }
    let digits: Vec<u8> = hex.bytes().map(|b| (b as char).to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
    let full: Vec<u8> = match digits.len() {
        3 | 4 => digits.iter().flat_map(|d| [*d, *d]).collect(),
        6 | 8 => digits.clone(),
        _ => return None,
    };
    let byte = |i: usize| (full[2 * i] * 16 + full[2 * i + 1]) as f64 / 255.0;
    let p = p3_of(byte(0), byte(1), byte(2), BOOST);
    let alpha = if full.len() == 8 { Some(byte(3)) } else { None };
    let s = match alpha {
        Some(a) if a < 0.999 => format!("color(display-p3 {:.4} {:.4} {:.4} / {:.3})", p[0], p[1], p[2], a),
        _ => format!("color(display-p3 {:.4} {:.4} {:.4})", p[0], p[1], p[2]),
    };
    cache.insert(hex.to_string(), s.clone());
    Some(s)
}

/// Every hex colour of a style sheet as Display P3. A `#` is a colour only inside a block of declarations: an
/// identifier selector that happens to be made of hex digits (`#face`, `#bad`) is left alone, and so are strings,
/// comments and the addresses inside `url(...)`.
pub fn convert_css(css: &str) -> String {
    let mut cache = HashMap::new();
    convert_css_with(css, &mut cache, false)
}

/// The same for the value of a `style="..."` attribute, which is a list of declarations from the first byte.
fn convert_declarations(css: &str, cache: &mut HashMap<String, String>) -> String {
    convert_css_with(css, cache, true)
}

/// Does the block that opens after `prelude` hold rules (`@media`) rather than declarations?
fn holds_rules(prelude: &str) -> bool {
    let p = prelude.trim_start();
    ["@media", "@supports", "@container", "@layer", "@scope", "@document", "@starting-style", "@keyframes", "@-webkit-keyframes"]
        .iter()
        .any(|a| p.starts_with(a))
}

fn convert_css_with(css: &str, cache: &mut HashMap<String, String>, declarations_first: bool) -> String {
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len() + css.len() / 8);
    // true: the innermost block holds declarations, so a `#` is a colour
    let mut stack: Vec<bool> = vec![declarations_first];
    let mut prelude_from = 0;
    let mut i = 0;
    let mut last = 0;
    while i < bytes.len() {
        let c = bytes[i];
        // a comment
        if c == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i = css[i + 2..].find("*/").map_or(bytes.len(), |e| i + 2 + e + 2);
            continue;
        }
        // a string: its content is text
        if c == b'"' || c == b'\'' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] != c {
                j += if bytes[j] == b'\\' { 2 } else { 1 };
            }
            i = (j + 1).min(bytes.len());
            continue;
        }
        // an address: copy up to the closing parenthesis (quotes may hold one)
        if bytes[i..].starts_with(b"url(") {
            let mut j = i + 4;
            let mut quote = 0u8;
            while j < bytes.len() {
                let d = bytes[j];
                if quote != 0 {
                    if d == quote {
                        quote = 0;
                    }
                } else if d == b'\'' || d == b'"' {
                    quote = d;
                } else if d == b')' {
                    break;
                }
                j += 1;
            }
            i = (j + 1).min(bytes.len());
            continue;
        }
        match c {
            b'{' => {
                stack.push(!holds_rules(&css[prelude_from..i]));
                prelude_from = i + 1;
            }
            b'}' => {
                if stack.len() > 1 {
                    stack.pop();
                }
                prelude_from = i + 1;
            }
            b';' => prelude_from = i + 1,
            b'#' if *stack.last().unwrap_or(&false) => {
                let before = if i == 0 { b' ' } else { bytes[i - 1] };
                let word = before.is_ascii_alphanumeric() || before == b'_' || before == b'&' || before == b'/';
                if !word {
                    let mut j = i + 1;
                    while j < bytes.len() && bytes[j].is_ascii_hexdigit() {
                        j += 1;
                    }
                    let after = if j < bytes.len() { bytes[j] } else { b' ' };
                    let continues = after.is_ascii_alphanumeric() || after == b'_' || after == b'-';
                    if !continues && matches!(j - i - 1, 3 | 4 | 6 | 8) {
                        if let Some(p3) = hex_to_p3(&css[i + 1..j], cache) {
                            out.push_str(&css[last..i]);
                            out.push_str(&p3);
                            last = j;
                        }
                        i = j;
                        continue;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    out.push_str(&css[last..]);
    out
}

/// The `<style>` blocks and the `style="..."` attributes of a page.
pub fn convert_html(html: &str) -> String {
    let mut cache = HashMap::new();
    let mut out = String::with_capacity(html.len() + html.len() / 64);
    let mut rest = html;
    while let Some(start) = rest.find("<style") {
        let Some(open_end) = rest[start..].find('>') else { break };
        let body_from = start + open_end + 1;
        let Some(close) = rest[body_from..].find("</style>") else { break };
        out.push_str(&convert_attributes(&rest[..body_from], &mut cache));
        out.push_str(&convert_css_with(&rest[body_from..body_from + close], &mut cache, false));
        rest = &rest[body_from + close..];
    }
    out.push_str(&convert_attributes(rest, &mut cache));
    out
}

fn convert_attributes(html: &str, cache: &mut HashMap<String, String>) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(" style=\"") {
        let from = at + " style=\"".len();
        let Some(len) = rest[from..].find('"') else { break };
        out.push_str(&rest[..from]);
        out.push_str(&convert_declarations(&rest[from..from + len], cache));
        rest = &rest[from + len..];
    }
    out.push_str(rest);
    out
}

/// Converts the stylesheets and the pages of the finished site in place. Returns the number of files
/// that changed.
pub fn convert_tree(root: &Path) -> std::io::Result<usize> {
    let mut changed = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            // Prism's own theme and the vendored scripts are not the site's colours
            if !matches!(ext, "css" | "html") || path.components().any(|c| c.as_os_str() == "prism") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let converted = if ext == "css" { convert_css(&text) } else { convert_html(&text) };
            if converted != text {
                std::fs::write(&path, converted)?;
                changed += 1;
            }
        }
    }
    Ok(changed)
}

#[cfg(test)]
#[path = "display_p3_test.rs"]
mod display_p3_test;
