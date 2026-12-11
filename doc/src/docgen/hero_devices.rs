//! The hero pictures of the products: a desktop window and a phone in one picture.
//!
//! Each product page has one picture in its top band, a window of a real app on a desktop and a phone in front of it.
//! CI composes the pictures from the screenshots of the apps: `scripts/site_screens.py heroes` writes
//! `site-screens/heroes/<product>.webp` and `heroes.json`, in the artifact of the screenshots. The website job unpacks the
//! artifact into `doc/target/site-screens/`, and [`publish`] copies the files to `<site>/heroes/`.
//!
//! The data is `[heroes]` and `[[hero]]` in `scripts/site_screens.toml`, compiled in: the size and the budgets, and for each
//! product the alt text. [`check_against`] holds the folder against it. The manifest must agree with the data, every file
//! must exist with the bytes and the pixel size the manifest says, and no picture or the set as a
//! whole may be over its budget.
//!
//! The file has [`SCALE`] times as many pixels as the page shows, so the picture stays sharp on a dense display.
//! A page asks for the picture of its product with [`picture_html`]. A local build has no input folder, and the page then
//! has [`placeholder_html`] in its top band: an empty panel of the size of the picture, so the band keeps its two columns.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_derive::Deserialize;

use super::site_screens::{self, webp_dimensions};

/// The folder of the pictures in the input and on the site.
pub const DIR: &str = site_screens::HERO_DIR;

/// The name of the manifest in the folder.
pub const MANIFEST: &str = "heroes.json";

/// The pixels of a file for each CSS px of the picture on the page.
pub const SCALE: u32 = 2;

/// The products that have a closing band, whether or not their top band has a picture.
pub const CTA_PRODUCTS: [&str; 6] = ["workspace", "ui", "storage", "sdk", "ci", "pages"];

/// The products whose top band has a composed desktop-and-phone picture.
/// The other product pages show a release box, prices, a terminal or a diagram instead.
pub const HERO_PICTURE_PRODUCTS: [&str; 2] = ["workspace", "storage"];

/// One hero picture, as `heroes.json` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Hero {
    /// The id of the product in `doc/site_map.toml`.
    pub product: String,
    /// The name of the picture. The hero of a product has the id of the product as its name. A picture for a block further down the
    /// page of the product (`ci-runs`) has a name that starts with the id and a dash.
    pub name: String,
    /// The file in the folder: `<name>.webp`.
    pub file: String,
    /// One sentence that says what the picture shows.
    pub alt: String,
    /// The pixels of the file.
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
}

impl Hero {
    /// The address of the picture on the site: `/heroes/<product>.webp`.
    pub fn url(&self) -> String {
        format!("/{DIR}/{}", self.file)
    }
}

#[derive(Debug, Deserialize)]
struct Manifest {
    schema: u32,
    #[serde(default)]
    heroes: Vec<Hero>,
}

#[derive(Debug, Deserialize)]
struct Data {
    #[serde(default)]
    heroes: Option<Sizes>,
    #[serde(default, rename = "hero")]
    list: Vec<HeroData>,
}

/// `[heroes]` of the scene data.
#[derive(Debug, Deserialize)]
pub(crate) struct Sizes {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) max_bytes: u64,
    pub(crate) total_bytes: u64,
}

/// A `[[hero]]` of the scene data: the product and its alt text. The scenes the picture is made from are the business of the script.
#[derive(Debug, Deserialize)]
pub(crate) struct HeroData {
    pub(crate) product: String,
    #[serde(default)]
    pub(crate) name: Option<String>,
    pub(crate) alt: String,
}

impl HeroData {
    /// The name of the picture: its own, else the id of its product.
    pub(crate) fn name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.product)
    }
}

fn data(text: &str) -> Result<(Sizes, Vec<HeroData>), String> {
    let data: Data = toml::from_str(text).map_err(|e| format!("the scene data is not readable: {e}"))?;
    let sizes = data.heroes.ok_or_else(|| "the scene data has no [heroes]".to_string())?;
    Ok((sizes, data.list))
}

/// Where the CI artifact holds the pictures: `doc/target/site-screens/heroes` of the project.
pub fn input_dir(project_root: &Path) -> PathBuf {
    site_screens::input_dir(project_root).join(DIR)
}

/// Checks the folder against the scene data text and returns the pictures in the order of the data, or every problem.
pub(crate) fn check_against(text: &str, dir: &Path) -> Result<Vec<Hero>, Vec<String>> {
    let (sizes, list) = data(text).map_err(|e| vec![e])?;
    let manifest_text = fs::read_to_string(dir.join(MANIFEST)).map_err(|e| vec![format!("{DIR}/{MANIFEST} is not readable: {e}")])?;
    let manifest: Manifest = serde_json::from_str(&manifest_text).map_err(|e| vec![format!("{DIR}/{MANIFEST} is not valid: {e}")])?;
    let mut problems = Vec::new();
    if manifest.schema != site_screens::SCHEMA {
        problems.push(format!("{DIR}/{MANIFEST} has the schema {}, this reader knows {}", manifest.schema, site_screens::SCHEMA));
    }
    let listed: Vec<&str> = manifest.heroes.iter().map(|h| h.name.as_str()).collect();
    let expected: Vec<&str> = list.iter().map(HeroData::name).collect();
    if listed != expected {
        problems.push(format!("{DIR}/{MANIFEST} lists {listed:?}, the data has {expected:?}"));
        return Err(problems);
    }
    let mut total = 0u64;
    for (hero, spec) in manifest.heroes.iter().zip(&list) {
        let who = format!("hero {}", hero.name);
        if hero.product != spec.product {
            problems.push(format!("{who}: the product is {}, the data says {}", hero.product, spec.product));
        }
        if hero.alt != spec.alt || hero.alt.trim().is_empty() {
            problems.push(format!("{who}: the alt text differs from the data"));
        }
        if hero.file != format!("{}.webp", hero.name) {
            problems.push(format!("{who}: the file is {}, not {}.webp", hero.file, hero.name));
        }
        if (hero.width, hero.height) != (sizes.width, sizes.height) {
            problems.push(format!("{who}: the size is {}x{}, the data says {}x{}", hero.width, hero.height, sizes.width, sizes.height));
        }
        match fs::read(dir.join(&hero.file)) {
            Err(e) => problems.push(format!("{who}: {} is not readable: {e}", hero.file)),
            Ok(bytes) => {
                let len = bytes.len() as u64;
                total += len;
                if len != hero.bytes {
                    problems.push(format!("{who}: {MANIFEST} says {} bytes, the file has {len}", hero.bytes));
                }
                if len > sizes.max_bytes {
                    problems.push(format!("{who}: {len} bytes, the budget of a hero picture is {}", sizes.max_bytes));
                }
                match webp_dimensions(&bytes) {
                    None => problems.push(format!("{who}: {} is not a WebP file", hero.file)),
                    Some(px) if px != (hero.width, hero.height) => {
                        problems.push(format!("{who}: the file is {}x{} pixels, {MANIFEST} says {}x{}", px.0, px.1, hero.width, hero.height))
                    }
                    Some(_) => {}
                }
            }
        }
    }
    if total > sizes.total_bytes {
        problems.push(format!("the hero pictures are {total} bytes together, the budget is {}", sizes.total_bytes));
    }
    if let Ok(rd) = fs::read_dir(dir) {
        let mut names: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for name in names {
            if name != MANIFEST && !manifest.heroes.iter().any(|h| h.file == name) {
                problems.push(format!("{DIR}/{name} is in the folder but not in {MANIFEST}"));
            }
        }
    }
    if problems.is_empty() { Ok(manifest.heroes) } else { Err(problems) }
}

/// The pictures of the project's input folder, checked. `Ok(None)` when the folder does not exist.
/// It is an error when the build requires the folder (`required`).
pub fn load_input(project_root: &Path, required: bool) -> Result<Option<Vec<Hero>>, Vec<String>> {
    let dir = input_dir(project_root);
    if !dir.is_dir() {
        if required {
            return Err(vec![format!(
                "{} is missing and the build requires the hero pictures: the screenshot job makes them next to the screenshots",
                dir.display()
            )]);
        }
        return Ok(None);
    }
    check_against(site_screens::DATA_TOML, &dir).map(Some)
}

/// The pictures for the pages: empty when the build has none. A picture that does not fit the data is an error only
/// when the build requires them (`require`), and then it fails the build.
pub fn load_for_pages(project_root: &Path, require: bool) -> anyhow::Result<Vec<Hero>> {
    match load_input(project_root, require) {
        Ok(Some(heroes)) => Ok(heroes),
        Ok(None) => Ok(Vec::new()),
        Err(problems) => anyhow::bail!("the hero pictures are not fit for the site:\n  {}", problems.join("\n  ")),
    }
}

/// Copies the pictures of the input into `<site_root>/heroes/`. Returns the number copied, 0 without an input folder.
pub fn publish(project_root: &Path, site_root: &Path, required: bool) -> anyhow::Result<usize> {
    let heroes = load_for_pages(project_root, required)?;
    if heroes.is_empty() {
        println!("  [--] no hero pictures in {}: the product pages show an empty panel in their top band and in their blocks", input_dir(project_root).display());
        return Ok(0);
    }
    let to = site_root.join(DIR);
    fs::create_dir_all(&to)?;
    for hero in &heroes {
        fs::copy(input_dir(project_root).join(&hero.file), to.join(&hero.file))?;
    }
    println!("  [OK] {} hero pictures copied to /{DIR}/", heroes.len());
    Ok(heroes.len())
}

/// The picture with a name, if the build has one: the hero of a product by the id of the product.
pub fn find<'a>(heroes: &'a [Hero], name: &str) -> Option<&'a Hero> {
    heroes.iter().find(|h| h.name == name)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The picture of a product for its top band: a figure with one image. The image carries its size in CSS px, so the page does not
/// jump, and the alt text of the data. It is the first picture of the page, so it loads at once. An empty string when the build has
/// no picture of the product.
pub fn picture_html(heroes: &[Hero], product: &str) -> String {
    let Some(hero) = find(heroes, product) else {
        return String::new();
    };
    format!(
        "<figure class=\"hero-devices\"><img class=\"hero-devices-img\" src=\"{}\" alt=\"{}\" width=\"{}\" height=\"{}\" \
         fetchpriority=\"high\" decoding=\"async\"></figure>\n",
        esc(&hero.url()),
        esc(&hero.alt),
        hero.width / SCALE,
        hero.height / SCALE
    )
}

/// The empty panel that stands where the picture of the top band goes when the build has none: a figure of the same class and the
/// same box as the picture (the CSS gives it the aspect ratio of the file, 600 by 380), with no text, hidden from a screen reader.
pub fn placeholder_html() -> String {
    "<figure class=\"hero-devices hero-devices-empty\" aria-hidden=\"true\"></figure>\n".to_string()
}

/// The empty panel of a block further down the page whose picture the build does not have.
pub const EMPTY_BLOCK_PICTURE: &str = "<div class=\"pf-shot-empty\" aria-hidden=\"true\"></div>\n";

/// What fills the marker of a product: its picture, else the empty panel.
pub fn picture_or_placeholder_html(heroes: &[Hero], product: &str) -> String {
    match find(heroes, product) {
        Some(_) => picture_html(heroes, product),
        None => placeholder_html(),
    }
}

/// The start of the marker of the picture in a page: `<!-- HERO_PICTURE ci -->`.
pub const MARKER_START: &str = "<!-- HERO_PICTURE ";

/// The marker a page puts in the place of its hero picture, for the product `product`.
pub fn marker(product: &str) -> String {
    format!("{MARKER_START}{product} -->")
}

/// Replaces every marker `<!-- {start}<product> -->` of `html` by what `make` gives for the product. `None` when there is no marker.
fn replace_markers(html: &str, start: &str, make: &dyn Fn(&str, &str) -> String) -> Option<String> {
    if !html.contains(start) {
        return None;
    }
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(start) {
        out.push_str(&rest[..at]);
        let after = &rest[at + start.len()..];
        let Some(end) = after.find(" -->") else {
            // not a marker of ours: keep the text as it is
            out.push_str(&rest[at..at + start.len()]);
            rest = after;
            continue;
        };
        let product = &after[..end];
        out.push_str(&make(product, html));
        rest = &after[end + " -->".len()..];
    }
    out.push_str(rest);
    Some(out)
}

/// The page with the picture and the closing band in the place of their markers. A marker of a product with no picture gets the empty
/// panel, and a closing band of a page with no button is taken away. `None` for a page without a marker.
pub fn fill_page(html: &str, heroes: &[Hero]) -> Option<String> {
    let with_picture = replace_markers(html, MARKER_START, &|product, _| picture_or_placeholder_html(heroes, product));
    let page = with_picture.as_deref().unwrap_or(html);
    let with_band = replace_markers(page, super::closing_band::MARKER_START, &|product, whole| {
        super::closing_band::band_for(product, whole)
    });
    with_band.or(with_picture)
}

/// Every HTML file under `dir`, in the order of their paths.
fn html_pages(dir: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "html") {
                out.push(path);
            }
        }
    }
    let mut pages = Vec::new();
    walk(dir, &mut pages);
    pages.sort();
    pages
}

/// Fills the markers of every page of the finished site. Returns the number of pages changed.
pub fn fill_tree(site_root: &Path, heroes: &[Hero]) -> std::io::Result<usize> {
    let pages = html_pages(site_root);
    let mut changed = 0;
    for page in pages {
        let Ok(text) = fs::read_to_string(&page) else { continue };
        if let Some(filled) = fill_page(&text, heroes) {
            fs::write(&page, filled)?;
            changed += 1;
        }
    }
    Ok(changed)
}

/// The markers that a finished site still holds, as `<page>: <marker>`: none may be left.
pub fn markers_left(site_root: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let pages = html_pages(site_root);
    for page in pages {
        let Ok(text) = fs::read_to_string(&page) else { continue };
        for start in [MARKER_START, super::closing_band::MARKER_START] {
            if text.contains(start) {
                problems.push(format!("{} still has the marker {}", page.strip_prefix(site_root).unwrap_or(&page).display(), start.trim()));
            }
        }
    }
    problems
}

/// Holds the finished site against its hero pictures: a page that names `/heroes/<file>.webp` needs the file, and a file in the
/// tree needs a page that shows it. A build without hero pictures has no page that names one, so there is nothing to hold.
pub fn verify_tree(site_root: &Path) -> Vec<String> {
    let mut on_disk: Vec<String> = Vec::new();
    if let Ok(files) = fs::read_dir(site_root.join(DIR)) {
        for f in files.flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if name.ends_with(".webp") {
                on_disk.push(format!("/{DIR}/{name}"));
            }
        }
    }
    on_disk.sort();
    let mut shown = std::collections::BTreeSet::new();
    let mut problems = Vec::new();
    let prefix = format!("/{DIR}/");
    let pages = html_pages(site_root);
    for page in pages {
        let Ok(text) = fs::read_to_string(&page) else { continue };
        let mut rest = text.as_str();
        while let Some(at) = rest.find(&prefix) {
            rest = &rest[at..];
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || "/-_.".contains(c))).unwrap_or(rest.len());
            let url = &rest[..end];
            rest = &rest[end..];
            if url.ends_with(".webp") {
                if !on_disk.iter().any(|u| u == url) {
                    problems.push(format!("{} shows {url}, which is not in the site", page.strip_prefix(site_root).unwrap_or(&page).display()));
                }
                shown.insert(url.to_string());
            }
        }
    }
    for url in &on_disk {
        if !shown.contains(url) {
            problems.push(format!("{url} is in the site but no page shows it"));
        }
    }
    problems
}

#[cfg(test)]
#[path = "hero_devices_test.rs"]
mod hero_devices_test;
