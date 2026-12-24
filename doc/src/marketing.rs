//! The pages of the root marketing site: the home page, the pages of the products, the apps and
//! the forward of the old addresses.
//!
//! `azul-doc deploy` writes them as one step of the build, and `azul-doc marketing` writes just
//! these into a finished site. Both call [`write_site`], so the pages are the same.
//!
//! The command is for the words of the site. It reads the files of the checkout it is started in
//! (the templates, the data files of the products, the copy in `api.json`) and not the copies
//! compiled into the binary, so a binary built from an older commit shows the words of the
//! checkout. What it does not do is told on its last lines, see [`NOT_DONE`].

use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use crate::{api, dllgen, docgen, l10n, live_templates, settings};

/// What the local run leaves to the full site build. The command prints it after every run.
pub const NOT_DONE: &[&str] = &[
    "the pages under /ui (the nav strip and the footer of every page, the guide, the blog, the release notes)",
    "sitemap.xml, robots.txt and the search index",
    "the screenshots of the apps, unless doc/target/site-screens is there",
    "everything that is code and not words: a change in a .rs file needs a new azul-doc and the full run",
    "the codegen (the API pages, the widget pages)",
];

/// The options of `azul-doc marketing`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// The finished site the pages are written into. Default: `doc/target/deploy`, where
    /// `azul-doc deploy` writes it.
    pub site: Option<PathBuf>,
    /// The checkout whose files are read. Default: the checkout the tool finds from where it is
    /// started (or the folder of `AZUL_ROOT`).
    pub checkout: Option<PathBuf>,
    /// Also write the pages of the documentation under /ui that need no build of the library (the landing, the guide, the
    /// reference of the API, the releases index, the donation page), to check their words with `azul-doc l10n audit`.
    pub with_docs: bool,
}

const USAGE: &str =
    "usage: azul-doc marketing [--site <folder of a finished site>] [--checkout <azul checkout>] [--with-docs]";

/// Reads the arguments after `marketing`.
pub fn parse_args(args: &[&str]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        if *flag == "--with-docs" {
            options.with_docs = true;
            continue;
        }
        let slot = match *flag {
            "--site" => &mut options.site,
            "--checkout" => &mut options.checkout,
            other => return Err(format!("unknown argument `{other}`; {USAGE}")),
        };
        let value = rest
            .next()
            .ok_or_else(|| format!("`{flag}` needs a folder; {USAGE}"))?;
        if slot.is_some() {
            return Err(format!("`{flag}` is given twice; {USAGE}"));
        }
        *slot = Some(PathBuf::from(value));
    }
    Ok(options)
}

/// Writes the page `name` under `dir` (both addresses, see `docgen::write_page_clean_url`) and
/// adds the two files to `written`.
fn write_page(dir: &Path, name: &str, html: &str, written: &mut Vec<PathBuf>) -> anyhow::Result<()> {
    docgen::write_page_clean_url(dir, name, html)?;
    written.push(dir.join(format!("{name}.html")));
    written.push(dir.join(name).join("index.html"));
    Ok(())
}

/// A folder the reader named on the command line. A relative one is relative to the folder the
/// command was started in (`start`), and not to `doc/`, where the tool works.
pub fn resolve(path: &Path, start: Option<&Path>) -> PathBuf {
    match start {
        Some(start) if path.is_relative() => start.join(path),
        _ => path.to_path_buf(),
    }
}

/// `azul-doc marketing`: writes the marketing pages into a finished site from the files of the
/// checkout, sizes their pictures and says what it left to the full build. `start` is the folder
/// the command was started in.
pub fn run(
    options: &Options,
    found_root: &Path,
    start: Option<&Path>,
    settings: &settings::ToolSettings,
) -> anyhow::Result<()> {
    let started = Instant::now();
    let project_root = match &options.checkout {
        Some(checkout) => resolve(checkout, start),
        None => found_root.to_path_buf(),
    };
    let doc_dir = project_root.join("doc");
    anyhow::ensure!(
        project_root.join("api.json").is_file() && doc_dir.is_dir(),
        "{} is not an azul checkout (no api.json and doc/)",
        project_root.display()
    );
    // The files are looked up from `doc/`, see live_templates.
    std::env::set_current_dir(&doc_dir)?;
    live_templates::enable();
    let site = match &options.site {
        Some(site) => resolve(site, start),
        None => doc_dir.join("target").join("deploy"),
    };
    fs::create_dir_all(&site)?;
    let site = site.canonicalize()?;
    let api_data = crate::load_api_json(&project_root.join("api.json"))?;
    let pages = write_site(&project_root, &site, &api_data, settings)?;
    if options.with_docs {
        let written = write_docs_pages(&site, &api_data, settings)?;
        println!("[marketing] {written} page(s) of the documentation written under /ui (--with-docs)");
    }
    // The keys of the generators become English text and the elements get their markers.
    for line in l10n::pass::run(&site, &project_root, false)?.lines {
        println!("[marketing] {line}");
    }
    // The description, the address and the card of each page (docgen/page_meta.rs).
    let about = docgen::page_meta::run(&site, &doc_dir, settings)?;
    println!("[marketing] {} pages say what they are, {} cards drawn", about.pages, about.cards);
    // The pictures of the pages come from the finished site. A site without them leaves the
    // sizes out and says so; the full build has them.
    let pictures = docgen::img_dims::annotate_pages(&site, &pages)?;
    println!(
        "[marketing] {} pages written into {} in {:.2} s, from the files of {}",
        pages.len() / 2,
        site.display(),
        started.elapsed().as_secs_f64(),
        project_root.display()
    );
    if !pictures.problems.is_empty() {
        println!(
            "[marketing] {} picture(s) have no size here, their files are not in {}: copy a finished site (the artifact of a run) there first",
            pictures.problems.len(),
            site.display()
        );
        for problem in pictures.problems.iter().take(5) {
            println!("  {problem}");
        }
    }
    println!("[marketing] not done here, needs the full run:");
    for line in NOT_DONE {
        println!("  - {line}");
    }
    Ok(())
}

/// Writes generated files under `output_dir`: a page (`.html`) with its clean twin and without links to missing pages, any other
/// file as it is. Gives how many pages were written.
fn write_generated(output_dir: &Path, files: impl IntoIterator<Item = (String, String)>) -> anyhow::Result<usize> {
    let mut count = 0;
    for (path, html) in files {
        if path.ends_with(".html") {
            crate::write_page_with_clean_twin(output_dir, &path, &crate::strip_html_links(&html))?;
            count += 1;
        } else {
            let target = output_dir.join(&path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(target, html)?;
        }
    }
    Ok(count)
}

/// The pages of the documentation under `/ui` that the build writes without the library: the landing, the guide, the reference of the
/// API, the widgets page, the releases index and the donation page. The pages of the releases need the build of the library and
/// are left to the full run. Gives how many pages were written.
fn write_docs_pages(site: &Path, api_data: &api::ApiData, settings: &settings::ToolSettings) -> anyhow::Result<usize> {
    let output_dir = site.join("ui");
    let image_path = output_dir.join("images");
    fs::create_dir_all(&image_path)?;
    let image_url = format!("{}/images", docgen::UI_PATH);
    let generated = docgen::generate_docs(api_data, &image_path, &image_url, true, "https://azul.rs")?;
    let mut count = write_generated(&output_dir, generated)?;
    // the widgets page: drawn with the real widgets, so a machine that cannot draw them leaves it out and says so
    match docgen::widgets::build(api_data, settings) {
        Ok(widgets) => {
            count += write_generated(&output_dir, widgets.docs)?;
            for (path, bytes) in widgets.images {
                let target = output_dir.join(path);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(target, bytes)?;
            }
        }
        Err(why) => println!("[marketing] the widgets page is left out: {why}"),
    }
    let versions = api_data.get_sorted_versions();
    let index = crate::strip_html_links(&dllgen::deploy::generate_releases_index(&versions));
    crate::write_page_with_clean_twin(&output_dir, "releases.html", &index)?;
    count += 1;
    let funding = include_str!("../../.github/FUNDING.yml");
    if let Ok(donation) = docgen::donate::generate_donation_page(funding) {
        crate::write_page_with_clean_twin(&output_dir, "donate.html", &crate::strip_html_links(&donation))?;
        count += 1;
    }
    Ok(count)
}

/// Writes the pages of the root marketing site into `root_dir` and gives the files it wrote.
/// The files of the site that are only copied (the stylesheet, the scripts, the logo) are
/// copied too.
pub fn write_site(
    project_root: &Path,
    root_dir: &Path,
    api_data: &api::ApiData,
    settings: &settings::ToolSettings,
) -> anyhow::Result<Vec<PathBuf>> {
    let mut written: Vec<PathBuf> = Vec::new();
    let templates_dir = project_root.join("doc").join("templates");
    // The source marks the dark colours once. The file that goes out has them under both dark selectors.
    fs::write(
        root_dir.join("flora.css"),
        crate::css_palette::expanded(&fs::read_to_string(templates_dir.join("flora.css"))?),
    )?;
    // The behavior of the navigation (flyovers, drawer, beta banner). Every
    // page loads it from the root, see docgen::azlin_nav.
    fs::copy(
        templates_dir.join("site-nav.js"),
        root_dir.join("site-nav.js"),
    )?;
    // The row that shows the pictures of a page large (docgen/pictures.rs).
    for name in ["gallery.js", "gallery.css"] {
        fs::copy(templates_dir.join(name), root_dir.join(name))?;
    }
    // The sign-up of the beta banner. Its files come from another
    // change. A page that has a banner links them, and they are copied
    // here when they exist.
    for name in ["notify.js", "notify.css"] {
        let src = templates_dir.join(name);
        if src.exists() {
            fs::copy(src, root_dir.join(name))?;
        }
    }
    // Brand logo for the marketing nav (same asset the /ui docs use).
    fs::copy(templates_dir.join("logo.svg"), root_dir.join("logo.svg"))?;
    // The icon of each product: the orb in its color, as an SVG and as two PNG files. The blog has its own orb.
    for (path, bytes) in docgen::favicon::files(&docgen::apps::site_map()).map_err(anyhow::Error::msg)? {
        let dest = root_dir.join(path.trim_start_matches('/'));
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(dest, bytes)?;
    }
    // Browsers ask for /favicon.ico whenever a page carries no icon link (the marketing landing, /os, /ws, every 404
    // page): the orb of the logo in its socket, drawn by `favicon::ico`. The docs under /ui write their own copy.
    fs::write(root_dir.join("favicon.ico"), docgen::favicon::ico().map_err(anyhow::Error::msg)?)?;
    // Animated foam decoration for the landing hero (copied from the
    // erp-site design; that repo ships no hero video, so only the SVG).
    fs::copy(templates_dir.join("foam.svg"), root_dir.join("foam.svg"))?;
    // The hero of the front page is a picture of the run of the screenshots (docgen/hero_devices.rs), no file of the templates.
    // Landing-only stylesheet for the /ui docs index (debug mode links
    // it externally; production inlines it — see get_landing_head_tags).
    fs::copy(
        templates_dir.join("ui-landing.css"),
        root_dir.join("ui-landing.css"),
    )?;
    // The "Get notified" form: its script, its styles and /notify.html,
    // the page for visitors whose browser runs no script.
    docgen::notify::write_site_files(root_dir)?;
    // Shared docs shell stylesheet (api/guide/releases/donate/blog).
    // Debug mode links it externally; production inlines it (see
    // get_docs_head_tags).
    fs::copy(
        templates_dir.join("azul-docs.css"),
        root_dir.join("azul-docs.css"),
    )?;
    // The nav strip is generated, not copied: hand-written copies in
    // each template is how /os kept an old label after the others
    // were renamed. The pages of the site are listed in
    // doc/site_map.toml and every page fills its <!-- NAV --> marker
    // through docgen::azlin_nav.
    let site_map = docgen::site_map::SiteMap::embedded();
    let latest = api_data.get_latest_version_str().unwrap_or("0.0.0").to_string();
    // The text of the apps and the date of the release, from api.json.
    let no_copy = indexmap::IndexMap::new();
    // The web version of an app is linked when its host answers (doc/site_hosts.toml).
    let app_copy = docgen::site_hosts::SiteHosts::embedded()
        .map_err(anyhow::Error::msg)?
        .shown(api_data.get_version(&latest).map(|v| &v.apps).unwrap_or(&no_copy));
    let app_copy = &app_copy;
    let latest_date = api_data
        .get_version(&latest)
        .map(|v| v.date.clone())
        .unwrap_or_default();
    let apps_map = docgen::apps::site_map();
    let screens = project_root.join("doc").join("target").join("site-screens");
    // The hero links to the Workspace app product page and its web version. The section under it shows what
    // the page says (`suite_front_html`).
    let hero_actions = match apps_map.suite_app() {
        Some(suite) => {
            let web = app_copy
                .get(&suite.package)
                .and_then(|c| c.web.as_deref())
                .map(|href| docgen::app_copy::web_link_html(&suite.name, href))
                .unwrap_or_default();
            format!(
                "<a href=\"/apps/{}\" class=\"btn btn-primary btn-hero-primary\">{}</a>{web}",
                suite.slug,
                l10n::en("apps-download")
            )
        }
        None => String::from("<a href=\"#notify\" class=\"btn btn-primary btn-hero-primary\">Get notified</a>"),
    };
    let page = l10n::fill(&fs::read_to_string(templates_dir.join("azlin-index.template.html"))?)
        .replace("<!-- HERO_ACTIONS -->", &hero_actions)
        .replace(docgen::story::MARKER, &docgen::story::section_html(&apps_map, "workspace"))
        .replace(
            "<!-- APP_CARDS -->",
            &docgen::apps::front_cards_html(
                &apps_map,
                &screens,
                &latest,
                &|package: &str| {
                    let slug = apps_map
                        .front_apps
                        .iter()
                        .find(|f| f.package == package)
                        .map_or("", |f| f.slug.as_str());
                    docgen::app_copy::card_html(app_copy.get(package), slug)
                },
                &|package: &str| app_copy.get(package).and_then(|c| c.web.clone()),
            ),
        )
        .replace(
            "<!-- SUITE_SECTION -->",
            &docgen::apps::suite_front_html(
                &apps_map,
                &dllgen::demo_apps::Manifest::embedded(),
                &screens,
                apps_map.suite_app().and_then(|suite| app_copy.get(&suite.package)),
            ),
        )
        .replace("    <!-- HEAD -->\n", "")
        .replace("<!-- FAVICON -->", &docgen::favicon::links_or("workspace", &docgen::default_icon_links("", '"', "    ")))
        .replace("<!-- THEME-BOOT -->", docgen::get_theme_boot_script())
        .replace("<!-- NAV -->", &docgen::azlin_nav("workspace"))
        .replace("<!-- FOOTER -->", &docgen::azlin_footer());
    fs::write(root_dir.join("index.html"), page)?;
    written.push(root_dir.join("index.html"));
    // The pages of the products that are not shipped, written from
    // doc/product_pages.toml.
    // The Sync SDK and Storage Server pages are fed from their own data:
    // the use cases with examples in every language of the language bar, and the
    // features of AzCtl with their pictures (docgen::storage_pages).
    let installation = api_data
        .get_latest_version_str()
        .and_then(|v| api_data.get_version(v))
        .map(|v| &v.installation)
        .ok_or_else(|| anyhow::anyhow!("api.json lists no version"))?;
    // The hero pictures of this build. A build without the screenshot job has none, and then the blocks of the pages leave their hero
    // pictures out, as the top bands do (the fill pass of `azul-doc deploy`).
    let hero_list = docgen::hero_devices::load_for_pages(project_root, settings.require_site_screens)?;
    let product_pages = docgen::storage_pages::extend(
        docgen::product_page::pages_for(&site_map, Some(&hero_list)),
        &site_map,
        installation,
    )
    .map_err(anyhow::Error::msg)?;
    for (path, html) in product_pages {
        write_page(root_dir, &path, &html, &mut written)?;
    }
    // The pages of the tools (Page Proxy, Azlin CI, Azlin Control, the program of AzDrive for servers): the
    // layout of an app page, unlisted, found by the button of their product only.
    for (path, html) in docgen::tool_pages::pages(&docgen::apps::site_map()).map_err(anyhow::Error::msg)? {
        write_page(root_dir, &path, &html, &mut written)?;
    }
    // The docs of the tools: the commands of Azlin CI (/ci/docs), what Page Proxy does beyond its
    // download (/pages/proxy/docs) and the screens of AzWorkspace (/workspace/docs).
    for (path, html) in docgen::tool_docs::pages(&docgen::apps::site_map()).map_err(anyhow::Error::msg)? {
        write_page(root_dir, &path, &html, &mut written)?;
    }
    // The sub-pages of the docs: one Markdown file for each feature (doc/docs_pages/<family>/<slug>.md), written below the
    // entry page of its family.
    // The imprint comes from the environment, or it is the placeholders of the checkout, and the build says so.
    let imprint = docgen::imprint::load(project_root, settings.imprint_toml.as_deref()).map_err(anyhow::Error::msg)?;
    if let Some(warning) = imprint.warning() {
        eprintln!("{warning}");
    }
    for (path, html) in docgen::docs_pages::pages(project_root, &docgen::apps::site_map(), &imprint).map_err(anyhow::Error::msg)? {
        write_page(root_dir, &path, &html, &mut written)?;
    }
    // The blog: a page of the root that belongs to no product (`blog` in site_map.toml), and a stub for each
    // post at the address it had below /ui. The index at /ui/blog is a redirect of the site map.
    for (path, html) in docgen::blog::pages() {
        write_page(root_dir, &path, &html, &mut written)?;
    }
    let feed = root_dir.join(docgen::blog::FEED_PATH.trim_start_matches('/'));
    fs::write(feed, docgen::blog::feed_xml())?;
    for (from, to) in docgen::blog::legacy_redirects() {
        write_page(
            root_dir,
            from.trim_matches('/'),
            &dllgen::deploy::redirect_stub_html(&to),
            &mut written,
        )?;
    }
    docgen::storage_pages::write_assets(project_root, root_dir)?;
    docgen::product_page::write_assets(project_root, root_dir)?;
    // The flow diagrams of the docs pages (doc/*/flow/*.svg at /docs-flow/<group>/).
    docgen::docs_flow::write_assets(project_root, root_dir)?;
    // The apps of the demo list: /apps and a page, a releases page and a
    // docs page for each app. The screenshots come from the screenshot
    // job (doc/target/site-screens), and the pages leave the strip out
    // when it has not run.
    for (path, html) in docgen::apps::pages(
        &latest,
        &latest_date,
        project_root,
        &project_root.join("doc").join("target").join("site-screens"),
        app_copy,
    ) {
        write_page(root_dir, &path, &html, &mut written)?;
    }
    // The pictures of the apps. CI takes them from the real apps and unpacks them
    // into doc/target/site-screens. They are copied to /apps/<slug>/. A local build
    // has none and the pages leave the pictures out. CI sets the switch of the tool's
    // settings (`require_site_screens`), and then a missing or unfit folder fails the build.
    docgen::site_screens::publish(project_root, root_dir, settings.require_site_screens)?;
    // The hero pictures of the products ride in the same artifact (doc/target/site-screens/heroes). They are copied to /heroes/.
    docgen::hero_devices::publish(project_root, root_dir, settings.require_site_screens)?;
    // Properly sized fallback placeholders for scenes that have no screenshot yet.
    for (path, svg) in docgen::apps::placeholder_files() {
        let dest = root_dir.join(path);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(dest, svg)?;
    }
    // The old address /ws forwards to its new home.
    for redirect in &site_map.redirects {
        write_page(
            root_dir,
            redirect.from.trim_matches('/'),
            &dllgen::deploy::redirect_stub_html(&redirect.to),
            &mut written,
        )?;
    }
    // The releases whose files the pages link (the Storage Server, the tools, the demos of the release `latest`), and the pages that
    // link them: the deploy marks the files that are not published (docgen::release_downloads).
    docgen::release_downloads::write(root_dir, &written, &latest)?;
    println!("  [OK] Generated root marketing landing, product pages, redirects + flora.css");
    Ok(written)
}

#[cfg(test)]
#[path = "marketing_test.rs"]
mod marketing_test;
