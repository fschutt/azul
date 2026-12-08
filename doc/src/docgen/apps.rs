//! The apps of the demo list: `/apps`, `/apps/<slug>`, `/apps/<slug>/releases` and
//! `/apps/<slug>/docs`.
//!
//! The list of the apps is data in `scripts/demo_apps.toml`. The groups of the menu, their order
//! and the names of the apps in it are data in `doc/site_map.toml`. An app in no group is a hidden
//! demo: its pages are written and carry `noindex`, and nothing links them. The builds are the
//! ones the Demos section of the release page links. Nothing on these pages is written by hand
//! except the names of the sections.

use std::path::{Path, PathBuf};

use serde_derive::Deserialize;

use indexmap::IndexMap;

use super::{
    app_copy,
    product_page::{hero_html, pair_section_html, shell, shell_with_head, Feature, Image},
    site_map::{AppGroup, FrontApp, Group, GroupApp, Page, SiteMap},
    UI_PATH,
};
use crate::api::{AppCopy, Device};
use crate::dllgen::{
    demo_apps::{cell, columns_of, release_name, web_anchor, App, Cell, Column, Manifest},
    deploy::asset_url,
};

/// The tag of a hidden demo page: no search engine lists it.
pub static NOINDEX: &str = "<meta name=\"robots\" content=\"noindex\">";

/// The color set of the apps pages: they belong to the Workspace.
static ACCENT: &str = "green";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The name of an app on the pages: without the `Az` of its package name (`AzMeet` is `Meet`).
///
/// The full name stays where it is a technical name: the package, the files and the names of the
/// downloads. The addresses of the pages have no `Az` either, see [`slug`]. Only an `Az` that
/// starts a second word of capitals is cut, so `Azlin Docs` keeps its name.
pub fn short_name(name: &str) -> &str {
    match name.strip_prefix("Az") {
        Some(rest) if rest.chars().next().is_some_and(char::is_uppercase) => rest,
        _ => name,
    }
}

/// The address of an app under `/apps`: the slug of its front page card, else its package name
/// without the `Az`, in lower case (`AzReview` is `/apps/review`). No address has the `Az`.
pub fn slug(map: &SiteMap, app: &App) -> String {
    map.front_apps
        .iter()
        .find(|f| f.package == app.package)
        .map_or_else(|| short_name(&app.package).to_lowercase(), |f| f.slug.clone())
}

/// The app of the suite, when `app` is it.
fn suite_of<'a>(map: &'a SiteMap, app: &App) -> Option<&'a FrontApp> {
    map.suite_app().filter(|s| s.package == app.package)
}

/// The name of an app on its pages. The app of the suite has the name of its entry in the site
/// map, the others the name of the demo list.
fn name_of<'a>(map: &'a SiteMap, app: &'a App) -> &'a str {
    suite_of(map, app).map_or_else(|| short_name(app.display_name()), |s| s.name.as_str())
}

/// True when the app is in a group of the site map or is the app of the suite: it is in the menu,
/// the drawer and the list of apps. An app that is in none is a hidden demo.
pub fn is_listed(map: &SiteMap, app: &App) -> bool {
    suite_of(map, app).is_some()
        || map
            .app_groups
            .iter()
            .any(|g| g.apps.iter().any(|a| a.package == app.package))
}

/// The apps of a group with the name the menu shows, as the demo list has them. A package that
/// the demo list does not have is left out here and caught by a test.
fn group_apps<'a>(group: &'a AppGroup, manifest: &'a Manifest) -> Vec<(&'a App, &'a GroupApp)> {
    group
        .apps
        .iter()
        .filter_map(|a| manifest.app(&a.package).map(|app| (app, a)))
        .collect()
}

/// The addresses of the hidden demos, `/apps/<slug>`: the pages of an address below one of them
/// are not in the sitemap.
pub fn hidden_paths() -> Vec<String> {
    let map = site_map();
    Manifest::embedded()
        .apps
        .iter()
        .filter(|a| !is_listed(&map, a))
        .map(|a| format!("/apps/{}", slug(&map, a)))
        .collect()
}

/// True when `path` is the page of a hidden demo or a page below it (`/apps/<slug>/releases`).
pub fn is_hidden_path(hidden: &[String], path: &str) -> bool {
    hidden
        .iter()
        .any(|h| path == h || path.strip_prefix(h.as_str()).is_some_and(|rest| rest.starts_with('/')))
}

/// The shell of a page of an app. A hidden demo carries `noindex` and lights the Apps entry of the
/// menu, as it has no entry of its own.
fn app_shell(map: &SiteMap, app: &App, title: &str, main: &str) -> String {
    if is_listed(map, app) {
        shell(title, ACCENT, &format!("app-{}", slug(map, app)), main)
    } else {
        shell_with_head(title, ACCENT, "workspace-apps", main, NOINDEX)
    }
}

/// The site map with the apps added to the Workspace: a group for each group of the demo list,
/// with the apps by name.
pub fn site_map() -> SiteMap {
    with_apps(SiteMap::embedded(), &Manifest::embedded())
}

/// `map` with the apps of `manifest` added: the groups of apps in the Workspace. The suite menu is
/// the one of the map: Overview, Workspace (the page of the app of the suite), Apps and FAQ.
pub fn with_apps(mut map: SiteMap, manifest: &Manifest) -> SiteMap {
    let groups: Vec<Group> = map
        .app_groups
        .iter()
        .map(|group| Group {
            title: group.title.clone(),
            pages: group_apps(group, manifest)
                .into_iter()
                .map(|(app, listed)| {
                    let slug = slug(&map, app);
                    Page {
                        id: format!("app-{slug}"),
                        title: listed.name.clone(),
                        href: format!("/apps/{slug}"),
                        external: false,
                        planned: false,
                    }
                })
                .collect(),
        })
        .filter(|g| !g.pages.is_empty())
        .collect();
    map.add_groups("workspace", groups);
    map
}

/// The `Web` link of an app from its copy: empty for an app that has no address.
fn web_of(name: &str, copy: Option<&AppCopy>) -> String {
    copy.and_then(|c| c.web.as_deref())
        .map(|href| app_copy::web_link_html(name, href))
        .unwrap_or_default()
}

// ---- the screenshots -------------------------------------------------------------------------

/// One screenshot of an app, as the screenshot job writes it into `screens.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct Screen {
    pub platform: String,
    pub file: String,
    pub width: u32,
    pub height: u32,
    /// What the picture shows, from the scene definition of the screenshot job.
    #[serde(default)]
    pub alt: String,
    /// The name of the scene in the screenshot job.
    #[serde(default)]
    pub name: String,
    /// The key of the scene: the feature the picture shows. Unique for a platform in an app.
    #[serde(default)]
    pub key: Option<String>,
    /// Whether the picture is for the strip of the page. A picture that only a section of the
    /// page uses says `false`.
    #[serde(default = "yes")]
    pub strip: bool,
}

fn yes() -> bool {
    true
}

impl Screen {
    /// The key of the scene, else its name in lower case, else the empty string.
    pub fn scene_key(&self) -> String {
        match &self.key {
            Some(key) if !key.is_empty() => key.clone(),
            _ => super::app_copy::key_of_name(&self.name),
        }
    }
}

#[derive(Debug, Deserialize)]
struct Screens {
    #[serde(default)]
    screens: Vec<Screen>,
}

/// Reads `<root>/<slug>/screens.json`. Without the file there are no screens, and the pages
/// leave the strip out.
pub fn screens_of(root: &Path, slug: &str) -> Vec<Screen> {
    let Ok(text) = std::fs::read_to_string(root.join(slug).join("screens.json")) else {
        return Vec::new();
    };
    serde_json::from_str::<Screens>(&text)
        .map(|s| s.screens)
        .unwrap_or_default()
}

/// The size of a phone picture of the screenshot job, in points (`scripts/site_screens.toml`).
pub const PHONE_SIZE: (u32, u32) = (412, 891);
/// The size of a desktop picture of the screenshot job, in points.
pub const DESKTOP_SIZE: (u32, u32) = (1280, 800);

/// The Workspace green of `--site-accent-green` in flora.css, the tint of the placeholders.
static PLACEHOLDER_TINT: &str = "#396A4E";
static PLACEHOLDER_MOBILE: &str = "/apps/placeholder-mobile.svg";
static PLACEHOLDER_DESKTOP: &str = "/apps/placeholder-desktop.svg";

/// A flat picture of exactly the size of the pictures of the screenshot job, in the tint of the
/// product. It has no text. It keeps the layout final until the job has run.
pub fn placeholder_svg((width, height): (u32, u32)) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"0 0 {width} {height}\"><rect width=\"{width}\" height=\"{height}\" \
         fill=\"{PLACEHOLDER_TINT}\" fill-opacity=\"0.22\"/></svg>\n"
    )
}

/// The files of the placeholders, as (path of the file under the site root, svg).
pub fn placeholder_files() -> Vec<(String, String)> {
    vec![
        (
            PLACEHOLDER_MOBILE.trim_start_matches('/').to_string(),
            placeholder_svg(PHONE_SIZE),
        ),
        (
            PLACEHOLDER_DESKTOP.trim_start_matches('/').to_string(),
            placeholder_svg(DESKTOP_SIZE),
        ),
    ]
}

/// The pictures an app shows until the screenshot job has run: a phone and a desktop placeholder.
pub fn placeholder_screens() -> Vec<Screen> {
    vec![
        Screen {
            platform: "mobile".to_string(),
            file: PLACEHOLDER_MOBILE.to_string(),
            width: PHONE_SIZE.0,
            height: PHONE_SIZE.1,
            alt: String::new(),
            name: String::new(),
            key: None,
            strip: true,
        },
        Screen {
            platform: "desktop".to_string(),
            file: PLACEHOLDER_DESKTOP.to_string(),
            width: DESKTOP_SIZE.0,
            height: DESKTOP_SIZE.1,
            alt: String::new(),
            name: String::new(),
            key: None,
            strip: true,
        },
    ]
}

fn is_placeholder(screen: &Screen) -> bool {
    screen.file == PLACEHOLDER_MOBILE || screen.file == PLACEHOLDER_DESKTOP
}

/// The screens of an app: those of the screenshot job, else the placeholders.
pub fn screens_or_placeholders(root: &Path, slug: &str) -> Vec<Screen> {
    let found = screens_of(root, slug);
    if found.is_empty() {
        placeholder_screens()
    } else {
        found
    }
}

/// The strip of screenshots of an app: the phone first, then the desktop, in one row that
/// scrolls sideways. The scroller takes the focus, so the keyboard can scroll it.
pub fn strip_html(name: &str, slug: &str, screens: &[Screen]) -> String {
    // A picture that only a feature section uses (`strip = false`) is not in the strip.
    let screens: Vec<&Screen> = screens.iter().filter(|s| s.strip).collect();
    if screens.is_empty() {
        return String::new();
    }
    let mut ordered: Vec<&Screen> = screens.iter().copied().filter(|s| s.platform == "mobile").collect();
    ordered.extend(screens.iter().copied().filter(|s| s.platform != "mobile"));
    let mut out = format!(
        "<div class=\"shots\" tabindex=\"0\" role=\"region\" aria-label=\"{}\">\n",
        esc(name)
    );
    for s in ordered {
        let src = if s.file.starts_with('/') {
            s.file.clone()
        } else {
            format!("/apps/{slug}/{}", s.file)
        };
        let alt = if is_placeholder(s) {
            ""
        } else if s.alt.is_empty() {
            name
        } else {
            &s.alt
        };
        out.push_str(&format!(
            "<img class=\"shot\" src=\"{}\" alt=\"{}\" width=\"{}\" height=\"{}\" loading=\"lazy\">\n",
            esc(&src),
            esc(alt),
            s.width,
            s.height
        ));
    }
    out.push_str("</div>\n");
    out
}

/// The page of the web build of an app: the Docker instructions on the release page, the one web
/// build the pipeline has. `None` for an app without one. The address ends in the anchor that the
/// release page gives those instructions (`demo_apps::web_anchor`), so the button shows only for an
/// app whose instructions have the anchor.
fn web_version_href(version: &str, app: &App) -> Option<String> {
    web_anchor(app).map(|anchor| format!("{UI_PATH}/release/{version}#{anchor}"))
}

/// The two buttons of an app: `Download` to its page, and `Web version` where there is a web
/// build. `web_link` is the `Web` link to the web version of the app, or empty.
fn app_buttons_html(slug: &str, version: &str, app: Option<&App>, web_link: &str) -> String {
    let web = app
        .and_then(|a| web_version_href(version, a))
        .map(|href| {
            format!(
                "<a class=\"btn btn-secondary\" href=\"{}\">Web version</a>",
                esc(&href)
            )
        })
        .unwrap_or_default();
    format!(
        "<p class=\"app-actions\"><a class=\"btn btn-primary\" href=\"/apps/{slug}\">Download</a>{web}{web_link}</p>\n"
    )
}

/// The entries of the front page: for each app of `front_app` in the site map one card, with its
/// text (`text` gives it for a package), its strip of pictures, and below the card the buttons
/// `Download` and, where the app has a web build, `Web version`, then the `Web` link to the
/// address `web` gives for a package. A product in beta marks its cards with `Beta`.
pub fn front_cards_html(
    map: &SiteMap,
    screens: &Path,
    version: &str,
    text: &dyn Fn(&str) -> String,
    web: &dyn Fn(&str) -> Option<String>,
) -> String {
    let manifest = Manifest::embedded();
    let beta = map.product("workspace").is_some_and(|p| p.status == "beta");
    let marker = if beta { " <span class=\"pill\">Beta</span>" } else { "" };
    let mut out = String::new();
    for front in map.front_apps.iter().filter(|f| !f.suite) {
        let web_link = web(&front.package)
            .map(|href| app_copy::web_link_html(&front.name, &href))
            .unwrap_or_default();
        out.push_str(&format!(
            "<div class=\"app-entry\">\n<article class=\"feature-card app-card\" aria-label=\"{name}\">\n\
             <h3>{name}{marker}</h3>\n{}{}</article>\n{}</div>\n",
            text(&front.package),
            strip_html(
                &front.name,
                &front.slug,
                &screens_or_placeholders(screens, &front.slug)
            ),
            app_buttons_html(&front.slug, version, manifest.app(&front.package), &web_link),
            name = esc(&front.name),
        ));
    }
    out
}

// ---- the app of the suite on the front page --------------------------------------------------

/// The name of the system of a column, for the button: `Download for macOS`.
fn os_label(column: Column) -> &'static str {
    match os_of(column) {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        "android" => "Android",
        _ => "iOS",
    }
}

/// Picks the build of the visitor's system for the main button. Without script the button keeps
/// the first build, and the list of builds below is plain links.
static OS_PICK: &str = r#"<script>(function(){var r=document.currentScript.previousElementSibling;var m=r&&r.querySelector('.ws-main');var s=r&&r.querySelector('.ws-other');if(!m||!s)return;var p=(navigator.userAgentData&&navigator.userAgentData.platform)||navigator.userAgent||"";var os=/Android/i.test(p)?"android":/iPhone|iPad|iPod/i.test(p)?"ios":/Win/i.test(p)?"windows":/Mac/i.test(p)?"macos":/Linux|X11|CrOS/i.test(p)?"linux":"";var o=os&&s.querySelector('option[data-os="'+os+'"]');if(!o)return;m.href=o.value;m.textContent='Download for '+o.getAttribute('data-label');var f=r.querySelector('.ws-file');if(f)f.textContent=o.getAttribute('data-file');})();</script>
"#;

/// The right column of the section of the suite app: the toolbar with the list of the other
/// platforms, and the dark panel with the main button (the build of the visitor's system), the web
/// version where the entry has one, and the link to the page of the app.
fn suite_panel_html(suite: &FrontApp, app: &App, version: &str) -> String {
    let builds: Vec<(Column, String, String)> = columns_of(app)
        .into_iter()
        .filter_map(|column| match cell(app, column) {
            Cell::Download { path } => Some((column, asset_url(version, &path), release_name(app, column))),
            _ => None,
        })
        .collect();
    let mut out = String::from("<div class=\"ws-download\">\n");
    out.push_str("<div class=\"tab-bar example-toolbar\">\n<span class=\"ws-title\">Download</span>\n");
    if !builds.is_empty() {
        out.push_str(
            "<select class=\"ws-other\" aria-label=\"Other platforms\" onchange=\"if(this.value){location.href=this.value}\">\n",
        );
        out.push_str("<option value=\"\">Other platforms</option>\n");
        for (column, href, file) in &builds {
            out.push_str(&format!(
                "<option value=\"{}\" data-os=\"{}\" data-label=\"{}\" data-file=\"{}\">{}</option>\n",
                esc(href),
                os_of(*column),
                os_label(*column),
                esc(file),
                esc(column.heading()),
            ));
        }
        out.push_str("</select>\n");
    }
    out.push_str("</div>\n<div class=\"code-panel ws-panel\">\n<div class=\"install-commands ws-steps\">\n");
    if let Some((column, href, file)) = builds.first() {
        out.push_str(&format!(
            "<div class=\"install-step\"><a class=\"btn btn-primary ws-main\" href=\"{}\">Download for {}</a></div>\n\
             <div class=\"install-step\"><span class=\"command note ws-file\">{}</span></div>\n",
            esc(href),
            os_label(*column),
            esc(file),
        ));
    }
    if let Some(web) = &suite.web {
        out.push_str(&format!(
            "<div class=\"install-step\">{}</div>\n",
            app_copy::web_link_html(&suite.name, web)
        ));
    }
    out.push_str(&format!(
        "<div class=\"install-step\"><a class=\"ws-more\" href=\"/apps/{}\">More about {}</a></div>\n",
        suite.slug,
        esc(&suite.name)
    ));
    out.push_str("</div>\n</div>\n</div>\n");
    if !builds.is_empty() {
        out.push_str(OS_PICK);
    }
    out
}

/// The section of the front page for the app of the suite, above the cards: the name with the Beta
/// marker, the card text of the app and its picture at the left, the download panel at the right.
/// It is the example section of /ui (the shared two-column component). The words and the picture
/// are the copy of the app in api.json (`card`, and the first desktop picture of its sections),
/// the downloads are the builds of the demo list. Nothing is drawn when the map has no app of the
/// suite or the demo list does not have its package.
pub fn suite_section_html(
    map: &SiteMap,
    manifest: &Manifest,
    screens: &Path,
    version: &str,
    copy: Option<&AppCopy>,
) -> String {
    let Some(suite) = map.suite_app() else {
        return String::new();
    };
    let Some(app) = manifest.app(&suite.package) else {
        return String::new();
    };
    let text = copy
        .and_then(|c| c.card.iter().chain(c.description.iter()).find(|l| !l.trim().is_empty()))
        .cloned()
        .unwrap_or_default();
    let image = copy
        .and_then(|c| {
            c.sections
                .iter()
                .flat_map(|s| s.shots.iter())
                .find(|shot| shot.device == Device::Desktop)
        })
        .map(|shot| {
            let (src, width, height, alt) =
                app_copy::shot_source(&suite.slug, shot, &screens_or_placeholders(screens, &suite.slug));
            Image { src, alt, width, height }
        });
    let feature = Feature {
        name: suite.name.clone(),
        text,
        items: Vec::new(),
        flag: Some("Beta".to_string()),
        status: None,
        image,
        code: Some(suite_panel_html(suite, app, version)),
    };
    pair_section_html(&feature)
}

// ---- the pages -------------------------------------------------------------------------------

/// The system a build is for, as the script of the page names it.
fn os_of(column: Column) -> &'static str {
    match column {
        Column::Linux => "linux",
        Column::MacosArm64 | Column::MacosIntel => "macos",
        Column::Windows => "windows",
        Column::AndroidArm64 | Column::AndroidX86_64 => "android",
        Column::IosDevice | Column::IosSim => "ios",
    }
}

/// A few lines that move the tiles of the system of the visitor to the front of the grid, in
/// their order. A Mac gets both macOS tiles first, because a browser cannot tell Apple Silicon from
/// Intel. Without script the tiles stay in the order of the list, as plain links.
static OS_FIRST: &str = r#"<script>(function(){var g=document.currentScript.previousElementSibling;var p=(navigator.userAgentData&&navigator.userAgentData.platform)||navigator.userAgent||"";var os=/Android/i.test(p)?"android":/iPhone|iPad|iPod/i.test(p)?"ios":/Win/i.test(p)?"windows":/Mac/i.test(p)?"macos":/Linux|X11|CrOS/i.test(p)?"linux":"";if(!g||!os)return;var t=g.querySelectorAll('[data-os="'+os+'"]');for(var i=t.length-1;i>=0;i--)g.insertBefore(t[i],g.firstChild);})();</script>
"#;

/// What a visitor has to know before the file of a phone build helps: the iOS device build is not
/// signed, and the other two builds are not for a phone you carry. Desktop builds need no line.
fn note_of(column: Column) -> Option<&'static str> {
    match column {
        Column::AndroidArm64 => Some("For Android phones. You install the file yourself."),
        Column::AndroidX86_64 => Some("For the Android emulator."),
        Column::IosDevice => Some("Unsigned build. It needs sideloading."),
        Column::IosSim => Some("For the iOS Simulator only."),
        _ => None,
    }
}

/// The downloads of an app as the release page shows its downloads: a tile for each build with
/// the platform and the name of the file, and for a phone build one line on what the file is. The tiles are the `.docs-card` of flora.css. The tile of
/// each build names its system in `data-os`, and [`OS_FIRST`] puts the tiles of the visitor's
/// system first.
fn downloads_html(version: &str, app: &App) -> String {
    let mut tiles = String::new();
    for column in columns_of(app) {
        if let Cell::Download { path } = cell(app, column) {
            let note = note_of(column)
                .map(|note| format!("<p class=\"docs-card-note\">{note}</p>"))
                .unwrap_or_default();
            tiles.push_str(&format!(
                "<a class=\"docs-card\" data-os=\"{}\" href=\"{}\"><h4>{}</h4><p class=\"docs-card-file\">{}</p>{note}</a>\n",
                os_of(column),
                esc(&asset_url(version, &path)),
                column.heading(),
                esc(&release_name(app, column)),
            ));
        }
    }
    if tiles.is_empty() {
        String::new()
    } else {
        format!("<div class=\"docs-card-grid\">\n{tiles}</div>\n{OS_FIRST}")
    }
}

fn section(inner: &str) -> String {
    format!(
        "<section class=\"app-section\">\n<div class=\"container\">\n{inner}</div>\n</section>\n"
    )
}

/// `/apps`: every app of the demo list under its group.
pub fn index_html(
    map: &SiteMap,
    manifest: &Manifest,
    copy: &IndexMap<String, AppCopy>,
) -> String {
    let mut body = String::new();
    if let Some(suite) = map.suite_app().filter(|s| manifest.app(&s.package).is_some()) {
        body.push_str(&format!(
            "<h2>The suite</h2>\n<ul class=\"app-list\">\n<li><a href=\"/apps/{}\">{}</a></li>\n</ul>\n",
            suite.slug,
            esc(&suite.name)
        ));
    }
    for group in &map.app_groups {
        let apps = group_apps(group, manifest);
        if apps.is_empty() {
            continue;
        }
        body.push_str(&format!("<h2>{}</h2>\n<ul class=\"app-list\">\n", esc(&group.title)));
        for (app, listed) in apps {
            body.push_str(&format!(
                "<li><a href=\"/apps/{}\">{}</a> {}</li>\n",
                slug(map, app),
                esc(&listed.name),
                web_of(&listed.name, copy.get(&app.package))
            ));
        }
        body.push_str("</ul>\n");
    }
    let main = format!("{}{}", hero_html("Apps", ""), section(&body));
    shell("Apps - Azlin", ACCENT, "workspace-apps", &main)
}

/// `/apps/<slug>`: the app, its description, its feature sections or else its strip of pictures,
/// its builds and, where there is one, its web version. The description and the sections are the
/// copy of the app in api.json.
pub fn app_html(
    map: &SiteMap,
    app: &App,
    version: &str,
    screens: &[Screen],
    copy: Option<&AppCopy>,
) -> String {
    let slug = slug(map, app);
    let name = name_of(map, app);
    let downloads = downloads_html(version, app);
    let downloads = if downloads.is_empty() {
        String::new()
    } else {
        format!("<h2>Downloads</h2>\n{downloads}")
    };
    let web = web_version_href(version, app)
        .map(|href| {
            format!(
                "<p class=\"app-actions\"><a class=\"btn btn-secondary\" href=\"{}\">Web version</a></p>\n",
                esc(&href)
            )
        })
        .unwrap_or_default();
    // The feature sections show the pictures of the app. An app without sections shows its strip.
    let sections = app_copy::sections_html(copy, &slug, screens);
    let strip = if sections.is_empty() {
        strip_html(name, &slug, screens)
    } else {
        String::new()
    };
    let body = format!(
        "{}{sections}{strip}{downloads}{web}<p class=\"app-links\"><a href=\"/apps/{slug}/releases\">Releases</a> \
         <a href=\"/apps/{slug}/docs\">Docs</a></p>\n",
        app_copy::description_html(copy),
    );
    let main = format!("{}{}", hero_html(name, &web_of(name, copy)), section(&body));
    app_shell(map, app, &format!("{name} - Azlin"), &main)
}

/// `/apps/<slug>/releases`: the builds of the current version, and the changelog of the app from
/// api.json. `date` is the date of the current release.
pub fn releases_html(
    map: &SiteMap,
    app: &App,
    version: &str,
    copy: Option<&AppCopy>,
    date: &str,
) -> String {
    let slug = slug(map, app);
    let downloads = downloads_html(version, app);
    let downloads = if downloads.is_empty() {
        String::new()
    } else {
        format!("<h2>Downloads</h2>\n{downloads}")
    };
    let body = format!(
        "{downloads}{}<p><a href=\"/apps/{slug}\">{}</a></p>\n",
        app_copy::changelog_html(copy, version, date),
        esc(name_of(map, app))
    );
    let main = format!(
        "{}{}",
        hero_html(
            &format!("{} releases", name_of(map, app)),
            &web_of(name_of(map, app), copy)
        ),
        section(&body)
    );
    app_shell(
        map,
        app,
        &format!("{} releases - Azlin", name_of(map, app)),
        &main,
    )
}

/// `/apps/<slug>/docs`: the documentation of the app. It holds the docs of the app from api.json.
/// An app without them shows the README of its folder when there is one, and nothing else.
pub fn docs_html(
    map: &SiteMap,
    app: &App,
    readme: Option<&str>,
    copy: Option<&AppCopy>,
) -> String {
    let slug = slug(map, app);
    let docs = app_copy::docs_html(copy);
    let docs = if docs.is_empty() {
        let readme_html = readme
            .map(|md| comrak::markdown_to_html(md, &comrak::Options::default()))
            .unwrap_or_default();
        format!("<div class=\"app-readme\">\n{readme_html}</div>\n")
    } else {
        docs
    };
    let body = format!(
        "{docs}<p><a href=\"/apps/{slug}\">{}</a></p>\n",
        esc(name_of(map, app))
    );
    let main = format!(
        "{}{}",
        hero_html(
            &format!("{} documentation", name_of(map, app)),
            &web_of(name_of(map, app), copy)
        ),
        section(&body)
    );
    app_shell(
        map,
        app,
        &format!("{} documentation - Azlin", name_of(map, app)),
        &main,
    )
}

/// Every page of the apps, as (path of the file under the site root, html). `repo` is the root
/// of the repository, where the READMEs are. `screens` is the folder of the screenshot job.
/// `copy` is the text of the apps in api.json by package, and `date` the date of `version`.
pub fn pages(
    version: &str,
    date: &str,
    repo: &Path,
    screens: &Path,
    copy: &IndexMap<String, AppCopy>,
) -> Vec<(String, String)> {
    let map = site_map();
    let manifest = Manifest::embedded();
    let mut out = vec![("apps".to_string(), index_html(&map, &manifest, copy))];
    for app in &manifest.apps {
        let slug = slug(&map, app);
        let readme: Option<String> = ["README.md", "readme.md"]
            .iter()
            .map(|n| PathBuf::from(repo).join(&app.dir).join(n))
            .find_map(|p| std::fs::read_to_string(p).ok());
        out.push((
            format!("apps/{slug}"),
            app_html(
                &map,
                app,
                version,
                &screens_or_placeholders(screens, &slug),
                copy.get(&app.package),
            ),
        ));
        out.push((
            format!("apps/{slug}/releases"),
            releases_html(&map, app, version, copy.get(&app.package), date),
        ));
        out.push((
            format!("apps/{slug}/docs"),
            docs_html(&map, app, readme.as_deref(), copy.get(&app.package)),
        ));
    }
    out
}

#[cfg(test)]
#[path = "apps_test.rs"]
mod apps_test;
