//! The app screenshots of the site: read, checked and copied into the site tree.
//!
//! CI takes the pictures from the real apps. `scripts/site_screens.py` makes them and
//! `scripts/ci/site_screens_job.sh` runs it. The job writes one folder per app: `<slug>/screens.json`
//! and the images `<slug>/<platform>-<n>.webp`. It uploads the folders as an artifact.
//! The website job unpacks the artifact into `doc/target/site-screens/` before `azul-doc deploy` runs.
//!
//! The hero pictures of the products are in the same artifact, in `heroes/` (`hero_devices`).
//!
//! The pages read the same files. A page never names an image by hand. It asks for the screens of
//! an app and gets them in order: the phone screens first, then the desktop screens.
//! A feature section asks for a screen by its key. A screen with `strip` false is not in the strip.
//! [`Screen::width`] and [`Screen::height`] are the CSS size of a picture. The file has
//! [`Screen::scale`] times as many pixels, so the picture stays sharp on a dense display.
//!
//! The scene data is `scripts/site_screens.toml`. It is compiled in and holds the sizes and the byte
//! budgets. [`check_app`] holds each folder against it. The manifest must agree with the data.
//! Every file must exist with the bytes and the pixel size the manifest says.
//! No picture may be over its budget. [`publish`] runs that check, then copies the images to
//! `<site>/apps/<slug>/`. The pages carry the texts, so the manifest stays out of the site.
//!
//! A local build has no input folder, and the pages leave the strip out.
//! CI asks the tool to require the pictures. There a missing folder fails the build. The caller
//! passes that in: this module reads no environment.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde_derive::Deserialize;

use super::site_pictures;

/// The `schema` of `screens.json` and of the scene data.
pub const SCHEMA: u32 = 1;

/// `scripts/site_screens.toml`, compiled in.
pub(crate) static DATA_TOML: &str = include_str!("../../../scripts/site_screens.toml");

/// The kind of window of a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    /// A phone window. It comes first on a page.
    Mobile,
    /// A desktop window.
    Desktop,
}

impl Platform {
    /// The word of the file names and of the manifest.
    pub fn word(self) -> &'static str {
        match self {
            Platform::Mobile => "mobile",
            Platform::Desktop => "desktop",
        }
    }
}

/// One picture of an app, as `screens.json` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Screen {
    /// `mobile-1`, `desktop-2`: the platform and the place among the screens of that platform.
    pub id: String,
    pub platform: Platform,
    /// The name of the scene.
    pub name: String,
    /// The alt text of the image.
    pub alt: String,
    /// A stable word for a feature section of a page, such as `chart`. It is unique on its platform.
    /// The file names are positional and change when scenes are inserted. A page names a screen by its key.
    pub key: String,
    /// Whether the strip of the app shows the picture. A picture made only for a feature section says `false`.
    #[serde(default = "crate::docgen::serde_defaults::yes")]
    pub strip: bool,
    /// The file in the folder of the app.
    pub file: String,
    /// The CSS width of the picture, in px.
    pub width: u32,
    /// The CSS height of the picture, in px.
    pub height: u32,
    /// The pixels of the file per CSS px.
    pub scale: u32,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub bytes: u64,
    /// The parts of the picture that the pages show (`docgen/pictures.rs`), in the px of `width` and `height`.
    #[serde(default)]
    pub cut: super::pictures::Cuts,
    /// The size of the words in those parts, in the same px.
    #[serde(default)]
    pub text: Option<u32>,
}

/// The screens of one app.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AppScreens {
    pub schema: u32,
    /// The name of the folder and of the page: `docs` for `/apps/docs`.
    pub slug: String,
    /// The name the site shows: `Azlin Docs`.
    pub name: String,
    /// The package of the app in `scripts/demo_apps.toml`.
    pub package: String,
    /// The phone screens, then the desktop screens.
    pub screens: Vec<Screen>,
}

impl AppScreens {
    /// The phone screens, in order.
    pub fn mobile(&self) -> impl Iterator<Item = &Screen> {
        self.screens.iter().filter(|s| s.platform == Platform::Mobile)
    }

    /// The desktop screens, in order.
    pub fn desktop(&self) -> impl Iterator<Item = &Screen> {
        self.screens.iter().filter(|s| s.platform == Platform::Desktop)
    }

    /// The screens of the strip, in order: the phone screens, then the desktop screens.
    pub fn strip_screens(&self) -> impl Iterator<Item = &Screen> {
        self.screens.iter().filter(|s| s.strip)
    }

    /// The screen of a platform with a key, for a feature section.
    pub fn by_key(&self, platform: Platform, key: &str) -> Option<&Screen> {
        self.screens
            .iter()
            .find(|s| s.platform == platform && s.key == key)
    }

    /// The URL of a screen's image on the site, root-relative: `/apps/docs/mobile-1.webp`.
    pub fn url(&self, screen: &Screen) -> String {
        format!("/apps/{}/{}", self.slug, screen.file)
    }
}

// ---------------------------------------------------------------------------------------------
// The scene data (only what the check needs: the sizes and the budgets)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct Data {
    schema: u32,
    platform: BTreeMap<String, PlatformData>,
    budget: BudgetData,
    #[serde(default, rename = "app")]
    apps: Vec<AppData>,
}

#[derive(Debug, Deserialize)]
struct PlatformData {
    /// The window, in points. The picture is as wide as the window.
    width: u32,
    height: u32,
    scale: u32,
    /// The bands of the preset the picture leaves out, in points.
    #[serde(default)]
    crop_top: u32,
    #[serde(default)]
    crop_bottom: u32,
    max_bytes: u64,
}

impl PlatformData {
    /// The height of the picture: the window without the cropped bands.
    fn picture_height(&self) -> u32 {
        self.height.saturating_sub(self.crop_top + self.crop_bottom)
    }
}

#[derive(Debug, Deserialize)]
struct BudgetData {
    app_bytes: u64,
}

#[derive(Debug, Deserialize)]
struct AppData {
    package: String,
    slug: String,
    name: String,
    /// The bytes of all pictures of this app, over the budget of the data. A page with more scenes needs more.
    #[serde(default)]
    app_bytes: Option<u64>,
    #[serde(default, rename = "scene")]
    scenes: Vec<SceneData>,
    /// The platforms the pages show. An empty list: no page of /apps shows the app, and its scenes only make pictures for the product
    /// pages (the forge views). Without the key the app shows both.
    #[serde(default)]
    platforms: Option<Vec<String>>,
}

impl AppData {
    /// Whether a page of /apps shows pictures of this app: it has a folder in the artifact.
    fn has_pages(&self) -> bool {
        self.platforms.as_ref().is_none_or(|p| !p.is_empty())
    }
}

#[derive(Debug, Deserialize)]
struct SceneData {
    platform: Platform,
    name: String,
    alt: String,
    key: String,
    #[serde(default = "crate::docgen::serde_defaults::yes")]
    strip: bool,
    /// The bands of the preset that this scene leaves out of its picture, in points, when they are not the platform's.
    #[serde(default)]
    crop_top: Option<u32>,
    #[serde(default)]
    crop_bottom: Option<u32>,
}

impl SceneData {
    /// The height of the picture of this scene: the window of the platform without the bands the scene crops (its own, else the
    /// platform's). A scene that puts a window on a phone display, or that keeps a band, differs from its platform.
    fn picture_height(&self, platform: &PlatformData) -> u32 {
        if self.crop_top.is_none() && self.crop_bottom.is_none() {
            return platform.picture_height();
        }
        let top = self.crop_top.unwrap_or(platform.crop_top);
        let bottom = self.crop_bottom.unwrap_or(platform.crop_bottom);
        platform.height.saturating_sub(top + bottom)
    }
}

fn data(text: &str) -> Result<Data, String> {
    let data: Data = toml::from_str(text).map_err(|e| format!("the scene data is not readable: {e}"))?;
    if data.schema != SCHEMA {
        return Err(format!("the scene data has the schema {}, this reader knows {SCHEMA}", data.schema));
    }
    Ok(data)
}

// ---------------------------------------------------------------------------------------------
// The WebP header
// ---------------------------------------------------------------------------------------------

/// The pixel size a WebP file declares, read from its header. `None` for a file that is not WebP.
pub fn webp_dimensions(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 30 || &b[0..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        return None;
    }
    match &b[12..16] {
        // Lossy: a frame tag of three bytes, the start code 9d 01 2a, then two 14 bit sizes.
        b"VP8 " => {
            if b[23..26] != [0x9d, 0x01, 0x2a] {
                return None;
            }
            let w = u16::from_le_bytes([b[26], b[27]]) & 0x3fff;
            let h = u16::from_le_bytes([b[28], b[29]]) & 0x3fff;
            Some((u32::from(w), u32::from(h)))
        }
        // Lossless: the signature 0x2f, then two 14 bit sizes minus one.
        b"VP8L" => {
            if b[20] != 0x2f {
                return None;
            }
            let bits = u32::from_le_bytes([b[21], b[22], b[23], b[24]]);
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        // Extended: the canvas is two 24 bit sizes minus one.
        b"VP8X" => {
            let w = u32::from(b[24]) | u32::from(b[25]) << 8 | u32::from(b[26]) << 16;
            let h = u32::from(b[27]) | u32::from(b[28]) << 8 | u32::from(b[29]) << 16;
            Some((w + 1, h + 1))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Check, load, publish
// ---------------------------------------------------------------------------------------------

/// Where the CI artifact is unpacked: `doc/target/site-screens` of the project.
pub fn input_dir(project_root: &Path) -> PathBuf {
    project_root.join("doc").join("target").join("site-screens")
}

/// Checks one app folder against the scene data text and returns its screens, or every problem.
fn check_against(text: &str, dir: &Path) -> Result<AppScreens, Vec<String>> {
    let slug = dir.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
    let data = data(text).map_err(|e| vec![e])?;
    let manifest_path = dir.join("screens.json");
    let manifest_text = fs::read_to_string(&manifest_path)
        .map_err(|e| vec![format!("{slug}: screens.json is not readable: {e}")])?;
    let app: AppScreens = serde_json::from_str(&manifest_text)
        .map_err(|e| vec![format!("{slug}: screens.json is not valid: {e}")])?;
    let mut problems = Vec::new();
    if app.schema != SCHEMA {
        problems.push(format!("{slug}: screens.json has the schema {}, this reader knows {SCHEMA}", app.schema));
    }
    if app.slug != slug {
        problems.push(format!("{slug}: screens.json names the slug {}", app.slug));
    }
    let Some(spec) = data.apps.iter().find(|a| a.slug == slug) else {
        problems.push(format!("{slug}: no [[app]] of scripts/site_screens.toml has this slug"));
        return Err(problems);
    };
    if app.name != spec.name || app.package != spec.package {
        problems.push(format!("{slug}: screens.json says {} ({}), the data says {} ({})", app.name, app.package, spec.name, spec.package));
    }
    let wanted: Vec<(Platform, usize)> = {
        let mut counts: BTreeMap<Platform, usize> = BTreeMap::new();
        spec.scenes
            .iter()
            .map(|s| {
                let n = counts.entry(s.platform).or_insert(0);
                *n += 1;
                (s.platform, *n)
            })
            .collect()
    };
    let listed: Vec<&str> = app.screens.iter().map(|s| s.id.as_str()).collect();
    let expected: Vec<String> = wanted.iter().map(|(p, n)| format!("{}-{}", p.word(), n)).collect();
    if listed != expected {
        problems.push(format!("{slug}: screens.json lists {listed:?}, the data has {expected:?}"));
        return Err(problems);
    }
    let mut seen_desktop = false;
    let mut app_bytes = 0u64;
    for (screen, scene) in app.screens.iter().zip(&spec.scenes) {
        let who = format!("{slug} {} ({})", screen.id, screen.name);
        let platform = &data.platform[screen.platform.word()];
        if screen.platform == Platform::Desktop {
            seen_desktop = true;
        } else if seen_desktop {
            problems.push(format!("{who}: a phone screen after a desktop screen"));
        }
        if screen.name != scene.name || screen.alt != scene.alt || screen.alt.trim().is_empty() {
            problems.push(format!("{who}: the name or the alt text differs from the data"));
        }
        if screen.key != scene.key || screen.strip != scene.strip {
            problems.push(format!("{who}: the key or the strip flag differs from the data"));
        }
        if screen.file != format!("{}.webp", screen.id) {
            problems.push(format!("{who}: the file is {}, not {}.webp", screen.file, screen.id));
        }
        let picture_height = scene.picture_height(platform);
        if (screen.width, screen.height, screen.scale) != (platform.width, picture_height, platform.scale)
            || screen.pixel_width != screen.width * screen.scale
            || screen.pixel_height != screen.height * screen.scale
        {
            problems.push(format!(
                "{who}: the size {}x{} at {}x is not the picture of the scene ({}x{} at {}x)",
                screen.width, screen.height, screen.scale, platform.width, picture_height, platform.scale
            ));
        }
        match fs::read(dir.join(&screen.file)) {
            Err(e) => problems.push(format!("{who}: {} is not readable: {e}", screen.file)),
            Ok(bytes) => {
                let len = bytes.len() as u64;
                app_bytes += len;
                if len != screen.bytes {
                    problems.push(format!("{who}: screens.json says {} bytes, the file has {len}", screen.bytes));
                }
                if len > platform.max_bytes {
                    problems.push(format!("{who}: {len} bytes, the budget of a {} picture is {}", screen.platform.word(), platform.max_bytes));
                }
                match webp_dimensions(&bytes) {
                    None => problems.push(format!("{who}: {} is not a WebP file", screen.file)),
                    Some(px) if px != (screen.pixel_width, screen.pixel_height) => problems.push(format!(
                        "{who}: the file is {}x{} pixels, screens.json says {}x{}",
                        px.0, px.1, screen.pixel_width, screen.pixel_height
                    )),
                    Some(_) => {}
                }
            }
        }
    }
    let budget = spec.app_bytes.unwrap_or(data.budget.app_bytes);
    if app_bytes > budget {
        problems.push(format!("{slug}: {app_bytes} bytes of pictures, the budget of this app is {budget}"));
    }
    let english: Vec<_> = app.screens.iter().map(|s| (s.file.clone(), (s.pixel_width, s.pixel_height))).collect();
    let codes = site_pictures::released_languages().map_err(|e| vec![e.to_string()])?;
    let budget_of = |file: &str| app.screens.iter().find(|s| s.file == file).map_or(0, |s| data.platform[s.platform.word()].max_bytes);
    let (in_languages, wrong) = site_pictures::language_files(dir, &english, &codes, budget_of);
    problems.extend(wrong.into_iter().map(|p| format!("{slug}: {p}")));
    let mut files: Vec<String> = match fs::read_dir(dir) {
        Ok(rd) => rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
        Err(e) => {
            problems.push(format!("{slug}: the folder is not readable: {e}"));
            Vec::new()
        }
    };
    files.sort();
    for f in files {
        if f != "screens.json" && !app.screens.iter().any(|s| s.file == f) && !in_languages.contains(&f) {
            problems.push(format!("{slug}: {f} is in the folder but not in screens.json"));
        }
    }
    if problems.is_empty() { Ok(app) } else { Err(problems) }
}

/// Checks one app folder (`<root>/<slug>`) against the compiled-in scene data and returns its screens.
pub fn check_app(dir: &Path) -> Result<AppScreens, Vec<String>> {
    check_against(DATA_TOML, dir)
}

/// The folder of the hero pictures in the artifact, next to the folders of the apps (`hero_devices` reads it).
pub(crate) const HERO_DIR: &str = "heroes";

/// Reads and checks every app folder of `root`, in the order of the scene data.
/// It fails with every problem of every app, and when an app of the data has no folder.
/// The folder of an app the site map hides (see [`hidden_slugs`]) is skipped, and is a problem only when it holds pictures.
pub fn load(root: &Path) -> Result<Vec<AppScreens>, Vec<String>> {
    let spec = data(DATA_TOML).map_err(|e| vec![e])?;
    load_with(root, &spec, &hidden_slugs(&spec))
}

/// The slugs of the apps of the data that the site map hides: outside its groups, or with `linked = false`. The pages of such an app
/// show placeholders, so the site carries a picture of it nowhere. `scripts/site_screens.py` leaves the same apps out of the pack.
fn hidden_slugs(spec: &Data) -> Vec<String> {
    let map = super::apps::site_map();
    spec.apps.iter().filter(|a| !super::apps::package_is_linked(&map, &a.package)).map(|a| a.slug.clone()).collect()
}

fn load_with(root: &Path, spec: &Data, hidden: &[String]) -> Result<Vec<AppScreens>, Vec<String>> {
    let mut apps = Vec::new();
    let mut problems = Vec::new();
    for app in &spec.apps {
        // An app that no page shows (the forge views: the source of a picture of /ci) has no folder.
        if !app.has_pages() {
            continue;
        }
        if hidden.contains(&app.slug) {
            let pictures = fs::read_dir(root.join(&app.slug))
                .map(|rd| rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "webp")).count())
                .unwrap_or(0);
            if pictures > 0 {
                problems.push(format!("{}: {pictures} picture(s) of an app the site map hides, the site shows them nowhere", app.slug));
            }
            continue;
        }
        match check_app(&root.join(&app.slug)) {
            Ok(a) => apps.push(a),
            Err(p) => problems.extend(p),
        }
    }
    if let Ok(rd) = fs::read_dir(root) {
        let mut names: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for n in names {
            // The folder of the hero pictures rides in the same artifact: `hero_devices` reads it.
            if n != HERO_DIR && !spec.apps.iter().any(|a| a.slug == n) {
                problems.push(format!("{n}/ is in {} but in no [[app]] of scripts/site_screens.toml", root.display()));
            }
        }
    }
    if problems.is_empty() { Ok(apps) } else { Err(problems) }
}

/// The screens of the project's input folder. `Ok(None)` when it does not exist.
/// It is an error when the build requires the folder (`required`).
pub fn load_input(project_root: &Path, required: bool) -> Result<Option<Vec<AppScreens>>, Vec<String>> {
    site_pictures::load_folder(
        &input_dir(project_root),
        required,
        "the screenshots: the website job unpacks the site-app-shots artifact there",
        load,
    )
}

/// Copies the images of the checked folders of the input into `<site_root>/apps/<slug>/`.
/// Returns the number of images copied, 0 without an input folder. With `required` a missing
/// folder is an error.
pub fn publish(project_root: &Path, site_root: &Path, required: bool) -> anyhow::Result<usize> {
    let apps = match load_input(project_root, required) {
        Ok(Some(apps)) => apps,
        Ok(None) => {
            println!("  [--] no app screenshots in {}: the pages have no screenshot strips", input_dir(project_root).display());
            return Ok(0);
        }
        Err(problems) => anyhow::bail!("the app screenshots are not fit for the site:\n  {}", problems.join("\n  ")),
    };
    let input = input_dir(project_root);
    let codes = site_pictures::released_languages()?;
    let mut copied = 0;
    for app in &apps {
        let to = site_root.join("apps").join(&app.slug);
        fs::create_dir_all(&to)?;
        for screen in &app.screens {
            fs::copy(input.join(&app.slug).join(&screen.file), to.join(&screen.file))?;
            copied += 1;
            for file in codes.iter().filter_map(|code| site_pictures::language_file(&screen.file, code)) {
                let from = input.join(&app.slug).join(&file);
                if from.is_file() {
                    fs::copy(from, to.join(&file))?;
                    copied += 1;
                }
            }
        }
    }
    println!("  [OK] {copied} app screenshots of {} apps copied to /apps/", apps.len());
    Ok(copied)
}

/// The pages that may show a screenshot: the HTML files at the root of the site and under `apps/`.
fn pages_of(site_root: &Path) -> Vec<PathBuf> {
    let mut pages = Vec::new();
    if let Ok(rd) = fs::read_dir(site_root) {
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_file() && path.extension().is_some_and(|e| e == "html") {
                pages.push(path);
            }
        }
    }
    pages.extend(site_pictures::html_pages(&site_root.join("apps")));
    pages.sort();
    pages
}

/// Holds the finished site against its screenshots, like the link and orphan lints do for the rest.
///
/// A page that names `/apps/<slug>/<file>.webp` needs the file.
/// A screenshot in the tree needs a page that shows it.
/// A local build has no screenshots in the tree, so there is nothing to hold.
pub fn verify_tree(site_root: &Path) -> Vec<String> {
    let mut on_disk: Vec<String> = Vec::new();
    if let Ok(apps) = fs::read_dir(site_root.join("apps")) {
        for app in apps.flatten().filter(|a| a.path().is_dir()) {
            let slug = app.file_name().to_string_lossy().into_owned();
            if let Ok(files) = fs::read_dir(app.path()) {
                for f in files.flatten() {
                    let name = f.file_name().to_string_lossy().into_owned();
                    if name.ends_with(".webp") {
                        on_disk.push(format!("/apps/{slug}/{name}"));
                    }
                }
            }
        }
    }
    on_disk.sort();
    site_pictures::scan_pages(site_root, "/apps/", &on_disk, &pages_of(site_root))
}

#[cfg(test)]
#[path = "site_screens_test.rs"]
mod site_screens_test;
