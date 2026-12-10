//! The pages of the products that are not shipped: a title, and one block for each feature.
//!
//! The text is in `doc/product_pages.toml`. A feature has a name and one or two short sentences. It may carry a
//! label (`status = "planned"` shows "Status: planned"), a picture, code, a diagram or a terminal session. The label comes off
//! when the feature ships.
//!
//! [`feature_blocks_html`] and [`page_html`] take the features as a list, so a page can be fed
//! from another data file. The pages take the colors of their product through `<html
//! data-accent>`, which flora.css maps onto the stone and the band.

use serde_derive::Deserialize;

use super::diagram::{self, Diagram};
use super::example_block;
use super::orb;
use super::site_map::{Product, SiteMap};

/// The page shell, with markers for the parts this module fills in.
static TEMPLATE: &str = include_str!("../../templates/product.template.html");

/// The orb mark and stylesheet tokens used to tint inline hero diagrams.
static LOGO_SVG: &str = include_str!("../../templates/logo.svg");
static FLORA_CSS: &str = include_str!("../../templates/flora.css");

/// The stylesheet of /ui that holds the two-column grid of its example blocks.
pub static LANDING_CSS_LINK: &str = "<link rel=\"stylesheet\" href=\"/ui-landing.css\">";

/// The features of the pages, compiled into the binary.
static EMBEDDED: &str = include_str!("../../product_pages.toml");

/// The statuses a feature may carry.
pub static STATUSES: &[&str] = &["planned"];

/// Built-in right-column hero architecture diagrams.
pub static HERO_DIAGRAMS: &[&str] = &["sharedot_mesh"];

/// Sentence and word limits for `intro` and `feature.text`.
pub const TEXT_SENTENCES_MAX: usize = 2;
pub const TEXT_WORDS_MAX: usize = 40;

/// The most items a block may list, and the most words of one item.
pub const ITEMS_MAX: usize = 8;
pub const ITEM_WORDS_MAX: usize = 14;

/// The most lines and characters of a printed terminal session.
pub const TERMINAL_LINES_MAX: usize = 16;
pub const TERMINAL_CHARS_MAX: usize = 100;

/// The most buttons under the title of a page.
pub const BUTTONS_MAX: usize = 3;

/// The most words of a headline: the line in the band of a page that stands in place of the product
/// name.
pub const HEADLINE_WORDS_MAX: usize = 8;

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
    /// A diagram for the right column, drawn as inline SVG in the colors of the product, where
    /// other pages show code.
    #[serde(default)]
    pub diagram: Option<Diagram>,
    /// A printed terminal session for the right column: a line that starts with `$ ` is a command,
    /// every other line is output. The page says whether the program exists, so a session for a
    /// product that is planned carries the beta bar of the page and no label of its own.
    #[serde(default)]
    pub terminal: Vec<String>,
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
    /// What the product is, in one or two short sentences. They stand directly under the title, in
    /// the band at the top, as they do on the other product pages.
    #[serde(default)]
    pub intro: Option<String>,
    /// The buttons under the title: the first is the primary button, the others are secondary.
    #[serde(default, rename = "button")]
    pub buttons: Vec<Button>,
    /// Optional heading above the right-column terminal session in the hero band.
    #[serde(default)]
    pub hero_title: Option<String>,
    /// Optional printed terminal session shown in the right column of the hero band.
    #[serde(default)]
    pub hero_terminal: Vec<String>,
    /// Optional named architecture SVG shown in the right column of the hero band.
    #[serde(default)]
    pub hero_diagram: Option<String>,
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
    let refused = refused_keys(text);
    if !refused.is_empty() {
        return Err(refused);
    }
    let content: Content = toml::from_str(text).map_err(|e| vec![format!("not readable: {e}")])?;
    let problems = validate(&content.pages, &SiteMap::embedded());
    if problems.is_empty() {
        Ok(content.pages)
    } else {
        Err(problems)
    }
}

/// The keys that the data of the pages does not have: `headline` of a page (the headlines have a file
/// of their own). It is refused with a message that says what to do, and not as an unknown key.
fn refused_keys(text: &str) -> Vec<String> {
    let Ok(value) = toml::from_str::<toml::Value>(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let pages = value.get("page").and_then(|p| p.as_array()).cloned().unwrap_or_default();
    for page in &pages {
        let product = page.get("product").and_then(|p| p.as_str()).unwrap_or("?");
        if page.get("headline").is_some() {
            out.push(format!(
                "the page of `{product}` has a `headline` key. The headlines are in doc/page_headlines.toml. \
                 Remove the line."
            ));
        }
    }
    out
}

/// The headlines of the pages: one line for each product, in the band at the top in place of the
/// product name. The file is `doc/page_headlines.toml`, apart from the texts of the pages, so a new
/// version of those texts does not take the headlines with it.
static HEADLINES: &str = include_str!("../../page_headlines.toml");

/// One headline of the data file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Headline {
    /// The id of the product in the site map.
    pub product: String,
    /// One line of at most [`HEADLINE_WORDS_MAX`] words. A full stop or a question mark in it is
    /// fine.
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct HeadlineContent {
    #[serde(default, rename = "headline")]
    headlines: Vec<Headline>,
}

/// The headlines of the data file (in live mode, the file of the checkout). A test keeps it valid.
pub fn headlines() -> Vec<Headline> {
    parse_headlines(&crate::live_templates::data("page_headlines.toml", HEADLINES)).unwrap_or_else(|problems| {
        panic!(
            "doc/page_headlines.toml is not valid:\n  {}",
            problems.join("\n  ")
        )
    })
}

/// The headline of the page of a product, if it has one. A page without one shows the name of the
/// product in the band at the top.
pub fn headline_of(product: &str) -> Option<String> {
    headlines().into_iter().find(|h| h.product == product).map(|h| h.text)
}

/// Reads and checks the headlines against the site map.
pub fn parse_headlines(text: &str) -> Result<Vec<Headline>, Vec<String>> {
    let content: HeadlineContent = toml::from_str(text).map_err(|e| vec![format!("not readable: {e}")])?;
    let problems = validate_headlines(&content.headlines, &SiteMap::embedded());
    if problems.is_empty() {
        Ok(content.headlines)
    } else {
        Err(problems)
    }
}

/// What can be wrong with the headlines: a product that the site map does not have, a product
/// listed twice, a line that is empty, longer than [`HEADLINE_WORDS_MAX`] words or on more than one
/// line.
pub fn validate_headlines(headlines: &[Headline], map: &SiteMap) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for h in headlines {
        let what = format!("the headline of `{}`", h.product);
        if map.product(&h.product).is_none() {
            problems.push(format!("{what} names a product the site map does not have"));
        }
        if seen.contains(&h.product.as_str()) {
            problems.push(format!("{what} is listed twice"));
        }
        seen.push(&h.product);
        if let Some(problem) = headline_problem(&h.text) {
            problems.push(format!("{what}: {problem}"));
        }
    }
    problems
}

/// What is wrong with a headline, if anything: it is one line of one to [`HEADLINE_WORDS_MAX`] words.
pub fn headline_problem(headline: &str) -> Option<String> {
    let words = headline.split_whitespace().count();
    if words == 0 || words > HEADLINE_WORDS_MAX || headline.contains('\n') {
        Some(format!("the headline is one line of one to {HEADLINE_WORDS_MAX} words"))
    } else {
        None
    }
}

/// The title in the band at the top of a page: the headline when there is one, otherwise the name of
/// the product.
pub fn heading_of<'a>(name: &'a str, headline: Option<&'a str>) -> &'a str {
    headline.map(str::trim).filter(|h| !h.is_empty()).unwrap_or(name)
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
        if let Some(intro) = &page.intro {
            if intro.trim().is_empty()
                || intro.split(". ").count() > TEXT_SENTENCES_MAX
                || intro.split_whitespace().count() > TEXT_WORDS_MAX
            {
                problems.push(format!(
                    "{what}: the intro is one or two sentences of at most {TEXT_WORDS_MAX} words"
                ));
            }
        }
        if let Some(title) = &page.hero_title {
            if title.trim().is_empty() || title.split_whitespace().count() > 4 {
                problems.push(format!("{what}: the hero title is one to four words"));
            }
            if page.hero_terminal.is_empty() {
                problems.push(format!("{what}: hero_title requires hero_terminal"));
            }
        }
        if let Some(kind) = &page.hero_diagram {
            if !HERO_DIAGRAMS.contains(&kind.as_str()) {
                problems.push(format!("{what}: unknown hero_diagram `{kind}`"));
            }
            if !page.hero_terminal.is_empty() {
                problems.push(format!(
                    "{what}: a page has at most one of hero_terminal and hero_diagram"
                ));
            }
        }
        if !page.hero_terminal.is_empty() {
            if page.hero_terminal.len() > TERMINAL_LINES_MAX
                || page.hero_terminal.iter().any(|l| l.chars().count() > TERMINAL_CHARS_MAX)
            {
                problems.push(format!(
                    "{what}: the hero terminal has at most {TERMINAL_LINES_MAX} lines of {TERMINAL_CHARS_MAX} characters"
                ));
            }
            if !page.hero_terminal[0].starts_with("$ ") {
                problems.push(format!("{what}: the hero terminal starts with a command (`$ `)"));
            }
        }
        for feature in &page.features {
            let name = &feature.name;
            if name.trim().is_empty() || feature.text.trim().is_empty() {
                problems.push(format!("{what}: a feature needs a name and a sentence"));
            }
            if feature.text.split(". ").count() > TEXT_SENTENCES_MAX
                || feature.text.split_whitespace().count() > TEXT_WORDS_MAX
            {
                problems.push(format!(
                    "{what}: `{name}` must be one or two sentences of at most {TEXT_WORDS_MAX} words"
                ));
            }
            let shown = [feature.code.is_some(), feature.diagram.is_some(), !feature.terminal.is_empty()];
            if shown.iter().filter(|s| **s).count() > 1 {
                problems.push(format!("{what}: `{name}` has one of code, diagram and terminal"));
            }
            if let Some(d) = &feature.diagram {
                for problem in diagram::validate(d) {
                    problems.push(format!("{what}: the diagram of `{name}`: {problem}"));
                }
            }
            if !feature.terminal.is_empty() {
                if feature.terminal.len() > TERMINAL_LINES_MAX
                    || feature.terminal.iter().any(|l| l.chars().count() > TERMINAL_CHARS_MAX)
                {
                    problems.push(format!(
                        "{what}: the terminal of `{name}` has at most {TERMINAL_LINES_MAX} lines of {TERMINAL_CHARS_MAX} characters"
                    ));
                }
                if !feature.terminal[0].starts_with("$ ") {
                    problems.push(format!("{what}: the terminal of `{name}` starts with a command (`$ `)"));
                }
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
    feature.image.is_some() || right_column(feature).is_some()
}

/// The right column of a block: its code as it is, or its diagram, or the panel of its terminal
/// session.
fn right_column(feature: &Feature) -> Option<String> {
    if let Some(code) = &feature.code {
        return Some(code.clone());
    }
    if let Some(d) = &feature.diagram {
        return Some(diagram::svg_html(d));
    }
    if !feature.terminal.is_empty() {
        return Some(example_block::terminal_column_html(&feature.terminal));
    }
    None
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

fn feature_intro_html(feature: &Feature) -> String {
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
    format!(
        "<div class=\"feature-intro\">\n<h2 class=\"feature-title\">{name}{flag}</h2>\n<div class=\"description\">\n{description}</div>\n{status}</div>\n",
        name = esc(&feature.name),
        status = status_html(feature),
    )
}

/// A block with a picture or code, drawn as the example sections of /ui are (`feature-section`,
/// `ui-example-grid`, `feature-intro`, `feature-image`, `feature-code`): the words on the left, the
/// picture under them, and on the right the code column. The picture slot is left out when there
/// is no picture, and so is the code column when there is no code. The page links ui-landing.css.
pub fn pair_section_html(feature: &Feature) -> String {
    // The picture of a block without code takes the second column. Beside code it stands under the
    // words, as the screenshot does on /ui.
    let right = right_column(feature);
    let grid = if right.is_some() { "ui-example-grid" } else { "ui-example-grid pf-image-only" };
    let mut out = format!(
        "<section class=\"feature-section\" aria-label=\"{label}\">\n<div class=\"container\">\n<div class=\"{grid}\">\n{intro}",
        label = esc(&feature.name),
        intro = feature_intro_html(feature),
    );
    if let Some(image) = &feature.image {
        out.push_str(&format!(
            "<div class=\"feature-image\">\n<div class=\"screenshot-wrapper\">\n{}</div>\n</div>\n",
            image_html(image)
        ));
    }
    if let Some(code) = right {
        out.push_str(&format!("<div class=\"feature-code\">\n{code}\n</div>\n"));
    }
    out.push_str("</div>\n</div>\n</section>\n");
    out
}

/// A words-only block on a page that also carries two-column sections: drawn as an unboxed
/// `feature-section` so mixed pages keep one unified editorial layout without `.pf` card lists.
pub fn plain_section_html(feature: &Feature) -> String {
    format!(
        "<section class=\"feature-section\" aria-label=\"{label}\">\n<div class=\"container\">\n{intro}</div>\n</section>\n",
        label = esc(&feature.name),
        intro = feature_intro_html(feature),
    )
}

/// The features of a page as sections. When every block is words-only, they render as one compact
/// list of `.pf` cards in a section called `label`. When a page has two-column blocks, every block
/// renders as a full-width editorial `feature-section` (two-column when paired, single-column when
/// words-only) so `.pf` card lists never clash with `feature-section` rows.
pub fn feature_sections_html(features: &[Feature], label: &str) -> String {
    if features.is_empty() {
        return String::new();
    }
    if !features.iter().any(is_pair) {
        return format!(
            "<section class=\"pf-section\" aria-label=\"{}\">\n<div class=\"container\">\n\
             <ul class=\"pf-list\">\n{}</ul>\n</div>\n</section>\n",
            esc(label),
            feature_blocks_html(features)
        );
    }
    let mut out = String::new();
    for feature in features {
        if is_pair(feature) {
            out.push_str(&pair_section_html(feature));
        } else {
            out.push_str(&plain_section_html(feature));
        }
    }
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

/// The sentences under the title of a page, in the band at the top: what the product is.
pub fn intro_html(intro: &str) -> String {
    format!("<p class=\"hero-subtitle\">{}</p>\n", esc(intro))
}

/// The top of a product page, in the one order of every product of the suite: the title, the
/// sentences that say what the product is, the main action (the download button of an app, the
/// first button of a service), and the link to its web version. A part that is empty is left out.
/// The pages of the apps, the product pages and the front page take their top from here, so they
/// cannot drift apart.
pub fn top_html(title: &str, intro: Option<&str>, main: &str, web: &str) -> String {
    top_html_with_media(title, intro, main, web, "")
}

/// [`top_html`] with a right-column element inside the hero container (such as a product picture).
pub fn top_html_with_media(title: &str, intro: Option<&str>, main: &str, web: &str, media: &str) -> String {
    hero_with_media(
        title,
        &format!("{}{main}{web}", intro.map(intro_html).unwrap_or_default()),
        media,
    )
}

/// A whole page with buttons under the title.
pub fn page_html_with(product: &Product, features: &[Feature], buttons: &[Button]) -> String {
    page_html_full(product, None, features, buttons)
}

/// The optional right-column terminal panel inside the hero band.
fn hero_terminal_html(title: Option<&str>, lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let heading = title
        .map(|t| {
            format!(
                "<p class=\"hero-terminal-title\" style=\"margin:0 0 8px;font-family:var(--font-caps);\
                 font-size:15px;font-weight:700;font-variant:all-small-caps;letter-spacing:0.06em;\
                 color:var(--fl-band-soft)\">{}</p>\n",
                esc(t)
            )
        })
        .unwrap_or_default();
    let panel = example_block::terminal_column_html(lines);
    format!("<div class=\"hero-terminal\" style=\"min-width:0\">\n{heading}{panel}\n</div>\n")
}

/// Extracts the gradient/filter `<defs>` entries and drawable shapes from `templates/logo.svg`
/// tinted to `accent`, defining `<g id="pages-orb-<accent>">` with unique internal IDs.
fn orb_symbol_defs(accent: &str) -> String {
    let tones = orb::tones(FLORA_CSS, accent)
        .unwrap_or_else(|| panic!("flora.css has no color for the accent `{accent}`"));
    let mut swapped = orb::orb_svg(LOGO_SVG, &tones).unwrap_or_else(|e| panic!("{e}"));
    let prefix = format!("pages-orb-{accent}-");
    for id in ["a", "b", "c"] {
        swapped = swapped
            .replace(&format!("id=\"{id}\""), &format!("id=\"{prefix}{id}\""))
            .replace(&format!("url(#{id})"), &format!("url(#{prefix}{id})"));
    }
    let defs_open = swapped.find("<defs>").expect("logo.svg <defs>") + "<defs>".len();
    let defs_close = swapped.find("</defs>").expect("logo.svg </defs>");
    let svg_close = swapped.rfind("</svg>").expect("logo.svg </svg>");
    let inner_defs = swapped[defs_open..defs_close].trim();
    let shapes = swapped[defs_close + "</defs>".len()..svg_close].trim();
    format!("{inner_defs}\n<g id=\"pages-orb-{accent}\">\n{shapes}\n</g>\n")
}

fn place_orb(accent: &str, cx: f64, cy: f64, diameter: f64) -> String {
    let scale = diameter / 26.458;
    let tx = cx - diameter / 2.0;
    let ty = cy - diameter / 2.0;
    format!(
        "<use href=\"#pages-orb-{accent}\" transform=\"translate({tx:.2} {ty:.2}) scale({scale:.4})\"/>\n"
    )
}

/// One line of text in the hero picture. `class` is a `.pg-*` class of flora.css.
fn pg_text(x: i32, y: i32, class: &str, anchor: &str, text: &str) -> String {
    format!("<text class=\"{class}\" x=\"{x}\" y=\"{y}\" text-anchor=\"{anchor}\">{}</text>\n", esc(text))
}

/// An arrow from `(x1, y1)` to `(x2, y2)` with its head at the end. `class` is `pg-arrow` or the
/// dashed `pg-arrow pg-dash`.
fn pg_arrow(class: &str, x1: f64, y1: f64, x2: f64, y2: f64) -> String {
    let (dx, dy) = (x2 - x1, y2 - y1);
    let n = dx.hypot(dy);
    let (ux, uy) = (dx / n, dy / n);
    let (hx, hy) = (x2 - ux * 7.0, y2 - uy * 7.0);
    let (px, py) = (-uy * 4.5, ux * 4.5);
    format!(
        "<path class=\"{class}\" d=\"M{x1:.1} {y1:.1} L{x2:.1} {y2:.1} M{:.1} {:.1} L{x2:.1} {y2:.1} L{:.1} {:.1}\"/>\n",
        hx + px,
        hy + py,
        hx - px,
        hy - py
    )
}

/// The hero picture of ShareDot Pages (`/pages`), 400 units wide, built from the orb of
/// `templates/logo.svg` in the colors of the products. Many green AzDrive orbs sync a `.sdt`
/// file through the small red Sync SDK orb into a ring of three rose Storage Server orbs. The
/// public link goes from there through another Sync SDK orb to many black AzPageProxy orbs, which
/// serve the page to the internet. The green AzWorkspace orb stands outside: it gives the DNS
/// lines of the domain to copy, or sets them with a Cloudflare token. The text is at least 13
/// units, so it is readable at the width of a phone. The words and the shapes are in flora.css (`.pg-*`).
pub fn sharedot_hero_svg() -> String {
    let mut defs = String::new();
    for accent in ["green", "pink", "red", "black"] {
        defs.push_str(&orb_symbol_defs(accent));
    }
    let mut body = String::new();
    // Many AzDrive devices with the file they sync.
    body.push_str(&pg_text(70, 26, "pg-label", "middle", "AzDrive"));
    for (cx, cy) in [(42.0, 72.0), (98.0, 72.0), (42.0, 114.0), (98.0, 114.0)] {
        body.push_str(&place_orb("green", cx, cy, 30.0));
    }
    body.push_str("<rect class=\"pg-chip\" x=\"34\" y=\"138\" width=\"72\" height=\"22\" rx=\"4\"/>\n");
    body.push_str(&pg_text(70, 154, "pg-mono", "middle", "page.sdt"));
    // The file goes through the Sync SDK into the ring of Storage Servers.
    body.push_str(&pg_arrow("pg-arrow", 124.0, 93.0, 158.0, 93.0));
    body.push_str(&place_orb("red", 176.0, 93.0, 26.0));
    body.push_str(&pg_arrow("pg-arrow", 194.0, 93.0, 246.0, 93.0));
    body.push_str(&pg_text(176, 124, "pg-label", "middle", "Sync SDK"));
    body.push_str(&pg_text(300, 22, "pg-label", "middle", "Storage Server"));
    body.push_str(&pg_text(300, 38, "pg-note", "middle", "ciphertext only"));
    body.push_str("<circle class=\"pg-ring\" cx=\"300\" cy=\"100\" r=\"48\"/>\n");
    body.push_str("<polygon class=\"pg-tri\" points=\"300,74 277.5,113 322.5,113\"/>\n");
    for (cx, cy) in [(300.0, 74.0), (277.5, 113.0), (322.5, 113.0)] {
        body.push_str(&place_orb("pink", cx, cy, 32.0));
    }
    // The public link goes to the AzPageProxy VMs, which serve it.
    body.push_str(&pg_arrow("pg-arrow", 300.0, 150.0, 300.0, 163.0));
    body.push_str(&place_orb("red", 300.0, 176.0, 22.0));
    body.push_str(&pg_arrow("pg-arrow", 300.0, 189.0, 300.0, 214.0));
    body.push_str(&pg_text(286, 180, "pg-note", "end", "public link"));
    for cx in [249.0, 283.0, 317.0, 351.0] {
        body.push_str(&place_orb("black", cx, 232.0, 26.0));
    }
    body.push_str(&pg_text(300, 264, "pg-label", "middle", "AzPageProxy"));
    body.push_str(&pg_arrow("pg-arrow", 300.0, 272.0, 300.0, 297.0));
    body.push_str("<rect class=\"pg-net\" x=\"212\" y=\"300\" width=\"176\" height=\"34\" rx=\"6\"/>\n");
    body.push_str(&pg_text(300, 322, "pg-label", "middle", "The internet (HTTPS)"));
    // AzWorkspace stands outside: you copy its DNS lines, or give it a Cloudflare token. No domain
    // is set up in one click, because no provider has the template yet.
    body.push_str(&place_orb("green", 84.0, 232.0, 36.0));
    body.push_str(&pg_text(84, 268, "pg-label", "middle", "AzWorkspace"));
    body.push_str(&pg_text(84, 286, "pg-note", "middle", "DNS lines to copy,"));
    body.push_str(&pg_text(84, 303, "pg-note", "middle", "or a Cloudflare token"));
    body.push_str(&pg_arrow("pg-arrow pg-dash", 108.0, 232.0, 230.0, 232.0));
    body.push_str(&pg_text(170, 224, "pg-note pg-gold", "middle", "domain / DNS"));

    let alt = "How a ShareDot page gets online. Many AzDrive devices sync a page.sdt file through the Sync SDK \
               into a ring of three Storage Servers. Many AzPageProxy VMs sync the public link and \
               serve the page to the internet over HTTPS. AzWorkspace gives you the DNS lines of your domain to copy, or sets them with a Cloudflare token.";
    format!(
        "<svg class=\"pages-hero-svg\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 400 346\" \
         role=\"img\" aria-label=\"{alt}\">\n<title>{alt}</title>\n<defs>\n{defs}</defs>\n{body}</svg>"
    )
}

fn hero_diagram_html(kind: Option<&str>) -> String {
    match kind {
        Some("sharedot_mesh") => format!(
            "<div class=\"hero-diagram\">\n{}\n</div>\n",
            sharedot_hero_svg()
        ),
        _ => String::new(),
    }
}

/// A whole page: the title with `intro` directly under it and the buttons after it, then the blocks.
/// A page with a terminal session loads the script that copies its commands.
pub fn page_html_full(product: &Product, intro: Option<&str>, features: &[Feature], buttons: &[Button]) -> String {
    page_html_with_hero(product, intro, features, buttons, None, &[])
}

/// [`page_html_full`] with an optional right-column terminal panel in the hero band.
pub fn page_html_with_hero(
    product: &Product,
    intro: Option<&str>,
    features: &[Feature],
    buttons: &[Button],
    hero_title: Option<&str>,
    hero_terminal: &[String],
) -> String {
    page_html_with_hero_media(
        product,
        intro,
        features,
        buttons,
        hero_title,
        hero_terminal,
        None,
        None,
    )
}

/// [`page_html_with_hero`] with an optional named hero architecture diagram and an optional
/// headline, which is the title in the band in place of the name of the product.
#[allow(clippy::too_many_arguments)]
pub fn page_html_with_hero_media(
    product: &Product,
    intro: Option<&str>,
    features: &[Feature],
    buttons: &[Button],
    hero_title: Option<&str>,
    hero_terminal: &[String],
    hero_diagram: Option<&str>,
    headline: Option<&str>,
) -> String {
    let blocks = feature_sections_html(features, "Features");
    let media = if !hero_terminal.is_empty() {
        hero_terminal_html(hero_title, hero_terminal)
    } else {
        hero_diagram_html(hero_diagram)
    };
    let script = if !hero_terminal.is_empty() || features.iter().any(|f| !f.terminal.is_empty()) {
        example_block::commands_script_html()
    } else {
        String::new()
    };
    let main = format!(
        "{}{blocks}{script}",
        top_html_with_media(heading_of(&product.name, headline), intro, &buttons_html(buttons), "", &media)
    );
    shell(
        &format!("{} - Azlin", product.name),
        &product.accent,
        &product.id,
        &main,
    )
}

/// The band at the top of a page: the title, and `after` below it.
pub fn hero_html(title: &str, after: &str) -> String {
    hero_with_media(title, after, "")
}

/// [`hero_html`] with an optional right-column element (`media`) inside the hero container.
fn hero_with_media(title: &str, after: &str, media: &str) -> String {
    format!(
        "<section class=\"hero\" aria-labelledby=\"hero-heading\">\n\
         <div class=\"container\"><div class=\"hero-content\">\n\
         <h1 id=\"hero-heading\">{}</h1>\n{after}\
         </div>{media}</div>\n\
         </section>\n",
        esc(title)
    )
}

/// The tiles that the apps of the suite have of their own (`doc/templates/patterns/app-<slug>.svg`, one rule
/// each in `flora.css`). An app that is not in the list takes the tile of the suite.
pub const APP_TILES: &[&str] = &[
    "builder", "calculator", "calendar", "clock", "code", "companion", "contacts", "dashboard", "docs",
    "drive", "erp", "mail", "maps", "meet", "monitor", "music", "news", "notes", "paint", "passwordmanager",
    "pdf", "photo", "player", "present", "reader", "review", "setup", "sheets", "shells", "tasks", "term",
    "videocut", "widgets", "workspace",
];

/// The pattern of the band at the top of a page (`data-tile` of the page, one rule per name in
/// `flora.css`). Every product has its own ornament, and every app of the suite has a medallion of its
/// own. The pages of the suite that no app owns (the overview, the questions) have the horns.
pub fn tile_for(page_id: &str) -> Option<String> {
    if let Some(slug) = page_id.strip_prefix("app-") {
        return Some(if APP_TILES.contains(&slug) { format!("app-{slug}") } else { "horns".to_string() });
    }
    let tile = match page_id {
        "workspace" | "workspace-apps" | "workspace-faq" => "horns",
        "storage" | "storage-releases" | "storage-docs" => "flame",
        "sdk" | "sdk-docs" => "wreath",
        "ci" => "vine",
        "pages" => "rauten",
        _ => return None,
    };
    Some(tile.to_string())
}

/// Puts `main` into the page shell. `page_id` is the page of the site map that lights the
/// navigation, and `accent` the color set of the page.
pub fn shell(title: &str, accent: &str, page_id: &str, main: &str) -> String {
    shell_with_head(title, accent, page_id, main, "")
}

/// [`shell`] with more tags in the head of the page, for example `noindex` on a hidden page.
pub fn shell_with_head(title: &str, accent: &str, page_id: &str, main: &str, extra_head: &str) -> String {
    let template = crate::live_templates::get("product.template.html", TEMPLATE);
    // The editorial feature sections, two-column blocks and terminal panels take their layout from
    // the stylesheet of /ui.
    let landing = if main.contains("class=\"ui-example-grid")
        || main.contains("class=\"code-panel\"")
        || main.contains("class=\"feature-section\"")
    {
        LANDING_CSS_LINK
    } else {
        ""
    };
    let head = format!("{landing}{extra_head}");
    template
        .replace("@TITLE@", &esc(title))
        .replace("@ACCENT@", accent)
        .replace("@TILE@", &tile_for(page_id).map(|t| format!(" data-tile=\"{t}\"")).unwrap_or_default())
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
            page_html_with_hero_media(
                product,
                data.intro.as_deref(),
                &data.features,
                &data.buttons,
                data.hero_title.as_deref(),
                &data.hero_terminal,
                data.hero_diagram.as_deref(),
                headline_of(&data.product).as_deref(),
            ),
        ));
    }
    out
}

#[cfg(test)]
#[path = "product_page_test.rs"]
mod product_page_test;
