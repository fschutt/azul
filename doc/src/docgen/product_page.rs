//! The front pages of the products: a title, and one block for each feature.
//!
//! The text is in `doc/product_pages.toml`. A feature has a name and one or two short sentences. It may carry a
//! picture, code or a terminal session. A page says what the product does and carries no status label: a `status` key
//! in the data file is refused.
//!
//! [`feature_blocks_html`] and [`page_html`] take the features as a list, so a page can be fed
//! from another data file. The pages take the colors of their product through `<html
//! data-accent>`, which flora.css maps onto the stone and the band.

use serde_derive::Deserialize;

use super::example_block;
use super::site_map::{Product, SiteMap};
use crate::docgen::example_block::esc;
use crate::l10n;

/// The stylesheet of /ui that holds the two-column grid of its example blocks.
pub static LANDING_CSS_LINK: &str = "<link rel=\"stylesheet\" href=\"/ui-landing.css\">";

/// The features of the pages, compiled into the binary.
static EMBEDDED: &str = include_str!("../../product_pages.toml");

/// Built-in right-column hero architecture diagrams.
pub static HERO_DIAGRAMS: &[&str] = &["sharedot_mesh"];

/// Sentence and word limits for `intro` and `feature.text`.
pub const TEXT_SENTENCES_MAX: usize = 2;
pub const TEXT_WORDS_MAX: usize = 40;
/// A block of a page is a heading and up to three short sentences.
pub const FEATURE_SENTENCES_MAX: usize = 3;

/// The most items a block may list, and the most words of one item.
pub const ITEMS_MAX: usize = 8;
pub const ITEM_WORDS_MAX: usize = 14;

/// The most lines and characters of a printed terminal session or a printed screen.
pub const TERMINAL_LINES_MAX: usize = 24;
pub const TERMINAL_CHARS_MAX: usize = 100;

/// A list of definitions (a term with its words, as the list of commands of a page): the most entries, the most characters of a
/// term and the most words of an explanation.
pub const DEFINITIONS_MAX: usize = 40;
pub const DEFINITION_TERM_CHARS_MAX: usize = 110;
pub const DEFINITION_WORDS_MAX: usize = 24;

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
    /// One or two words in the style of a small label, beside the heading, for example
    /// `Preliminary`.
    #[serde(default)]
    pub flag: Option<String>,
    #[serde(default)]
    pub image: Option<Image>,
    /// A phone and a desktop screenshot shown together in the picture column.
    #[serde(default)]
    pub image_pair: Option<ImagePair>,
    /// Code that is already rendered as HTML.
    #[serde(default)]
    pub code: Option<String>,
    /// A printed terminal session for the right column: a line that starts with `$ ` is a command,
    /// every other line is output. The page says whether the program exists, so a session for a
    /// product that is planned carries the beta bar of the page and no label of its own.
    #[serde(default)]
    pub terminal: Vec<String>,
    /// A printed screen for the right column: what the reader sees in an app, as lines of text. No line is a command, and the panel
    /// has no Copy button. A block has one of `code`, `terminal` and `screen`.
    #[serde(default)]
    pub screen: Vec<String>,
    /// A list of definitions under the text: a term (a command, for example) and what it does, one below the other. It is a list of
    /// words, never a table, so it reads on a phone.
    #[serde(default)]
    pub definitions: Vec<Definition>,
    /// Set by the build, never by the data: the block had a hero picture, and this build has none. The block then shows the empty
    /// panel of the size of the picture (`pf-shot-empty`), so the page keeps its two columns.
    #[serde(skip)]
    pub placeholder: bool,
    /// Set by the build, never by the data: the start of the keys of the words of this block (`pp-ci-f3`). A block with no key
    /// (the blocks of the storage pages, of the tools) has its words as they are.
    #[serde(skip)]
    pub key: Option<String>,
}

/// One entry of a list of definitions: the term, shown as code, and the words that say what it is or does.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub term: String,
    pub text: String,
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

/// The two device pictures of one feature.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImagePair {
    pub mobile: Image,
    pub desktop: Image,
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
    crate::live_templates::load_data("product_pages.toml", EMBEDDED, parse)
}

/// Reads and checks the data of the pages against the site map.
pub fn parse(text: &str) -> Result<Vec<PageData>, Vec<String>> {
    let refused = refused_keys(text);
    if !refused.is_empty() {
        return Err(refused);
    }
    crate::live_templates::parse_checked(
        text,
        |content: &Content| validate(&content.pages, &SiteMap::embedded()),
        |content| content.pages,
    )
}

/// The keys that the data of the pages no longer has: `status` of a feature (the pages show no
/// "planned" label any more) and `headline` of a page (the headlines have a file of their own).
/// They are refused with a message that says what to do, and not as unknown keys.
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
        let features = page.get("feature").and_then(|f| f.as_array()).cloned().unwrap_or_default();
        for feature in &features {
            if feature.get("status").is_some() {
                let name = feature.get("name").and_then(|n| n.as_str()).unwrap_or("?");
                out.push(format!(
                    "the page of `{product}`: `{name}` has a `status` key. The pages show no \"planned\" \
                     label: a page says what the product does. \
                     Remove the line."
                ));
            }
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
    crate::live_templates::load_data("page_headlines.toml", HEADLINES, parse_headlines)
}

/// The headline of the page of a product, if it has one. A page without one shows the name of the
/// product in the band at the top.
pub fn headline_of(product: &str) -> Option<String> {
    headlines().into_iter().find(|h| h.product == product).map(|h| h.text)
}

/// Reads and checks the headlines against the site map.
pub fn parse_headlines(text: &str) -> Result<Vec<Headline>, Vec<String>> {
    crate::live_templates::parse_checked(
        text,
        |content: &HeadlineContent| validate_headlines(&content.headlines, &SiteMap::embedded()),
        |content| content.headlines,
    )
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
            problems.extend(feature_problems(&what, feature));
        }
    }
    problems
}

/// What can be wrong with one feature of a page or of a tool page. `what` names the page in the messages.
pub fn feature_problems(what: &str, feature: &Feature) -> Vec<String> {
    let mut problems = Vec::new();
    let name = &feature.name;
    if name.trim().is_empty() || feature.text.trim().is_empty() {
        problems.push(format!("{what}: a feature needs a name and a sentence"));
    }
    if feature.text.split(". ").count() > FEATURE_SENTENCES_MAX || feature.text.split_whitespace().count() > TEXT_WORDS_MAX {
        problems.push(format!("{what}: `{name}` must be one to {FEATURE_SENTENCES_MAX} short sentences of at most {TEXT_WORDS_MAX} words"));
    }
    let right_columns = [feature.code.is_some(), !feature.terminal.is_empty(), !feature.screen.is_empty()];
    if right_columns.iter().filter(|c| **c).count() > 1 {
        problems.push(format!("{what}: `{name}` has one of code, terminal and screen"));
    }
    if !feature.terminal.is_empty() {
        if feature.terminal.len() > TERMINAL_LINES_MAX || feature.terminal.iter().any(|l| l.chars().count() > TERMINAL_CHARS_MAX) {
            problems.push(format!(
                "{what}: the terminal of `{name}` has at most {TERMINAL_LINES_MAX} lines of {TERMINAL_CHARS_MAX} characters"
            ));
        }
        if !feature.terminal[0].starts_with("$ ") {
            problems.push(format!("{what}: the terminal of `{name}` starts with a command (`$ `)"));
        }
    }
    if !feature.screen.is_empty() {
        if feature.screen.len() > TERMINAL_LINES_MAX || feature.screen.iter().any(|l| l.chars().count() > TERMINAL_CHARS_MAX) {
            problems.push(format!(
                "{what}: the screen of `{name}` has at most {TERMINAL_LINES_MAX} lines of {TERMINAL_CHARS_MAX} characters"
            ));
        }
        if feature.screen.iter().any(|l| l.starts_with("$ ")) {
            problems.push(format!("{what}: the screen of `{name}` shows no command (`$ `); that is a terminal"));
        }
    }
    if feature.items.len() > ITEMS_MAX {
        problems.push(format!("{what}: `{name}` lists at most {ITEMS_MAX} items"));
    }
    for item in &feature.items {
        if item.trim().is_empty() || item.split_whitespace().count() > ITEM_WORDS_MAX {
            problems.push(format!("{what}: an item of `{name}` is one line of at most {ITEM_WORDS_MAX} words"));
        }
    }
    if feature.definitions.len() > DEFINITIONS_MAX {
        problems.push(format!("{what}: `{name}` lists at most {DEFINITIONS_MAX} definitions"));
    }
    for definition in &feature.definitions {
        if definition.term.trim().is_empty()
            || definition.term.chars().count() > DEFINITION_TERM_CHARS_MAX
            || definition.text.trim().is_empty()
            || definition.text.split_whitespace().count() > DEFINITION_WORDS_MAX
        {
            problems.push(format!(
                "{what}: a definition of `{name}` is a term of at most {DEFINITION_TERM_CHARS_MAX} characters and at most {DEFINITION_WORDS_MAX} words"
            ));
        }
    }
    if let Some(flag) = &feature.flag {
        if flag.trim().is_empty() || flag.split_whitespace().count() > 2 {
            problems.push(format!("{what}: the flag of `{name}` is one or two words"));
        }
    }
    if feature.image.is_some() && feature.image_pair.is_some() {
        problems.push(format!("{what}: `{name}` has one of image and image_pair"));
    }
    let pair_images = feature.image_pair.as_ref().map(|pair| [&pair.mobile, &pair.desktop]);
    for image in feature.image.iter().chain(pair_images.into_iter().flatten()) {
        if image.alt.trim().is_empty() || image.width == 0 || image.height == 0 {
            problems.push(format!("{what}: the picture of `{name}` needs a description and a size"));
        }
    }
    problems
}

/// The key of a text of the page of a product: `pp-<product>-<what>`. The English is in `doc/product_pages.toml`, in
/// `doc/page_headlines.toml` or in `doc/page_cta.toml`, and `azul-doc l10n sync-mirrors` writes it to `doc/l10n/en/products.ftl`.
pub fn page_key(product: &str, what: &str) -> String {
    format!("pp-{product}-{what}")
}

/// The start of the keys of the words of the block `index` (from 0) of the page of a product.
pub fn feature_key(product: &str, index: usize) -> String {
    format!("pp-{product}-f{}", index + 1)
}

/// A text of a block: the key's token when the block has a key, else the words escaped as they are.
fn feature_text(feature: &Feature, what: &str, english: &str) -> String {
    match &feature.key {
        Some(base) => l10n::mirror(&format!("{base}-{what}"), english),
        None => esc(english),
    }
}

/// The English of the words of one block, with their keys.
pub(crate) fn feature_entries(base: &str, feature: &Feature, out: &mut Vec<(String, String)>) {
    out.push((format!("{base}-name"), feature.name.clone()));
    out.push((format!("{base}-text"), feature.text.clone()));
    if let Some(flag) = &feature.flag {
        out.push((format!("{base}-flag"), flag.clone()));
    }
    for (i, item) in feature.items.iter().enumerate() {
        out.push((format!("{base}-item-{}", i + 1), item.clone()));
    }
    for (i, definition) in feature.definitions.iter().enumerate() {
        out.push((format!("{base}-def-{}", i + 1), definition.text.clone()));
    }
    if let Some(image) = &feature.image {
        out.push((format!("{base}-alt"), image.alt.clone()));
    }
    if let Some(pair) = &feature.image_pair {
        out.push((format!("{base}-alt-mobile"), pair.mobile.alt.clone()));
        out.push((format!("{base}-alt-desktop"), pair.desktop.alt.clone()));
    }
}

/// The words of the pages of the products with their keys: the data of the pages, the headlines and the closing lines. This is
/// what `azul-doc l10n sync-mirrors` writes to `doc/l10n/en/products.ftl`.
pub fn mirror_entries() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let map = SiteMap::embedded();
    for page in embedded() {
        let product = page.product.as_str();
        if let Some(entry) = map.product(product) {
            out.push((page_key(product, "title"), page_title(entry)));
        }
        if let Some(intro) = &page.intro {
            out.push((page_key(product, "intro"), intro.clone()));
        }
        if let Some(title) = &page.hero_title {
            out.push((page_key(product, "hero-title"), title.clone()));
        }
        for (i, button) in page.buttons.iter().enumerate() {
            out.push((page_key(product, &format!("btn-{}", i + 1)), button.label.clone()));
        }
        for (i, feature) in page.features.iter().enumerate() {
            feature_entries(&feature_key(product, i), feature, &mut out);
        }
    }
    for headline in headlines() {
        let text = headline.text.trim();
        if !text.is_empty() {
            out.push((page_key(&headline.product, "headline"), text.to_string()));
        }
    }
    for product in super::hero_devices::CTA_PRODUCTS {
        if let Some(title) = super::closing_band::title_of(product) {
            out.push((page_key(product, "cta"), title));
        }
    }
    out.extend(super::hero_devices::mirror_entries());
    out.extend(super::storage_pages::mirror_entries());
    out
}

/// A block that has a picture or code stands in two columns on a desktop, as the example blocks of
/// /ui do: the words on one side, the picture or the code on the other. On a phone the parts stand
/// one below the other.
fn is_pair(feature: &Feature) -> bool {
    feature.image.is_some() || feature.image_pair.is_some() || feature.placeholder || right_column(feature).is_some()
}

/// The right column of a block: its code as it is, the panels of its terminal session, or its printed screen.
fn right_column(feature: &Feature) -> Option<String> {
    if let Some(code) = &feature.code {
        return Some(code.clone());
    }
    if !feature.terminal.is_empty() {
        return Some(example_block::terminal_column_html(&feature.terminal));
    }
    if !feature.screen.is_empty() {
        return Some(example_block::screen_column_html(&feature.name, &feature.screen));
    }
    None
}

/// The list under the text of a block: the compact list of its items, then its list of definitions. A definition is a term in
/// code and its words, in a `<dl>`: no table, so the list reads on a phone.
fn lists_html(feature: &Feature) -> String {
    let mut out = String::new();
    if !feature.items.is_empty() {
        out.push_str("<ul class=\"pf-items\">\n");
        for (i, item) in feature.items.iter().enumerate() {
            out.push_str(&format!("<li>{}</li>\n", feature_text(feature, &format!("item-{}", i + 1), item)));
        }
        out.push_str("</ul>\n");
    }
    if !feature.definitions.is_empty() {
        out.push_str("<dl class=\"pf-defs\">\n");
        for (i, definition) in feature.definitions.iter().enumerate() {
            out.push_str(&format!(
                "<dt><code>{}</code></dt>\n<dd>{}</dd>\n",
                esc(&definition.term),
                feature_text(feature, &format!("def-{}", i + 1), &definition.text)
            ));
        }
        out.push_str("</dl>\n");
    }
    out
}

/// The words of a block: the heading with its flag, the sentence and the lists.
fn words_html(feature: &Feature) -> String {
    let flag = feature
        .flag
        .as_ref()
        .map(|f| format!(" <span class=\"pf-flag\">{}</span>", feature_text(feature, "flag", f)))
        .unwrap_or_default();
    format!(
        "<h2>{}{flag}</h2>\n<p>{}</p>\n{}",
        feature_text(feature, "name", &feature.name),
        feature_text(feature, "text", &feature.text),
        lists_html(feature)
    )
}

fn image_html(image: &Image, alt: &str) -> String {
    format!(
        "<img class=\"pf-shot\" src=\"{}\" alt=\"{alt}\" width=\"{}\" height=\"{}\" loading=\"lazy\">\n",
        esc(&image.src),
        image.width,
        image.height
    )
}

fn image_pair_html(pair: &ImagePair, feature: &Feature) -> String {
    let shot = |image: &Image, platform: &str| {
        format!(
            "<img class=\"app-feature-shot app-feature-shot-{platform}\" src=\"{}\" alt=\"{}\" width=\"{}\" height=\"{}\" loading=\"lazy\">\n",
            esc(&image.src),
            feature_text(feature, &format!("alt-{platform}"), &image.alt),
            image.width,
            image.height
        )
    };
    format!(
        "<div class=\"app-feature-shots app-feature-shots-pair\">\n{}{}</div>\n",
        shot(&pair.mobile, "mobile"),
        shot(&pair.desktop, "desktop")
    )
}

/// The blocks of a list of features that have words only, as `<li>`s of a list: the name, the
/// sentence and the list. A block with a picture or code is not a card of the
/// list but a section of its own, see [`feature_sections_html`].
pub fn feature_blocks_html(features: &[Feature]) -> String {
    let mut out = String::new();
    for feature in features.iter().filter(|f| !is_pair(f)) {
        out.push_str(&format!(
            "<li class=\"pf\">\n{}</li>\n",
            words_html(feature)
        ));
    }
    out
}

fn feature_intro_html(feature: &Feature) -> String {
    let flag = feature
        .flag
        .as_ref()
        .map(|f| format!(" <span class=\"pf-flag\">{}</span>", feature_text(feature, "flag", f)))
        .unwrap_or_default();
    let description = format!("<p>{}</p>\n{}", feature_text(feature, "text", &feature.text), lists_html(feature));
    format!(
        "<div class=\"feature-intro\">\n<h2 class=\"feature-title\">{name}{flag}</h2>\n<div class=\"description\">\n{description}</div>\n</div>\n",
        name = feature_text(feature, "name", &feature.name),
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
        label = feature_text(feature, "name", &feature.name),
        intro = feature_intro_html(feature),
    );
    if let Some(image) = &feature.image {
        out.push_str(&format!(
            "<div class=\"feature-image\">\n<div class=\"screenshot-wrapper\">\n{}</div>\n</div>\n",
            image_html(image, &feature_text(feature, "alt", &image.alt))
        ));
    } else if let Some(pair) = &feature.image_pair {
        out.push_str(&format!(
            "<div class=\"feature-image feature-image-pair\">\n{}</div>\n",
            image_pair_html(pair, feature)
        ));
    } else if feature.placeholder {
        out.push_str(&format!(
            "<div class=\"feature-image\">\n<div class=\"screenshot-wrapper\">\n{}</div>\n</div>\n",
            super::hero_devices::EMPTY_BLOCK_PICTURE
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
        label = feature_text(feature, "name", &feature.name),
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
    editorial_sections_html(features)
}

/// The features of a product page as sections, one under the other: a block with a picture, code or
/// a terminal session stands in two columns, any other block in one. There is no list of cards, so a
/// page that has only words keeps the look of the pages that have sessions.
pub fn editorial_sections_html(features: &[Feature]) -> String {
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

/// The buttons under the title of the page of `product`: the first is the primary one.
fn buttons_html(product: &str, buttons: &[Button]) -> String {
    if buttons.is_empty() {
        return String::new();
    }
    let mut out = String::from("<p class=\"app-actions\">");
    for (i, b) in buttons.iter().enumerate() {
        let kind = if i == 0 { "btn-primary" } else { "btn-secondary" };
        out.push_str(&format!(
            "<a class=\"btn {kind}\" href=\"{}\">{}</a>",
            esc(&b.href),
            l10n::mirror(&page_key(product, &format!("btn-{}", i + 1)), &b.label)
        ));
    }
    out.push_str("</p>\n");
    out
}

/// The sentences under the title of a page, in the band at the top: what the product is.
pub fn intro_html(intro: &str) -> String {
    intro_words_html(&esc(intro))
}

/// [`intro_html`] for words that are already HTML: escaped text or the token of a key.
fn intro_words_html(words: &str) -> String {
    format!("<p class=\"hero-subtitle\">{words}</p>\n")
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
    top_html_with_media_html(&esc(title), intro.map(esc).as_deref(), main, web, media)
}

/// [`top_html_with_media`] for a title and an intro that are already HTML (the token of a key, for example).
pub(crate) fn top_html_with_media_html(title_html: &str, intro_html: Option<&str>, main: &str, web: &str, media: &str) -> String {
    hero_with_media_html(
        title_html,
        &format!("{}{main}{web}", intro_html.map(intro_words_html).unwrap_or_default()),
        media,
    )
}

/// A whole page with buttons under the title.
pub fn page_html_with(product: &Product, features: &[Feature], buttons: &[Button]) -> String {
    page_html_full(product, None, features, buttons)
}

/// Where the top band of a page of a product has its picture: the marker that the finished site turns into the hero picture
/// (docgen/hero_devices.rs). A build with no picture of the product puts an empty panel of the size of the picture in its place.
pub fn hero_picture_slot(product_id: &str) -> String {
    super::hero_devices::marker(product_id)
}

/// Where the front page of a product ends: the marker that the finished site turns into the closing band
/// (docgen/closing_band.rs). Only the front page has it, no tool page, docs page or app page of the product.
pub fn closing_band_slot(product_id: &str) -> String {
    super::closing_band::marker(product_id)
}

/// The terminal panel of the page of `product`, for the right column of the top band.
fn hero_terminal_html(product: &str, title: Option<&str>, lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let heading = title
        .map(|t| format!("<p class=\"pf-media-title\">{}</p>\n", l10n::mirror(&page_key(product, "hero-title"), t)))
        .unwrap_or_default();
    let panel = example_block::terminal_column_html(lines);
    format!("<div class=\"pf-media-terminal\">\n{heading}{panel}\n</div>\n")
}

/// The hero picture of ShareDot Pages (`/pages`), 300 units wide: a hand-drawn diagram of how a page
/// gets online. A developer publishes a page file through Sync to the Storage Mesh. A proxy serves it
/// to users by a link. An administrator points the domain at the proxy. It is drawn in
/// [`super::sharedot_hero`], and the words and the colors are real text and rules of flora.css
/// (`.pages-hero-svg`). The text is at least 13 units, so it reads at the width of a phone. The result
/// ends with a newline.
pub fn sharedot_hero_svg() -> String {
    super::sharedot_hero::svg()
}

/// The diagram of a page, for the right column of the top band. Its words and lines are in the
/// ink of the band; the landing stylesheet removes the panel used by tool-page previews.
pub fn hero_diagram_html(kind: Option<&str>) -> String {
    match kind {
        Some("sharedot_mesh") => format!(
            "<div class=\"pf-media-diagram\">\n{}</div>\n",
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
/// headline. A terminal or diagram is the band's right-column media; otherwise the page emits
/// its product-picture marker.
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
    let blocks = editorial_sections_html(features);
    // A terminal or architecture diagram is the right column of the band itself. Only a page
    // without either one asks for a composed product picture.
    let hero_media = if !hero_terminal.is_empty() {
        hero_terminal_html(&product.id, hero_title, hero_terminal)
    } else if hero_diagram.is_some() {
        hero_diagram_html(hero_diagram)
    } else {
        hero_picture_slot(&product.id)
    };
    let title = headline_html(product, headline);
    let intro = intro.map(|intro| intro_token(&product.id, intro));
    let main = format!(
        "{}{blocks}{closing}",
        top_html_with_media_html(&title, intro.as_deref(), &buttons_html(&product.id, buttons), "", &hero_media),
        closing = closing_band_slot(&product.id)
    );
    shell_with_head_html(&page_title_html(product), &product.accent, &product.id, &main, "")
}

/// The title in the band at the top of the page of a product: the headline with its key, or the name of the product when the page
/// has no headline. The headline and the intro are words of the data files, so they carry a key.
pub(crate) fn headline_html(product: &Product, headline: Option<&str>) -> String {
    match headline.map(str::trim).filter(|h| !h.is_empty()) {
        Some(headline) => l10n::mirror(&page_key(&product.id, "headline"), headline),
        None => esc(&product.name),
    }
}

/// The sentences under the title of the page of a product, as the token of their key.
pub(crate) fn intro_token(product: &str, intro: &str) -> String {
    l10n::mirror(&page_key(product, "intro"), intro)
}

/// The title of the page of a product, as the tab shows it: `<name> - Azlin`, with the key of the title.
pub(crate) fn page_title_html(product: &Product) -> String {
    l10n::mirror(&page_key(&product.id, "title"), &page_title(product))
}

/// The English of the title of the page of a product.
fn page_title(product: &Product) -> String {
    format!("{} - Azlin", product.name)
}

/// The band at the top of a page: the title, and `after` below it.
pub fn hero_html(title: &str, after: &str) -> String {
    hero_with_media(title, after, "")
}

/// [`hero_html`] with an optional right-column element (`media`) inside the hero container.
fn hero_with_media(title: &str, after: &str, media: &str) -> String {
    hero_with_media_html(&esc(title), after, media)
}

/// [`hero_with_media`] with a title that is already HTML.
fn hero_with_media_html(title_html: &str, after: &str, media: &str) -> String {
    format!(
        "<section class=\"hero\" aria-labelledby=\"hero-heading\">\n\
         <div class=\"container\"><div class=\"hero-content\">\n\
         <h1 id=\"hero-heading\">{title_html}</h1>\n{after}\
         </div>{media}</div>\n\
         </section>\n"
    )
}

/// The pattern of the band at the top of a page (`data-tile` of the page, one rule per name in
/// `flora.css`). Every product has its own ornament. The pages of an app have the motif of its group in the
/// site map (`tile` of the `[[app_group]]`: flame, wreath, vine or horns), and the pages of the suite that no app
/// owns (the overview, the questions) have the horns. The front page has the cross
/// (`front-cross`, named in its template), and /ui and Pages keep their own.
pub fn tile_for(page_id: &str) -> Option<String> {
    if let Some(slug) = page_id.strip_prefix("app-") {
        return Some(SiteMap::embedded().app_tile(slug).to_string());
    }
    let tile = match page_id {
        "workspace" | "workspace-apps" | "workspace-docs" | "workspace-faq" => "horns",
        "storage" | "storage-releases" | "storage-docs" | "storage-ctl" => "damask",
        "sdk" | "sdk-docs" => "rosette",
        "ci" | "ci-docs" | "ci-ctl" => "lattice",
        "pages" | "pages-proxy" | "pages-proxy-docs" => "rauten",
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
    shell_with_head_html(&esc(title), accent, page_id, main, extra_head)
}

/// [`shell_with_head`] with a title that is already HTML: escaped words or the token of a key.
pub(crate) fn shell_with_head_html(title_html: &str, accent: &str, page_id: &str, main: &str, extra_head: &str) -> String {
    // The page shell, with markers for the parts this module fills in.
    let template = crate::live_templates::template!("product.template.html");
    // The editorial feature sections, two-column blocks and terminal panels take their layout from
    // the stylesheet of /ui.
    let landing = if main.contains("class=\"ui-example-grid")
        || main.contains("class=\"code-panel\"")
        || main.contains("class=\"feature-section\"")
        || main.contains("class=\"pf-media-diagram\"")
    {
        LANDING_CSS_LINK
    } else {
        ""
    };
    let head = format!("{landing}{extra_head}");
    template
        .replace("@TITLE@", title_html)
        .replace("@ACCENT@", accent)
        .replace("@TILE@", &tile_for(page_id).map(|t| format!(" data-tile=\"{t}\"")).unwrap_or_default())
        .replace("@FAVICON@", &super::favicon::links_or(page_id, &super::default_icon_links("", '"', "    ")))
        .replace("<!-- THEME-BOOT -->", super::get_theme_boot_script())
        .replace("<!-- HEAD -->", &head)
        .replace("<!-- NAV -->", &super::azlin_nav(page_id))
        .replace("<!-- MAIN -->", main)
        .replace("<!-- FOOTER -->", &super::azlin_footer())
}

/// Every page of this module, as (path of the file under the site root, html). The files are written
/// whether or not the pages are marked planned in the site map. The flag and the file change
/// together, and the build fails when they disagree.
pub fn pages(map: &SiteMap) -> Vec<(String, String)> {
    pages_for(map, None)
}

/// [`pages`] for a build that knows its hero pictures. A block may show a hero picture (`/heroes/<file>.webp`). A build that has no hero
/// pictures at all (`Some` with an empty list: the screenshot job did not run) shows an empty panel of the size of the picture in
/// their place, as the top band does. A build that has some keeps every block picture: one that is missing fails the check of the finished site
/// (`hero_devices::verify_tree`). `None` keeps everything, for a caller that does not ask.
pub fn pages_for(map: &SiteMap, heroes: Option<&[super::hero_devices::Hero]>) -> Vec<(String, String)> {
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
                &features_for_build(&data.product, &data.features, heroes),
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

/// The blocks of a page for a build: the pictures that point into the folder of the hero pictures are taken out when the build has no hero
/// pictures at all, and the block shows the empty panel (`placeholder`) where the picture was.
fn features_for_build(product: &str, features: &[Feature], heroes: Option<&[super::hero_devices::Hero]>) -> Vec<Feature> {
    let none_at_all = heroes.is_some_and(<[_]>::is_empty);
    let prefix = format!("/{}/", super::hero_devices::DIR);
    features
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, mut feature)| {
            feature.key = Some(feature_key(product, index));
            if none_at_all && feature.image.as_ref().is_some_and(|image| image.src.starts_with(&prefix)) {
                feature.image = None;
                feature.placeholder = true;
            }
            feature
        })
        .collect()
}

/// Publishes the source pictures named by feature image pairs. They are real app screenshots,
/// kept with the product-page data rather than added to the app's screenshot-strip manifest.
pub fn write_assets(project_root: &std::path::Path, site_root: &std::path::Path) -> anyhow::Result<()> {
    let codes = super::site_pictures::released_languages()?;
    for page in embedded() {
        for pair in page.features.iter().filter_map(|feature| feature.image_pair.as_ref()) {
            for image in [&pair.mobile, &pair.desktop] {
                let relative = image.src.strip_prefix('/').ok_or_else(|| {
                    anyhow::anyhow!("product picture {} is not a root-relative site path", image.src)
                })?;
                let name = std::path::Path::new(relative).file_name().ok_or_else(|| {
                    anyhow::anyhow!("product picture {} has no file name", image.src)
                })?;
                let from = project_root.join("doc").join("product_pages").join("img").join(name);
                let to = site_root.join(relative);
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::copy(&from, &to).map_err(|error| {
                    anyhow::anyhow!("product picture {}: {error}", from.display())
                })?;
                // the same picture in the other languages of the site (img_dims.rs shows it on their pages)
                for file in codes.iter().filter_map(|code| super::site_pictures::language_file(&name.to_string_lossy(), code)) {
                    let from = from.with_file_name(&file);
                    if from.is_file() {
                        std::fs::copy(&from, to.with_file_name(&file)).map_err(|error| {
                            anyhow::anyhow!("product picture {}: {error}", from.display())
                        })?;
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "product_page_test.rs"]
mod product_page_test;
