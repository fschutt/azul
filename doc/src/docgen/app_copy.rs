//! The text of the app pages: a card, a description, docs and a changelog for each app.
//!
//! The text is in `api.json`, under `apps` in the entry of a version. An app is keyed by its
//! `package` in `scripts/demo_apps.toml`. Each text is an array of strings that make up one
//! Markdown document, as `notes` does. One function below renders each of the three pages:
//!
//! - `/apps/<slug>`: [`description_html`] (and [`card_html`] on the front page)
//! - `/apps/<slug>/docs`: [`docs_html`]
//! - `/apps/<slug>/releases`: [`changelog_html`]
//!
//! The functions take `Option<&AppCopy>` and give an empty string for an app without copy.
//! [`problems`] holds the rules that keep the copy honest. `azul-doc check` runs it and a test
//! runs it on the `api.json` of the repository.

use std::collections::{BTreeMap, BTreeSet};

use indexmap::IndexMap;
use serde_derive::Deserialize;

use super::{
    apps::{placeholder_screens, short_name, Screen},
    markdown_lines,
    site_map::SiteMap,
};
use crate::{
    api::{AppCopy, AppSection, ChangelogEntry, Device, SectionShot},
    dllgen::demo_apps::Manifest,
    l10n,
};
use crate::docgen::example_block::esc;

/// The most words a card may have.
pub const CARD_MAX_WORDS: usize = 40;

/// The fewest and the most words a description may have.
pub const DESCRIPTION_WORDS: std::ops::RangeInclusive<usize> = 30..=200;

/// The most words one sentence may have.
pub const SENTENCE_MAX_WORDS: usize = 40;

/// The scenes of the screenshot job: `scripts/site_screens.toml`, compiled into the binary.
static SCREENS_TOML: &str = include_str!("../../../scripts/site_screens.toml");

/// The scenes the pages want and the job does not have yet: `scripts/site_scenes_wanted.toml`.
static WANTED_TOML: &str = include_str!("../../../scripts/site_scenes_wanted.toml");

/// The most sections of an app.
pub const SECTIONS_MAX: usize = 6;

/// The fewest sections of an app on the front page.
pub const FRONT_SECTIONS_MIN: usize = 3;

/// The most words of a section heading.
pub const TITLE_MAX_WORDS: usize = 6;

/// The most characters of a section heading.
pub const TITLE_MAX_CHARS: usize = 40;

/// The most words of the text of a section.
pub const SECTION_TEXT_MAX_WORDS: usize = 60;

/// The most words of a sentence of the text of a section.
pub const SECTION_SENTENCE_MAX_WORDS: usize = 25;

/// The most characters of the alt text of a picture.
pub const ALT_MAX_CHARS: usize = 160;

/// Strings that must not reach a public page: web addresses, mail addresses, the header of a key
/// and notes to self. What a product is and how it works may be public. A page says what exists and
/// nothing about plans.
static PRIVATE: &[&str] = &[
    "http://",
    "https://",
    "www.",
    "@",
    "-----begin",
    "todo",
    "fixme",
];

/// British spellings. The pages use US spelling.
static BRITISH: &[&str] = &[
    "colour",
    "behaviour",
    "favour",
    "centre",
    "grey",
    "organis",
    "recognis",
    "licence",
    "catalogue",
    "analyse",
];

/// The apps whose copy is still to be written. [`problems`] does not ask for their copy. The
/// commit that adds the copy of an app takes the app off this list, and a test keeps the list
/// honest. It is empty when every app has its text.
pub static PENDING: &[&str] = &[];

/// The lines of a Markdown document as HTML. Raw HTML in the lines is left out.
pub fn markdown_html(lines: &[String]) -> String {
    comrak::markdown_to_html(&lines.join("\n"), &comrak::Options::default())
}

fn block(class: &str, lines: &[String]) -> String {
    if lines.iter().all(|l| l.trim().is_empty()) {
        return String::new();
    }
    format!(
        "<div class=\"{class}\">\n{}</div>\n",
        markdown_html(lines)
    )
}

/// One paragraph of the lines of a text, or a blank line between two.
enum Para {
    Blank,
    Text { key: String, text: String },
}

/// Whether `text` is plain words: the Markdown renderer gives a paragraph with the words escaped and nothing else, so
/// the words can be a key of the mirror.
fn plain_paragraph(text: &str) -> bool {
    markdown_html(&[text.to_string()]) == format!("<p>{}</p>\n", esc(text))
}

/// The paragraphs of `lines`, a paragraph being the lines up to a blank one, each with its key `<prefix>-<n>`. `None`
/// when a paragraph is more than plain words (a list, a heading, a link): the block has no keys then and stays English.
fn paragraphs(prefix: &str, lines: &[String]) -> Option<Vec<Para>> {
    let mut out = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    let flush = |run: &mut Vec<&str>, out: &mut Vec<Para>| -> bool {
        if run.is_empty() {
            return true;
        }
        let text = run.join("\n");
        run.clear();
        if !plain_paragraph(&text) {
            return false;
        }
        let key = format!("{prefix}-{}", out.iter().filter(|p| matches!(p, Para::Text { .. })).count() + 1);
        out.push(Para::Text { key, text });
        true
    };
    for line in lines {
        if line.trim().is_empty() {
            if !flush(&mut run, &mut out) {
                return None;
            }
            out.push(Para::Blank);
        } else {
            run.push(line);
        }
    }
    flush(&mut run, &mut out).then_some(out)
}

/// The keys and the English of the paragraphs of `lines`, for `azul-doc l10n sync-mirrors`. Empty when the block stays English.
pub fn block_entries(prefix: &str, lines: &[String]) -> Vec<(String, String)> {
    paragraphs(prefix, lines)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| match p {
            Para::Text { key, text } => Some((key, text)),
            Para::Blank => None,
        })
        .collect()
}

/// [`markdown_html`] with the words of each plain paragraph as a key of the mirror (`<prefix>-<n>`). The tokens stand in the
/// Markdown where the words stood, and the English that comes back is what the renderer wrote.
fn mirrored_html(prefix: &str, lines: &[String]) -> String {
    let Some(paras) = paragraphs(prefix, lines) else {
        return markdown_html(lines);
    };
    let tokens: Vec<String> = paras
        .iter()
        .map(|p| match p {
            Para::Blank => String::new(),
            Para::Text { key, text } => l10n::mirror_md(key, text),
        })
        .collect();
    markdown_html(&tokens)
}

fn mirrored_block(class: &str, prefix: &str, lines: &[String]) -> String {
    if lines.iter().all(|l| l.trim().is_empty()) {
        return String::new();
    }
    format!("<div class=\"{class}\">\n{}</div>\n", mirrored_html(prefix, lines))
}

/// The text on the card of the front page of the app `slug`.
pub fn card_html(copy: Option<&AppCopy>, slug: &str) -> String {
    copy.map(|c| mirrored_block("app-copy app-card-text", &format!("app-{slug}-card"), &c.card))
        .unwrap_or_default()
}

/// The parts of a description, which is Markdown lines: the short description before its first list
/// item, and the list items that say what the app does (the sections of the page hold the same words,
/// with pictures). An item that starts with `Status: planned.` is shown nowhere, and
/// [`problems`] fails on it: a page says what exists, nothing about plans.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DescriptionParts {
    pub intro: Vec<String>,
    pub features: Vec<String>,
}

/// What a list item must never start with: it would say that the thing it names is not built yet.
const PLANNED_LABEL: &str = "Status: planned.";

pub fn description_parts(lines: &[String]) -> DescriptionParts {
    let mut parts = DescriptionParts::default();
    let mut in_list = false;
    for line in lines {
        if let Some(item) = line.trim_start().strip_prefix("- ") {
            in_list = true;
            if !item.starts_with(PLANNED_LABEL) {
                parts.features.push(item.trim().to_string());
            }
        } else if !in_list {
            parts.intro.push(line.clone());
        }
    }
    while parts.intro.last().is_some_and(|l| l.trim().is_empty()) {
        parts.intro.pop();
    }
    parts
}

/// The short description as one text: the sentences of the description before its list, joined.
/// It stands under the title of the page of the app.
pub fn intro_text(copy: Option<&AppCopy>) -> Option<String> {
    let parts = description_parts(&copy?.description);
    let text = parts.intro.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

/// The short description on the page of the app: the lines of the description before its list. The
/// list is not in the header. Its words are in the sections.
pub fn description_html(copy: Option<&AppCopy>, slug: &str) -> String {
    copy.map(|c| {
        mirrored_block(
            "app-copy app-description",
            &format!("app-{slug}-intro"),
            &description_parts(&c.description).intro,
        )
    })
    .unwrap_or_default()
}

/// The list items of the description as cards, one sentence each, for an app that has no sections.
pub fn points_html(copy: Option<&AppCopy>, slug: &str) -> String {
    let Some(copy) = copy else {
        return String::new();
    };
    let parts = description_parts(&copy.description);
    if parts.features.is_empty() {
        return String::new();
    }
    let cards: String = parts
        .features
        .iter()
        .enumerate()
        .map(|(n, f)| {
            format!(
                "<div class=\"app-point\">\n{}</div>\n",
                mirrored_html(&format!("app-{slug}-point-{}", n + 1), std::slice::from_ref(f))
            )
        })
        .collect();
    format!("<div class=\"app-points\">\n{cards}</div>\n")
}

/// The body of the docs page.
pub fn docs_html(copy: Option<&AppCopy>) -> String {
    copy.map(|c| block("app-copy app-docs", &c.docs))
        .unwrap_or_default()
}

/// Parses a `<!-- shot:desktop:<scene_key> -->` or `<!-- shot:mobile:<scene_key> -->` line from
/// `copy.docs`.
pub fn parse_shot_marker(line: &str) -> Option<(Device, &str)> {
    let inner = line.trim().strip_prefix("<!-- shot:")?.strip_suffix("-->")?.trim();
    let (dev, key) = inner.split_once(':')?;
    let device = match dev.trim() {
        "desktop" => Device::Desktop,
        "mobile" => Device::Mobile,
        _ => return None,
    };
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    Some((device, key))
}

/// Resolves a `<!-- shot:<device>:<scene_key> -->` marker to a `<figure class="pd-figure">` using
/// [`shot_source`], which falls back to the properly sized placeholder SVG when the screenshot is
/// not present.
pub fn docs_figure_html(
    slug: &str,
    device: Device,
    scene_key: &str,
    copy: Option<&AppCopy>,
    screens: &[Screen],
) -> String {
    let platform = device.name();
    let alt = copy
        .and_then(|c| {
            c.sections
                .iter()
                .flat_map(|s| s.shots.iter())
                .find(|s| s.device == device && s.scene == scene_key)
                .map(|s| s.alt.clone())
        })
        .or_else(|| {
            screens
                .iter()
                .find(|s| s.platform == platform && !s.file.starts_with('/') && s.scene_key() == scene_key)
                .filter(|s| !s.alt.is_empty())
                .map(|s| s.alt.clone())
        })
        .unwrap_or_default();
    let shot = SectionShot {
        device,
        scene: scene_key.to_string(),
        alt,
    };
    let (src, width, height, alt) = shot_source(slug, &shot, screens);
    format!(
        "<figure class=\"pd-figure\"><img src=\"{}\" alt=\"{}\" width=\"{}\" height=\"{}\" loading=\"lazy\"></figure>\n",
        esc(&src),
        esc(&alt),
        width,
        height
    )
}

/// Renders Markdown lines of `copy.docs` to HTML, turning `<!-- shot:desktop:<scene_key> -->` and
/// `<!-- shot:mobile:<scene_key> -->` lines (outside fenced code blocks) into
/// `<figure class="pd-figure">` elements.
pub fn docs_markdown_html(
    lines: &[String],
    slug: &str,
    copy: Option<&AppCopy>,
    screens: &[Screen],
) -> String {
    let mut out = String::new();
    let mut chunk: Vec<String> = Vec::new();
    let flush = |chunk: &mut Vec<String>, out: &mut String| {
        if !chunk.is_empty() {
            out.push_str(&markdown_html(chunk));
            chunk.clear();
        }
    };
    for (line, prose) in markdown_lines::with_prose(lines) {
        if prose {
            if let Some((device, key)) = parse_shot_marker(line) {
                flush(&mut chunk, &mut out);
                out.push_str(&docs_figure_html(slug, device, key, copy, screens));
                continue;
            }
        }
        chunk.push(line.clone());
    }
    flush(&mut chunk, &mut out);
    out
}

/// The name of an app in its web address: its name on its page without the `Az`, in lower case.
/// An app of the front page has the name of its card without `Azlin ` (`Azlin Docs` is `docs`).
pub fn web_name(map: &SiteMap, package: &str) -> String {
    let name = match map.front_apps.iter().find(|f| f.package == package) {
        Some(front) => front.name.strip_prefix("Azlin ").unwrap_or(&front.name),
        None => short_name(package),
    };
    name.to_lowercase()
}

/// The address the data of an app must hold in `web`: `https://<name>.azlin.io`. The pages read
/// the address from the data, and [`problems`] compares the data with this rule.
pub fn web_address(map: &SiteMap, package: &str) -> String {
    format!("https://{}.azlin.io", web_name(map, package))
}

/// The `Web` link of an app: an external link to its web version. The arrow is an icon that the
/// screen reader skips, and the link says in its name and its tooltip that it leaves the site.
pub fn web_link_html(name: &str, href: &str) -> String {
    let label = l10n::args("apps-web-open", &[("name", name)]);
    format!(
        "<a class=\"app-web\" href=\"{}\" target=\"_blank\" rel=\"noopener\" aria-label=\"{label}\" title=\"{label}\">{}\
         <svg class=\"app-web-icon\" viewBox=\"0 0 16 16\" width=\"12\" height=\"12\" aria-hidden=\"true\" focusable=\"false\">\
         <path d=\"M5 3h8v8M13 3 3 13\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.6\" \
         stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg></a>",
        esc(href),
        l10n::en("apps-web"),
    )
}

// ---- the sections ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ScreensFile {
    #[serde(default)]
    app: Vec<ScreensApp>,
}

#[derive(Debug, Deserialize)]
struct ScreensApp {
    package: String,
    #[serde(default)]
    scene: Vec<ScreensScene>,
}

#[derive(Debug, Deserialize)]
struct ScreensScene {
    platform: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    key: Option<String>,
    /// What the picture shows: the alt text of the picture in the strip.
    #[serde(default)]
    alt: String,
}

/// The words of the front page that come from `api.json` and `scripts/site_screens.toml`, with their keys and their English,
/// in the order the files give them. The cards of the apps with their strips, and the app of the suite with its description,
/// its sections and the descriptions of its pictures. `copy_of` gives the copy of a package. `azul-doc l10n sync-mirrors`
/// writes these into `doc/l10n/en/`.
pub fn front_entries<'a>(map: &SiteMap, copy_of: &dyn Fn(&str) -> Option<&'a AppCopy>) -> Vec<(String, String)> {
    let screens: ScreensFile = toml::from_str(SCREENS_TOML).unwrap_or_else(|e| panic!("scripts/site_screens.toml: {e}"));
    let mut out = Vec::new();
    for front in &map.front_apps {
        let slug = &front.slug;
        let copy = copy_of(&front.package);
        out.push((name_key(slug), front.name.clone()));
        if front.suite {
            let Some(copy) = copy else { continue };
            out.extend(block_entries(&format!("app-{slug}-intro"), &description_parts(&copy.description).intro));
            out.extend(section_entries(slug, copy));
            continue;
        }
        if let Some(copy) = copy {
            out.extend(block_entries(&format!("app-{slug}-card"), &copy.card));
        }
        for app in screens.app.iter().filter(|a| a.package == front.package) {
            for scene in app.scene.iter().filter(|s| !s.alt.is_empty()) {
                let key = scene.key.clone().filter(|k| !k.is_empty()).unwrap_or_else(|| key_of_name(&scene.name));
                out.push((strip_alt_key(slug, &scene.platform, &key), scene.alt.clone()));
            }
        }
    }
    out
}

/// The title, the text and the descriptions of the pictures of each section of the page of the app `slug`, with their English.
pub fn section_entries(slug: &str, copy: &AppCopy) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (index, section) in copy.sections.iter().enumerate() {
        out.push((section_title_key(slug, index), section.title.clone()));
        out.extend(block_entries(&section_text_prefix(slug, index), &section.text));
        for (n, shot) in section.shots.iter().enumerate() {
            if !shot.alt.is_empty() {
                out.push((shot_alt_key(slug, index, n), shot.alt.clone()));
            }
        }
    }
    out
}

/// The sections of the pages of the apps, by the slug of the app (the section of the suite is in `front_entries`). An app with no
/// section is left out.
pub fn page_entries<'a>(map: &SiteMap, copy_of: &dyn Fn(&str) -> Option<&'a AppCopy>) -> Vec<(String, Vec<(String, String)>)> {
    let suite = map.suite_app().map(|s| s.package.clone());
    let packages = map
        .front_apps
        .iter()
        .map(|f| f.package.as_str())
        .chain(map.app_groups.iter().flat_map(|g| g.apps.iter()).map(|a| a.package.as_str()));
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for package in packages {
        if suite.as_deref() == Some(package) || !seen.insert(package) {
            continue;
        }
        if let Some(copy) = copy_of(package) {
            let slug = map.app_slug(package);
            let entries = section_entries(&slug, copy);
            if !entries.is_empty() {
                out.push((slug.to_string(), entries));
            }
        }
    }
    out
}

/// A scene that a section wants and the screenshot job does not have yet.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wanted {
    pub package: String,
    pub device: Device,
    /// One lowercase word for the feature. A section that shows a phone picture and a desktop
    /// picture side by side gives both scenes the same key.
    pub key: String,
    /// What the picture must show: the state of the app, in words.
    pub shows: String,
    /// What the document, workbook, deck or mailbox must hold for the picture.
    pub sample: String,
    /// What the picture shows, in one plain sentence. The section that shows the scene uses the
    /// same words as its alt text.
    pub alt: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WantedFile {
    #[serde(default)]
    #[allow(dead_code)]
    schema: u32,
    #[serde(default)]
    scene: Vec<Wanted>,
}

/// The key of a scene name: lower case, the other characters as hyphens (`Find and replace` is
/// `find-and-replace`).
pub fn key_of_name(name: &str) -> String {
    let mut key = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            key.push(c.to_ascii_lowercase());
        } else if !key.is_empty() && !key.ends_with('-') {
            key.push('-');
        }
    }
    key.trim_end_matches('-').to_string()
}

/// Whether `key` is a key: lower case letters, digits and hyphens, at most 24 characters.
fn is_key(key: &str) -> bool {
    !key.is_empty()
        && key.chars().count() <= 24
        && key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The scenes the sections may name: those of `scripts/site_screens.toml`, and those of
/// `scripts/site_scenes_wanted.toml`. A scene has a device and a key. The key is the `key` of the
/// scene in the file, else its `name` in lower case. Keys are unique for a device in an app.
#[derive(Debug, Clone, Default)]
pub struct Scenes {
    /// The (device, key) pairs the job has, by package.
    pub taken: BTreeMap<String, BTreeSet<(String, String)>>,
    /// The scenes that are asked for.
    pub wanted: Vec<Wanted>,
}

impl Scenes {
    /// The files compiled into this binary. A test parses them.
    pub fn embedded() -> Scenes {
        Scenes::parse(SCREENS_TOML, WANTED_TOML)
            .unwrap_or_else(|e| panic!("the scene lists do not parse: {e}"))
    }

    pub fn parse(screens: &str, wanted: &str) -> Result<Scenes, String> {
        let screens: ScreensFile = toml::from_str(screens)
            .map_err(|e| format!("scripts/site_screens.toml is not readable: {e}"))?;
        let wanted: WantedFile = toml::from_str(wanted)
            .map_err(|e| format!("scripts/site_scenes_wanted.toml is not readable: {e}"))?;
        let mut taken: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
        for app in screens.app {
            let keys = taken.entry(app.package).or_default();
            for scene in app.scene {
                let key = scene.key.unwrap_or_else(|| key_of_name(&scene.name));
                keys.insert((scene.platform, key));
            }
        }
        Ok(Scenes {
            taken,
            wanted: wanted.scene,
        })
    }

    /// Whether the job has the scene.
    pub fn has(&self, package: &str, device: Device, key: &str) -> bool {
        self.taken
            .get(package)
            .is_some_and(|keys| keys.contains(&(device.name().to_string(), key.to_string())))
    }

    /// Whether the job takes phone pictures of the app and no desktop picture: an app that is built for phones only.
    pub fn phone_only(&self, package: &str) -> bool {
        self.taken
            .get(package)
            .is_some_and(|keys| !keys.is_empty() && keys.iter().all(|(device, _)| device == Device::Mobile.name()))
    }

    fn wanted_scene(&self, package: &str, device: Device, key: &str) -> Option<&Wanted> {
        self.wanted
            .iter()
            .find(|w| w.package == package && w.device == device && w.key == key)
    }

    /// Whether the job has the scene, or the pages ask for it.
    pub fn knows(&self, package: &str, device: Device, key: &str) -> bool {
        self.has(package, device, key) || self.wanted_scene(package, device, key).is_some()
    }
}

/// What is wrong with the list of wanted scenes: it must ask for what the job does not have, once.
pub fn wanted_problems(scenes: &Scenes, manifest: &Manifest) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<(String, Device, String)> = BTreeSet::new();
    for w in &scenes.wanted {
        let at = format!(
            "scripts/site_scenes_wanted.toml, {} {} {}",
            w.package,
            w.device.name(),
            w.key
        );
        let Some(app) = manifest.app(&w.package) else {
            out.push(format!("{at}: not an app of the demo list"));
            continue;
        };
        if w.device == Device::Mobile
            && !app
                .platforms
                .iter()
                .any(|p| matches!(p.id(), "android" | "ios"))
        {
            out.push(format!("{at}: the app has no phone build"));
        }
        if !is_key(&w.key) {
            out.push(format!(
                "{at}: the key is one lowercase word, at most 24 characters"
            ));
        }
        if scenes.has(&w.package, w.device, &w.key) {
            out.push(format!(
                "{at}: the job has the scene already, take it off the list"
            ));
        }
        if !seen.insert((w.package.clone(), w.device, w.key.clone())) {
            out.push(format!("{at}: asked for twice"));
        }
        if w.shows.trim().is_empty() || w.shows.split_whitespace().count() > 80 {
            out.push(format!("{at}: `shows` is one to 80 words"));
        }
        if w.sample.trim().is_empty() || w.sample.split_whitespace().count() > 60 {
            out.push(format!("{at}: `sample` is one to 60 words"));
        }
        if w.alt.trim().is_empty() || w.alt.chars().count() > ALT_MAX_CHARS || !is_plain(&w.alt) {
            out.push(format!(
                "{at}: `alt` is plain words, at most {ALT_MAX_CHARS} characters"
            ));
        }
        if !(w.shows.is_ascii() && w.sample.is_ascii()) {
            out.push(format!("{at}: use ASCII only"));
        }
    }
    out
}

/// The file of a shot, its size and its description: the screen of the job with the same platform
/// and key, else the flat placeholder of the device at the exact size of the job's pictures.
pub fn shot_source(slug: &str, shot: &SectionShot, screens: &[Screen]) -> (String, u32, u32, String) {
    let platform = shot.device.name();
    match screens
        .iter()
        .find(|s| s.platform == platform && !s.file.starts_with('/') && s.scene_key() == shot.scene)
    {
        Some(s) => (format!("/apps/{slug}/{}", s.file), s.width, s.height, shot.alt.clone()),
        None => {
            let fallback = placeholder_screens();
            let p = fallback
                .iter()
                .find(|p| p.platform == platform)
                .unwrap_or(&fallback[0]);
            (p.file.clone(), p.width, p.height, String::new())
        }
    }
}

/// The picture of a shot as an `<img>` of a feature section. `key` is the key of its description.
fn shot_html(slug: &str, key: &str, shot: &SectionShot, screens: &[Screen]) -> String {
    let platform = shot.device.name();
    let (src, width, height, alt) = shot_source(slug, shot, screens);
    let alt = if alt.is_empty() { String::new() } else { l10n::mirror(key, &alt) };
    format!(
        "<img class=\"app-feature-shot app-feature-shot-{platform}\" src=\"{}\" alt=\"{}\" \
         width=\"{}\" height=\"{}\" loading=\"lazy\">\n",
        esc(&src),
        alt,
        width,
        height
    )
}

/// The key of the name of an app of the front page. The name is a brand: every language writes it as it is.
pub fn name_key(slug: &str) -> String {
    format!("app-{slug}-name")
}

/// The key of the description of a picture of the strip of an app: the scene `scene` of the screenshot job on `platform`.
pub fn strip_alt_key(slug: &str, platform: &str, scene: &str) -> String {
    let scene = key_of_name(scene);
    let scene = if scene.is_empty() { "scene".to_string() } else { scene };
    format!("app-{slug}-strip-{}-{scene}", key_of_name(platform))
}

/// The key of the title of the section `index` (counted from 0) of the app `slug`.
pub fn section_title_key(slug: &str, index: usize) -> String {
    format!("app-{slug}-s{}-title", index + 1)
}

/// The prefix of the keys of the text of the section `index` of the app `slug`.
pub fn section_text_prefix(slug: &str, index: usize) -> String {
    format!("app-{slug}-s{}-text", index + 1)
}

/// The key of the description of the picture `shot` (counted from 0) of the section `index` of the app `slug`.
pub fn shot_alt_key(slug: &str, index: usize, shot: usize) -> String {
    format!("app-{slug}-s{}-alt-{}", index + 1, shot + 1)
}

/// The heading and the text of a section: an `<h2>` and the Markdown of the lines.
pub fn section_text_html(slug: &str, index: usize, section: &AppSection) -> String {
    format!(
        "<h2>{}</h2>\n{}",
        l10n::mirror(&section_title_key(slug, index), &section.title),
        mirrored_html(&section_text_prefix(slug, index), &section.text)
    )
}

fn section_html(slug: &str, index: usize, section: &AppSection, screens: &[Screen]) -> String {
    let side = if index % 2 == 0 { "left" } else { "right" };
    // Only a picture the job has made is a picture. A section without one has no picture slot.
    let pictures: Vec<String> = section
        .shots
        .iter()
        .enumerate()
        .map(|(n, shot)| shot_html(slug, &shot_alt_key(slug, index, n), shot, screens))
        .filter(|html| !html.is_empty())
        .collect();
    let plain = if pictures.is_empty() { " app-feature-plain" } else { "" };
    let mut out = format!(
        "<section class=\"app-feature app-feature-text-{side}{plain}\" aria-label=\"{}\">\n\
         <div class=\"app-feature-text\">\n{}",
        l10n::mirror(&section_title_key(slug, index), &section.title),
        section_text_html(slug, index, section)
    );
    if let Some(cta) = &section.cta {
        out.push_str(&format!(
            "<p class=\"app-feature-cta\"><a class=\"btn btn-secondary\" href=\"{}\">{}</a></p>\n",
            esc(&cta.href),
            esc(&cta.label)
        ));
    }
    out.push_str("</div>\n");
    if !pictures.is_empty() {
        let pair = if pictures.len() > 1 { " app-feature-shots-pair" } else { "" };
        out.push_str(&format!("<div class=\"app-feature-shots{pair}\">\n{}</div>\n", pictures.concat()));
    }
    out.push_str("</section>\n");
    out
}

/// The feature blocks of the page of an app: a heading and a text next to one or two pictures.
/// The first block has the text at the left and the picture at the right, the next one is
/// mirrored, and so on: the classes `app-feature-text-left` and `app-feature-text-right` say
/// which. `slug` is the address of the app under `/apps`, and `screens` are its screens from the
/// screenshot job (or the placeholders). A scene the job has not made yet shows the placeholder.
pub fn sections_html(copy: Option<&AppCopy>, slug: &str, screens: &[Screen]) -> String {
    let Some(copy) = copy.filter(|c| !c.sections.is_empty()) else {
        return String::new();
    };
    let mut out = String::from("<div class=\"app-features\">\n");
    for (index, section) in copy.sections.iter().enumerate() {
        out.push_str(&section_html(slug, index, section, screens));
    }
    out.push_str("</div>\n");
    out
}

/// The date a changelog entry shows: its own, else the date of the release it belongs to.
fn entry_date<'a>(
    entry: &'a ChangelogEntry,
    release_version: &str,
    release_date: &'a str,
) -> Option<&'a str> {
    match entry.date.as_deref() {
        Some(date) => Some(date),
        None if entry.version == release_version && !release_date.is_empty() => {
            Some(release_date)
        }
        None => None,
    }
}

/// The body of the releases page: a section for each release, newest first as the data has them.
/// `release_version` and `release_date` are those of the `api.json` entry that is being built.
///
/// The version and the date of a release are one heading line (`<h2 class="app-release-head">`). The notes
/// stand under it in a box of their own (`app-release-notes`) that the stylesheet sets in by 1.5em, so the
/// eye finds the version and the date first and the notes second.
pub fn changelog_html(
    copy: Option<&AppCopy>,
    release_version: &str,
    release_date: &str,
) -> String {
    let Some(copy) = copy else {
        return String::new();
    };
    let mut out = String::new();
    for entry in &copy.changelog {
        let date = entry_date(entry, release_version, release_date)
            .map(|date| format!(" <time class=\"app-release-date\" datetime=\"{0}\">{0}</time>", esc(date)))
            .unwrap_or_default();
        out.push_str(&format!(
            "<section class=\"app-copy app-release\">\n<h2 class=\"app-release-head\">{}{date}</h2>\n\
             <div class=\"app-release-notes\">\n{}</div>\n</section>\n",
            esc(&entry.version),
            markdown_html(&entry.notes),
        ));
    }
    out
}

// ---- the rules ------------------------------------------------------------------------------

fn words(lines: &[String]) -> usize {
    lines.iter().map(|l| l.split_whitespace().count()).sum()
}

/// A line without its code spans: `<id>.md` in backticks is code, not HTML.
fn outside_code(line: &str) -> String {
    line.split('`')
        .step_by(2)
        .collect::<Vec<_>>()
        .join(" ")
}

/// What is wrong with the lines of one text.
fn line_problems(what: &str, lines: &[String], out: &mut Vec<String>) {
    for (i, line) in lines.iter().enumerate() {
        let at = format!("{what}, line {}", i + 1);
        if !line.is_ascii() {
            out.push(format!("{at}: use ASCII only"));
        }
        if line != line.trim_end() || line.contains('\t') {
            out.push(format!("{at}: no tabs and no trailing blanks"));
        }
        if line.trim_start().starts_with('|') {
            out.push(format!("{at}: no tables, use a list"));
        }
        if line.starts_with("# ") {
            out.push(format!("{at}: the page has its own title, start at ##"));
        }
        let plain = outside_code(line);
        if what.ends_with(" docs") && parse_shot_marker(line).is_some() {
            continue;
        }
        if plain.contains('<') {
            out.push(format!("{at}: no HTML"));
        }
        let lower = line.to_lowercase();
        for word in PRIVATE {
            if lower.contains(word) {
                out.push(format!("{at}: `{word}` must not reach a public page"));
            }
        }
        for word in BRITISH {
            if lower.contains(word) {
                out.push(format!("{at}: `{word}` is British, use US spelling"));
            }
        }
        if line.contains("Status:") {
            out.push(format!(
                "{at}: no status line. A page says what exists and nothing about plans, so a `Status: planned.` item is not allowed"
            ));
        }
        for sentence in plain.split(". ") {
            if sentence.split_whitespace().count() > SENTENCE_MAX_WORDS {
                out.push(format!(
                    "{at}: a sentence of more than {SENTENCE_MAX_WORDS} words, split it"
                ));
            }
        }
    }
}

/// A text that is plain: no Markdown marks, no HTML, no `Status:` label.
fn is_plain(text: &str) -> bool {
    text.is_ascii()
        && !text.contains(&['*', '_', '`', '#', '<', '>', '[', ']', '|', '\t'][..])
        && text == text.trim()
}

/// What is wrong with the sections of one app.
fn section_problems(
    package: &str,
    copy: &AppCopy,
    front: bool,
    scenes: &Scenes,
    out: &mut Vec<String>,
) {
    let sections = &copy.sections;
    if sections.len() > SECTIONS_MAX {
        out.push(format!(
            "{package} sections: {} sections, at most {SECTIONS_MAX}",
            sections.len()
        ));
    }
    if front && sections.len() < FRONT_SECTIONS_MIN {
        out.push(format!(
            "{package} sections: an app of the front page needs at least {FRONT_SECTIONS_MIN} sections"
        ));
    }
    let mut titles = BTreeSet::new();
    for (i, section) in sections.iter().enumerate() {
        let what = format!("{package} section {}", i + 1);
        let title = &section.title;
        if title.trim().is_empty()
            || title.chars().count() > TITLE_MAX_CHARS
            || title.split_whitespace().count() > TITLE_MAX_WORDS
            || title.ends_with('.')
            || !is_plain(title)
        {
            out.push(format!(
                "{what}: the title is plain, at most {TITLE_MAX_WORDS} words and {TITLE_MAX_CHARS} \
                 characters, with no full stop"
            ));
        }
        if !titles.insert(title.to_lowercase()) {
            out.push(format!("{what}: the title `{title}` is used twice"));
        }
        if section.text.iter().all(|l| l.trim().is_empty()) {
            out.push(format!("{what}: the text is empty"));
        }
        if words(&section.text) > SECTION_TEXT_MAX_WORDS {
            out.push(format!(
                "{what}: the text has more than {SECTION_TEXT_MAX_WORDS} words, one to three short sentences"
            ));
        }
        for line in &section.text {
            let plain = outside_code(line);
            for sentence in plain.split(". ") {
                if sentence.split_whitespace().count() > SECTION_SENTENCE_MAX_WORDS {
                    out.push(format!(
                        "{what}: a sentence of more than {SECTION_SENTENCE_MAX_WORDS} words, split it"
                    ));
                }
            }
        }
        line_problems(&what, &section.text, out);
        // the pictures
        let shots = &section.shots;
        let devices: Vec<Device> = shots.iter().map(|s| s.device).collect();
        let shape_ok = match devices.as_slice() {
            [Device::Desktop] | [Device::Mobile, Device::Desktop] => true,
            [Device::Mobile] => scenes.phone_only(package),
            _ => false,
        };
        if !shape_ok {
            out.push(format!(
                "{what}: the pictures are one desktop picture, or a phone picture and then a desktop picture (one phone picture for an app that is built for phones only)"
            ));
        }
        for shot in shots {
            let scene = &shot.scene;
            if !is_key(scene) {
                out.push(format!(
                    "{what}: `{scene}` is not a key of a scene (lower case letters, digits and hyphens)"
                ));
            } else if !scenes.knows(package, shot.device, scene) {
                out.push(format!(
                    "{what}: the app has no {} scene `{scene}` in scripts/site_screens.toml, and none is asked for in scripts/site_scenes_wanted.toml",
                    shot.device.name()
                ));
            }
            if shot.alt.trim().is_empty() || shot.alt.chars().count() > ALT_MAX_CHARS || !is_plain(&shot.alt)
            {
                out.push(format!(
                    "{what}: the alt text of `{scene}` is plain words, at most {ALT_MAX_CHARS} characters"
                ));
            }
            line_problems(&what, std::slice::from_ref(&shot.alt), out);
            if let Some(w) = scenes.wanted_scene(package, shot.device, scene) {
                if w.alt != shot.alt {
                    out.push(format!(
                        "{what}: the alt text of `{scene}` differs from the one in scripts/site_scenes_wanted.toml"
                    ));
                }
            }
        }
        if shots.len() == 2 && shots[0].scene != shots[1].scene {
            out.push(format!(
                "{what}: a phone picture and a desktop picture side by side have the same key"
            ));
        }
        if let Some(cta) = &section.cta {
            let ok_href = cta.href.starts_with('/')
                && !cta.href.starts_with("//")
                && cta.href.is_ascii()
                && !cta.href.contains(&[' ', '<', '>', '"', '\t'][..]);
            if cta.label.trim().is_empty()
                || cta.label.split_whitespace().count() > 4
                || !is_plain(&cta.label)
            {
                out.push(format!("{what}: the link has a plain label of at most four words"));
            }
            if !ok_href {
                out.push(format!("{what}: the link goes to an address that starts at the root of the site"));
            }
        }
    }
}

/// What is wrong with the copy of the apps: the keys against the demo list, a card for each app
/// of the front page, and the rules for the lines. An empty list means the copy can ship.
pub fn problems(
    apps: &IndexMap<String, AppCopy>,
    manifest: &Manifest,
    map: &SiteMap,
) -> Vec<String> {
    problems_with_pending(apps, manifest, map, PENDING)
}

/// [`problems`] with the apps whose copy may be missing named by the caller.
pub fn problems_with_pending(
    apps: &IndexMap<String, AppCopy>,
    manifest: &Manifest,
    map: &SiteMap,
    pending: &[&str],
) -> Vec<String> {
    problems_with(apps, manifest, map, pending, &Scenes::embedded())
}

/// [`problems`] with the pending apps and the scenes named by the caller.
pub fn problems_with(
    apps: &IndexMap<String, AppCopy>,
    manifest: &Manifest,
    map: &SiteMap,
    pending: &[&str],
    scenes: &Scenes,
) -> Vec<String> {
    let mut out = wanted_problems(scenes, manifest);
    for app in &manifest.apps {
        if !apps.contains_key(&app.package) && !pending.contains(&app.package.as_str()) {
            out.push(format!(
                "{}: no copy in api.json under `apps` (scripts/demo_apps.toml lists the app)",
                app.package
            ));
        }
    }
    for package in apps.keys() {
        if manifest.app(package).is_none() {
            out.push(format!(
                "{package}: copy for an app that scripts/demo_apps.toml does not list"
            ));
        }
    }
    for front in &map.front_apps {
        let has_card = apps.get(&front.package).is_some_and(|c| !c.card.is_empty());
        if !has_card {
            out.push(format!(
                "{}: the front page shows a card for the app, and the card has no text",
                front.package
            ));
        }
    }
    for (package, copy) in apps {
        let what = |part: &str| format!("{package} {part}");
        if copy.card.len() > 1 {
            out.push(format!("{}: one line, one or two sentences", what("card")));
        }
        if words(&copy.card) > CARD_MAX_WORDS {
            out.push(format!(
                "{}: more than {CARD_MAX_WORDS} words",
                what("card")
            ));
        }
        let description = words(&copy.description);
        if !DESCRIPTION_WORDS.contains(&description) {
            out.push(format!(
                "{}: {description} words, expected {} to {}",
                what("description"),
                DESCRIPTION_WORDS.start(),
                DESCRIPTION_WORDS.end()
            ));
        }
        let expected = web_address(map, package);
        match &copy.web {
            None => out.push(format!(
                "{}: missing, the address of the web version is {expected}",
                what("web")
            )),
            Some(web) if *web != expected => {
                out.push(format!("{}: {web}, the rule gives {expected}", what("web")));
            }
            Some(_) => {}
        }
        if copy.docs.iter().all(|l| l.trim().is_empty()) {
            out.push(format!("{}: empty", what("docs")));
        }
        if copy.changelog.is_empty() {
            out.push(format!("{}: needs an entry", what("changelog")));
        }
        let front = map.front_apps.iter().any(|f| f.package == *package);
        section_problems(package, copy, front, scenes, &mut out);
        line_problems(&what("card"), &copy.card, &mut out);
        line_problems(&what("description"), &copy.description, &mut out);
        line_problems(&what("docs"), &copy.docs, &mut out);
        for entry in &copy.changelog {
            let part = format!("changelog {}", entry.version);
            if entry.version.trim().is_empty() || entry.notes.is_empty() {
                out.push(format!("{}: a version and notes are needed", what(&part)));
            }
            if let Some(date) = &entry.date {
                let digits = date.chars().filter(char::is_ascii_digit).count();
                if date.len() != 10 || digits != 8 {
                    out.push(format!("{}: the date is YYYY-MM-DD", what(&part)));
                }
            }
            line_problems(&what(&part), &entry.notes, &mut out);
        }
    }
    out
}

#[cfg(test)]
#[path = "app_copy_test.rs"]
mod app_copy_test;
