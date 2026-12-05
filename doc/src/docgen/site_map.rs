//! The site map: the products of the site, their groups and their pages.
//!
//! `doc/site_map.toml` is the one list. The navigation, the footer, `sitemap.xml` and the site
//! search read it, so a page is added in one place and shows up in all of them.
//!
//! A page marked `planned` is listed in the file but is not public. It stays out of the
//! navigation, the sitemap and the search. [`SiteMap::verify_tree`] runs on the finished build
//! and fails when the file of a public page is missing or when a planned page already exists.
//! That keeps the flag honest: whoever adds a page removes the flag in the same commit.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use serde_derive::Deserialize;

use super::SITE_ROOT;

/// The site map, compiled into the binary.
static EMBEDDED: &str = include_str!("../../site_map.toml");

/// The colour sets flora.css defines as `--site-accent-<name>`.
pub static ACCENTS: &[&str] = &["blue", "green", "pink", "red", "violet"];

/// Where a product stands.
pub static STATUSES: &[&str] = &["available", "beta", "planned"];

/// The whole site map.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteMap {
    /// The roadmap overview page. It belongs to no product.
    pub roadmap: Roadmap,
    /// The products, in the order of the navigation.
    #[serde(default, rename = "product")]
    pub products: Vec<Product>,
    /// Old addresses that forward to a page.
    #[serde(default, rename = "redirect")]
    pub redirects: Vec<Redirect>,
}

/// An old address. The build writes a small page there that forwards to `to`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Redirect {
    pub from: String,
    pub to: String,
}

/// The roadmap overview page.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roadmap {
    pub id: String,
    pub title: String,
    pub href: String,
    pub blurb: String,
    /// The opening sentence of the page.
    pub lede: String,
    /// One sentence under the list of products.
    pub note: String,
    /// How readers learn about news.
    pub news: String,
    #[serde(default)]
    pub planned: bool,
}

/// One product: a tab of the navigation.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Product {
    pub id: String,
    pub name: String,
    /// The colour set of the product, one of [`ACCENTS`].
    pub accent: String,
    /// One of [`STATUSES`].
    pub status: String,
    /// Shows the beta banner on every page of the product.
    pub beta: bool,
    /// The place of the product on the roadmap page, counted from 1.
    pub step: u32,
    /// The line under the product name in the flyover.
    pub tagline: String,
    /// One sentence for the roadmap page and the search.
    pub summary: String,
    /// The text of the generated product page. Products with a hand-written page have none.
    #[serde(default)]
    pub page: Option<ProductPage>,
    #[serde(default, rename = "group")]
    pub groups: Vec<Group>,
}

/// The text of a generated product page.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductPage {
    pub lede: String,
    /// What the product is: one paragraph per entry.
    pub what: Vec<String>,
    /// Who the product is for: one bullet per entry.
    pub who: Vec<String>,
    /// The sentence on where the product stands.
    pub status: String,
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
    /// The line under the title in the flyover.
    pub blurb: String,
    #[serde(default)]
    pub external: bool,
    #[serde(default)]
    pub planned: bool,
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

    /// The label of the status, as the roadmap page shows it.
    pub fn status_label(&self) -> &'static str {
        match self.status.as_str() {
            "available" => "Available",
            "beta" => "In beta",
            _ => "Planned",
        }
    }
}

impl SiteMap {
    /// The map compiled into the binary. A test keeps it valid.
    pub fn embedded() -> SiteMap {
        SiteMap::parse(EMBEDDED).unwrap_or_else(|problems| {
            panic!(
                "doc/site_map.toml is not valid:\n  {}",
                problems.join("\n  ")
            )
        })
    }

    /// Reads and checks a map. Every problem is reported, not only the first.
    pub fn parse(text: &str) -> Result<SiteMap, Vec<String>> {
        let map: SiteMap = toml::from_str(text).map_err(|e| vec![format!("not readable: {e}")])?;
        let problems = map.validate();
        if problems.is_empty() {
            Ok(map)
        } else {
            Err(problems)
        }
    }

    /// Everything that can be wrong with the map without looking at the built site.
    pub fn validate(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let mut ids: BTreeSet<&str> = BTreeSet::new();
        let mut product_ids: BTreeSet<&str> = BTreeSet::new();
        let mut steps: BTreeSet<u32> = BTreeSet::new();
        if !ids.insert(&self.roadmap.id) {
            problems.push(format!("page id `{}` is used twice", self.roadmap.id));
        }
        check_page(
            &mut problems,
            "roadmap",
            PageText {
                id: &self.roadmap.id,
                title: &self.roadmap.title,
                href: &self.roadmap.href,
                blurb: &self.roadmap.blurb,
                external: false,
            },
        );
        for product in &self.products {
            let what = format!("product `{}`", product.id);
            if !product_ids.insert(&product.id) {
                problems.push(format!("{what} is listed twice"));
            }
            if product.name.trim().is_empty()
                || product.tagline.trim().is_empty()
                || product.summary.trim().is_empty()
            {
                problems.push(format!("{what} needs a name, a tagline and a summary"));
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
            if !steps.insert(product.step) {
                problems.push(format!(
                    "{what} shares the roadmap step {} with another product",
                    product.step
                ));
            }
            if product.pages().next().is_none() {
                problems.push(format!("{what} has no pages"));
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
                        blurb: &page.blurb,
                        external: page.external,
                    },
                );
            }
        }
        let mut paths: BTreeSet<&str> = BTreeSet::new();
        paths.insert(self.roadmap.href.as_str());
        for product in &self.products {
            paths.extend(product.pages().filter(|p| !p.external).map(Page::path));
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
        let count = self.products.len() as u32;
        if steps != (1..=count).collect::<BTreeSet<u32>>() {
            problems.push(format!(
                "the roadmap steps must be 1 to {count}, once each; found {steps:?}"
            ));
        }
        problems
    }

    /// The products that have a public page, in the order of the navigation.
    pub fn public_products(&self) -> Vec<&Product> {
        self.products.iter().filter(|p| p.is_public()).collect()
    }

    /// Every product, by roadmap step.
    pub fn roadmap_order(&self) -> Vec<&Product> {
        let mut products: Vec<&Product> = self.products.iter().collect();
        products.sort_by_key(|p| p.step);
        products
    }

    /// The product that owns the page `page_id`.
    pub fn product_of(&self, page_id: &str) -> Option<&Product> {
        self.products
            .iter()
            .find(|p| p.pages().any(|page| page.id == page_id))
    }

    /// The href of the page `page_id`, whichever product it belongs to.
    pub fn page_href(&self, page_id: &str) -> Option<&str> {
        self.products
            .iter()
            .flat_map(|p| p.pages())
            .find(|page| page.id == page_id)
            .map(|page| page.href.as_str())
    }

    /// The product with the id `id`.
    pub fn product(&self, id: &str) -> Option<&Product> {
        self.products.iter().find(|p| p.id == id)
    }

    /// The paths of the public internal pages, without fragments, each once.
    fn public_paths(&self) -> BTreeSet<String> {
        let mut paths = BTreeSet::new();
        for product in &self.products {
            for page in product.pages().filter(|p| p.is_public() && !p.external) {
                paths.insert(page.path().to_string());
            }
        }
        if !self.roadmap.planned {
            paths.insert(self.roadmap.href.clone());
        }
        paths
    }

    /// `sitemap.xml`: the public pages of the map plus `extra` site paths (guide chapters, blog
    /// posts and the like, which the docs generator knows). The addresses are absolute because the
    /// format asks for it.
    pub fn sitemap_xml(&self, extra: &[String]) -> String {
        let mut paths = self.public_paths();
        paths.extend(extra.iter().cloned());
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
        );
        for path in &paths {
            xml.push_str(&format!(
                "  <url><loc>{}</loc></url>\n",
                xml_escape(&format!("{SITE_ROOT}{path}"))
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
    /// existing `api-index` adapter reads it unchanged.
    pub fn search_json(&self) -> String {
        #[derive(serde_derive::Serialize)]
        struct Entry {
            k: &'static str,
            n: String,
            p: String,
            a: String,
            d: String,
        }
        #[derive(serde_derive::Serialize)]
        struct Index {
            v: &'static str,
            e: Vec<Entry>,
        }
        let mut entries = Vec::new();
        for product in &self.products {
            let home = product.home().map(|h| h.id.as_str());
            for page in product.pages().filter(|p| p.is_public()) {
                let is_home = Some(page.id.as_str()) == home;
                let mut d = page.blurb.clone();
                if is_home {
                    d = format!("{} {} {}", product.tagline, product.summary, d);
                    if let Some(text) = &product.page {
                        d.push(' ');
                        d.push_str(&text.what.join(" "));
                    }
                }
                entries.push(Entry {
                    k: "g",
                    n: if is_home {
                        format!("{} overview", product.name)
                    } else {
                        page.title.clone()
                    },
                    p: product.name.clone(),
                    a: page.href.clone(),
                    d,
                });
            }
        }
        if !self.roadmap.planned {
            entries.push(Entry {
                k: "g",
                n: self.roadmap.title.clone(),
                p: "Azlin".to_string(),
                a: self.roadmap.href.clone(),
                d: format!("{} {}", self.roadmap.blurb, self.roadmap.lede),
            });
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
    /// id. A planned page must not have a file yet: its flag is stale.
    pub fn verify_tree(&self, root: &Path) -> Vec<String> {
        let mut problems = Vec::new();
        let mut entries: Vec<TreeEntry<'_>> = Vec::new();
        for product in &self.products {
            for page in product.pages().filter(|p| !p.external) {
                entries.push(TreeEntry {
                    id: &page.id,
                    path: page.path(),
                    fragment: page.fragment(),
                    planned: page.planned,
                });
            }
        }
        entries.push(TreeEntry {
            id: &self.roadmap.id,
            path: &self.roadmap.href,
            fragment: None,
            planned: self.roadmap.planned,
        });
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
    blurb: &'a str,
    external: bool,
}

/// What can be wrong with one page entry, wherever it is listed.
fn check_page(problems: &mut Vec<String>, what: &str, page: PageText<'_>) {
    let PageText {
        id,
        title,
        href,
        blurb,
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
    if title.trim().is_empty() || blurb.trim().is_empty() {
        problems.push(format!("{what}: `{id}` needs a title and a blurb"));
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
    let mut pages = BTreeSet::new();
    for entry in walkdir::WalkDir::new(ui_dir)
        .into_iter()
        .filter_map(Result::ok)
    {
        let Ok(rel) = entry.path().strip_prefix(ui_dir) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let Some(stem) = rel.strip_suffix(".html") else {
            continue;
        };
        pages.insert(if stem == "index" {
            format!("{}/", super::UI_PATH)
        } else if let Some(dir) = stem.strip_suffix("/index") {
            format!("{}/{dir}", super::UI_PATH)
        } else {
            format!("{}/{stem}", super::UI_PATH)
        });
    }
    pages.into_iter().collect()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
#[path = "site_map_test.rs"]
mod site_map_test;
