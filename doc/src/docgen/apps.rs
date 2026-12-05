//! The apps of the demo list: `/apps`, `/apps/<slug>`, `/apps/<slug>/releases` and
//! `/apps/<slug>/docs`.
//!
//! The list, the groups and the label of an app are data in `scripts/demo_apps.toml`. The builds
//! are the ones the Demos section of the release page links. Nothing on these pages is written by
//! hand except the names of the sections.

use std::path::{Path, PathBuf};

use serde_derive::Deserialize;

use super::{
    product_page::{hero_html, shell},
    site_map::{Group, Page, SiteMap},
};
use crate::dllgen::{
    demo_apps::{cell, columns_of, App, Cell, Manifest},
    deploy::asset_url,
};

/// The groups of the apps page, in order.
pub static GROUPS: &[&str] = &["Workspace", "Utilities", "Personal", "Other"];

/// The color set of the apps pages: they belong to the Workspace.
static ACCENT: &str = "green";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The address of an app under `/apps`: the slug of its front page card, else its package in
/// lower case.
pub fn slug(map: &SiteMap, app: &App) -> String {
    map.front_apps
        .iter()
        .find(|f| f.package == app.package)
        .map_or_else(|| app.package.to_lowercase(), |f| f.slug.clone())
}

fn group_of(app: &App) -> &str {
    app.group.as_deref().unwrap_or("Other")
}

/// The site map with the apps added to the Workspace: a group for each group of the demo list,
/// with the apps by name.
pub fn site_map() -> SiteMap {
    let mut map = SiteMap::embedded();
    let manifest = Manifest::embedded();
    let groups: Vec<Group> = GROUPS
        .iter()
        .map(|title| Group {
            title: (*title).to_string(),
            pages: manifest
                .apps
                .iter()
                .filter(|a| group_of(a) == *title)
                .map(|a| {
                    let slug = slug(&map, a);
                    Page {
                        id: format!("app-{slug}"),
                        title: a.display_name().to_string(),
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

/// The label next to the name of an app: `Demo` while the app has `status = "demo"`.
fn label_html(app: &App) -> String {
    match app.status.as_deref() {
        Some("demo") => "<span class=\"app-label\">Demo</span>".to_string(),
        _ => String::new(),
    }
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

/// The pictures of an app until the screenshot job has run: what the repository already holds.
/// The files of the job take their place, and this list goes.
fn interim_screens(slug: &str) -> Vec<Screen> {
    match slug {
        "docs" => vec![Screen {
            platform: "desktop".to_string(),
            file: "/azwriter-hero.png".to_string(),
            width: 1280,
            height: 809,
            alt: "Azlin Docs".to_string(),
        }],
        _ => Vec::new(),
    }
}

/// The screens of an app: those of the screenshot job, else the interim pictures.
pub fn screens_or_interim(root: &Path, slug: &str) -> Vec<Screen> {
    let found = screens_of(root, slug);
    if found.is_empty() {
        interim_screens(slug)
    } else {
        found
    }
}

/// The strip of screenshots of an app: the phone first, then the desktop, in one row that
/// scrolls sideways. The scroller takes the focus, so the keyboard can scroll it.
pub fn strip_html(name: &str, slug: &str, screens: &[Screen]) -> String {
    if screens.is_empty() {
        return String::new();
    }
    let mut ordered: Vec<&Screen> = screens.iter().filter(|s| s.platform == "mobile").collect();
    ordered.extend(screens.iter().filter(|s| s.platform != "mobile"));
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
        out.push_str(&format!(
            "<img class=\"shot\" src=\"{}\" alt=\"{}\" width=\"{}\" height=\"{}\" loading=\"lazy\">\n",
            esc(&src),
            esc(if s.alt.is_empty() { name } else { &s.alt }),
            s.width,
            s.height
        ));
    }
    out.push_str("</div>\n");
    out
}

/// The cards of the front page: for each app of `front_app` in the site map, its name, its strip
/// of screenshots and a button to its page.
pub fn front_cards_html(map: &SiteMap, screens: &Path) -> String {
    let mut out = String::new();
    for front in &map.front_apps {
        out.push_str(&format!(
            "<article class=\"feature-card app-card\" aria-label=\"{name}\">\n<h3>{name}</h3>\n{}\
             <a class=\"btn btn-primary\" href=\"/apps/{}\">Open</a>\n</article>\n",
            strip_html(
                &front.name,
                &front.slug,
                &screens_or_interim(screens, &front.slug)
            ),
            front.slug,
            name = esc(&front.name),
        ));
    }
    out
}

// ---- the pages -------------------------------------------------------------------------------

fn downloads_html(version: &str, app: &App) -> String {
    let mut items = String::new();
    for column in columns_of(app) {
        if let Cell::Download { path } = cell(app, column) {
            items.push_str(&format!(
                "<li><a href=\"{}\">{} {}</a></li>\n",
                esc(&asset_url(version, &path)),
                column.heading(),
                column.file_kind()
            ));
        }
    }
    if items.is_empty() {
        String::new()
    } else {
        format!("<ul class=\"app-dl\">\n{items}</ul>\n")
    }
}

fn section(inner: &str) -> String {
    format!(
        "<section class=\"app-section\">\n<div class=\"container\">\n{inner}</div>\n</section>\n"
    )
}

/// `/apps`: every app of the demo list under its group.
pub fn index_html(map: &SiteMap, manifest: &Manifest) -> String {
    let mut body = String::new();
    for group in GROUPS {
        let apps: Vec<&App> = manifest
            .apps
            .iter()
            .filter(|a| group_of(a) == *group)
            .collect();
        if apps.is_empty() {
            continue;
        }
        body.push_str(&format!("<h2>{group}</h2>\n<ul class=\"app-list\">\n"));
        for app in apps {
            body.push_str(&format!(
                "<li><a href=\"/apps/{}\">{}</a> {}</li>\n",
                slug(map, app),
                esc(app.display_name()),
                label_html(app)
            ));
        }
        body.push_str("</ul>\n");
    }
    let main = format!("{}{}", hero_html("Apps", ""), section(&body));
    shell("Apps - Azlin", ACCENT, "workspace-apps", &main)
}

/// `/apps/<slug>`: the app, its builds and its strip of screenshots.
pub fn app_html(map: &SiteMap, app: &App, version: &str, screens: &[Screen]) -> String {
    let slug = slug(map, app);
    let name = app.display_name();
    let downloads = downloads_html(version, app);
    let downloads = if downloads.is_empty() {
        String::new()
    } else {
        format!("<h2>Downloads</h2>\n{downloads}")
    };
    let body = format!(
        "<p>{}</p>\n{}{downloads}<p class=\"app-links\"><a href=\"/apps/{slug}/releases\">Releases</a> \
         <a href=\"/apps/{slug}/docs\">Docs</a></p>\n",
        esc(&app.description),
        strip_html(name, &slug, screens),
    );
    let main = format!("{}{}", hero_html(name, &label_html(app)), section(&body));
    shell(
        &format!("{name} - Azlin"),
        ACCENT,
        &format!("app-{slug}"),
        &main,
    )
}

/// `/apps/<slug>/releases`: the releases of the app. Today that is the demo builds of the current
/// version.
pub fn releases_html(map: &SiteMap, app: &App, version: &str) -> String {
    let slug = slug(map, app);
    let body = format!(
        "<h2>{}</h2>\n{}<p><a href=\"/apps/{slug}\">{}</a></p>\n",
        esc(version),
        downloads_html(version, app),
        esc(app.display_name())
    );
    let main = format!(
        "{}{}",
        hero_html(&format!("{} releases", app.display_name()), ""),
        section(&body)
    );
    shell(
        &format!("{} releases - Azlin", app.display_name()),
        ACCENT,
        &format!("app-{slug}"),
        &main,
    )
}

/// `/apps/<slug>/docs`: the documentation of the app. It holds the README of the app's folder
/// when there is one, and nothing else.
pub fn docs_html(map: &SiteMap, app: &App, readme: Option<&str>) -> String {
    let slug = slug(map, app);
    let readme_html = readme
        .map(|md| comrak::markdown_to_html(md, &comrak::Options::default()))
        .unwrap_or_default();
    let body = format!(
        "<div class=\"app-readme\">\n{readme_html}</div>\n<p><a href=\"/apps/{slug}\">{}</a></p>\n",
        esc(app.display_name())
    );
    let main = format!(
        "{}{}",
        hero_html(&format!("{} documentation", app.display_name()), ""),
        section(&body)
    );
    shell(
        &format!("{} documentation - Azlin", app.display_name()),
        ACCENT,
        &format!("app-{slug}"),
        &main,
    )
}

/// Every page of the apps, as (path of the file under the site root, html). `repo` is the root
/// of the repository, where the READMEs are. `screens` is the folder of the screenshot job.
pub fn pages(version: &str, repo: &Path, screens: &Path) -> Vec<(String, String)> {
    let map = site_map();
    let manifest = Manifest::embedded();
    let mut out = vec![("apps".to_string(), index_html(&map, &manifest))];
    for app in &manifest.apps {
        let slug = slug(&map, app);
        let readme: Option<String> = ["README.md", "readme.md"]
            .iter()
            .map(|n| PathBuf::from(repo).join(&app.dir).join(n))
            .find_map(|p| std::fs::read_to_string(p).ok());
        out.push((
            format!("apps/{slug}"),
            app_html(&map, app, version, &screens_or_interim(screens, &slug)),
        ));
        out.push((
            format!("apps/{slug}/releases"),
            releases_html(&map, app, version),
        ));
        out.push((
            format!("apps/{slug}/docs"),
            docs_html(&map, app, readme.as_deref()),
        ));
    }
    out
}

#[cfg(test)]
#[path = "apps_test.rs"]
mod apps_test;
