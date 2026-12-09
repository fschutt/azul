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

/// Inline hero architecture SVG for ShareDot Pages (`/pages`), built from `templates/logo.svg`
/// tinted via `orb::tones` across `green` (`AzDrive` & `AzWorkspace`), `red` (`Sync SDK`),
/// `pink` (`Storage Server` ring) and `black` (`AzPageProxy` VMs).
pub fn sharedot_hero_svg() -> String {
    let mut defs = String::new();
    for accent in ["green", "pink", "red", "black"] {
        defs.push_str(&orb_symbol_defs(accent));
    }
    let mut orbs = String::new();
    // Outside green orb: AzWorkspace Admin GUI configuring Public link <-> Domain / DNS.
    orbs.push_str(&place_orb("green", 214.0, 51.0, 32.0));
    // Left: many green AzDrive orbs syncing a .sdt file.
    for (cx, cy) in [(48.0, 182.0), (96.0, 196.0), (50.0, 234.0), (94.0, 252.0)] {
        orbs.push_str(&place_orb("green", cx, cy, 26.0));
    }
    // Via: small red Sync SDK orbs on the sync paths into the storage ring.
    for cy in [192.0, 226.0, 260.0] {
        orbs.push_str(&place_orb("red", 168.0, cy, 18.0));
    }
    // Center: ring of three rose (pink) Storage Server orbs.
    for (cx, cy) in [(276.0, 188.0), (241.0, 250.0), (311.0, 250.0)] {
        orbs.push_str(&place_orb("pink", cx, cy, 32.0));
    }
    // Via: small red Sync SDK orbs syncing the public link to AzPageProxy VMs.
    for cy in [192.0, 226.0, 260.0] {
        orbs.push_str(&place_orb("red", 378.0, cy, 16.0));
    }
    // Right: many black AzPageProxy VM orbs serving HTTPS locally to the internet.
    for (cx, cy) in [(454.0, 184.0), (506.0, 192.0), (454.0, 228.0), (506.0, 236.0)] {
        orbs.push_str(&place_orb("black", cx, cy, 24.0));
    }

    let alt = "ShareDot Pages architecture: AzDrive devices sync an encrypted .sdt file via the Sync SDK to a three-node Storage Server ring; AzPageProxy VMs sync the public link and serve HTTPS on custom domains configured in AzWorkspace.";
    format!(
        "<svg class=\"pages-hero-svg\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 560 360\" \
         style=\"display:block;width:100%;height:auto\" role=\"img\" aria-label=\"{alt}\">\n\
         <title>{alt}</title>\n\
         <defs>\n{defs}</defs>\n\
         <rect x=\"4\" y=\"4\" width=\"552\" height=\"352\" rx=\"6\" fill=\"rgba(255,255,255,0.03)\" stroke=\"rgba(255,255,255,0.14)\" stroke-width=\"1\"/>\n\
         <text x=\"18\" y=\"38\" fill=\"#DCC17C\" font-family=\"var(--font-caps)\" font-size=\"11.5\" font-weight=\"700\" letter-spacing=\"1.2\">SHAREDOT MESH</text>\n\
         <text x=\"18\" y=\"57\" fill=\"#F3EFEA\" font-family=\"var(--font-serif)\" font-size=\"13\">Publish once in AzDrive,</text>\n\
         <text x=\"18\" y=\"74\" fill=\"#D2D2D8\" font-family=\"var(--font-serif)\" font-size=\"13\">serve globally over HTTPS.</text>\n\
         <rect x=\"186\" y=\"16\" width=\"358\" height=\"70\" rx=\"5\" fill=\"rgba(255,255,255,0.04)\" stroke=\"rgba(255,255,255,0.18)\" stroke-dasharray=\"4 3\"/>\n\
         <text x=\"240\" y=\"46\" fill=\"#F3EFEA\" font-family=\"var(--font-sans)\" font-size=\"13\" font-weight=\"700\">AzWorkspace Admin GUI</text>\n\
         <text x=\"240\" y=\"64\" fill=\"#D2D2D8\" font-family=\"var(--font-mono)\" font-size=\"10.5\">Public link &lt;-&gt; Domain / DNS</text>\n\
         <path d=\"M276 116 L276 88\" fill=\"none\" stroke=\"rgba(220,193,124,0.45)\" stroke-width=\"1.4\" stroke-dasharray=\"3 3\"/>\n\
         <text x=\"283\" y=\"105\" fill=\"#D2D2D8\" font-family=\"var(--font-serif)\" font-size=\"10\">public link</text>\n\
         <path d=\"M468 86 L468 114 M463 107 L468 114 L473 107\" fill=\"none\" stroke=\"#DCC17C\" stroke-width=\"1.8\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\n\
         <text x=\"477\" y=\"105\" fill=\"#E8CF8C\" font-family=\"var(--font-serif)\" font-size=\"10.5\">domain / DNS</text>\n\
         <rect x=\"16\" y=\"118\" width=\"116\" height=\"200\" rx=\"5\" fill=\"rgba(57,106,78,0.14)\" stroke=\"rgba(255,255,255,0.16)\"/>\n\
         <text x=\"74\" y=\"137\" text-anchor=\"middle\" fill=\"#F3EFEA\" font-family=\"var(--font-sans)\" font-size=\"13\" font-weight=\"700\">AzDrive</text>\n\
         <text x=\"74\" y=\"152\" text-anchor=\"middle\" fill=\"#D2D2D8\" font-family=\"var(--font-serif)\" font-size=\"11\">syncs .sdt file</text>\n\
         <rect x=\"34\" y=\"284\" width=\"80\" height=\"20\" rx=\"3\" fill=\"rgba(0,0,0,0.38)\" stroke=\"rgba(255,255,255,0.22)\"/>\n\
         <text x=\"74\" y=\"298\" text-anchor=\"middle\" fill=\"#F3EFEA\" font-family=\"var(--font-mono)\" font-size=\"10.5\">page.sdt</text>\n\
         <text x=\"74\" y=\"338\" text-anchor=\"middle\" fill=\"#D2D2D8\" font-family=\"var(--font-serif)\" font-size=\"11\">Team devices</text>\n\
         <text x=\"170\" y=\"154\" text-anchor=\"middle\" fill=\"#F3EFEA\" font-family=\"var(--font-sans)\" font-size=\"11.5\" font-weight=\"700\">Sync SDK</text>\n\
         <text x=\"170\" y=\"168\" text-anchor=\"middle\" fill=\"#D2D2D8\" font-family=\"var(--font-serif)\" font-size=\"10.5\">encrypted</text>\n\
         <path d=\"M132 192 L206 192 M200 188 L206 192 L200 196 M132 226 L206 226 M200 222 L206 226 L200 230 M132 260 L206 260 M200 256 L206 260 L200 264\" fill=\"none\" stroke=\"rgba(243,239,234,0.62)\" stroke-width=\"1.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\n\
         <rect x=\"208\" y=\"118\" width=\"136\" height=\"200\" rx=\"5\" fill=\"rgba(146,63,102,0.16)\" stroke=\"rgba(255,255,255,0.18)\"/>\n\
         <text x=\"276\" y=\"137\" text-anchor=\"middle\" fill=\"#F3EFEA\" font-family=\"var(--font-sans)\" font-size=\"13\" font-weight=\"700\">Storage Server</text>\n\
         <text x=\"276\" y=\"152\" text-anchor=\"middle\" fill=\"#D2D2D8\" font-family=\"var(--font-serif)\" font-size=\"11\">3-node storage mesh</text>\n\
         <circle cx=\"276\" cy=\"229\" r=\"39\" fill=\"none\" stroke=\"rgba(235,185,208,0.45)\" stroke-width=\"1.8\" stroke-dasharray=\"4 3\"/>\n\
         <polygon points=\"276,188 241,250 311,250\" fill=\"rgba(146,63,102,0.14)\" stroke=\"rgba(235,185,208,0.55)\" stroke-width=\"1.5\"/>\n\
         <rect x=\"226\" y=\"284\" width=\"100\" height=\"20\" rx=\"3\" fill=\"rgba(0,0,0,0.38)\" stroke=\"rgba(255,255,255,0.22)\"/>\n\
         <text x=\"276\" y=\"298\" text-anchor=\"middle\" fill=\"#F3EFEA\" font-family=\"var(--font-mono)\" font-size=\"10\">ciphertext mesh</text>\n\
         <text x=\"276\" y=\"338\" text-anchor=\"middle\" fill=\"#D2D2D8\" font-family=\"var(--font-serif)\" font-size=\"11\">Encrypted storage</text>\n\
         <text x=\"380\" y=\"154\" text-anchor=\"middle\" fill=\"#F3EFEA\" font-family=\"var(--font-sans)\" font-size=\"11.5\" font-weight=\"700\">Public link</text>\n\
         <text x=\"380\" y=\"168\" text-anchor=\"middle\" fill=\"#D2D2D8\" font-family=\"var(--font-serif)\" font-size=\"10.5\">sync copy</text>\n\
         <path d=\"M344 192 L414 192 M408 188 L414 192 L408 196 M344 226 L414 226 M408 222 L414 226 L408 230 M344 260 L414 260 M408 256 L414 260 L408 264\" fill=\"none\" stroke=\"rgba(243,239,234,0.62)\" stroke-width=\"1.6\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\n\
         <rect x=\"416\" y=\"118\" width=\"128\" height=\"200\" rx=\"5\" fill=\"rgba(255,255,255,0.05)\" stroke=\"rgba(255,255,255,0.20)\"/>\n\
         <text x=\"480\" y=\"137\" text-anchor=\"middle\" fill=\"#F3EFEA\" font-family=\"var(--font-sans)\" font-size=\"13\" font-weight=\"700\">AzPageProxy</text>\n\
         <text x=\"480\" y=\"152\" text-anchor=\"middle\" fill=\"#D2D2D8\" font-family=\"var(--font-serif)\" font-size=\"11\">ShareDot VMs</text>\n\
         <path d=\"M454 252 L454 280 M450 274 L454 280 L458 274 M506 254 L506 280 M502 274 L506 280 L510 274\" fill=\"none\" stroke=\"#DCC17C\" stroke-width=\"1.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\n\
         <rect x=\"426\" y=\"284\" width=\"108\" height=\"20\" rx=\"3\" fill=\"rgba(220,193,124,0.18)\" stroke=\"#C6B279\" stroke-width=\"1\"/>\n\
         <text x=\"480\" y=\"298\" text-anchor=\"middle\" fill=\"#F3EFEA\" font-family=\"var(--font-mono)\" font-size=\"10\" font-weight=\"700\">HTTPS -&gt; Internet</text>\n\
         <text x=\"480\" y=\"338\" text-anchor=\"middle\" fill=\"#D2D2D8\" font-family=\"var(--font-serif)\" font-size=\"11\">Serves the internet</text>\n\
         {orbs}</svg>"
    )
}

fn hero_diagram_html(kind: Option<&str>) -> String {
    match kind {
        Some("sharedot_mesh") => format!(
            "<div class=\"hero-diagram\" style=\"min-width:0;order:2\">\n{}\n</div>\n",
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
    )
}

/// [`page_html_with_hero`] with an optional named hero architecture diagram.
pub fn page_html_with_hero_media(
    product: &Product,
    intro: Option<&str>,
    features: &[Feature],
    buttons: &[Button],
    hero_title: Option<&str>,
    hero_terminal: &[String],
    hero_diagram: Option<&str>,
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
        top_html_with_media(&product.name, intro, &buttons_html(buttons), "", &media)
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
            ),
        ));
    }
    out
}

#[cfg(test)]
#[path = "product_page_test.rs"]
mod product_page_test;
