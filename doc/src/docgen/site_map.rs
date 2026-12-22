//! The site map: the products of the site, their groups and their pages.
//!
//! `doc/site_map.toml` is the one list. The navigation, the footer, `sitemap.xml` and the site
//! search read it. A page is added in one place and shows up in all of them.
//!
//! A page marked `planned` is listed in the file but is not public. It stays out of the
//! navigation, the sitemap and the search. [`SiteMap::verify_tree`] runs on the finished build
//! and fails when the file of a public page is missing or when a planned page already exists.
//! That keeps the flag honest: whoever adds a page removes the flag in the same commit.
//!
//! The entry of an app in a group can say `linked = false`. The menus still name the app, as plain text.
//! The sitemap, the search and the lists of public paths leave it out, and [`SiteMap::verify_tree`] does not
//! ask for its file. The pages of the app are written by `apps.rs`.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use serde_derive::Deserialize;

use super::SITE_ROOT;
use crate::docgen::example_block::esc;

/// The site map, compiled into the binary.
static EMBEDDED: &str = include_str!("../../site_map.toml");

/// The color sets flora.css defines as `--site-accent-<name>`.
pub static ACCENTS: &[&str] = &["blue", "green", "pink", "red", "violet", "black"];

/// The longest short label of a tab, in characters.
pub const SHORT_MAX: usize = 10;

/// Where a product stands.
pub static STATUSES: &[&str] = &["available", "beta", "planned"];

/// The whole site map.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteMap {
    /// The products, in the order of the navigation.
    #[serde(default, rename = "product")]
    pub products: Vec<Product>,
    /// Old addresses that forward to a page.
    #[serde(default, rename = "redirect")]
    pub redirects: Vec<Redirect>,
    /// The apps the front page shows a card for.
    #[serde(default, rename = "front_app")]
    pub front_apps: Vec<FrontApp>,
    /// The groups of apps in the flyover of the Workspace, in order. An app of the demo list that
    /// is in none of them is a hidden demo: its pages are written and found by address only.
    #[serde(default, rename = "app_group")]
    pub app_groups: Vec<AppGroup>,
    /// The hidden demos whose pages have a name and an address of their own. Nothing links them.
    #[serde(default, rename = "hidden_app")]
    pub hidden_apps: Vec<HiddenApp>,
}

/// A hidden demo that keeps the name and the address its pages had when the site showed it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HiddenApp {
    pub package: String,
    pub name: String,
    pub slug: String,
}

/// A group of apps in the flyover of the Workspace, the drawer and the list of apps.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppGroup {
    pub title: String,
    /// The motif of the band on the pages of the apps of this group: one of [`APP_MOTIFS`]. A group without
    /// one has the horns, as an app that is in no group has.
    #[serde(default)]
    pub tile: Option<String>,
    #[serde(default, rename = "app")]
    pub apps: Vec<GroupApp>,
}

/// The hand-drawn motifs of the bands of the app pages (`doc/templates/patterns/<name>.svg`).
pub static APP_MOTIFS: &[&str] = &["flame", "wreath", "vine", "horns"];

/// An app in a group: its package in the demo list and the name the menu shows.
///
/// `linked = false` is the one switch that takes an app off the links of the site. Its name stays in the
/// menu, the drawer and the list of apps as plain text. No page links its address, and it is not in the
/// sitemap or the search. Its pages are still written, with `noindex` and without links of their own, so
/// an address typed by hand keeps working. Delete the line to link the app again.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupApp {
    pub package: String,
    pub name: String,
    #[serde(default = "crate::docgen::serde_defaults::yes")]
    pub linked: bool,
    /// The address of the app under `/apps`, when it is not the package name without the `Az` in lower case.
    #[serde(default)]
    pub slug: Option<String>,
}

/// An app with a card on the front page: its name there, its package in the demo list and the
/// slug of its page under `/apps`.
///
/// The app that holds the suite together is one entry with `suite = true`. It has no card: it has a
/// section of its own on the front page above the cards, the entry Workspace in the group Suite and its place first
/// in the list of apps. Its name, address, words, picture and downloads all follow this entry.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrontApp {
    pub name: String,
    pub package: String,
    pub slug: String,
    /// The app of the suite: a section instead of a card.
    #[serde(default)]
    pub suite: bool,
    /// The web version of the app, an `https://` address. Without it the section has no web link.
    #[serde(default)]
    pub web: Option<String>,
}

/// An old address. The build writes a small page there that forwards to `to`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Redirect {
    pub from: String,
    pub to: String,
}

/// One product: a tab of the navigation.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Product {
    pub id: String,
    pub name: String,
    /// The label of the tab when the strip is too narrow for `name`: one word of at most
    /// [`SHORT_MAX`] characters. The tab shows it, and its accessible name stays `name`.
    pub short: String,
    /// The color set of the product, one of [`ACCENTS`].
    pub accent: String,
    /// One of [`STATUSES`].
    pub status: String,
    /// Shows the beta banner on every page of the product.
    pub beta: bool,
    #[serde(default, rename = "group")]
    pub groups: Vec<Group>,
}

/// A group of pages in the flyover.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub title: String,
    #[serde(default, rename = "page")]
    pub pages: Vec<Page>,
}

/// One page of a product.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    /// The name a page gives to [`super::AzlinPage::active_nav`]. Unique on the whole site.
    pub id: String,
    pub title: String,
    /// A site path such as `/ui/guide`, or an `https://` address when `external` is set.
    pub href: String,
    #[serde(default)]
    pub external: bool,
    #[serde(default)]
    pub planned: bool,
    /// The page carries `noindex`: it is in the menus and the search, and it is not in `sitemap.xml`.
    #[serde(default)]
    pub noindex: bool,
    /// The page is listed in the menu of this product and belongs to no product. It lights no tab, has no
    /// beta banner and no icon of a product, and its initial keeps the red. The blog is one.
    #[serde(default)]
    pub standalone: bool,
    /// False for the entry of an app whose group entry says `linked = false`: the menus show the title as
    /// plain text, and no list of pages names the address. The file does not set it. `with_apps` does.
    #[serde(skip_deserializing, default = "crate::docgen::serde_defaults::yes")]
    pub linked: bool,
}

impl Page {
    /// The href without its `#fragment`.
    pub fn path(&self) -> &str {
        self.href.split('#').next().unwrap_or(&self.href)
    }

    /// The `#fragment` of the href, without the `#`.
    pub fn fragment(&self) -> Option<&str> {
        self.href.split_once('#').map(|(_, f)| f)
    }

    /// True when the page is shown on the site.
    pub fn is_public(&self) -> bool {
        !self.planned
    }
}

impl Product {
    /// The groups that hold at least one public page, with only those pages.
    pub fn public_groups(&self) -> Vec<(&Group, Vec<&Page>)> {
        self.groups
            .iter()
            .filter_map(|g| {
                let pages: Vec<&Page> = g.pages.iter().filter(|p| p.is_public()).collect();
                (!pages.is_empty()).then_some((g, pages))
            })
            .collect()
    }

    /// The overview of the product: its first public page. The tab links here.
    pub fn home(&self) -> Option<&Page> {
        self.groups
            .iter()
            .flat_map(|g| g.pages.iter())
            .find(|p| p.is_public())
    }

    /// True when the product has a public page, so that its tab can be shown.
    pub fn is_public(&self) -> bool {
        self.home().is_some()
    }

    /// Every page of the product, planned ones too.
    pub fn pages(&self) -> impl Iterator<Item = &Page> {
        self.groups.iter().flat_map(|g| g.pages.iter())
    }
}

impl SiteMap {
    /// The map compiled into the binary (in live mode, the file of the
    /// checkout). A test keeps it valid.
    pub fn embedded() -> SiteMap {
        crate::live_templates::load_data("site_map.toml", EMBEDDED, SiteMap::parse)
    }

    /// Reads and checks a map. Every problem is reported, not only the first.
    pub fn parse(text: &str) -> Result<SiteMap, Vec<String>> {
        crate::live_templates::parse_checked(text, SiteMap::validate, |map| map)
    }

    /// Everything that can be wrong with the map without looking at the built site.
    pub fn validate(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let mut ids: BTreeSet<&str> = BTreeSet::new();
        let mut product_ids: BTreeSet<&str> = BTreeSet::new();
        let mut shorts: BTreeSet<&str> = BTreeSet::new();
        for product in &self.products {
            let what = format!("product `{}`", product.id);
            if !product_ids.insert(&product.id) {
                problems.push(format!("{what} is listed twice"));
            }
            if product.name.trim().is_empty() {
                problems.push(format!("{what} needs a name"));
            }
            if product.short.trim().is_empty() {
                problems.push(format!("{what} needs a short label for its tab"));
            } else if product.short.split_whitespace().count() != 1
                || product.short != product.short.trim()
            {
                problems.push(format!(
                    "{what} has the short label `{}`; it is one word",
                    product.short
                ));
            } else if product.short.chars().count() > SHORT_MAX {
                problems.push(format!(
                    "{what} has the short label `{}`; it has at most {SHORT_MAX} characters",
                    product.short
                ));
            }
            if !product.short.trim().is_empty() && !shorts.insert(&product.short) {
                problems.push(format!(
                    "{what} has the short label `{}`, which another product has",
                    product.short
                ));
            }
            if !ACCENTS.contains(&product.accent.as_str()) {
                problems.push(format!(
                    "{what} has the accent `{}`; flora.css defines {ACCENTS:?}",
                    product.accent
                ));
            }
            if !STATUSES.contains(&product.status.as_str()) {
                problems.push(format!(
                    "{what} has the status `{}`; use one of {STATUSES:?}",
                    product.status
                ));
            }
            if product.status == "available" && product.beta {
                problems.push(format!(
                    "{what} is available, so it must not carry the beta banner"
                ));
            }
            if product.status != "available" && !product.beta {
                problems.push(format!(
                    "{what} is not available yet, so it must carry the beta banner"
                ));
            }
            if product.pages().next().is_none() {
                problems.push(format!("{what} has no pages"));
            }
            if product.home().is_some_and(|home| home.standalone) {
                problems.push(format!("{what}: its first page is the overview that its tab links to, so it is not standalone"));
            }
            for page in product.pages() {
                if !ids.insert(&page.id) {
                    problems.push(format!("page id `{}` is used twice", page.id));
                }
                check_page(
                    &mut problems,
                    &what,
                    PageText {
                        id: &page.id,
                        title: &page.title,
                        href: &page.href,
                        external: page.external,
                    },
                );
            }
        }
        let mut group_titles: BTreeSet<&str> = BTreeSet::new();
        let mut group_packages: BTreeSet<&str> = BTreeSet::new();
        let mut group_names: BTreeSet<&str> = BTreeSet::new();
        for group in &self.app_groups {
            if let Some(tile) = group.tile.as_deref().filter(|t| !APP_MOTIFS.contains(t)) {
                problems.push(format!(
                    "the app group `{}` has the tile `{tile}`; it is one of {}",
                    group.title,
                    APP_MOTIFS.join(", ")
                ));
            }
            if group.title.trim().is_empty() {
                problems.push("an app group needs a title".to_string());
            }
            if !group_titles.insert(&group.title) {
                problems.push(format!("the app group `{}` is listed twice", group.title));
            }
            if group.apps.is_empty() {
                problems.push(format!("the app group `{}` has no apps", group.title));
            }
            for app in &group.apps {
                if !group_packages.insert(&app.package) {
                    problems.push(format!("the app `{}` is in two groups, or twice in one", app.package));
                }
                if app.name.trim().is_empty() || !group_names.insert(&app.name) {
                    problems.push(format!(
                        "the app `{}` needs a name that no other app has: `{}`",
                        app.package, app.name
                    ));
                }
            }
        }
        if self.front_apps.iter().filter(|f| f.suite).count() > 1 {
            problems.push("only one front app is the app of the suite".to_string());
        }
        for app in &self.front_apps {
            let slug_ok = !app.slug.is_empty()
                && app
                    .slug
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if !slug_ok {
                problems.push(format!(
                    "the slug of the front app `{}`, `{}`, is lowercase words with hyphens",
                    app.name, app.slug
                ));
            }
            if app.slug.starts_with("az") {
                problems.push(format!(
                    "the slug of the front app `{}`, `{}`, has no `az` prefix: `/apps/docs`, not `/apps/azdocs`",
                    app.name, app.slug
                ));
            }
            if let Some(web) = &app.web {
                if !web.starts_with("https://") {
                    problems.push(format!(
                        "the web version of the front app `{}` is an https:// address",
                        app.name
                    ));
                } else if *web != format!("https://{}.azlin.io", app.slug) {
                    problems.push(format!(
                        "the web version of the front app `{}` is `https://{}.azlin.io`, not `{web}`",
                        app.name, app.slug
                    ));
                }
            }
        }
        let mut paths: BTreeSet<String> = BTreeSet::new();
        for product in &self.products {
            paths.extend(product.pages().filter(|p| !p.external).map(|p| p.path().to_string()));
        }
        // the pages of the apps are added to the map when the site is built: their addresses are targets of a redirect too,
        // and so are the two pages below each of them
        let listed = self.app_groups.iter().flat_map(|g| g.apps.iter()).map(|a| (&a.package, &a.name, a.slug.as_ref()));
        let hidden = self.hidden_apps.iter().map(|a| (&a.package, &a.name, Some(&a.slug)));
        for app in &self.hidden_apps {
            if self.app_groups.iter().any(|g| g.apps.iter().any(|a| a.package == app.package)) {
                problems.push(format!("the app `{}` is in a group and in [[hidden_app]]", app.name));
            }
        }
        for (package, name, slug) in listed.chain(hidden) {
            let page = format!("/apps/{}", self.app_slug(package));
            paths.insert(format!("{page}/releases"));
            paths.insert(format!("{page}/docs"));
            paths.insert(page);
            if let Some(slug) = slug {
                let ok = !slug.is_empty()
                    && !slug.starts_with("az")
                    && slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
                if !ok {
                    problems.push(format!("the slug of the app `{}`, `{slug}`, is lowercase words with hyphens and has no `az` prefix", name));
                }
            }
        }
        let mut froms: BTreeSet<&str> = BTreeSet::new();
        for redirect in &self.redirects {
            let (from, to) = (redirect.from.as_str(), redirect.to.as_str());
            if !from.starts_with('/') || from.contains(".html") || from.contains('#') {
                problems.push(format!(
                    "the redirect from `{from}` must be a path that starts with `/`"
                ));
            }
            if paths.contains(from) {
                problems.push(format!("the redirect from `{from}` would hide a page"));
            }
            if !froms.insert(from) {
                problems.push(format!("the address `{from}` is redirected twice"));
            }
            if !paths.contains(to) {
                problems.push(format!(
                    "the redirect from `{from}` goes to `{to}`, which is no page of the map"
                ));
            }
        }
        problems
    }

    /// The products that have a public page, in the order of the navigation.
    pub fn public_products(&self) -> Vec<&Product> {
        self.products.iter().filter(|p| p.is_public()).collect()
    }

    /// The product that owns the page `page_id`. A standalone page has none.
    pub fn product_of(&self, page_id: &str) -> Option<&Product> {
        self.products
            .iter()
            .find(|p| p.pages().any(|page| page.id == page_id && !page.standalone))
    }

    /// The page `page_id`, whichever product lists it.
    pub fn page(&self, page_id: &str) -> Option<&Page> {
        self.products.iter().flat_map(|p| p.pages()).find(|page| page.id == page_id)
    }

    /// Adds groups to the product `id`: the apps of the demo list are not written in the file.
    pub fn add_groups(&mut self, id: &str, groups: Vec<Group>) {
        if let Some(product) = self.products.iter_mut().find(|p| p.id == id) {
            product.groups.extend(groups);
        }
    }

    /// True unless the group entry of the app says `linked = false`. An app that is in no group is linked
    /// as far as this goes: it has no entry to unlink.
    pub fn is_app_linked(&self, package: &str) -> bool {
        self.app_groups
            .iter()
            .flat_map(|g| g.apps.iter())
            .find(|a| a.package == package)
            .is_none_or(|a| a.linked)
    }

    /// The address of an app under `/apps`: the slug of its front page card, else the slug of its entry in a
    /// group or among the hidden apps, else its package name without the `Az`, in lower case (`AzReview` is `/apps/review`).
    pub fn app_slug(&self, package: &str) -> String {
        if let Some(front) = self.front_apps.iter().find(|f| f.package == package) {
            return front.slug.clone();
        }
        let entry = self.app_groups.iter().flat_map(|g| g.apps.iter()).find(|a| a.package == package);
        let hidden = self.hidden_apps.iter().find(|a| a.package == package);
        match entry.and_then(|a| a.slug.clone()).or_else(|| hidden.map(|a| a.slug.clone())) {
            Some(slug) => slug,
            None => super::apps::short_name(package).to_lowercase(),
        }
    }

    /// The motif of the band on the pages of the app with this slug: that of its group. An app that is in no
    /// group, or in a group without a motif, has the horns.
    pub fn app_tile(&self, slug: &str) -> &str {
        self.app_groups
            .iter()
            .find(|g| g.apps.iter().any(|a| self.app_slug(&a.package) == slug))
            .and_then(|g| g.tile.as_deref())
            .unwrap_or("horns")
    }

    /// The app of the suite: the front app with `suite = true`.
    pub fn suite_app(&self) -> Option<&FrontApp> {
        self.front_apps.iter().find(|f| f.suite)
    }

    /// The product with the id `id`.
    pub fn product(&self, id: &str) -> Option<&Product> {
        self.products.iter().find(|p| p.id == id)
    }

    /// The paths of the public internal pages, without fragments, each once. The page of an unlinked app is
    /// not one of them: nothing names its address.
    pub fn public_paths(&self) -> BTreeSet<String> {
        let mut paths = BTreeSet::new();
        for product in &self.products {
            for page in product.pages().filter(|p| p.is_public() && p.linked && !p.external) {
                paths.insert(page.path().to_string());
            }
        }
        paths
    }

    /// `sitemap.xml`: the public pages of the map plus `extra` site paths (guide chapters, blog
    /// posts and the like, which the docs generator knows). The addresses are absolute because the
    /// format asks for it.
    pub fn sitemap_xml(&self, extra: &[String]) -> String {
        let mut paths = self.public_paths();
        for product in &self.products {
            for page in product.pages().filter(|p| p.noindex) {
                paths.remove(page.path());
            }
        }
        paths.extend(extra.iter().cloned());
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
        );
        for path in &paths {
            xml.push_str(&format!(
                "  <url><loc>{}</loc></url>\n",
                esc(&format!("{SITE_ROOT}{path}"))
            ));
        }
        xml.push_str("</urlset>\n");
        xml
    }

    /// `robots.txt`: everything may be crawled, and the sitemap is named.
    pub fn robots_txt() -> String {
        format!("User-agent: *\nAllow: /\n\nSitemap: {SITE_ROOT}/sitemap.xml\n")
    }

    /// The search index of the pages, in the shape of the guide index (see `search.rs`), so the
    /// existing `api-index` adapter reads it unchanged. An entry holds a name and an address.
    pub fn search_json(&self) -> String {
        #[derive(serde_derive::Serialize)]
        struct Entry {
            k: &'static str,
            n: String,
            p: String,
            a: String,
            d: &'static str,
        }
        #[derive(serde_derive::Serialize)]
        struct Index {
            v: &'static str,
            e: Vec<Entry>,
        }
        let mut entries = Vec::new();
        for product in &self.products {
            let home = product.home().map(|h| h.id.as_str());
            for page in product.pages().filter(|p| p.is_public() && p.linked) {
                let is_home = Some(page.id.as_str()) == home;
                entries.push(Entry {
                    k: "g",
                    n: if is_home {
                        format!("{} overview", product.name)
                    } else {
                        page.title.clone()
                    },
                    p: if page.standalone { "Azlin".to_string() } else { product.name.clone() },
                    a: page.href.clone(),
                    d: "",
                });
            }
        }
        serde_json::to_string(&Index {
            v: "site",
            e: entries,
        })
        .unwrap_or_default()
    }

    /// Checks the finished build in `root` against the map. Returns one line per problem.
    ///
    /// A public page needs its file, and the `#fragment` of its href needs an element with that
    /// id. A planned page must not have a file yet: its flag is stale. The page of an unlinked app is
    /// left out: nothing links it, so a missing file leaves no dead link.
    pub fn verify_tree(&self, root: &Path) -> Vec<String> {
        let mut problems = Vec::new();
        let mut entries: Vec<TreeEntry<'_>> = Vec::new();
        for product in &self.products {
            for page in product.pages().filter(|p| !p.external && p.linked) {
                entries.push(TreeEntry {
                    id: &page.id,
                    path: page.path(),
                    fragment: page.fragment(),
                    planned: page.planned,
                });
            }
        }
        for TreeEntry {
            id,
            path,
            fragment,
            planned,
        } in entries
        {
            let file = page_file(root, path);
            match (planned, file, fragment) {
                (false, None, _) => problems.push(format!(
                    "the page `{id}` points to {path}, but the build wrote no file for it"
                )),
                (true, Some(_), None) => problems.push(format!(
                    "the page `{id}` is marked planned in site_map.toml, but {path} exists: remove `planned = true`"
                )),
                (false, Some(file), Some(fragment)) => {
                    let html = std::fs::read_to_string(&file).unwrap_or_default();
                    if !html.contains(&format!("id=\"{fragment}\"")) && !html.contains(&format!("id='{fragment}'")) {
                        problems.push(format!(
                            "the page `{id}` points to {path}#{fragment}, but {path} has no element with that id"
                        ));
                    }
                }
                _ => {}
            }
        }
        for redirect in &self.redirects {
            match page_file(root, &redirect.from) {
                None => problems.push(format!("the redirect from {} has no file", redirect.from)),
                Some(file) => {
                    let html = std::fs::read_to_string(&file).unwrap_or_default();
                    if !html.contains(&format!("url={}", redirect.to)) {
                        problems.push(format!(
                            "the redirect page of {} does not forward to {}",
                            redirect.from, redirect.to
                        ));
                    }
                }
            }
        }
        problems
    }
}

/// A page of the map as [`SiteMap::verify_tree`] looks at it.
struct TreeEntry<'a> {
    id: &'a str,
    path: &'a str,
    fragment: Option<&'a str>,
    planned: bool,
}

/// The fields of a page that [`check_page`] looks at.
struct PageText<'a> {
    id: &'a str,
    title: &'a str,
    href: &'a str,
    external: bool,
}

/// What can be wrong with one page entry, wherever it is listed.
fn check_page(problems: &mut Vec<String>, what: &str, page: PageText<'_>) {
    let PageText {
        id,
        title,
        href,
        external,
    } = page;
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        problems.push(format!(
            "{what}: the id `{id}` must be lowercase letters, digits and `-`"
        ));
    }
    if title.trim().is_empty() {
        problems.push(format!("{what}: `{id}` needs a title"));
    }
    if external {
        if !href.starts_with("https://") || href.starts_with(SITE_ROOT) {
            problems.push(format!(
                "{what}: `{id}` is external, so its href `{href}` must be an https:// address of another site"
            ));
        }
    } else if !href.starts_with('/') || href.starts_with("//") {
        problems.push(format!(
            "{what}: `{id}` has the href `{href}`; an internal page is a path that starts with `/`"
        ));
    } else if href.contains(".html") {
        problems.push(format!(
            "{what}: `{id}` has the href `{href}`; pages are linked without `.html`"
        ));
    }
}

/// The file the build writes for a site path: `/ui/guide` is `ui/guide.html` or
/// `ui/guide/index.html`, `/` is `index.html`.
fn page_file(root: &Path, path: &str) -> Option<PathBuf> {
    let rel = path.trim_matches('/');
    let candidates = if rel.is_empty() {
        vec![root.join("index.html")]
    } else {
        vec![
            root.join(format!("{rel}.html")),
            root.join(rel).join("index.html"),
        ]
    };
    candidates.into_iter().find(|c| c.is_file())
}

/// The site paths of the pages under `ui_dir`, the folder the build writes the docs site to
/// (served as `/ui`). `ui/guide.html` and its twin `ui/guide/index.html` are one page, `/ui/guide`.
pub fn ui_pages_in(ui_dir: &Path) -> Vec<String> {
    pages_in(ui_dir, super::UI_PATH)
}

/// The site paths of the pages under `dir`, which the site serves as `prefix`.
pub fn pages_in(dir: &Path, prefix: &str) -> Vec<String> {
    let mut pages = BTreeSet::new();
    for path in super::site_pictures::html_pages(dir) {
        let Ok(rel) = path.strip_prefix(dir) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let Some(stem) = rel.strip_suffix(".html") else {
            continue;
        };
        pages.insert(if stem == "index" {
            format!("{prefix}/")
        } else if let Some(sub) = stem.strip_suffix("/index") {
            format!("{prefix}/{sub}")
        } else {
            format!("{prefix}/{stem}")
        });
    }
    pages.into_iter().collect()
}

#[cfg(test)]
#[path = "site_map_test.rs"]
mod site_map_test;
