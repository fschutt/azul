//! The pages of the tools: AzPageProxy, AzCI, AzCtl and the program of AzDrive for servers.
//!
//! A tool page has the layout of an app page (`docgen::apps`): the title with two sentences and a
//! `Download` button, a box for each system, then Install, Use and Where it fits. The data is
//! `doc/tool_pages.toml`. The pages are not in the sitemap and they carry `noindex`. The page of the
//! product has a button that leads here (`[[page.button]]` in `doc/product_pages.toml`, labelled
//! `Download <name>`). The tools with `menu = true` are also the group "Server tools" of the flyovers,
//! the drawer and the footer, and one line under the title of the page of their product.
//!
//! The boxes show the real files. The address of a file comes from one function,
//! [`downloads::release_asset_url`], so the day the downloads go through another host, one place changes.
//! A system with no published file shows the grey box "Not yet available", the same box as the pages of
//! the apps. The pages promise no date.
//!
//! The server tools, which are the files of the two releases the pages link:
//!
//! | Tool | Release | Files |
//! |---|---|---|
//! | azdrive | `server-tools-<version>` of this repository, listed in `examples/azlin-deliver/server-binaries.json` | `azdrive-x86_64-unknown-linux-musl`, `azdrive-aarch64-unknown-linux-musl` |
//! | AzCtl | `storage-latest` of the public downloads repository of the Storage Server | the files of `Download AzCtl` in `doc/storage_pages/storage_server.toml` |
//! | AzCI, AzPageProxy | none | none yet |

use std::collections::BTreeMap;

use serde_derive::Deserialize;

use super::{
    app_copy,
    apps::{section, tile_html, unavailable_box_html, NOINDEX, OS_FIRST},
    product_page::{shell_with_head, top_html},
    site_map::{ServerTools, SiteMap, ToolLink},
    storage_pages::{downloads, server},
};

/// The tools, compiled into the binary.
static EMBEDDED: &str = include_str!("../../tool_pages.toml");

/// The list of the files of the server tools release: the one the AzWorkspace app pins.
static SERVER_BINARIES: &str = include_str!("../../../examples/azlin-deliver/server-binaries.json");

/// The repository whose release `server-tools-<version>` holds the server tools.
pub static SERVER_TOOLS_REPO: &str = "fschutt/azul";

/// The file of the server tools release that lists the SHA-256 of every file.
pub static SERVER_TOOLS_CHECKSUMS: &str = "server-binaries.json";

/// The most words of the copy of a page, the code blocks left out, and the most words of the summary.
pub const WORDS_MAX: usize = 270;
pub const SUMMARY_WORDS_MAX: usize = 40;

/// Words a page of a tool never uses: it says what exists, and nothing about dates or plans.
static PROMISE_WORDS: [&str; 8] = ["soon", "coming", "planned", "upcoming", "roadmap", "future", "later", "eventually"];

/// A system a tool can be built for. The pages show their boxes in this order.
pub struct Platform {
    pub id: &'static str,
    /// The heading of the box.
    pub heading: &'static str,
    /// The family the script of the page looks for (`linux`, `macos`, `windows`, `android`).
    pub os: &'static str,
}

/// Every system a box can stand for, in the one order of the pages.
pub static PLATFORMS: [Platform; 6] = [
    Platform { id: "linux-x86_64", heading: "Linux x86-64", os: "linux" },
    Platform { id: "linux-arm64", heading: "Linux arm64", os: "linux" },
    Platform { id: "macos-arm64", heading: "macOS Apple Silicon", os: "macos" },
    Platform { id: "macos-x86_64", heading: "macOS Intel", os: "macos" },
    Platform { id: "windows-x86_64", heading: "Windows x86-64", os: "windows" },
    Platform { id: "android-arm64", heading: "Android arm64 APK", os: "android" },
];

/// Where the files of a tool are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    /// No file is published.
    None,
    /// The release `server-tools-<version>` of this repository.
    ServerTools,
    /// The release of the Storage Server, the download `Download AzCtl`.
    Storage,
}

/// One tool, as `doc/tool_pages.toml` has it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    /// The address of the page, for example `/ci/ctl`.
    pub path: String,
    /// The product of the site map whose tab the page lights and whose color it takes.
    pub product: String,
    /// The page of the site map to light instead of the overview of the product.
    #[serde(default)]
    pub lights: Option<String>,
    pub name: String,
    /// Two sentences under the title.
    pub summary: String,
    pub source: Source,
    /// The ids of [`PLATFORMS`] the page shows a box for.
    pub platforms: Vec<String>,
    /// The file of each system that has one, by the id of the system.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// Markdown: how to get the program and put it in place.
    pub install: String,
    /// Markdown: the commands to type, as the program's own help prints them.
    #[serde(rename = "use")]
    pub usage: String,
    /// Markdown: where the tool fits, with a link to the page of its product.
    pub fits: String,
    /// True for a server tool the menus link: the group "Server tools" of the flyovers, the drawer and
    /// the footer, and the line under the title of the page of its product. One tool for each product.
    #[serde(default)]
    pub menu: bool,
}

/// The words the menus use for the group of the server tools.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MenuWords {
    /// The title of the group, in the flyovers, the drawer and the footer.
    pub title: String,
    /// The words before the link under the title of the page of a product.
    pub line: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Content {
    #[serde(default)]
    menu: MenuWords,
    #[serde(default, rename = "tool")]
    tools: Vec<Tool>,
}

/// The data of the tools as the menus read it: no check, because every page asks for it.
/// [`embedded`] holds the checks, and a test runs them.
fn read() -> Content {
    toml::from_str(&crate::live_templates::data("tool_pages.toml", EMBEDDED))
        .unwrap_or_else(|e| panic!("doc/tool_pages.toml is not readable: {e}"))
}

/// The group "Server tools" of the menus, from the tools that have `menu = true`, in the order of the data.
pub fn server_tools() -> ServerTools {
    let content = read();
    ServerTools {
        title: content.menu.title.clone(),
        links: content
            .tools
            .iter()
            .filter(|t| t.menu)
            .map(|t| ToolLink { name: t.name.clone(), href: t.path.clone() })
            .collect(),
    }
}

/// The links of the group as a list inside `<ul>` tags, for the footer and for any band of links.
pub fn links_html(tools: &ServerTools) -> String {
    let items: String = tools
        .links
        .iter()
        .map(|l| format!("<li><a href=\"{}\">{}</a></li>\n", esc(&l.href), esc(&l.name)))
        .collect();
    format!("<ul>\n{items}</ul>")
}

/// The footer line of the server tools: the title and a link for each tool. Empty when no tool has a
/// menu entry.
pub fn footer_html() -> String {
    let tools = server_tools();
    if tools.links.is_empty() {
        return String::new();
    }
    format!(
        "<nav class=\"docs-footer-tools\" aria-label=\"{title}\">\n<span class=\"docs-footer-label\" aria-hidden=\"true\">{title}</span>\n{links}\n</nav>\n",
        title = esc(&tools.title),
        links = links_html(&tools),
    )
}

/// The line under the title of the page of a product that has a server tool: `Server tool: AzCI`,
/// with the name as the link. Empty for a product with no tool in the menus.
pub fn hero_line_html(product: &str) -> String {
    let content = read();
    match content.tools.iter().find(|t| t.menu && t.product == product) {
        Some(tool) => format!(
            "<p class=\"hero-tool\">{}: <a href=\"{}\">{}</a></p>\n",
            esc(&content.menu.line),
            esc(&tool.path),
            esc(&tool.name)
        ),
        None => String::new(),
    }
}

/// The tools of the data file (in live mode, the file of the checkout). A test keeps it valid.
pub fn embedded() -> Vec<Tool> {
    parse(&crate::live_templates::data("tool_pages.toml", EMBEDDED)).unwrap_or_else(|problems| {
        panic!("doc/tool_pages.toml is not valid:\n  {}", problems.join("\n  "))
    })
}

/// Reads and checks the data of the tools against the site map.
pub fn parse(text: &str) -> Result<Vec<Tool>, Vec<String>> {
    let content: Content = toml::from_str(text).map_err(|e| vec![format!("not readable: {e}")])?;
    let mut problems = validate(&content.tools, &super::apps::site_map());
    problems.extend(validate_menu(&content.menu, &content.tools));
    if problems.is_empty() {
        Ok(content.tools)
    } else {
        Err(problems)
    }
}

/// The lines of a text that are not in a fenced code block.
pub fn prose(text: &str) -> String {
    let mut fenced = false;
    let mut out = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The words of a text that are not in a fenced code block.
pub fn words_outside_code(text: &str) -> usize {
    prose(text).split_whitespace().count()
}

/// What can be wrong with the data of the tools.
pub fn validate(tools: &[Tool], map: &SiteMap) -> Vec<String> {
    let mut problems = Vec::new();
    let public = map.public_paths();
    let mut seen: Vec<&str> = Vec::new();
    for tool in tools {
        let what = format!("the tool `{}`", tool.name);
        let path = tool.path.as_str();
        if !path.starts_with('/') || path.starts_with("//") || path.ends_with('/') || path.contains(".html") {
            problems.push(format!("{what}: the path `{path}` must start with `/`, have no `.html` and no `/` at the end"));
        }
        if path.trim_matches('/').split('/').count() < 2 {
            problems.push(format!("{what}: the path `{path}` lies under the page of a product, so it has two parts"));
        }
        if seen.contains(&path) {
            problems.push(format!("{what}: the path `{path}` is used twice"));
        }
        seen.push(path);
        if public.contains(path) {
            problems.push(format!("{what}: `{path}` is a page of the site map, and a tool page is unlisted"));
        }
        if map.product(&tool.product).is_none() {
            problems.push(format!("{what}: the product `{}` is not in the site map", tool.product));
        }
        if let Some(id) = &tool.lights {
            let known = map.products.iter().flat_map(|p| p.pages()).any(|p| &p.id == id);
            if !known && !id.starts_with("app-") {
                problems.push(format!("{what}: `lights` names `{id}`, which is no page of the site map"));
            }
        }
        if tool.name.trim().is_empty() || tool.name.split_whitespace().count() > 4 {
            problems.push(format!("{what}: the name is one to four words"));
        }
        let summary = tool.summary.trim();
        if summary.is_empty()
            || summary.split(". ").count() > 2
            || summary.split_whitespace().count() > SUMMARY_WORDS_MAX
        {
            problems.push(format!("{what}: the summary is one or two sentences of at most {SUMMARY_WORDS_MAX} words"));
        }
        if tool.platforms.is_empty() {
            problems.push(format!("{what}: the page needs at least one system"));
        }
        let mut systems: Vec<&str> = Vec::new();
        for id in &tool.platforms {
            if !PLATFORMS.iter().any(|p| p.id == id) {
                problems.push(format!("{what}: `{id}` is no system of the pages"));
            }
            if systems.contains(&id.as_str()) {
                problems.push(format!("{what}: the system `{id}` is listed twice"));
            }
            systems.push(id);
        }
        for id in tool.files.keys() {
            if !tool.platforms.contains(id) {
                problems.push(format!("{what}: the file of `{id}` has no box, `platforms` does not list it"));
            }
        }
        match (tool.source, tool.files.is_empty()) {
            (Source::None, false) => problems.push(format!("{what}: source `none` has no files")),
            (Source::ServerTools | Source::Storage, true) => {
                problems.push(format!("{what}: a source with a release needs the files it publishes"))
            }
            _ => {}
        }
        let copy = [&tool.summary, &tool.install, &tool.usage, &tool.fits];
        for (part, text) in [("install", &tool.install), ("use", &tool.usage), ("fits", &tool.fits)] {
            if text.trim().is_empty() {
                problems.push(format!("{what}: `{part}` is empty"));
            }
        }
        let words: usize = copy.iter().map(|t| words_outside_code(t)).sum();
        if words > WORDS_MAX {
            problems.push(format!("{what}: the copy has {words} words outside the code, at most {WORDS_MAX}"));
        }
        for text in copy {
            let text = prose(text);
            let lower = text.to_lowercase();
            for word in PROMISE_WORDS {
                if lower.split(|c: char| !c.is_alphanumeric()).any(|w| w == word) {
                    problems.push(format!("{what}: the copy says `{word}`; a page says what exists and promises no date"));
                }
            }
            if text.contains("http") || text.contains("](#") || text.contains("<") {
                problems.push(format!("{what}: the copy links only pages of this site, by their path, and holds no HTML"));
            }
        }
    }
    problems
}

/// What can be wrong with the words and the choice of the tools of the menus. `menu` is read from the
/// same file as the tools.
pub fn validate_menu(menu: &MenuWords, tools: &[Tool]) -> Vec<String> {
    let mut problems = Vec::new();
    let listed: Vec<&Tool> = tools.iter().filter(|t| t.menu).collect();
    if listed.is_empty() {
        return problems;
    }
    for (what, text) in [("title", &menu.title), ("line", &menu.line)] {
        if text.trim().is_empty() || text.split_whitespace().count() > 3 {
            problems.push(format!("[menu] the {what} is one to three words"));
        }
    }
    let mut products: Vec<&str> = Vec::new();
    for tool in listed {
        if products.contains(&tool.product.as_str()) {
            problems.push(format!(
                "the tool `{}`: the product `{}` has another tool in the menus; the line under its title holds one",
                tool.name, tool.product
            ));
        }
        products.push(&tool.product);
    }
    problems
}

/// The address of the page of the tool of `product`, when it has one: the page its main button leads to.
pub fn path_of(product: &str) -> Option<String> {
    embedded().into_iter().find(|t| t.product == product).map(|t| t.path)
}

/// The addresses of the pages of the tools. They are not in the sitemap.
pub fn paths() -> Vec<String> {
    embedded().into_iter().map(|t| t.path).collect()
}

/// A release that holds the files of a tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub repo: String,
    pub tag: String,
    /// The file that lists the SHA-256 of the others.
    pub checksums: String,
    /// The files of the release a page may name.
    pub files: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Binaries {
    binaries: Vec<Binary>,
}

#[derive(Debug, Deserialize)]
struct Binary {
    name: String,
    version: String,
    target: String,
}

/// The release of the server tools, from the list of `server-binaries.json`.
pub fn server_tools_release(list: &str) -> Result<Release, String> {
    let list: Binaries = serde_json::from_str(list).map_err(|e| format!("server-binaries.json: {e}"))?;
    let version = list
        .binaries
        .first()
        .map(|b| b.version.clone())
        .ok_or_else(|| "server-binaries.json lists no file".to_string())?;
    if list.binaries.iter().any(|b| b.version != version) {
        return Err("server-binaries.json lists files of two versions".to_string());
    }
    let mut files: Vec<String> = list.binaries.iter().map(|b| format!("{}-{}", b.name, b.target)).collect();
    files.push(SERVER_TOOLS_CHECKSUMS.to_string());
    Ok(Release {
        repo: SERVER_TOOLS_REPO.to_string(),
        tag: format!("server-tools-{version}"),
        checksums: SERVER_TOOLS_CHECKSUMS.to_string(),
        files,
    })
}

/// The release of the Storage Server, from the data of its page.
pub fn storage_release(content: &server::Content) -> Result<Release, String> {
    let settings = content
        .downloads
        .as_ref()
        .ok_or_else(|| "the Storage Server data has no [downloads] table".to_string())?;
    let azctl = content
        .download
        .iter()
        .find(|d| d.label == "Download AzCtl")
        .ok_or_else(|| "the Storage Server data has no download `Download AzCtl`".to_string())?;
    let mut files: Vec<String> = azctl.files.iter().map(|f| f.file.clone()).collect();
    files.push(settings.checksums.file.clone());
    Ok(Release {
        repo: settings.repo.clone(),
        tag: settings.tag.clone(),
        checksums: settings.checksums.file.clone(),
        files,
    })
}

/// The release a tool takes its files from.
fn release_of(source: Source) -> Result<Option<Release>, String> {
    match source {
        Source::None => Ok(None),
        Source::ServerTools => server_tools_release(SERVER_BINARIES).map(Some),
        Source::Storage => {
            let content = server::Content::parse(&server::content_text())?;
            storage_release(&content).map(Some)
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The box of each system of the tool, in the one order of the pages: a tile with the link of the file
/// for a system that has one, the grey box for one that has none. `release` is where the files are.
fn boxes_html(tool: &Tool, release: Option<&Release>) -> Result<String, String> {
    let mut tiles = String::new();
    for platform in PLATFORMS.iter().filter(|p| tool.platforms.iter().any(|id| id == p.id)) {
        match (tool.files.get(platform.id), release) {
            (Some(file), Some(release)) => {
                if !release.files.contains(file) {
                    return Err(format!(
                        "the tool `{}` names the file `{file}`, and the release {} does not have it",
                        tool.name, release.tag
                    ));
                }
                let href = downloads::release_asset_url(&release.repo, &release.tag, file);
                tiles.push_str(&tile_html(platform.os, &href, platform.heading, file));
            }
            _ => tiles.push_str(&unavailable_box_html(platform.heading)),
        }
    }
    Ok(format!("<div class=\"docs-card-grid\">\n{tiles}</div>\n{OS_FIRST}"))
}

/// The line under the boxes that links the file with the SHA-256 of every file. A tool with no file has none.
fn checksums_html(release: Option<&Release>) -> String {
    match release {
        Some(release) => format!(
            "<p class=\"app-copy\">SHA-256 of every file: <a href=\"{}\">{}</a></p>\n",
            esc(&downloads::release_asset_url(&release.repo, &release.tag, &release.checksums)),
            esc(&release.checksums)
        ),
        None => String::new(),
    }
}

fn markdown(text: &str) -> String {
    let lines: Vec<String> = text.trim().lines().map(str::to_string).collect();
    app_copy::markdown_html(&lines)
}

/// The page of one tool.
pub fn page_html(map: &SiteMap, tool: &Tool, release: Option<&Release>) -> Result<String, String> {
    let product = map
        .product(&tool.product)
        .ok_or_else(|| format!("the tool `{}` names the product `{}`, which the site map does not have", tool.name, tool.product))?;
    let lights = match &tool.lights {
        Some(id) => id.clone(),
        None => product
            .home()
            .map(|p| p.id.clone())
            .ok_or_else(|| format!("the product `{}` has no public page", product.id))?,
    };
    let button = "<p class=\"app-actions\"><a class=\"btn btn-primary app-main\" href=\"#downloads\">Download</a></p>\n";
    let top = top_html(&tool.name, Some(tool.summary.as_str()), button, "");
    let body = format!(
        "<h2 id=\"downloads\">Downloads</h2>\n{}{}<div class=\"app-copy\">\n<h2>Install</h2>\n{}<h2>Use</h2>\n{}<h2>Where it fits</h2>\n{}</div>\n",
        boxes_html(tool, release)?,
        checksums_html(release),
        markdown(&tool.install),
        markdown(&tool.usage),
        markdown(&tool.fits),
    );
    Ok(shell_with_head(
        &format!("{} - Azlin", tool.name),
        &product.accent,
        &lights,
        &format!("{top}{}", section(&body)),
        NOINDEX,
    ))
}

/// Every tool page, as (path of the file under the site root, html).
pub fn pages(map: &SiteMap) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for tool in embedded() {
        let release = release_of(tool.source)?;
        out.push((tool.path.trim_matches('/').to_string(), page_html(map, &tool, release.as_ref())?));
    }
    Ok(out)
}

#[cfg(test)]
#[path = "tool_pages_test.rs"]
mod tool_pages_test;
