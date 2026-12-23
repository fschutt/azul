//! The apps of the demo list: `/apps`, `/apps/<slug>`, `/apps/<slug>/releases` and
//! `/apps/<slug>/docs`.
//!
//! The list of the apps is data in `scripts/demo_apps.toml`. The groups of the menu, their order
//! and the names of the apps in it are data in `doc/site_map.toml`. An app in no group is a hidden
//! demo: its pages are written and carry `noindex`, and nothing links them. An app whose entry in a group
//! says `linked = false` is written the same way, and its name stays in the menus as plain text. The builds
//! are the ones the Demos section of the release page links. Nothing on these pages is written by hand
//! except the names of the sections.

use std::path::{Path, PathBuf};

use serde_derive::Deserialize;

use indexmap::IndexMap;

use super::{
    app_copy, markdown_lines, product_docs,
    product_page::{hero_html, shell, shell_with_head, top_html_with_media},
    site_map::{AppGroup, FrontApp, Group, GroupApp, Page, SiteMap},
    UI_PATH,
};
use crate::api::AppCopy;
use crate::dllgen::{
    demo_apps::{builds_of, columns_of, unavailable_of, App, Column, Manifest, NOT_YET_AVAILABLE},
    deploy::asset_url,
};
use crate::docgen::example_block::esc;
use crate::docgen::docs_chrome::{self, Frame};
use crate::l10n;

/// The tag of a hidden demo page: no search engine lists it.
pub static NOINDEX: &str = "<meta name=\"robots\" content=\"noindex\">";

/// The main button at the top of the page of an app or of a tool. It goes to the list of downloads below.
pub fn download_button() -> String {
    format!(
        "<a class=\"btn btn-primary app-main\" href=\"#downloads\">{}</a>",
        l10n::en("apps-download")
    )
}

/// The color set of the apps pages: they belong to the Workspace.
static ACCENT: &str = "green";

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
    map.app_slug(&app.package)
}

/// The app of the suite, when `app` is it.
fn suite_of<'a>(map: &'a SiteMap, app: &App) -> Option<&'a FrontApp> {
    map.suite_app().filter(|s| s.package == app.package)
}

/// The entry of an app in a group of the site map: the name the menu shows.
fn entry_of<'a>(map: &'a SiteMap, app: &App) -> Option<&'a GroupApp> {
    map.app_groups.iter().flat_map(|g| g.apps.iter()).find(|a| a.package == app.package)
}

/// The name of an app on its pages: the title, the headings, the releases and the links. The app of the
/// suite has the name of its entry in the site map. An app in a group has the name the menu shows for it,
/// so the menu and the page cannot call it two things. A hidden demo has the name of its entry in
/// `[[hidden_app]]`, else that of the demo list without the `Az`. The package stays the technical name, see [`short_name`].
fn name_of<'a>(map: &'a SiteMap, app: &'a App) -> &'a str {
    if let Some(suite) = suite_of(map, app) {
        return suite.name.as_str();
    }
    match (entry_of(map, app), map.hidden_apps.iter().find(|a| a.package == app.package)) {
        (Some(entry), _) => entry.name.as_str(),
        (None, Some(hidden)) => hidden.name.as_str(),
        (None, None) => short_name(app.display_name()),
    }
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

/// True when pages may link the app: it is the app of the suite, or it is in a group and the entry of the
/// group does not say `linked = false`. An app in no group is a hidden demo, and nothing links it either.
/// An app that is not linked keeps its name in the menus as plain text, and its pages are written like those
/// of a hidden demo.
pub fn is_linked(map: &SiteMap, app: &App) -> bool {
    package_is_linked(map, &app.package)
}

/// [`is_linked`] for a package name: the screenshot data names apps by package, and a package of it may be missing from the
/// demo list.
pub fn package_is_linked(map: &SiteMap, package: &str) -> bool {
    map.suite_app().is_some_and(|s| s.package == package)
        || (map.app_groups.iter().any(|g| g.apps.iter().any(|a| a.package == package)) && map.is_app_linked(package))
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

/// The addresses of the hidden demos and of the apps that are not linked, `/apps/<slug>`: the pages of an
/// address below one of them are not in the sitemap.
pub fn hidden_paths() -> Vec<String> {
    let map = site_map();
    Manifest::embedded()
        .apps
        .iter()
        .filter(|a| !is_linked(&map, a))
        .map(|a| format!("/apps/{}", slug(&map, a)))
        .collect()
}

/// The demo list without the hidden demos and the apps that are not linked. The Demos section of the release page lists the
/// downloads of this list: an app that no menu names has no link there either.
pub fn linked_manifest() -> Manifest {
    let map = site_map();
    let all = Manifest::embedded();
    let apps = all.apps.iter().filter(|a| is_linked(&map, a)).cloned().collect();
    Manifest { apps, ..all }
}

/// The addresses the sitemap leaves out, each with the pages below it: the hidden demos and the apps that are not linked, the
/// tools, the old addresses of the blog below /ui, and the old addresses of the site map (`from` of a redirect), which only
/// forward and carry `noindex`.
pub fn sitemap_hidden(map: &SiteMap) -> Vec<String> {
    let mut hidden = hidden_paths();
    hidden.extend(crate::docgen::tool_pages::paths());
    hidden.push(crate::docgen::blog::LEGACY_PATH.to_string());
    hidden.extend(map.redirects.iter().map(|r| r.from.clone()));
    hidden
}

/// True when `path` is the page of a hidden demo or a page below it (`/apps/<slug>/releases`).
pub fn is_hidden_path(hidden: &[String], path: &str) -> bool {
    hidden
        .iter()
        .any(|h| path == h || path.strip_prefix(h.as_str()).is_some_and(|rest| rest.starts_with('/')))
}

/// The shell of a page of an app. A hidden demo carries `noindex` and lights the Apps entry of the
/// menu, as it has no entry of its own. So does an app that is not linked: its entry is plain text.
fn app_shell(map: &SiteMap, app: &App, title: &str, main: &str, head: &str) -> String {
    // The layout of the screenshots in the top band of an app. This family stylesheet is inlined:
    // the product shell does not copy another root stylesheet into the deployed site.
    let css = crate::live_templates::template!("apps.css");
    let (page_id, noindex) = if is_linked(map, app) {
        (format!("app-{}", slug(map, app)), "")
    } else {
        ("workspace-apps".to_string(), NOINDEX)
    };
    shell_with_head(
        title,
        ACCENT,
        &page_id,
        main,
        &format!("<style>\n{css}\n</style>\n{noindex}{head}"),
    )
}

/// The site map with the apps added to the Workspace: a group for each group of the demo list,
/// with the apps by name.
pub fn site_map() -> SiteMap {
    with_apps(SiteMap::embedded(), &Manifest::embedded())
}

/// `map` with the apps of `manifest` added: the groups of apps in the Workspace. The suite menu is
/// the one of the map: Overview, Workspace (the page of the app of the suite), Apps, FAQ and Blog.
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
                        noindex: false,
                        standalone: false,
                        linked: listed.linked,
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
    #[serde(default = "crate::docgen::serde_defaults::yes")]
    pub strip: bool,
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
pub const PHONE_SIZE: (u32, u32) = (412, 915);
/// The size of a desktop picture of the screenshot job, in points.
pub const DESKTOP_SIZE: (u32, u32) = (1280, 800);

/// The Workspace green of `--site-accent-green` in flora.css, the tint of the placeholders.
static PLACEHOLDER_TINT: &str = "#396A4E";
static PLACEHOLDER_MOBILE: &str = "/apps/placeholder-mobile.svg";
static PLACEHOLDER_DESKTOP: &str = "/apps/placeholder-desktop.svg";

/// A flat picture of exactly the size of the pictures of the screenshot job, in the tint of the
/// product. It has no text. It keeps the layout true to size when a scene has no screenshot yet.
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

/// The screens of an app: those of the screenshot job, else the properly sized placeholders.
pub fn screens_or_placeholders(root: &Path, slug: &str) -> Vec<Screen> {
    let found = screens_of(root, slug);
    if found.is_empty() {
        placeholder_screens()
    } else {
        found
    }
}

/// The strip of screenshots of an app: the phone first, then the desktop, in one row that
/// scrolls sideways. The scroller takes the focus, so the keyboard can scroll it. `name_html` is the name of the app as it
/// stands in a text, already escaped.
pub fn strip_html(name_html: &str, slug: &str, screens: &[Screen]) -> String {
    // A picture that only a feature section uses (`strip = false`) is not in the strip.
    let screens: Vec<&Screen> = screens.iter().filter(|s| s.strip).collect();
    if screens.is_empty() {
        return String::new();
    }
    let mut ordered: Vec<&Screen> = screens.iter().copied().filter(|s| s.platform == "mobile").collect();
    ordered.extend(screens.iter().copied().filter(|s| s.platform != "mobile"));
    let mut out = format!(
        "<div class=\"shots\" tabindex=\"0\" role=\"region\" aria-label=\"{name_html}\">\n"
    );
    for s in ordered {
        let src = if s.file.starts_with('/') {
            s.file.clone()
        } else {
            format!("/apps/{slug}/{}", s.file)
        };
        let alt = if is_placeholder(s) {
            String::new()
        } else if s.alt.is_empty() {
            name_html.to_string()
        } else {
            l10n::mirror(&app_copy::strip_alt_key(slug, &s.platform, &s.scene_key()), &s.alt)
        };
        out.push_str(&format!(
            "<img class=\"shot\" src=\"{}\" alt=\"{alt}\" width=\"{}\" height=\"{}\" loading=\"lazy\">\n",
            esc(&src),
            s.width,
            s.height
        ));
    }
    out.push_str("</div>\n");
    out
}

/// The app's own first mobile and desktop screenshots for the top band. Placeholders belong to
/// missing feature pictures, not to this hero: with no real screenshot the usual empty hero panel
/// keeps the band's layout. The desktop picture is the largest above-the-fold resource, so it loads
/// eagerly at high priority; the phone is eager too, but without competing for that priority.
fn app_hero_html(name: &str, slug: &str, screens: &[Screen]) -> String {
    let mobile = screens
        .iter()
        .find(|s| s.platform == "mobile" && !is_placeholder(s));
    let desktop = screens
        .iter()
        .find(|s| s.platform == "desktop" && !is_placeholder(s));
    if mobile.is_none() && desktop.is_none() {
        return super::hero_devices::placeholder_html();
    }

    let mut images = String::new();
    for (screen, device) in [(mobile, "mobile"), (desktop, "desktop")] {
        let Some(screen) = screen else { continue };
        let src = if screen.file.starts_with('/') {
            screen.file.clone()
        } else {
            format!("/apps/{slug}/{}", screen.file)
        };
        let alt = if screen.alt.trim().is_empty() {
            format!("{name} on {device}")
        } else {
            screen.alt.clone()
        };
        let priority = if device == "desktop" {
            " loading=\"eager\" fetchpriority=\"high\" decoding=\"async\""
        } else {
            " loading=\"eager\" decoding=\"async\""
        };
        images.push_str(&format!(
            "<img class=\"hero-devices-img hero-devices-img-{device}\" src=\"{}\" alt=\"{}\" width=\"{}\" height=\"{}\"{priority}>\n",
            esc(&src),
            esc(&alt),
            screen.width,
            screen.height,
        ));
    }
    format!("<figure class=\"hero-devices hero-devices-pair\">\n{images}</figure>\n")
}

/// The buttons of an app at the end of its card: `Download` to its page, and the `Web` link to the web
/// version of the app, or none. An app has one web link, the external one: the Docker commands of
/// the release page are no button.
fn app_buttons_html(slug: &str, web_link: &str) -> String {
    format!(
        "<p class=\"app-actions\"><a class=\"btn btn-primary\" href=\"/apps/{slug}\">{}</a>{web_link}</p>\n",
        l10n::en("apps-download")
    )
}

/// The entries of the front page: for each app of `front_app` in the site map one card, with its
/// text (`text` gives it for a package), its strip of pictures, and at the end of the card, in the
/// same box as its name, the buttons `Download` and the `Web` link to the address `web` gives for a
/// package. The buttons are inside the card so that they stand on the left edge of its name and its
/// text, whatever the padding of the card is, and under the strip with no gap of the card between them.
/// A product in beta marks its cards with `Beta`.
pub fn front_cards_html(
    map: &SiteMap,
    screens: &Path,
    _version: &str,
    text: &dyn Fn(&str) -> String,
    web: &dyn Fn(&str) -> Option<String>,
) -> String {
    let beta = map.product("workspace").is_some_and(|p| p.status == "beta");
    let marker = if beta { format!(" <span class=\"pill\">{}</span>", l10n::en("apps-beta")) } else { String::new() };
    let mut out = String::new();
    for front in map.front_apps.iter().filter(|f| !f.suite) {
        // The card of an app that is not linked has no buttons: they would be its only links.
        let linked = map.is_app_linked(&front.package);
        let web_link = web(&front.package)
            .filter(|_| linked)
            .map(|href| app_copy::web_link_html(&front.name, &href))
            .unwrap_or_default();
        let buttons = if linked { app_buttons_html(&front.slug, &web_link) } else { String::new() };
        let name = l10n::mirror(&app_copy::name_key(&front.slug), &front.name);
        out.push_str(&format!(
            "<div class=\"app-entry\">\n<article class=\"feature-card app-card\" aria-label=\"{name}\">\n\
             <h3>{name}{marker}</h3>\n{}{}{}</article>\n</div>\n",
            text(&front.package),
            strip_html(&name, &front.slug, &screens_or_placeholders(screens, &front.slug)),
            buttons,
        ));
    }
    out
}

// ---- the app of the suite on the front page --------------------------------------------------

/// The section of the front page for the app of the suite, above the cards. It has the order of
/// the page of an app: the name with the Beta marker, the description, the main button and the web
/// link, the links to the releases and the documentation, the full list of downloads, then the
/// feature sections with their pictures. The words are the copy of the app in api.json
/// (`description` before its list, and `sections`), the downloads are the builds of the demo list.
/// Nothing is drawn when the map has no app of the suite or the demo list does not have its package.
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
    suite_section_with(suite, app, &screens_of(screens, &suite.slug), version, copy)
}

/// The name of the app of the suite as the head of its section: plain text. The head of a
/// block of the front page is never a link. The button of the block leads to the page of the app, as the
/// buttons of the cards do ([`app_buttons_html`]).
fn suite_title_html(suite: &FrontApp) -> String {
    format!(
        "<h2 class=\"suite-title\">{name}</h2>\n",
        name = l10n::mirror(&app_copy::name_key(&suite.slug), &suite.name),
    )
}

/// The section of the front page for the app of the suite, above the section of the apps: its name as plain
/// text, its description, the `Download` button to the page of the app, and its feature sections with their
/// pictures. The words are the copy of the app in api.json and the pictures are the ones of its page
/// (`screens`, the folder of the screenshot job), so the section says what `/apps/<slug>` says. It has no
/// download list: the page of the app holds the list. Like the hero and every card it has a heading that is
/// no link, a description set in the italic of the site, and a button. Nothing is drawn when the map has no
/// app of the suite or the demo list does not have its package.
pub fn suite_front_html(map: &SiteMap, manifest: &Manifest, screens: &Path, copy: Option<&AppCopy>) -> String {
    let Some(suite) = map.suite_app() else {
        return String::new();
    };
    if manifest.app(&suite.package).is_none() {
        return String::new();
    }
    let shots = screens_or_placeholders(screens, &suite.slug);
    format!(
        "<section class=\"app-section suite-section first-content-section\" aria-label=\"{name}\">\n<div class=\"container\">\n\
         {}{}{}{}</div>\n</section>\n",
        suite_title_html(suite),
        app_copy::description_html(copy, &suite.slug),
        app_buttons_html(&suite.slug, ""),
        app_copy::sections_html(copy, &suite.slug, &shots),
        name = l10n::mirror(&app_copy::name_key(&suite.slug), &suite.name),
    )
}

/// [`suite_section_html`] for the screens of the app, read already.
fn suite_section_with(suite: &FrontApp, app: &App, screens: &[Screen], version: &str, copy: Option<&AppCopy>) -> String {
    let web = suite
        .web
        .as_ref()
        .map(|href| app_copy::web_link_html(&suite.name, href))
        .unwrap_or_default();
    format!(
        "<section class=\"app-section suite-section\" aria-label=\"{name}\">\n<div class=\"container\">\n\
         {}{}{}{}{}{}</div>\n</section>\n",
        suite_title_html(suite),
        app_copy::description_html(copy, &suite.slug),
        main_button_html(app, &web),
        app_links_html(&suite.slug),
        downloads_section_html(version, app),
        app_copy::sections_html(copy, &suite.slug, screens),
        name = l10n::mirror(&app_copy::name_key(&suite.slug), &suite.name),
    )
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
/// their order, and point the main button of the page (`.app-main`) at the first of them. A Mac gets both
/// macOS tiles first, because a browser cannot tell Apple Silicon from Intel, and the button takes
/// the first. The label of the button stays `Download`: it never names a system. The lines hide nothing.
/// Without script, or for a system the list does not have, the tiles stay in the order of the list, as
/// plain links, and the button goes to the list.
pub(super) static OS_FIRST: &str = r#"<script>(function(){var g=document.currentScript.previousElementSibling;var p=(navigator.userAgentData&&navigator.userAgentData.platform)||navigator.userAgent||"";var os=/Android/i.test(p)?"android":/iPhone|iPad|iPod/i.test(p)?"ios":/Win/i.test(p)?"windows":/Mac/i.test(p)?"macos":/Linux|X11|CrOS/i.test(p)?"linux":"";if(!g||!os)return;var t=g.querySelectorAll('[data-os="'+os+'"]');for(var i=t.length-1;i>=0;i--)g.insertBefore(t[i],g.firstChild);var m=document.querySelector('.app-main');var f=g.firstElementChild;if(m&&f&&f.getAttribute('data-os')===os){m.href=f.href;}})();</script>
"#;

/// The box of a platform the app is built for but whose build has no file in this release. It has
/// the size and the shape of a download tile, in grey. It names the platform and says
/// [`NOT_YET_AVAILABLE`]. It is no link (`aria-disabled`), and it has no `data-os`, so the script of
/// the page never moves it.
fn unavailable_html(column: Column) -> String {
    unavailable_box_html(column.heading())
}

/// The grey box of a platform with no file, under the heading of the platform. The pages of the apps
/// and the pages of the tools (`docgen::tool_pages`) show the same box.
pub(super) fn unavailable_box_html(heading: &str) -> String {
    format!(
        "<div class=\"docs-card docs-card-unavailable\" role=\"group\" aria-disabled=\"true\"><h4>{}</h4><p class=\"docs-card-file\">{NOT_YET_AVAILABLE}</p></div>\n",
        esc(heading),
    )
}

/// The tile of a build: a link to the file under the heading of its platform. `os` is the family
/// the script of the page looks for (`linux`, `macos`, `windows`, `android`, `ios`).
pub(super) fn tile_html(os: &str, href: &str, heading: &str, file: &str) -> String {
    card_html(Some(os), href, heading, file)
}

/// The one builder of a download tile: a link to the file under a heading, with the name of the file under
/// the heading. `os` is the family of a platform build; a file that is no build for a system (the files of
/// the Storage Server: the ISO, the checksums) has none, so it has no `data-os` and [`OS_FIRST`] never moves it.
/// The deploy turns the tile of a file that is not published into the grey box of [`unavailable_box_html`]
/// (scripts/prune_dead_release_links.py): it keeps the heading and says "Not yet available" under it.
pub(super) fn card_html(os: Option<&str>, href: &str, heading: &str, file: &str) -> String {
    let os = os.map(|os| format!(" data-os=\"{os}\"")).unwrap_or_default();
    format!(
        "<a class=\"docs-card\"{os} href=\"{}\"><h4>{}</h4><p class=\"docs-card-file\">{}</p></a>\n",
        esc(href),
        esc(heading),
        esc(file),
    )
}

/// The downloads of an app as the release page shows its downloads: a tile for each build with
/// the platform and the name of the file, nothing else. The tiles are the `.docs-card` of
/// flora.css. The tile of each build names its system in `data-os`, and [`OS_FIRST`] puts the tiles
/// of the visitor's system first and points the main button at the first. A platform whose build has no file stands in its place as a grey box
/// ([`unavailable_html`]), so every platform keeps its place in the one order of the columns.
fn downloads_html(version: &str, app: &App) -> String {
    let builds = builds_of(app);
    let missing = unavailable_of(app);
    let mut tiles = String::new();
    for column in columns_of(app) {
        if let Some(build) = builds.iter().find(|b| b.column == column) {
            tiles.push_str(&tile_html(
                os_of(build.column),
                &asset_url(version, &build.path),
                build.column.heading(),
                &build.file,
            ));
        } else if missing.contains(&column) {
            tiles.push_str(&unavailable_html(column));
        }
    }
    if tiles.is_empty() {
        return String::new();
    }
    format!("<div class=\"docs-card-grid\">\n{tiles}</div>\n{OS_FIRST}")
}

/// The main button at the top of the page of an app, with the `Web` link beside it. The button
/// goes to the list of downloads below, and the script of the list points it at the build of the
/// visitor's system. Its label is `Download`, whatever the system. The button is left out for an app
/// with no download, the link for an app with no web version, and the line for an app with neither.
fn main_button_html(app: &App, web: &str) -> String {
    let button = if builds_of(app).is_empty() {
        String::new()
    } else {
        download_button()
    };
    if button.is_empty() && web.is_empty() {
        return String::new();
    }
    format!("<p class=\"app-actions\">{button}{web}</p>\n")
}

/// The address of the releases page of an app, with the slash at its start: `/apps/<slug>/releases`.
pub fn releases_href(slug: &str) -> String {
    format!("/apps/{slug}/releases")
}

/// The address of the releases page (the downloads) of a public app, by its package, for the pages that
/// point to it. An app that is not linked has no public page to point to.
///
/// # Errors
/// The demo list has no such package, or the app is a hidden demo or not linked.
pub fn releases_link(package: &str) -> Result<String, String> {
    let map = site_map();
    let manifest = Manifest::embedded();
    let app = manifest
        .app(package)
        .ok_or_else(|| format!("the demo list has no app `{package}`"))?;
    if !is_linked(&map, app) {
        return Err(format!("`{package}` is not linked: its pages are not public"));
    }
    Ok(releases_href(&slug(&map, app)))
}

/// The links to the releases and the documentation of an app, under its main button.
fn app_links_html(slug: &str) -> String {
    format!(
        "<p class=\"app-links\"><a href=\"{}\">{}</a> \
         <a href=\"/apps/{slug}/docs\">{}</a></p>\n",
        releases_href(slug),
        l10n::en("apps-releases"),
        l10n::en("apps-documentation")
    )
}

/// The full list of downloads, for the case that the main button guessed the system wrong.
fn downloads_section_html(version: &str, app: &App) -> String {
    let tiles = downloads_html(version, app);
    if tiles.is_empty() {
        String::new()
    } else {
        format!("<h2 id=\"downloads\">{}</h2>\n{tiles}", l10n::en("apps-downloads"))
    }
}

pub(super) fn section(inner: &str) -> String {
    format!(
        "<section class=\"app-section\">\n<div class=\"container\">\n{inner}</div>\n</section>\n"
    )
}

/// `/apps`: every app of the demo list under its group. The list names the apps and links their pages. An app
/// that is not linked is named in plain text. It has no `Web` link: that belongs to the page of an app and to
/// the front page.
pub fn index_html(map: &SiteMap, manifest: &Manifest) -> String {
    let mut body = String::new();
    if let Some(suite) = map.suite_app().filter(|s| manifest.app(&s.package).is_some()) {
        body.push_str(&format!(
            "<h2>{}</h2>\n<ul class=\"app-list\">\n<li><a href=\"/apps/{}\">{}</a></li>\n</ul>\n",
            l10n::en("apps-suite"),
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
            if listed.linked {
                body.push_str(&format!(
                    "<li><a href=\"/apps/{}\">{}</a></li>\n",
                    slug(map, app),
                    esc(&listed.name),
                ));
            } else {
                body.push_str(&format!("<li><span class=\"fl-plain\">{}</span></li>\n", esc(&listed.name)));
            }
        }
        body.push_str("</ul>\n");
    }
    let main = format!("{}{}", hero_html("Apps", ""), section(&body));
    shell("Apps - Azlin", ACCENT, "workspace-apps", &main)
}

/// `/apps/<slug>`, from the top: the title, the short description, the main button (`Download`)
/// and the `Web` link; then the links to the releases and the documentation; then the
/// full list of downloads; then the feature sections (a picture only where the screenshot job made
/// one), or else the strip and the points of the app. The words are the copy of the app in api.json.
pub fn app_html(
    map: &SiteMap,
    app: &App,
    version: &str,
    screens: &[Screen],
    copy: Option<&AppCopy>,
) -> String {
    let slug = slug(map, app);
    let name = name_of(map, app);
    // An app that is not linked has no links to its other pages and no link to its web version.
    let linked = is_linked(map, app);
    // The sections show the pictures of the app. An app without sections shows its strip and its
    // points.
    let sections = app_copy::sections_html(copy, &slug, screens);
    let features = if sections.is_empty() {
        format!("{}{}", strip_html(&esc(name), &slug, screens), app_copy::points_html(copy, &slug))
    } else {
        sections
    };
    let body = format!(
        "{}{}{features}",
        if linked { app_links_html(&slug) } else { String::new() },
        downloads_section_html(version, app),
    );
    let web = if linked { web_of(name, copy) } else { String::new() };
    let top = top_html_with_media(
        name,
        app_copy::intro_text(copy).as_deref(),
        &main_button_html(app, &web),
        "",
        &app_hero_html(name, &slug, screens),
    );
    let data = if linked { structured_data(app, &slug, version) } else { String::new() };
    app_shell(map, app, &format!("{name} - Azlin"), &format!("{top}{}", section(&body)), &data)
}

/// What an app is, for a search engine (schema.org, JSON-LD): its name, its systems, its version, its address and what the
/// download costs. The systems are those that the release builds it for. An app without a build has none of it.
fn structured_data(app: &App, slug: &str, version: &str) -> String {
    let mut systems: Vec<&str> = Vec::new();
    for build in builds_of(app) {
        let system = match os_of(build.column) {
            "windows" => "Windows",
            "macos" => "macOS",
            "linux" => "Linux",
            "android" => "Android",
            _ => "iOS",
        };
        if !systems.contains(&system) {
            systems.push(system);
        }
    }
    if systems.is_empty() {
        return String::new();
    }
    let data = serde_json::json!({
        "@context": "https://schema.org",
        "@type": "SoftwareApplication",
        "name": app.package,
        "operatingSystem": systems.join(", "),
        "softwareVersion": version,
        "url": format!("{}/apps/{slug}", super::SITE_ROOT),
        "offers": { "@type": "Offer", "price": "0", "priceCurrency": "EUR" },
    });
    // a `<` in the text would end the script for a browser
    format!("<script type=\"application/ld+json\">{}</script>\n", data.to_string().replace('<', "\\u003c"))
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
        format!("<h2>{}</h2>\n{downloads}", l10n::en("apps-downloads"))
    };
    // The way back to the page of the app is the first line under the title, in the row the page of the app has
    // for its links. Nothing trails the page. An app that is not linked has no link to its page.
    let back = if is_linked(map, app) {
        format!("<p class=\"app-links\"><a href=\"/apps/{slug}\">&larr; {}</a></p>\n", esc(name_of(map, app)))
    } else {
        String::new()
    };
    let body = format!("{back}{downloads}{}", app_copy::changelog_html(copy, version, date));
    let main = format!(
        "{}{}",
        hero_html(&format!("{} releases", name_of(map, app)), ""),
        section(&body)
    );
    app_shell(
        map,
        app,
        &format!("{} releases - Azlin", name_of(map, app)),
        &main,
        "",
    )
}

/// Splits `lines` of `copy.docs` on `## ` headings (ignoring fenced code blocks) into an optional
/// preamble before the first heading and `(id, title, body_lines)` sections.
fn split_doc_sections(lines: &[String]) -> (Vec<String>, Vec<(String, String, Vec<String>)>) {
    let mut preamble: Vec<String> = Vec::new();
    let mut sections: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut open: Option<(String, Vec<String>)> = None;
    let mut used_ids: Vec<String> = Vec::new();

    let push_section = |open: &mut Option<(String, Vec<String>)>,
                        sections: &mut Vec<(String, String, Vec<String>)>,
                        used_ids: &mut Vec<String>| {
        if let Some((title, body)) = open.take() {
            let base = product_docs::slug(&title);
            let base = if base.is_empty() {
                "section".to_string()
            } else {
                base
            };
            let mut id = base.clone();
            let mut n = 2usize;
            while used_ids.contains(&id) {
                id = format!("{base}-{n}");
                n += 1;
            }
            used_ids.push(id.clone());
            sections.push((id, title, body));
        }
    };

    for (line, prose) in markdown_lines::with_prose(lines) {
        if prose {
            if let Some(heading) = line.strip_prefix("## ") {
                let heading = heading.trim();
                if !heading.is_empty() {
                    push_section(&mut open, &mut sections, &mut used_ids);
                    open = Some((heading.to_string(), Vec::new()));
                    continue;
                }
            }
        }
        match open.as_mut() {
            Some((_, body)) => body.push(line.clone()),
            None => preamble.push(line.clone()),
        }
    }
    push_section(&mut open, &mut sections, &mut used_ids);
    (preamble, sections)
}

/// `/apps/<slug>/docs`: the documentation of the app. It holds the docs of the app from api.json
/// in the two-column product-docs layout (`.pd-layout` with `.pd-toc` left sidebar built from `## `
/// headings and `.docs-content` main column), with inline `<!-- shot:desktop:<key> -->` and
/// `<!-- shot:mobile:<key> -->` screenshot figures. An app whose docs have no `## ` headings or no
/// copy falls back gracefully to a single-column docs body (or its folder README).
pub fn docs_html(
    map: &SiteMap,
    app: &App,
    readme: Option<&str>,
    screens: &[Screen],
    copy: Option<&AppCopy>,
) -> String {
    let slug = slug(map, app);
    let name = name_of(map, app);
    let has_copy_docs = copy.is_some_and(|c| c.docs.iter().any(|l| !l.trim().is_empty()));
    let (body_section, script) = if has_copy_docs {
        let lines = &copy.unwrap().docs;
        let (preamble, sections) = split_doc_sections(lines);
        if sections.is_empty() {
            let content = app_copy::docs_markdown_html(lines, &slug, copy, screens);
            (
                format!(
                    "<div class=\"docs-content pd-content\">\n<div class=\"app-copy app-docs\">\n{content}</div>\n</div>\n"
                ),
                String::new(),
            )
        } else {
            let toc: String = sections
                .iter()
                .map(|(id, title, _)| product_docs::toc_item_html(id, title))
                .collect();
            let mut body = String::new();
            if preamble.iter().any(|l| !l.trim().is_empty()) {
                body.push_str(&app_copy::docs_markdown_html(&preamble, &slug, copy, screens));
            }
            for (id, title, sec_lines) in &sections {
                let html = app_copy::docs_markdown_html(sec_lines, &slug, copy, screens);
                body.push_str(&product_docs::section_html(id, title, &html));
            }
            (
                product_docs::layout_html(&toc, &body),
                format!("<script>{}</script>\n", product_docs::SPY),
            )
        }
    } else {
        let readme_html = readme
            .map(|md| comrak::markdown_to_html(md, &comrak::Options::default()))
            .unwrap_or_default();
        (
            format!(
                "<div class=\"docs-content pd-content\">\n<div class=\"app-readme\">\n{readme_html}</div>\n</div>\n"
            ),
            String::new(),
        )
    };

    let main = format!("{}\n{script}", docs_chrome::sections(&esc(name), &Frame::default(), &body_section));
    let (page_id, extra_head) = if is_linked(map, app) {
        (format!("app-{slug}"), "")
    } else {
        ("workspace-apps".to_string(), NOINDEX)
    };
    product_docs::docs_shell(
        ACCENT,
        &page_id,
        &format!("{name} documentation - Azlin"),
        extra_head,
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
    let mut out = vec![("apps".to_string(), index_html(&map, &manifest))];
    for app in &manifest.apps {
        let slug = slug(&map, app);
        let readme: Option<String> = ["README.md", "readme.md"]
            .iter()
            .map(|n| PathBuf::from(repo).join(&app.dir).join(n))
            .find_map(|p| std::fs::read_to_string(p).ok());
        let app_screens = screens_or_placeholders(screens, &slug);
        out.push((
            format!("apps/{slug}"),
            app_html(
                &map,
                app,
                version,
                &app_screens,
                copy.get(&app.package),
            ),
        ));
        out.push((
            releases_href(&slug).trim_start_matches('/').to_string(),
            releases_html(&map, app, version, copy.get(&app.package), date),
        ));
        out.push((
            format!("apps/{slug}/docs"),
            docs_html(
                &map,
                app,
                readme.as_deref(),
                &app_screens,
                copy.get(&app.package),
            ),
        ));
    }
    out
}

#[cfg(test)]
#[path = "apps_test.rs"]
mod apps_test;
