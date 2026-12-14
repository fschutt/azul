//! The closing band at the bottom of the front page of a product, above the footer.
//!
//! The top band of the page has the headline, the picture and the buttons. The closing band may say the headline again in
//! other words, in one short line, with the same buttons under it. It is flatter and lower than the top band. It has no
//! picture, no device frame, no diagram and no terminal.
//!
//! The line is `cta_title` in `doc/page_cta.toml`. A product may have an entry without a line: its band has the
//! buttons only. A product with no entry has no band. The buttons are not given again: [`buttons_of`]
//! takes them from the finished page, from its top band, so the labels and the targets are the same by construction.
//! A page whose top band has no button has no closing band.
//!
//! A page asks for the band with the marker [`marker`], a comment at the end of its main part. `hero_devices::fill_tree` runs
//! over the finished site and puts the band in the place of the marker, or takes the marker away.

use serde_derive::Deserialize;
use crate::docgen::example_block::esc;
use crate::l10n;

/// The most words of a closing line.
pub const TITLE_WORDS_MAX: usize = 8;

/// The most buttons in the band: the band has the buttons of the top band, so it has its limit.
pub const BUTTONS_MAX: usize = super::product_page::BUTTONS_MAX;

/// The file of the lines, compiled into the binary.
pub static CONTENT: &str = include_str!("../../page_cta.toml");

/// The start of the marker of a page: `<!-- CLOSING_BAND ci -->`.
pub const MARKER_START: &str = "<!-- CLOSING_BAND ";

/// The marker of a page of the product `product`.
pub fn marker(product: &str) -> String {
    super::embed::product_marker(MARKER_START, product)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Content {
    #[serde(default)]
    cta: Vec<Line>,
}

/// One line of the file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub product: String,
    /// The line over the buttons. An entry without one has a band with the buttons only.
    #[serde(default)]
    pub cta_title: Option<String>,
}

fn parse(text: &str) -> Result<Vec<Line>, String> {
    toml::from_str::<Content>(text).map(|c| c.cta).map_err(|e| format!("page_cta.toml is not readable: {e}"))
}

/// The problems of a file of lines: a product twice, an unknown product, a line that is empty, has more than eight words, or is not one line.
/// A product with no `cta_title` is no problem.
pub fn validate(text: &str) -> Vec<String> {
    let lines = match parse(text) {
        Ok(lines) => lines,
        Err(e) => return vec![e],
    };
    let mut problems = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for line in &lines {
        let at = format!("the closing line of `{}`", line.product);
        if !super::hero_devices::CTA_PRODUCTS.contains(&line.product.as_str()) {
            problems.push(format!("{at}: the product is one of {}", super::hero_devices::CTA_PRODUCTS.join(", ")));
        }
        if seen.contains(&line.product.as_str()) {
            problems.push(format!("{at} is given twice"));
        }
        seen.push(&line.product);
        let Some(title) = &line.cta_title else { continue };
        let words = title.split_whitespace().count();
        if title.contains('\n') || title.contains('<') || title.contains('>') {
            problems.push(format!("{at} is one line of plain text"));
        }
        if !(1..=TITLE_WORDS_MAX).contains(&words) {
            problems.push(format!("{at} has {words} words, it is one to {TITLE_WORDS_MAX}"));
        }
    }
    problems
}

/// The entry of a product, from the compiled-in file. `None` when the product has none, and then it has no band.
pub fn line_of(product: &str) -> Option<Line> {
    parse(&crate::live_templates::data("page_cta.toml", CONTENT)).ok()?.into_iter().find(|l| l.product == product)
}

/// The closing line of a product, from the compiled-in file. `None` when the product has no entry or its entry has no line.
pub fn title_of(product: &str) -> Option<String> {
    line_of(product)?.cta_title
}

/// The part of a page that is its top band: from the `<section>` of class `hero` or `ui-hero` to its `</section>`.
fn top_band(page: &str) -> Option<&str> {
    let start = ["<section class=\"hero\"", "<section class=\"ui-hero\""].iter().filter_map(|s| page.find(s)).min()?;
    let rest = &page[start..];
    let end = rest.find("</section>").map_or(rest.len(), |e| e + "</section>".len());
    Some(&rest[..end])
}

/// Whether the opening tag of an anchor has the class `btn`.
fn is_button(open_tag: &str) -> bool {
    let Some(at) = open_tag.find("class=\"") else { return false };
    let rest = &open_tag[at + "class=\"".len()..];
    let classes = rest.split('"').next().unwrap_or("");
    classes.split_whitespace().any(|c| c == "btn")
}

/// Takes `<svg ...>...</svg>` out of a piece of markup.
fn without_svg(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(start) = rest.find("<svg") {
        out.push_str(&rest[..start]);
        match rest[start..].find("</svg>") {
            Some(end) => rest = &rest[start + end + "</svg>".len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The buttons of the top band of a finished page, in order, at most [`BUTTONS_MAX`]: the anchors with the class `btn`, as they are
/// in the top band, without a picture (a text link such as the one to the web version is no button).
pub fn buttons_of(page: &str) -> Vec<String> {
    let Some(band) = top_band(page) else { return Vec::new() };
    let mut out = Vec::new();
    let mut rest = band;
    while let Some(start) = rest.find("<a ") {
        let after = &rest[start..];
        let Some(open_end) = after.find('>') else { break };
        let Some(close) = after.find("</a>") else { break };
        if is_button(&after[..open_end]) {
            out.push(without_svg(&after[..close + "</a>".len()]));
        }
        rest = &after[close + "</a>".len()..];
        if out.len() == BUTTONS_MAX {
            break;
        }
    }
    out
}

/// The band: the line, when there is one, and the buttons. An empty string without a button. A band without a line has no heading and
/// no `aria-labelledby`.
pub fn band_html(title: Option<&str>, buttons: &[String]) -> String {
    band_words_html(title.map(esc).as_deref(), buttons)
}

/// [`band_html`] for a line that is already HTML: escaped text or the token of a key.
fn band_words_html(title_html: Option<&str>, buttons: &[String]) -> String {
    if buttons.is_empty() {
        return String::new();
    }
    let (labelled, heading) = match title_html {
        Some(title) => (
            " aria-labelledby=\"cta-band-heading\"",
            format!("<h2 id=\"cta-band-heading\">{title}</h2>\n"),
        ),
        None => ("", String::new()),
    };
    format!(
        "<section class=\"cta-band\"{labelled}>\n\
         <div class=\"container\">\n\
         {heading}\
         <p class=\"cta-band-actions\">{}</p>\n\
         </div>\n\
         </section>\n",
        buttons.join("")
    )
}

/// The band of a page of `product`: its line and the buttons of the top band of `page`. Empty when the product has no entry or the
/// page has no button.
pub fn band_for(product: &str, page: &str) -> String {
    match line_of(product) {
        Some(line) => {
            let title = line.cta_title.as_deref().map(|t| l10n::mirror(&super::product_page::page_key(product, "cta"), t));
            band_words_html(title.as_deref(), &buttons_of(page))
        }
        None => String::new(),
    }
}

#[cfg(test)]
#[path = "closing_band_test.rs"]
pub(crate) mod closing_band_test;
