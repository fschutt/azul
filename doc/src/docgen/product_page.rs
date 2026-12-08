//! The pages of the products that are not shipped: a title, and one block for each feature.
//!
//! The text is in `doc/product_pages.toml`. A feature has a name and one or two short sentences. It may carry a
//! label (`status = "planned"` shows "Status: planned"), a picture and code. The label comes off
//! when the feature ships.
//!
//! [`feature_blocks_html`] and [`page_html`] take the features as a list, so a page can be fed
//! from another data file. The pages take the colors of their product through `<html
//! data-accent>`, which flora.css maps onto the stone and the band.

use serde_derive::Deserialize;

use super::site_map::{Product, SiteMap};

/// The page shell, with markers for the parts this module fills in.
static TEMPLATE: &str = include_str!("../../templates/product.template.html");

/// The stylesheet of /ui that holds the two-column grid of its example blocks.
pub static LANDING_CSS_LINK: &str = "<link rel=\"stylesheet\" href=\"/ui-landing.css\">";

/// The features of the pages, compiled into the binary.
static EMBEDDED: &str = include_str!("../../product_pages.toml");

/// The statuses a feature may carry.
pub static STATUSES: &[&str] = &["planned"];

/// The most items a block may list, and the most words of one item.
pub const ITEMS_MAX: usize = 8;
pub const ITEM_WORDS_MAX: usize = 14;

/// The most buttons under the title of a page.
pub const BUTTONS_MAX: usize = 3;

/// One feature of a product.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feature {
    pub name: String,
    /// One or two short sentences.
    pub text: String,
    /// A compact list under the text: one line for each item, at most [`ITEMS_MAX`] items of at
    /// most [`ITEM_WORDS_MAX`] words.
    #[serde(default)]
    pub items: Vec<String>,
    /// One or two words in the style of the status label, beside the heading, for example
    /// `Preliminary`.
    #[serde(default)]
    pub flag: Option<String>,
    /// `planned` shows the label "Status: planned". A feature that has shipped has none.
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub image: Option<Image>,
    /// Code that is already rendered as HTML.
    #[serde(default)]
    pub code: Option<String>,
}

/// A picture of a feature. The size keeps the page from jumping while it loads.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    pub src: String,
    pub alt: String,
    pub width: u32,
    pub height: u32,
}

/// A button under the title of a page. The first is the main one.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Button {
    pub label: String,
    /// A site path that starts with `/`, or an `https://` address.
    pub href: String,
}

/// The page of one product in the data file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageData {
    /// The id of the product in the site map.
    pub product: String,
    /// The buttons under the title: the first is the primary button, the others are secondary.
    #[serde(default, rename = "button")]
    pub buttons: Vec<Button>,
    #[serde(default, rename = "feature")]
    pub features: Vec<Feature>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Content {
    #[serde(default, rename = "page")]
    pages: Vec<PageData>,
}

/// The pages of the data file (in live mode, the file of the checkout). A test keeps it valid.
pub fn embedded() -> Vec<PageData> {
    parse(&crate::live_templates::data("product_pages.toml", EMBEDDED)).unwrap_or_else(|problems| {
        panic!(
            "doc/product_pages.toml is not valid:\n  {}",
            problems.join("\n  ")
        )
    })
}

/// Reads and checks the data of the pages against the site map.
pub fn parse(text: &str) -> Result<Vec<PageData>, Vec<String>> {
    let content: Content = toml::from_str(text).map_err(|e| vec![format!("not readable: {e}")])?;
    let problems = validate(&content.pages, &SiteMap::embedded());
    if problems.is_empty() {
        Ok(content.pages)
    } else {
        Err(problems)
    }
}

/// What can be wrong with the data of the pages.
pub fn validate(pages: &[PageData], map: &SiteMap) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen = Vec::new();
    for page in pages {
        let what = format!("the page of `{}`", page.product);
        if map.product(&page.product).is_none() {
            problems.push(format!("{what} names a product the site map does not have"));
        }
        if seen.contains(&page.product) {
            problems.push(format!("{what} is listed twice"));
        }
        seen.push(page.product.clone());
        if page.buttons.len() > BUTTONS_MAX {
            problems.push(format!("{what}: at most {BUTTONS_MAX} buttons"));
        }
        for button in &page.buttons {
            let label = &button.label;
            if label.trim().is_empty() || label.split_whitespace().count() > 4 {
                problems.push(format!("{what}: the label of a button is one to four words"));
            }
            let href = &button.href;
            if !(href.starts_with('/') && !href.starts_with("//") || href.starts_with("https://")) {
                problems.push(format!(
                    "{what}: the button `{label}` must go to a path that starts with `/` or to an https:// address"
                ));
            }
        }
        for feature in &page.features {
            let name = &feature.name;
            if name.trim().is_empty() || feature.text.trim().is_empty() {
                problems.push(format!("{what}: a feature needs a name and a sentence"));
            }
            if feature.text.split(". ").count() > 2 || feature.text.split_whitespace().count() > 40
            {
                problems.push(format!(
                    "{what}: `{name}` must be one or two sentences of at most 40 words"
                ));
            }
            if feature.items.len() > ITEMS_MAX {
                problems.push(format!("{what}: `{name}` lists at most {ITEMS_MAX} items"));
            }
            for item in &feature.items {
                if item.trim().is_empty() || item.split_whitespace().count() > ITEM_WORDS_MAX {
                    problems.push(format!(
                        "{what}: an item of `{name}` is one line of at most {ITEM_WORDS_MAX} words"
                    ));
                }
            }
            if let Some(flag) = &feature.flag {
                if flag.trim().is_empty() || flag.split_whitespace().count() > 2 {
                    problems.push(format!("{what}: the flag of `{name}` is one or two words"));
                }
            }
            if let Some(status) = &feature.status {
                if !STATUSES.contains(&status.as_str()) {
                    problems.push(format!("{what}: `{name}` has the status `{status}`"));
                }
            }
            if let Some(image) = &feature.image {
                if image.alt.trim().is_empty() || image.width == 0 || image.height == 0 {
                    problems.push(format!(
                        "{what}: the picture of `{name}` needs a description and a size"
                    ));
                }
            }
        }
    }
    problems
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A block that has a picture or code stands in two columns on a desktop, as the example blocks of
/// /ui do: the words on one side, the picture or the code on the other. On a phone the parts stand
/// one below the other.
fn is_pair(feature: &Feature) -> bool {
    feature.image.is_some() || feature.code.is_some()
}

/// The words of a block: the heading with its flag, the sentence and the list.
fn words_html(feature: &Feature) -> String {
    let flag = feature
        .flag
        .as_ref()
        .map(|f| format!(" <span class=\"pf-flag\">{}</span>", esc(f)))
        .unwrap_or_default();
    let mut out = format!(
        "<h2>{}{flag}</h2>\n<p>{}</p>\n",
        esc(&feature.name),
        esc(&feature.text)
    );
    if !feature.items.is_empty() {
        out.push_str("<ul class=\"pf-items\">\n");
        for item in &feature.items {
            out.push_str(&format!("<li>{}</li>\n", esc(item)));
        }
        out.push_str("</ul>\n");
    }
    out
}

fn status_html(feature: &Feature) -> String {
    feature
        .status
        .as_ref()
        .map(|status| format!("<span class=\"pf-status\">Status: {}</span>\n", esc(status)))
        .unwrap_or_default()
}

fn image_html(image: &Image) -> String {
    format!(
        "<img class=\"pf-shot\" src=\"{}\" alt=\"{}\" width=\"{}\" height=\"{}\" loading=\"lazy\">\n",
        esc(&image.src),
        esc(&image.alt),
        image.width,
        image.height
    )
}

/// The blocks of a list of features that have words only, as `<li>`s of a list: the name, the
/// sentence, the list and the status label. A block with a picture or code is not a card of the
/// list but a section of its own, see [`feature_sections_html`].
pub fn feature_blocks_html(features: &[Feature]) -> String {
    let mut out = String::new();
    for feature in features.iter().filter(|f| !is_pair(f)) {
        out.push_str(&format!(
            "<li class=\"pf\">\n{}{}</li>\n",
            words_html(feature),
            status_html(feature)
        ));
    }
    out
}

/// A block with a picture or code, drawn as the example sections of /ui are (`feature-section`,
/// `ui-example-grid`, `feature-intro`, `feature-image`, `feature-code`): the words on the left, the
/// picture under them, and on the right the code column. The picture slot is left out when there
/// is no picture, and so is the code column when there is no code. The page links ui-landing.css.
pub fn pair_section_html(feature: &Feature) -> String {
    // The picture of a block without code takes the second column. Beside code it stands under the
    // words, as the screenshot does on /ui.
    let grid = if feature.code.is_some() { "ui-example-grid" } else { "ui-example-grid pf-image-only" };
    let flag = feature
        .flag
        .as_ref()
        .map(|f| format!(" <span class=\"pf-flag\">{}</span>", esc(f)))
        .unwrap_or_default();
    let mut description = format!("<p>{}</p>\n", esc(&feature.text));
    if !feature.items.is_empty() {
        description.push_str("<ul class=\"pf-items\">\n");
        for item in &feature.items {
            description.push_str(&format!("<li>{}</li>\n", esc(item)));
        }
        description.push_str("</ul>\n");
    }
    let mut out = format!(
        "<section class=\"feature-section\" aria-label=\"{label}\">\n<div class=\"container\">\n<div class=\"{grid}\">\n\
         <div class=\"feature-intro\">\n<h2 class=\"feature-title\">{name}{flag}</h2>\n<div class=\"description\">\n{description}</div>\n{status}</div>\n",
        label = esc(&feature.name),
        name = esc(&feature.name),
        status = status_html(feature),
    );
    if let Some(image) = &feature.image {
        out.push_str(&format!(
            "<div class=\"feature-image\">\n<div class=\"screenshot-wrapper\">\n{}</div>\n</div>\n",
            image_html(image)
        ));
    }
    if let Some(code) = &feature.code {
        out.push_str(&format!("<div class=\"feature-code\">\n{code}\n</div>\n"));
    }
    out.push_str("</div>\n</div>\n</section>\n");
    out
}

/// The features of a page as sections. A run of blocks with words only is one list of cards in a
/// section called `label`. A block with a picture or code is a section of its own.
pub fn feature_sections_html(features: &[Feature], label: &str) -> String {
    let mut out = String::new();
    let mut plain: Vec<Feature> = Vec::new();
    let flush = |out: &mut String, plain: &mut Vec<Feature>| {
        if !plain.is_empty() {
            out.push_str(&format!(
                "<section class=\"pf-section\" aria-label=\"{}\">\n<div class=\"container\">\n\
                 <ul class=\"pf-list\">\n{}</ul>\n</div>\n</section>\n",
                esc(label),
                feature_blocks_html(plain)
            ));
            plain.clear();
        }
    };
    for feature in features {
        if is_pair(feature) {
            flush(&mut out, &mut plain);
            out.push_str(&pair_section_html(feature));
        } else {
            plain.push(feature.clone());
        }
    }
    flush(&mut out, &mut plain);
    out
}

/// A whole page: the shell, the title and the blocks of `features`.
pub fn page_html(product: &Product, features: &[Feature]) -> String {
    page_html_with(product, features, &[])
}

/// The buttons under the title: the first is the primary one.
fn buttons_html(buttons: &[Button]) -> String {
    if buttons.is_empty() {
        return String::new();
    }
    let mut out = String::from("<p class=\"app-actions\">");
    for (i, b) in buttons.iter().enumerate() {
        let kind = if i == 0 { "btn-primary" } else { "btn-secondary" };
        out.push_str(&format!(
            "<a class=\"btn {kind}\" href=\"{}\">{}</a>",
            esc(&b.href),
            esc(&b.label)
        ));
    }
    out.push_str("</p>\n");
    out
}

/// A whole page with buttons under the title.
pub fn page_html_with(product: &Product, features: &[Feature], buttons: &[Button]) -> String {
    let blocks = feature_sections_html(features, "Features");
    let main = format!("{}{blocks}", hero_html(&product.name, &buttons_html(buttons)));
    shell(
        &format!("{} - Azlin", product.name),
        &product.accent,
        &product.id,
        &main,
    )
}

/// The band at the top of a page: the title, and `after` below it.
pub fn hero_html(title: &str, after: &str) -> String {
    format!(
        "<section class=\"hero\" aria-labelledby=\"hero-heading\">\n\
         <div class=\"container\"><div class=\"hero-content\">\n\
         <h1 id=\"hero-heading\">{}</h1>\n{after}\
         </div></div>\n\
         </section>\n",
        esc(title)
    )
}

/// Puts `main` into the page shell. `page_id` is the page of the site map that lights the
/// navigation, and `accent` the color set of the page.
pub fn shell(title: &str, accent: &str, page_id: &str, main: &str) -> String {
    shell_with_head(title, accent, page_id, main, "")
}

/// [`shell`] with more tags in the head of the page, for example `noindex` on a hidden page.
pub fn shell_with_head(title: &str, accent: &str, page_id: &str, main: &str, extra_head: &str) -> String {
    let template = crate::live_templates::get("product.template.html", TEMPLATE);
    // The two-column blocks take their grid and their columns from the stylesheet of /ui.
    let landing = if main.contains("class=\"ui-example-grid") { LANDING_CSS_LINK } else { "" };
    let head = format!("{landing}{extra_head}");
    template
        .replace("@TITLE@", &esc(title))
        .replace("@ACCENT@", accent)
        .replace("<!-- HEAD -->", &head)
        .replace("<!-- NAV -->", &super::azlin_nav(page_id))
        .replace("<!-- MAIN -->", main)
        .replace("<!-- FOOTER -->", &super::azlin_footer())
}

/// Every page of this module, as (path of the file under the site root, html). The files are written
/// whether or not the pages are marked planned in the site map. The flag and the file change
/// together, and the build fails when they disagree.
pub fn pages(map: &SiteMap) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for data in embedded() {
        let Some(product) = map.product(&data.product) else {
            continue;
        };
        // A product that is hidden has no public page, and its page is not written.
        let Some(home) = product.home() else {
            continue;
        };
        out.push((
            home.path().trim_matches('/').to_string(),
            page_html_with(product, &data.features, &data.buttons),
        ));
    }
    out
}

#[cfg(test)]
#[path = "product_page_test.rs"]
mod product_page_test;
