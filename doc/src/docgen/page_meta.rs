//! What every page tells a search engine and a chat about itself: a description, its one address, and the title, the words and the
//! picture of the card that a chat shows under a link.
//!
//! [`run`] works on the finished pages, like the other passes over the site (`img_dims.rs`, `l10n/pass.rs`), so no generator writes
//! such a tag and a new page has them without a line of code:
//!
//! - The description is the first paragraph of the page, cut at the end of a sentence. `doc/page_descriptions.toml` has the words
//!   of the few pages whose first paragraph says something else.
//! - The address (`canonical`) is the one that the sitemap lists: a page is written twice, `x.html` and `x/index.html`.
//! - The picture is a card (`share_card.rs`). The front page of a product, each app that is linked and the blog have a card of their
//!   own, and every page below them shows it.
//!
//! The build stops when a page has no description or when two pages have the same one.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use image::RgbaImage;
use serde_derive::Deserialize;

use super::{
    apps,
    example_block::esc,
    share_card::{self, Card, Painter},
    site_map::SiteMap,
    site_pictures, SITE_ROOT, UI_PATH,
};
use crate::{
    l10n::{autokey, tree},
    settings::ToolSettings,
};

/// The folder of the cards on the site.
pub const DIR: &str = "/cards";

/// The most characters of a description: a search engine shows about 160, a chat about 200.
const DESCRIPTION_MAX: usize = 200;
/// A paragraph shorter than this is a label, and the next one is taken.
const DESCRIPTION_MIN: usize = 40;
/// The most characters of the text on a card, beside a picture and alone.
const CARD_TEXT_MAX: [usize; 2] = [120, 180];
/// A picture of a page is shown on its card when it is a window of a desktop: at least this wide, and wider than tall.
const PICTURE_MIN_WIDTH: u32 = 560;

/// The name of the site at the end of a title. The card names the site in its own place.
static SITE_NAMES: [&str; 4] = [" - Azlin", " - Azul GUI framework", " - Azul UI Framework", " - Azul Blog"];

static TEXTS: &str = include_str!("../../page_descriptions.toml");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TextsFile {
    #[serde(default)]
    page: Vec<TextOf>,
}

/// One `[[page]]` of `doc/page_descriptions.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TextOf {
    address: String,
    text: String,
}

/// The descriptions that are written by hand.
pub struct Texts(Vec<TextOf>);

impl Texts {
    /// The file of the checkout, or the copy in the binary.
    ///
    /// # Errors
    /// The file is not valid.
    pub fn embedded() -> Result<Texts, String> {
        Texts::parse(&crate::live_templates::data("page_descriptions.toml", TEXTS))
    }

    fn parse(text: &str) -> Result<Texts, String> {
        let file: TextsFile = toml::from_str(text).map_err(|e| format!("doc/page_descriptions.toml: {e}"))?;
        for entry in &file.page {
            if !entry.address.starts_with('/') || (entry.address.len() > 1 && entry.address.ends_with('/')) {
                return Err(format!("doc/page_descriptions.toml: `{}` is no address of a page", entry.address));
            }
        }
        Ok(Texts(file.page))
    }

    /// The words for the page at `address`, with `name` filled in. The entry with the fewest `*` wins.
    fn of(&self, address: &str, name: &str) -> Option<String> {
        self.0
            .iter()
            .filter(|entry| matches_address(&entry.address, address))
            .min_by_key(|entry| entry.address.matches('*').count())
            .map(|entry| entry.text.replace("{name}", name))
    }
}

/// True when `pattern` names the address `address`: the same parts, and a `*` for any one part.
fn matches_address(pattern: &str, address: &str) -> bool {
    let (mut p, mut a) = (pattern.split('/'), address.split('/'));
    loop {
        match (p.next(), a.next()) {
            (None, None) => return true,
            (Some(p), Some(a)) if p == a || (p == "*" && !a.is_empty()) => {}
            _ => return false,
        }
    }
}

/// The address a page answers at without a detour: `/ui/api/0.2.0/app` is a folder with an `index.html` and no
/// `app.html` beside it, so the host sends a reader on to `/ui/api/0.2.0/app/`. `path` is an address without the slash.
pub fn served(root: &Path, path: &str) -> String {
    let rel = path.trim_matches('/');
    if rel.is_empty() || path.ends_with('/') {
        return path.to_string();
    }
    let page = root.join(format!("{rel}.html"));
    if !page.is_file() && root.join(rel).join("index.html").is_file() {
        return format!("{path}/");
    }
    path.to_string()
}

/// The patterns, compiled once for all the pages of one run.
struct Reader {
    title: regex::Regex,
    paragraph: regex::Regex,
    dropped: regex::Regex,
    tag: regex::Regex,
    image: regex::Regex,
    description: regex::Regex,
    language: regex::Regex,
    key: regex::Regex,
}

/// What a page says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
struct About {
    title: String,
    /// The title without the name of the site.
    name: String,
    /// The first paragraph that says something, whole.
    lead: Option<String>,
    /// The key of the words of the lead in the dictionaries, when the script of the languages changes the paragraph as a whole.
    lead_key: Option<String>,
    /// The page has a description already: its generator wrote one.
    description: Option<String>,
    language: String,
    /// The addresses of the pictures of the page, in order.
    images: Vec<String>,
}

impl Reader {
    fn new() -> Reader {
        let re = |pattern: &str| regex::Regex::new(pattern).expect("a fixed pattern");
        Reader {
            title: re(r"(?s)<title[^>]*>(.*?)</title>"),
            paragraph: re(r"(?s)<p\b([^>]*)>(.*?)</p>"),
            dropped: re(r"(?s)<(script|style|svg|button|template)\b.*?</(?:script|style|svg|button|template)>"),
            tag: re(r"(?s)<[^>]*>"),
            image: re(r#"(?s)<img\b[^>]*?\ssrc="([^"]+)""#),
            description: re(r#"(?s)<meta\s+name=["']description["']\s+content="([^"]*)""#),
            language: re(r#"(?s)<html\b[^>]*\slang="([^"]+)""#),
            key: re(r#"\sdata-i18n="([^"]+)""#),
        }
    }

    /// The words of a piece of markup, on one line.
    fn text(&self, html: &str) -> String {
        let plain = self.dropped.replace_all(html, " ");
        let plain = plain.replace("<br>", " ").replace("<br/>", " ").replace("<br />", " ");
        let plain = self.tag.replace_all(&plain, "");
        let words = autokey::decode(&plain).unwrap_or_else(|| plain.into_owned());
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// `None` for a file that is no page of its own: a stub that forwards, or a file without the main part.
    fn read(&self, html: &str) -> Option<About> {
        if html.contains("http-equiv=\"refresh\"") {
            return None;
        }
        let head = &html[..html.find("</head>")?];
        let main = &html[html.find("<main")?..];
        let main = &main[..main.find("</main>").unwrap_or(main.len())];
        let title = self.text(self.title.captures(head)?.get(1)?.as_str());
        let name = SITE_NAMES.iter().find_map(|site| title.strip_suffix(site)).unwrap_or(&title).to_string();
        let lead = self
            .paragraph
            .captures_iter(main)
            .filter(|c| !c[1].contains("docs-meta"))
            .map(|c| {
                // a text with numbers of its own has them beside the key, and the tag of the head has no place for them
                let key = self.key.captures(&c[1]).filter(|_| !c[1].contains("data-i18n-args"));
                (self.text(&c[2]), key.map(|k| k[1].to_string()))
            })
            .find(|(text, _)| text.chars().count() >= DESCRIPTION_MIN);
        let first = |re: &regex::Regex, text: &str| re.captures(text).map(|c| c[1].to_string());
        let (lead, lead_key) = lead.map_or((None, None), |(text, key)| (Some(text), key));
        Some(About {
            title,
            name,
            lead,
            lead_key,
            description: first(&self.description, head).map(|d| self.text(&d)),
            language: first(&self.language, html).unwrap_or_else(|| "en".to_string()),
            images: self.image.captures_iter(main).map(|c| c[1].to_string()).collect(),
        })
    }
}

/// `text` cut to at most `max` characters: at the end of a sentence when one ends in the second half, else after a word, with
/// an ellipsis.
fn cut(text: &str, max: usize) -> String {
    // the words before a list end in a colon, and the list is not here: the sentence goes when there is one before it
    if let Some(open) = text.strip_suffix(':') {
        let before = open.rfind(". ").map(|at| &open[..=at]).filter(|before| before.chars().count() >= DESCRIPTION_MIN);
        return cut(&before.map_or_else(|| format!("{open}\u{2026}"), str::to_string), max);
    }
    if text.chars().count() <= max {
        return text.to_string();
    }
    let end = text.char_indices().nth(max).map_or(text.len(), |(at, _)| at);
    let part = &text[..end];
    let sentence = part
        .char_indices()
        .filter(|(at, c)| matches!(c, '.' | '!' | '?') && text[at + 1..].starts_with(' '))
        .map(|(at, _)| at + 1)
        .next_back();
    if let Some(at) = sentence.filter(|at| part[..*at].chars().count() * 3 >= max) {
        return part[..at].to_string();
    }
    let word = part.rfind(' ').unwrap_or(part.len());
    format!("{}\u{2026}", part[..word].trim_end_matches([',', ';', ':', '-', ' ']))
}

/// A page as the pass knows it before it writes.
struct Page {
    /// The files below the root of the site: `x.html` and `x/index.html`.
    files: Vec<String>,
    about: About,
    description: String,
    /// The key of the description in the dictionaries.
    key: Option<String>,
}

/// The pages that have a card of their own: the front pages of the products, the list of the apps, each app that is linked, and
/// the blog, with the accent of the product (`None` for the blog).
fn card_pages(map: &SiteMap) -> BTreeMap<String, Option<String>> {
    let mut out: BTreeMap<String, Option<String>> = BTreeMap::new();
    for product in map.products.iter().filter(|p| p.is_public()) {
        let own = product.home().into_iter().chain(product.pages().filter(|p| p.id.starts_with("app-") || p.id == "workspace-apps"));
        for page in own.filter(|p| p.is_public() && p.linked && p.path().starts_with('/')) {
            let address = page.path().trim_end_matches('/');
            out.insert(if address.is_empty() { "/".to_string() } else { address.to_string() }, Some(product.accent.clone()));
        }
    }
    out.insert(super::blog::BLOG_PATH.to_string(), None);
    out
}

/// The address of the card of the page with a card at `address`: `/cards/apps-mail.png`.
fn card_path(address: &str) -> String {
    let name = address.trim_matches('/').replace('/', "-");
    format!("{DIR}/{}.png", if name.is_empty() { "front" } else { &name })
}

/// The page whose card the page at `address` shows: itself, or the nearest one above it that has a card.
fn card_owner<'a>(cards: &'a BTreeMap<String, Option<String>>, address: &str) -> &'a str {
    cards
        .keys()
        .filter(|own| address == own.as_str() || own.as_str() == "/" || address.strip_prefix(own.as_str()).is_some_and(|rest| rest.starts_with('/')))
        .max_by_key(|own| own.len())
        .map_or("/", String::as_str)
}

/// The first picture of the page that is a window of a desktop, as pixels.
fn picture_of(root: &Path, about: &About) -> Option<RgbaImage> {
    about
        .images
        .iter()
        .filter(|src| src.starts_with('/') && (src.ends_with(".png") || src.ends_with(".webp")))
        .filter_map(|src| image::open(root.join(src.trim_start_matches('/'))).ok())
        .map(image::DynamicImage::into_rgba8)
        .find(|picture| picture.width() >= PICTURE_MIN_WIDTH && picture.width() * 10 >= picture.height() * 13)
}

/// The site a page belongs to, as its card names it.
fn brand(address: &str) -> &'static str {
    if address == UI_PATH || address.starts_with(&format!("{UI_PATH}/")) { "Azul" } else { "Azlin" }
}

/// The tags of a page, for the end of its head. `card` is the address of its picture.
fn tags(page: &Page, address: &str, url: &str, card: &str) -> String {
    let about = &page.about;
    let description = esc(&page.description);
    let mut out = String::new();
    if about.description.is_none() {
        let key = page.key.as_ref().map(|key| format!(" data-i18n-attr=\"content:{}\"", esc(key))).unwrap_or_default();
        out.push_str(&format!("<meta name=\"description\" content=\"{description}\"{key}>\n"));
    }
    let kind = if address.starts_with(&format!("{}/", super::blog::BLOG_PATH)) { "article" } else { "website" };
    let locale = if about.language == "de" { "de_DE" } else { "en_US" };
    out.push_str(&format!(
        "<link rel=\"canonical\" href=\"{url}\">\n\
         <meta property=\"og:type\" content=\"{kind}\">\n\
         <meta property=\"og:site_name\" content=\"{brand}\">\n\
         <meta property=\"og:locale\" content=\"{locale}\">\n\
         <meta property=\"og:title\" content=\"{name}\">\n\
         <meta property=\"og:description\" content=\"{description}\">\n\
         <meta property=\"og:url\" content=\"{url}\">\n\
         <meta property=\"og:image\" content=\"{SITE_ROOT}{card}\">\n\
         <meta property=\"og:image:type\" content=\"image/png\">\n\
         <meta property=\"og:image:width\" content=\"{width}\">\n\
         <meta property=\"og:image:height\" content=\"{height}\">\n\
         <meta name=\"twitter:card\" content=\"summary_large_image\">\n",
        url = esc(url),
        brand = brand(address),
        name = esc(&about.name),
        width = share_card::WIDTH,
        height = share_card::HEIGHT,
    ));
    out
}

/// The mark of a page that has its tags already: a second run leaves it alone.
const DONE: &str = "<meta property=\"og:type\"";

/// What a run did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub pages: usize,
    pub cards: usize,
}

/// Reads the pages of the site. The two files of one page are one entry.
fn read_pages(root: &Path, texts: &Texts) -> Result<BTreeMap<String, Page>, Vec<String>> {
    let reader = Reader::new();
    let mut pages: BTreeMap<String, Page> = BTreeMap::new();
    let mut problems = Vec::new();
    for path in site_pictures::html_pages(root) {
        let Ok(html) = fs::read_to_string(&path) else { continue };
        if html.contains(DONE) {
            continue;
        }
        let Some(about) = reader.read(&html) else { continue };
        let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        let address = tree::page_address(&rel);
        if let Some(page) = pages.get_mut(&address) {
            page.files.push(rel);
            continue;
        }
        let written = about.description.clone().or_else(|| texts.of(&address, &about.name));
        let (description, key) = match (written, &about.lead) {
            (Some(text), _) => (text, None),
            (None, Some(lead)) => {
                let short = cut(lead, DESCRIPTION_MAX);
                // the script of the languages has the words of the whole paragraph, and none for a part of it
                let key = about.lead_key.clone().filter(|_| short == *lead);
                (short, key)
            }
            (None, None) => {
                problems.push(format!("{address} has no paragraph that says what it is: write its line in doc/page_descriptions.toml"));
                continue;
            }
        };
        pages.insert(address, Page { files: vec![rel], about, description, key });
    }
    let mut same: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (address, page) in &pages {
        same.entry(&page.description).or_default().push(address);
    }
    for (description, addresses) in same.iter().filter(|(_, addresses)| addresses.len() > 1) {
        problems.push(format!(
            "{} have the same description, `{description}`: write a line for one of them in doc/page_descriptions.toml",
            addresses.join(", ")
        ));
    }
    if problems.is_empty() { Ok(pages) } else { Err(problems) }
}

/// Writes the tags into every page of the finished site `root` and draws the cards. `doc_dir` is `doc/` of the checkout.
///
/// # Errors
/// A page without a description, two pages with the same one, or a card that cannot be drawn.
pub fn run(root: &Path, doc_dir: &Path, settings: &ToolSettings) -> anyhow::Result<Report> {
    let texts = Texts::embedded().map_err(anyhow::Error::msg)?;
    let pages = read_pages(root, &texts).map_err(|problems| anyhow::anyhow!("{}", problems.join("\n  ")))?;
    let cards = card_pages(&apps::site_map());
    let mut report = Report::default();

    let shown: BTreeSet<&str> = pages.keys().map(|address| card_owner(&cards, address)).collect();
    let missing: Vec<&str> = shown.into_iter().filter(|own| !root.join(card_path(own).trim_start_matches('/')).is_file()).collect();
    if !missing.is_empty() {
        fs::create_dir_all(root.join(DIR.trim_start_matches('/')))?;
        let painter = Painter::new(doc_dir, settings).map_err(anyhow::Error::msg)?;
        for own in missing {
            // a part of the site is built alone (`azul-doc marketing`): the card of a page that is not there waits for the whole build
            let Some(page) = pages.get(own) else { continue };
            let picture = picture_of(root, &page.about);
            let text = cut(&page.description, CARD_TEXT_MAX[usize::from(picture.is_none())]);
            let bytes = painter
                .draw(&Card {
                    brand: brand(own),
                    // the title of the front page begins with the name that stands beside the orb
                    title: page.about.name.trim_start_matches("Azlin - "),
                    text: &text,
                    address: format!("{SITE_ROOT}{own}").trim_start_matches("https://").trim_end_matches('/'),
                    accent: cards[own].as_deref(),
                    picture: picture.as_ref(),
                })
                .map_err(|e| anyhow::anyhow!("the card of {own}: {e}"))?;
            fs::write(root.join(card_path(own).trim_start_matches('/')), bytes)?;
            report.cards += 1;
        }
    }

    for (address, page) in &pages {
        let url = format!("{SITE_ROOT}{}", served(root, address));
        let block = tags(page, address, &url, &card_path(card_owner(&cards, address)));
        for rel in &page.files {
            let path = root.join(rel);
            let html = fs::read_to_string(&path)?;
            let Some(at) = html.find("</head>") else { continue };
            fs::write(&path, format!("{}{block}{}", &html[..at], &html[at..]))?;
        }
        report.pages += 1;
    }
    Ok(report)
}

#[cfg(test)]
#[path = "page_meta_test.rs"]
mod page_meta_test;
