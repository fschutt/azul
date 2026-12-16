//! The orb: the brand mark in the socket of the nav strip. Its glass disc takes the color of the
//! product whose page it is on.
//!
//! The mark is an SVG, `templates/logo.svg`. Its disc is a gradient of two blue stops, and
//! around it are the gold edge, the soft shadow and the white arrow. [`orb_svg`] swaps those two
//! stops and nothing else, so the gold edge, the shadow and the arrow stay as they are. The
//! tones come from the colors of the product in `flora.css`, the same tokens that color the
//! buttons of the strip ([`tones`]). [`orb_mark`] gives the result inline, with its own ids, so
//! that a page can hold several orbs and needs no request for the mark.
//!
//! The blog belongs to no product. Its disc is the blue of the logo, with the liturgical wheel, spun and blurred, only
//! at its edge ([`blog_mark`]). The wheel, its blur steps, the blue middle and the gold edge take the place of the
//! blue disc of the logo. The shadow and the white arrow of the logo stay, last.

use super::favicon;
#[cfg(test)]
use super::site_map::ACCENTS;

/// The mark as drawn: a blue disc with a gold edge and a white arrow.
static LOGO: &str = include_str!("../../templates/logo.svg");

/// The stylesheet that holds the colors of the products, `--site-accent-<name>`.
pub(super) static FLORA: &str = include_str!("../../templates/flora.css");

/// The numbers of the mark of `templates/logo.svg`. Its view box is a square of `LOGO_SIZE` units. The disc has its
/// center at `LOGO_C` on both axes and the radius `LOGO_R`. Its gold edge is `LOGO_RIM` wide.
pub const LOGO_SIZE: f64 = 26.458;
pub const LOGO_C: f64 = 13.229;
pub const LOGO_R: f64 = 12.434;
pub const LOGO_RIM: f64 = 1.1815;

/// The bright and the dark stop of the disc in the logo.
const DISC_HI: &str = "#0071d3";
const DISC_LO: &str = "#000741";

/// The two stops of the disc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tones {
    /// The bright stop, as `#rrggbb`.
    pub hi: String,
    /// The dark stop, as `#rrggbb`.
    pub lo: String,
}

fn stop(color: &str, offset: &str) -> String {
    format!("<stop stop-color=\"{color}\" offset=\"{offset}\"/>")
}

/// The logo with the stops of its disc replaced by `tones`. Nothing else changes. It is an error
/// when the logo does not hold exactly one of each stop.
pub fn orb_svg(logo: &str, tones: &Tones) -> Result<String, String> {
    let hi = stop(DISC_HI, "0");
    let lo = stop(DISC_LO, "1");
    for (what, text) in [("bright", &hi), ("dark", &lo)] {
        let found = logo.matches(text.as_str()).count();
        if found != 1 {
            return Err(format!(
                "the logo has {found} {what} stops of the disc, not one: {text}"
            ));
        }
    }
    Ok(logo
        .replace(&hi, &stop(&tones.hi, "0"))
        .replace(&lo, &stop(&tones.lo, "1")))
}

/// The color of an accent in `css`, as three bytes, from `--site-accent-<accent>: #rrggbb;`. The name may have a suffix:
/// `green-glow` reads `--site-accent-green-glow`.
pub(super) fn token(css: &str, accent: &str) -> Option<[u8; 3]> {
    let key = format!("--site-accent-{accent}: #");
    let at = css.find(&key)? + key.len();
    let hex = css.get(at..at + 6)?;
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

fn rgb_to_hsl([r, g, b]: [u8; 3]) -> (f64, f64, f64) {
    let (r, g, b) = (f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn hsl_to_hex(h: f64, s: f64, l: f64) -> String {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 % 6 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

/// The stops of the disc for an accent. They have the hue of the color of the product, the same
/// color the buttons of the strip are made from. The logo is blue, so the blue accent keeps the
/// stops of the logo. A color that has no hue, like black, gives a neutral disc, dark in both stops.
/// `None` for an accent that `css` does not define.
pub fn tones(css: &str, accent: &str) -> Option<Tones> {
    if accent == "blue" {
        return Some(Tones {
            hi: DISC_HI.to_string(),
            lo: DISC_LO.to_string(),
        });
    }
    let (h, s, _) = rgb_to_hsl(token(css, accent)?);
    let (s, hi, lo) = if s < 0.12 {
        (s, 0.22, 0.04)
    } else {
        (s.max(0.55), 0.40, 0.12)
    };
    Some(Tones {
        hi: hsl_to_hex(h, s, hi),
        lo: hsl_to_hex(h, s, lo),
    })
}

/// The ids of the gradients and of the filter in the logo.
const IDS: [&str; 3] = ["a", "b", "c"];

/// The logo as an inline `<svg>`: the same shapes with the ids prefixed by `prefix`, so that two
/// copies in one page do not share a gradient. The root has the class of the mark, a role and a
/// name. Nothing else changes.
pub fn inline_svg(svg: &str, prefix: &str) -> Result<String, String> {
    inline_with(svg, prefix, &IDS)
}

/// [`inline_svg`] for a drawing whose gradients and groups have the ids `ids`. Each must be defined once and used, in a
/// `url(#id)` or in the `href="#id"` of a `<use>`.
fn inline_with(svg: &str, prefix: &str, ids: &[&str]) -> Result<String, String> {
    let open_end = svg
        .find('>')
        .ok_or_else(|| "the logo has no <svg> tag".to_string())?
        + 1;
    let root = &svg[..open_end];
    let view_box = root
        .split("viewBox=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .ok_or_else(|| "the logo has no viewBox".to_string())?;
    let mut body = svg[open_end..].trim_end().to_string();
    for id in ids {
        let def = format!("id=\"{id}\"");
        let (uses, links) = (format!("url(#{id})"), format!("href=\"#{id}\""));
        if body.matches(&def).count() != 1 || !(body.contains(&uses) || body.contains(&links)) {
            return Err(format!("the logo does not define and use the id `{id}` once"));
        }
        body = body
            .replace(&def, &format!("id=\"{prefix}{id}\""))
            .replace(&uses, &format!("url(#{prefix}{id})"))
            .replace(&links, &format!("href=\"#{prefix}{id}\""));
    }
    Ok(format!(
        "<svg class=\"nav-brand-logo\" viewBox=\"{view_box}\" role=\"img\" aria-label=\"Azul\" focusable=\"false\">{body}"
    ))
}

/// The stops of the disc for an accent of `flora.css`. It is an error to ask for an accent that the
/// stylesheet does not define.
pub fn accent_tones(accent: &str) -> Tones {
    tones(FLORA, accent)
        .unwrap_or_else(|| panic!("flora.css has no color for the accent `{accent}`"))
}

/// The mark of an orb as an inline `<svg>`: the disc in the color of `accent`, or the logo as it
/// is when `accent` is `None`. `prefix` makes its ids unique in the page.
pub fn orb_mark(accent: Option<&str>, prefix: &str) -> String {
    let tones = match accent {
        Some(accent) => accent_tones(accent),
        None => Tones {
            hi: DISC_HI.to_string(),
            lo: DISC_LO.to_string(),
        },
    };
    orb_svg(LOGO, &tones)
        .and_then(|svg| inline_svg(&svg, prefix))
        .unwrap_or_else(|e| panic!("{e}"))
}

/// The ids in the logo of the blog: the gold edge, the filter of the shadow of the arrow, the blue, the wheel, the mask of
/// the blue and its blur. The blue disc of the logo (`a`) is gone.
static BLOG_IDS: [&str; 6] = ["b", "c", "blue", "wheel", "swirl", "soft"];

/// The text of an element of `svg`, from `<tag ` up to the end of its tag, when `svg` holds exactly one of them.
fn only_element<'a>(svg: &'a str, tag: &str) -> Result<&'a str, String> {
    let open = format!("<{tag} ");
    if svg.matches(&open).count() != 1 {
        return Err(format!("the logo has {} <{tag}> elements, not one", svg.matches(&open).count()));
    }
    let start = svg.find(&open).unwrap_or(0);
    let end = svg[start..].find("/>").ok_or_else(|| format!("the <{tag}> of the logo is not closed"))? + start + 2;
    Ok(&svg[start..end])
}

/// The logo with the liturgical wheel at the edge of its disc. The blue disc of the logo (its one `<circle>`, and the
/// gradient it is filled with) is replaced by [`favicon::wheel_disc`], and the blue, the wheel and the mask of the blue
/// join the definitions ([`favicon::wheel_defs`]).
/// The gold gradient, the shadow of the arrow and the arrow stay where they are, after the disc. It is an error when
/// the logo is not the one this expects.
pub fn blog_logo(logo: &str) -> Result<String, String> {
    let disc = only_element(logo, "circle")?;
    if !disc.contains("fill=\"url(#a)\"") || !disc.contains("stroke=\"url(#b)\"") {
        return Err("the circle of the logo is not its disc with the gradient `a` and the gold edge `b`".to_string());
    }
    let mut svg = logo.replace(disc, &favicon::wheel_disc());
    // the gradient of the blue disc is not used any more: its definition goes, and the blue of the blog takes its place
    let close = "</radialGradient>";
    let start = svg
        .find("<radialGradient id=\"a\"")
        .ok_or_else(|| "the logo has no gradient `a`".to_string())?;
    let end = svg[start..]
        .find(close)
        .ok_or_else(|| "the gradient `a` of the logo is not closed".to_string())?
        + start
        + close.len();
    svg.replace_range(start..end, &favicon::wheel_defs());
    Ok(svg)
}

/// The mark of the orb of the blog as an inline `<svg>`, with its ids prefixed by `prefix` like [`orb_mark`].
pub fn blog_mark(prefix: &str) -> String {
    blog_logo(LOGO)
        .and_then(|svg| inline_with(&svg, prefix, &BLOG_IDS))
        .unwrap_or_else(|e| panic!("{e}"))
}

#[cfg(test)]
#[path = "orb_test.rs"]
mod orb_test;
