//! The demo apps of the release page, read from `scripts/demo_apps.toml`.
//!
//! That file is the ONE list of the Az apps. The plan job of rust.yml builds from it
//! (`scripts/demo_apps.py`), and the Demos section of the release page is generated from it here: the
//! manifest is compiled in, so the page can only list what the manifest names. The tests in
//! `demo_apps_test.rs` hold it against the Az packages of the workspace, against the names
//! `scripts/demo_apps.py` gives the built files and against the routing of `deploy::asset_url`.
//!
//! [`staged_name`], [`release_name`] and [`columns_of`] are the functions of the same names in
//! `scripts/demo_apps.py`, to the byte: a build stages `<Name>-linux`, the release carries
//! `<Name>-linux.tar.gz`, and the link of the page is the third place that has to spell it the same.
//!
//! The Demos section is a row of columns, one per kind of file, and in each column a link per app.
//! Nothing else is on it. An app that is not built for a platform, or whose build the manifest lists in
//! `known_failing`, has no link in that column. The links are written whether or not the file has been
//! published yet, and the deploy (`scripts/prune_dead_release_links.py`) drops the ones whose file does
//! not exist.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

/// `scripts/demo_apps.toml`, compiled in.
pub const MANIFEST_TOML: &str = include_str!("../../../scripts/demo_apps.toml");

/// The `schema` of the manifest this reader knows.
pub const SCHEMA: u32 = 1;

/// The longest `description` of an app (the limit `scripts/demo_apps.py check` holds it to).
pub const MAX_DESCRIPTION: usize = 110;

// ---------------------------------------------------------------------------------------------
// The manifest
// ---------------------------------------------------------------------------------------------

/// What an app is built for: the `platforms` of an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
pub enum Platform {
    #[serde(rename = "linux")]
    Linux,
    /// Apple Silicon, macOS 11 and later.
    #[serde(rename = "macos-arm64")]
    MacosArm64,
    /// x86_64, macOS 10.12 and later (built on an Apple Silicon runner).
    #[serde(rename = "macos-intel")]
    MacosIntel,
    #[serde(rename = "windows")]
    Windows,
    /// An arm64 APK and an x86_64 emulator APK.
    #[serde(rename = "android")]
    Android,
    /// An unsigned device .app and a Simulator .app, both zipped.
    #[serde(rename = "ios")]
    Ios,
}

impl Platform {
    /// The spelling of the manifest (`platforms = [...]`, and the platform keys of `known_failing`).
    pub fn id(self) -> &'static str {
        match self {
            Platform::Linux => "linux",
            Platform::MacosArm64 => "macos-arm64",
            Platform::MacosIntel => "macos-intel",
            Platform::Windows => "windows",
            Platform::Android => "android",
            Platform::Ios => "ios",
        }
    }

    pub fn from_id(id: &str) -> Option<Platform> {
        PLATFORMS.iter().copied().find(|p| p.id() == id)
    }
}

/// Every platform, in the order of `PLATFORMS` in `scripts/demo_apps.py`.
pub static PLATFORMS: [Platform; 6] = [
    Platform::Linux,
    Platform::MacosArm64,
    Platform::MacosIntel,
    Platform::Windows,
    Platform::Android,
    Platform::Ios,
];

/// One built file of an app, which is one column of the Demos section. A desktop platform is one file, a
/// phone platform two (the order of `ARTIFACT_COLUMNS` in `scripts/demo_apps.py`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Column {
    Linux,
    MacosArm64,
    MacosIntel,
    Windows,
    AndroidArm64,
    AndroidX86_64,
    IosDevice,
    IosSim,
}

/// Every column, in the order of `ARTIFACT_COLUMNS` in `scripts/demo_apps.py`.
pub static COLUMNS: [Column; 8] = [
    Column::Linux,
    Column::MacosArm64,
    Column::MacosIntel,
    Column::Windows,
    Column::AndroidArm64,
    Column::AndroidX86_64,
    Column::IosDevice,
    Column::IosSim,
];

impl Column {
    /// The spelling of the manifest and of `demo-status.json`: `linux`, `macos-arm64`, `macos-intel`,
    /// `windows`, `android-arm64`, `android-x86_64`, `ios-device`, `ios-sim`.
    pub fn id(self) -> &'static str {
        match self {
            Column::Linux => "linux",
            Column::MacosArm64 => "macos-arm64",
            Column::MacosIntel => "macos-intel",
            Column::Windows => "windows",
            Column::AndroidArm64 => "android-arm64",
            Column::AndroidX86_64 => "android-x86_64",
            Column::IosDevice => "ios-device",
            Column::IosSim => "ios-sim",
        }
    }

    pub fn from_id(id: &str) -> Option<Column> {
        COLUMNS.iter().copied().find(|c| c.id() == id)
    }

    /// The platform that builds this file: `android` builds both Android columns, `ios` both iOS ones.
    pub fn platform(self) -> Platform {
        match self {
            Column::Linux => Platform::Linux,
            Column::MacosArm64 => Platform::MacosArm64,
            Column::MacosIntel => Platform::MacosIntel,
            Column::Windows => Platform::Windows,
            Column::AndroidArm64 | Column::AndroidX86_64 => Platform::Android,
            Column::IosDevice | Column::IosSim => Platform::Ios,
        }
    }

    /// A desktop file is staged under `demos/` and shipped as a `.tar.gz`; a phone file is staged
    /// under `mobile-apps/` and shipped as it is.
    pub fn is_desktop(self) -> bool {
        matches!(
            self.platform(),
            Platform::Linux | Platform::MacosArm64 | Platform::MacosIntel | Platform::Windows
        )
    }

    /// The heading of the file on the pages of the apps (`docgen/apps.rs`).
    pub fn heading(self) -> &'static str {
        match self {
            Column::Linux => "Linux",
            Column::MacosArm64 => "macOS Apple Silicon",
            Column::MacosIntel => "macOS Intel",
            Column::Windows => "Windows",
            Column::AndroidArm64 => "Android arm64 APK",
            Column::AndroidX86_64 => "Android emulator APK",
            Column::IosDevice => "iOS device",
            Column::IosSim => "iOS Simulator .app",
        }
    }

    /// The heading of the column on the release page: `doc/templates/release-demos.toml`.
    pub fn release_heading(self) -> String {
        headings()
            .column
            .get(self.id())
            .cloned()
            .unwrap_or_else(|| panic!("doc/templates/release-demos.toml has no heading for {}", self.id()))
    }
}

/// The words of the Demos section, `doc/templates/release-demos.toml` compiled in. The owner's text: the file is locked by
/// `scripts/docs_lock.py`, so no heading is spelled in this module.
pub const HEADINGS_TOML: &str = include_str!("../../templates/release-demos.toml");

#[derive(Debug, Deserialize)]
struct Headings {
    column: BTreeMap<String, String>,
    web: WebHeading,
}

#[derive(Debug, Deserialize)]
struct WebHeading {
    heading: String,
}

fn headings() -> Headings {
    toml::from_str(HEADINGS_TOML)
        .unwrap_or_else(|e| panic!("doc/templates/release-demos.toml does not parse: {e}"))
}

/// The heading of the web column.
pub fn web_heading() -> String {
    headings().web.heading
}

/// One app of `scripts/demo_apps.toml`. The keys the page does not need (`weight`'s balancing, the
/// Android permissions, the iOS usage texts, ...) are not read; a key this reader does not know is
/// ignored, never an error.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct App {
    /// The identity of the app. `[[bin]]` and the stem of every asset are this one string. The cargo package is it too,
    /// unless `cargo_package` names another.
    pub package: String,
    /// The cargo package, when it is not the identity (`azlin-notes` for `AzNotes`).
    #[serde(default)]
    pub cargo_package: Option<String>,
    /// The crate's directory, relative to the repository root.
    pub dir: String,
    /// What the page calls the app (the package when the manifest names none).
    #[serde(default)]
    pub name: Option<String>,
    /// One line: what the app is. The scripts read it; the release page does not show it.
    pub description: String,
    pub platforms: Vec<Platform>,
    /// 1 (light) .. 3 (heavy): what the plan job balances its build groups by.
    #[serde(default = "default_weight")]
    pub weight: u32,
    /// The app has a Dockerfile (a command in the web column of the release page).
    #[serde(default)]
    pub docker: bool,
    /// What the app needs to show anything. The scripts read it; the release page does not show it.
    #[serde(default)]
    pub needs: Vec<String>,
    /// A column (`android-arm64`) or a platform (`android`, `ios`) whose build is known to fail, with
    /// the reason: the release page links nothing there.
    #[serde(default)]
    pub known_failing: BTreeMap<String, String>,
    /// Which libazul of `[lib.*]` a phone build links.
    #[serde(default)]
    pub mobile_lib: Option<String>,
    /// The app exists only as a QA build (AzSelfTest: every device capability, one probe each): an artifact of a
    /// run that asks for QA builds, linked against an artifact-only libazul. It is no link of the page, no
    /// release asset and no count, so `Manifest` never holds it (`apps_of_the_release`).
    #[serde(default)]
    pub qa_only: bool,
    /// The app was taken out of the release: no run builds it, so it has no file and no page links one. The site still
    /// writes its pages, with `noindex`, as those of a hidden demo.
    #[serde(default)]
    pub cut: bool,
    /// `demo` until the app ships. The apps page shows no label for it any more; the field stays
    /// because the manifest lists it.
    #[serde(default)]
    pub status: Option<String>,
}

fn default_weight() -> u32 {
    1
}

impl App {
    /// The name the page shows for the app.
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.package)
    }
}

/// `scripts/demo_apps.toml`: the apps, in the order the page lists them.
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    #[serde(default)]
    pub schema: u32,
    /// The apps of the release, in the order of the file: every `[[app]]` except the QA-only ones.
    #[serde(default, rename = "app", deserialize_with = "apps_of_the_release")]
    pub apps: Vec<App>,
}

/// The `[[app]]` tables that are apps of the release page. An app that says `qa_only = true` is built only as
/// a QA build (`scripts/demo_apps.py` keeps it apart as well), so it is dropped HERE, where the file is read:
/// nothing that renders, counts or links the apps can show it by forgetting to skip it.
fn apps_of_the_release<'de, D>(deserializer: D) -> Result<Vec<App>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let all = Vec::<App>::deserialize(deserializer)?;
    Ok(all.into_iter().filter(|app| !app.qa_only).collect())
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    /// The manifest compiled into this binary. A test parses it, so a failure here is a manifest that
    /// was committed without running the tests.
    pub fn embedded() -> Manifest {
        Manifest::parse(MANIFEST_TOML)
            .unwrap_or_else(|e| panic!("scripts/demo_apps.toml does not parse: {e}"))
    }

    pub fn app(&self, package: &str) -> Option<&App> {
        self.apps.iter().find(|a| a.package == package)
    }

    /// Everything in the manifest that the page could not render honestly: the half of
    /// `scripts/demo_apps.py check` that needs no other file.
    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.schema != SCHEMA {
            out.push(format!(
                "schema is {}, this reader knows {SCHEMA}",
                self.schema
            ));
        }
        if self.apps.is_empty() {
            out.push("the manifest names no app".to_string());
        }
        let mut seen = BTreeSet::new();
        for app in &self.apps {
            let p = &app.package;
            if !seen.insert(p.as_str()) {
                out.push(format!("{p} is listed twice"));
            }
            if !is_az_name(p) {
                out.push(format!(
                    "{p}: breaks the AzXxx convention (package, binary and asset stem are one string)"
                ));
            }
            let d = &app.description;
            if d.trim().is_empty() || d.chars().count() > MAX_DESCRIPTION || d.contains('\n') {
                out.push(format!(
                    "{p}: the description is empty, longer than {MAX_DESCRIPTION} characters or has a line break"
                ));
            }
            if app.dir.trim().is_empty() {
                out.push(format!("{p}: names no dir"));
            }
            if app.platforms.is_empty() {
                out.push(format!("{p}: builds for no platform"));
            }
            for (key, why) in &app.known_failing {
                if Column::from_id(key).is_none() && Platform::from_id(key).is_none() {
                    out.push(format!(
                        "{p}: known_failing names {key:?}, which is no column or platform"
                    ));
                }
                if why.trim().is_empty() {
                    out.push(format!("{p}: known_failing.{key} needs the reason"));
                }
            }
        }
        out
    }
}

/// `AzXxx`: "Az", an upper-case letter, then letters and digits.
pub fn is_az_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next() == Some('A')
        && chars.next() == Some('z')
        && chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_alphanumeric())
}

// ---------------------------------------------------------------------------------------------
// The names of the built files (the same functions as scripts/demo_apps.py's)
// ---------------------------------------------------------------------------------------------

/// The built files of an app, in column order: `columns_of` of `scripts/demo_apps.py`. An app that is cut from the
/// release has none.
pub fn columns_of(app: &App) -> Vec<Column> {
    COLUMNS
        .iter()
        .copied()
        .filter(|c| !app.cut && app.platforms.contains(&c.platform()))
        .collect()
}

/// The file a build produces for `column`: `staged_name` of `scripts/demo_apps.py`.
pub fn staged_name(app: &App, column: Column) -> String {
    let p = &app.package;
    match column {
        Column::Linux => format!("{p}-linux"),
        Column::MacosArm64 => format!("{p}-macos"),
        Column::MacosIntel => format!("{p}-macos-intel"),
        Column::Windows => format!("{p}-windows.exe"),
        Column::AndroidArm64 => format!("{p}-android-arm64.apk"),
        Column::AndroidX86_64 => format!("{p}-android-x86_64.apk"),
        Column::IosDevice => format!("{p}-ios-device.app.zip"),
        Column::IosSim => format!("{p}-ios-sim.app.zip"),
    }
}

/// The asset name on the GitHub release: `release_name` of `scripts/demo_apps.py`. The desktop
/// binaries are tarred, the phone files are not.
pub fn release_name(app: &App, column: Column) -> String {
    let name = staged_name(app, column);
    if column.is_desktop() {
        format!("{name}.tar.gz")
    } else {
        name
    }
}

/// The name the page hands to `deploy::asset_url` for a built file: `demos/<staged name>` or
/// `mobile-apps/<staged name>`. Nothing is stored under such a path; `asset_url` routes both prefixes
/// to the release asset of the file, flattened, and a desktop binary to its `.tar.gz`
/// ([`release_name`]).
pub fn asset_path(app: &App, column: Column) -> String {
    let dir = if column.is_desktop() {
        "demos"
    } else {
        "mobile-apps"
    };
    format!("{dir}/{}", staged_name(app, column))
}

/// The reason the manifest gives for a build that is known to fail: `known_failing` names the column
/// (`android-arm64`) or its platform (`android`), the column first. A blank reason names nothing.
pub fn known_failing(app: &App, column: Column) -> Option<&str> {
    [column.id(), column.platform().id()]
        .into_iter()
        .filter_map(|key| app.known_failing.get(key))
        .map(String::as_str)
        .find(|why| !why.trim().is_empty())
}

/// What the Demos section holds for one app and one column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cell<'a> {
    /// The app is not built for this platform at all: no link.
    NotBuilt,
    /// A build exists in principle: a link to the file (`path` goes to `deploy::asset_url`).
    Download { path: String },
    /// The manifest lists the build as failing: no link on the release page.
    Unavailable { reason: &'a str },
}

pub fn cell<'a>(app: &'a App, column: Column) -> Cell<'a> {
    if !columns_of(app).contains(&column) {
        return Cell::NotBuilt;
    }
    match known_failing(app, column) {
        Some(reason) => Cell::Unavailable { reason },
        None => Cell::Download {
            path: asset_path(app, column),
        },
    }
}

/// One file of an app that the release has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    pub column: Column,
    /// The name `deploy::asset_url` gets for the file.
    pub path: String,
    /// The name of the file on the release.
    pub file: String,
}

/// The files of an app that the release has, desktop and phone, in the one order of [`COLUMNS`].
/// Every page that lists downloads (the tiles of the app page, the panel of the front page) takes
/// its list from here. A page may move the build of the visitor's system to the top. It never
/// leaves a build out, and the other columns of the list keep their place.
pub fn builds_of(app: &App) -> Vec<Build> {
    columns_of(app)
        .into_iter()
        .filter_map(|column| match cell(app, column) {
            Cell::Download { path } => Some(Build { column, path, file: release_name(app, column) }),
            Cell::NotBuilt | Cell::Unavailable { .. } => None,
        })
        .collect()
}

/// The words in the grey box of a platform that has no file: the app pages and the Storage Server
/// page say it the same way (`scripts/prune_dead_release_links.py` is given it by `rust.yml`).
pub const NOT_YET_AVAILABLE: &str = "Not yet available";

/// The columns an app is built for whose build the manifest lists as failing: they have no file.
pub fn unavailable_of(app: &App) -> Vec<Column> {
    columns_of(app)
        .into_iter()
        .filter(|column| matches!(cell(app, *column), Cell::Unavailable { .. }))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The web (Docker) column
// ---------------------------------------------------------------------------------------------

/// The name the Dockerfile of a web app is published under, next to the other small assets of the
/// release (`release/<version>/<Package>.Dockerfile`).
pub fn dockerfile_name(app: &App) -> String {
    format!("{}.Dockerfile", app.package)
}

/// The anchor of the commands of a web app on the release page. The page of the app links to it
/// (`docgen/apps.rs`), so the button and the anchor come from this one function: an app without a
/// web row has neither.
pub fn web_anchor(app: &App) -> Option<String> {
    app.docker.then(|| format!("demo-web-{}", app.package))
}

/// What the deploy copies for the web rows: the Dockerfile of every app with `docker = true`
/// (relative to the repository root) and the name it is published under.
pub fn dockerfile_copies(manifest: &Manifest) -> Vec<(String, String)> {
    manifest
        .apps
        .iter()
        .filter(|a| a.docker)
        .map(|a| {
            (
                format!("{}/Dockerfile", a.dir.trim_end_matches('/')),
                dockerfile_name(a),
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The Demos section of the release page
// ---------------------------------------------------------------------------------------------

/// `asset_url(version, path)` of `deploy.rs`: where the page links the file at `path` of the release.
/// It is a parameter so that the generator knows nothing of where the release is hosted.
pub type AssetUrl = fn(&str, &str) -> String;

/// Text for an HTML text node or a single-quoted attribute.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\'' => out.push_str("&#39;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// One column of the Demos section: the heading of the file and a link for each app that is built as
/// that file. The class `release-os` is the one `docs-release.css` lays out as a column and
/// `scripts/prune_dead_release_links.py` reads as a list of downloads.
fn column_html(version: &str, manifest: &Manifest, column: Column, asset_url: AssetUrl) -> String {
    let items: Vec<String> = manifest
        .apps
        .iter()
        .filter_map(|app| match cell(app, column) {
            Cell::Download { path } => Some(format!(
                "<li><a href='{}'>{}</a></li>",
                esc(&asset_url(version, &path)),
                esc(app.display_name())
            )),
            Cell::NotBuilt | Cell::Unavailable { .. } => None,
        })
        .collect();
    if items.is_empty() {
        return String::new();
    }
    format!(
        "<li class='release-os'><strong>{}</strong>\n                  <ul>\n                    {}\n                  </ul></li>",
        esc(&column.release_heading()),
        items.join("\n                    ")
    )
}

/// The last column: for each app with a Dockerfile, the two commands that run it as a web app. The
/// image reuses the Linux x86-64 binary of the app and serves it in the browser.
fn web_column_html(version: &str, manifest: &Manifest, asset_url: AssetUrl) -> String {
    let items: Vec<String> = manifest
        .apps
        .iter()
        .filter(|a| a.docker)
        .map(|app| {
            // a command is copied out of the page, so its address names the site
            let url = esc(&crate::docgen::absolute_url(&asset_url(
                version,
                &dockerfile_name(app),
            )));
            // the image tag is the app's own name, lower-cased: the command a reader copies names the
            // thing they just clicked on
            let tag = esc(&app.package.to_lowercase());
            let anchor = web_anchor(app).unwrap_or_default();
            format!(
                "<li><strong>{name}</strong>\n                      <pre id='{anchor}'><code \
                 class='language-bash'>docker build {url} -t {tag}\ndocker run -p 8080:8080 \
                 {tag}</code></pre></li>",
                name = esc(app.display_name()),
            )
        })
        .collect();
    if items.is_empty() {
        return String::new();
    }
    format!(
        "<li class='release-os release-os-web'><strong>{}</strong>\n                  \
         <ul>\n                    {}\n                  </ul></li>",
        esc(&web_heading()),
        items.join("\n                    ")
    )
}

/// The Demos section of the release page: a list of columns, one per kind of file of the manifest, in
/// the order of [`COLUMNS`], then the web column.
pub fn demos_section_html(version: &str, manifest: &Manifest, asset_url: AssetUrl) -> String {
    let mut columns: Vec<String> = COLUMNS
        .iter()
        .copied()
        .map(|column| column_html(version, manifest, column, asset_url))
        .filter(|html| !html.is_empty())
        .collect();
    let web = web_column_html(version, manifest, asset_url);
    if !web.is_empty() {
        columns.push(web);
    }
    format!(
        "<ul class='release-demos' id='demo-list'>\n                {}\n              </ul>",
        columns.join("\n                ")
    )
}

#[cfg(test)]
#[path = "demo_apps_test.rs"]
mod tests;
