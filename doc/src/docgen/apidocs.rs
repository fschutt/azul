//! The API reference: one page per module, a long module in several pages.
//!
//! The reference used to be ONE page of 13 MB with 273,000 elements. The browser parsed all of it before the
//! sidebar showed, and the scripts of the page walked all of it. Now every module has a page of its own,
//! `/ui/api/<version>/<module>/`, and a module whose listing is longer than [`PART_BYTES`] has the further pages
//! `/ui/api/<version>/<module>/2/`, `/3/`, and so on. Every page is static HTML: the text is there for a crawler,
//! for a reader without script, and for a link that points into it.
//!
//! * `/ui/api/<version>` is the index: the modules, each with the first paragraph of its docs.
//! * Every page carries the same sidebar: the search, the types the guide leans on, every module (the one of the
//!   page is marked) and, below them, the types of the module of the page.
//! * A link to a type goes to the page that holds it. `<version>.pages.json` is the map from a class to its page.
//!   The search script and `api-nav.js` read it; `api-nav.js` also moves a link of the old kind
//!   (`/ui/api/<version>#st.Dom`) to the page that holds its target.
//!
//! The words of the reference are api.json's, rendered as before. This file changes where they are, not what
//! they say. The listing styles live in `templates/docs-api.css`, the scripts in `templates/api-lang.js` and
//! `templates/api-nav.js`; all three are written once for every page (`api_assets`), so the browser loads them
//! once.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use serde_derive::Serialize;

use super::UI_PATH;
use crate::{
    api::{ApiData, ClassData, VersionData},
    utils::{
        analyze::{
            analyze_type, enum_is_union, has_recursive_destructor, is_primitive_arg,
            search_for_class_by_class_name,
        },
        string::render_doc_block,
    },
};

/// How many types the "Commonly used" row offers.
const COMMON_LIMIT: usize = 30;

/// The most listing HTML a page of the reference is filled with, in bytes. A module whose listing is longer is cut
/// into pages of about equal length. A class is never cut, so the page of a very long class (`CallbackInfo`, about
/// 480 KB) is longer than this.
///
/// 450 KB of listing is about 9,500 elements: a page the browser lays out in a blink. The whole reference was
/// 273,000 elements. The limits of the tests (`apidocs_test.rs`) are set from the measurements of this value.
pub(crate) const PART_BYTES: usize = 450_000;

// ===========================================================================
// Where a type is
// ===========================================================================

/// The id of the entry of a class.
pub(crate) fn class_anchor(class: &str) -> String {
    format!("st.{class}")
}

/// The id of a variant of an enum.
pub(crate) fn variant_anchor(class: &str, variant: &str) -> String {
    format!("v.{class}.{variant}")
}

/// The id of a constructor or a method of a class.
pub(crate) fn member_anchor(class: &str, member: &str) -> String {
    format!("{class}.{member}")
}

/// The address of something inside the entry of `class`, from the address of the entry (what
/// [`class_hrefs`] gives): the same page, the id of `anchor`. An address that is not the entry of
/// `class` (the index of a class without an entry) stays as it is.
pub(crate) fn inside_entry(class_href: &str, class: &str, anchor: &str) -> String {
    match class_href.strip_suffix(&format!("#{}", class_anchor(class))) {
        Some(page) => format!("{page}#{anchor}"),
        None => class_href.to_string(),
    }
}

/// Where a link to a type goes. That depends on how the reference is split into pages.
struct Links<'a> {
    version: &'a str,
    /// The slug of the page being built (`dom/`, `widgets/2/`).
    here: &'a str,
    /// Class -> slug of the page that holds its entry. A class with no entry is not in the map.
    page_of: &'a BTreeMap<String, String>,
}

impl Links<'_> {
    /// The address of the entry of a class: a bare fragment on the page that holds it, the full path
    /// elsewhere. `None` for a class that has no entry (a type alias): there is nothing to link to.
    fn class(&self, class: &str) -> Option<String> {
        let page = self.page_of.get(class)?;
        Some(if page == self.here {
            format!("#{}", class_anchor(class))
        } else {
            format!("{UI_PATH}/api/{}/{page}#{}", self.version, class_anchor(class))
        })
    }
}

/// True for a class that the listing shows: one with fields, variants, a signature, constructors or methods.
/// A type alias and an opaque pointer have none of these and have no entry (their docs are in api.json only).
fn has_entry(class: &ClassData) -> bool {
    class.enum_fields.is_some()
        || class.struct_fields.is_some()
        || class.callback_typedef.is_some()
        || class.constructors.is_some()
        || class.functions.is_some()
}

// ===========================================================================
// The split
// ===========================================================================

/// One page of the reference of a version: a module, or a run of the classes of a long module.
struct PagePlan {
    /// The path of the page below the version, with the slash at the end: `dom/`, `widgets/2/`.
    slug: String,
    module: String,
    /// The position of the page among the pages of its module (from 1), and how many there are.
    part: usize,
    parts: usize,
    /// The classes of the page, in listing order. Only classes with an entry.
    classes: Vec<String>,
}

struct ModulePlan {
    name: String,
    /// Every class of the module, also those without an entry: the number the listing names.
    types: usize,
    /// Indices into `Plan::pages`.
    pages: Vec<usize>,
}

/// The whole split of a version: modules in listing order, their pages, and the page of every class.
struct Plan {
    modules: Vec<ModulePlan>,
    pages: Vec<PagePlan>,
    page_of: BTreeMap<String, String>,
}

/// Cuts a list of sizes into runs, each filled as far as `cap` allows. A run is never empty and a size is never cut,
/// so one size above the cap is a run of its own.
fn cut_sizes(sizes: &[usize], cap: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (i, &s) in sizes.iter().enumerate() {
        if i > start && size + s > cap {
            out.push(start..i);
            start = i;
            size = 0;
        }
        size += s;
    }
    out.push(start..sizes.len());
    out
}

/// Cuts a list of sizes into the fewest runs that are none longer than `limit`, and makes the runs about equal.
///
/// The runs follow the order of the list. The number of runs is the fewest that can fit; the cap is then the
/// smallest under which the list fits in that many runs, so no run is a short tail of the one before. A size
/// above the limit is a run of its own (a class is never cut). A module that fits is one run. An empty list is one
/// empty run: a module with no entries still has its page.
fn split_sizes(sizes: &[usize], limit: usize) -> Vec<Range<usize>> {
    let Some(&largest) = sizes.iter().max() else {
        return vec![0..0];
    };
    let total: usize = sizes.iter().sum();
    let mut runs = total.div_ceil(limit).max(1);
    loop {
        // The smallest cap under which the sizes fit in `runs` runs.
        let (mut lo, mut hi) = (largest, total);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if cut_sizes(sizes, mid).len() <= runs {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        // Fits under the limit, or cannot be made smaller: the largest class is the cap.
        if lo <= limit || lo == largest || runs >= sizes.len() {
            return cut_sizes(sizes, lo);
        }
        runs += 1;
    }
}

/// Splits the reference of a version into pages. Every class is rendered once for its length, with links that
/// need no map; the real links, which depend on the split, are rendered afterwards.
fn plan(version_data: &VersionData) -> Plan {
    let sizing_map: BTreeMap<String, String> = version_data
        .api
        .values()
        .flat_map(|module| module.classes.iter())
        .filter(|(_, class)| has_entry(class))
        .map(|(name, _)| (name.clone(), String::new()))
        .collect();
    let sizing = Links {
        version: "",
        here: "",
        page_of: &sizing_map,
    };

    let mut plan = Plan {
        modules: Vec::new(),
        pages: Vec::new(),
        page_of: BTreeMap::new(),
    };
    for (module_name, module) in by_priority(&version_data.api, |m| m.priority.unwrap_or(0.0)) {
        let mut names: Vec<String> = Vec::new();
        let mut sizes: Vec<usize> = Vec::new();
        for (class_name, class_data) in by_priority(&module.classes, |c| c.priority.unwrap_or(0.0)) {
            if !has_entry(class_data) {
                continue;
            }
            names.push(class_name.clone());
            sizes.push(render_class(version_data, class_name, class_data, &sizing).len());
        }

        let runs = split_sizes(&sizes, PART_BYTES);
        let parts = runs.len();
        let mut indices = Vec::new();
        for (i, run) in runs.into_iter().enumerate() {
            let slug = if i == 0 {
                format!("{module_name}/")
            } else {
                format!("{module_name}/{}/", i + 1)
            };
            for class in &names[run.clone()] {
                plan.page_of.insert(class.clone(), slug.clone());
            }
            indices.push(plan.pages.len());
            plan.pages.push(PagePlan {
                slug,
                module: module_name.clone(),
                part: i + 1,
                parts,
                classes: names[run].to_vec(),
            });
        }
        plan.modules.push(ModulePlan {
            name: module_name.clone(),
            types: module.classes.len(),
            pages: indices,
        });
    }
    plan
}

// ===========================================================================
// The pages
// ===========================================================================

/// Everything the pages of one version share.
struct Site<'a> {
    version: &'a str,
    version_data: &'a VersionData,
    plan: &'a Plan,
    /// "Commonly used", ranked from the guide.
    common: Vec<String>,
    /// The language picker, the same on every page.
    lang_bar: String,
}

/// Every file of the reference of one version, by path below the docs root (`api/0.2.0.html`,
/// `api/0.2.0/dom/index.html`, ...). The index is written as `api/<version>.html`; the build adds its twin
/// `api/<version>/index.html`, as it does for every page.
pub fn generate_api_site(api_data: &ApiData, version: &str) -> BTreeMap<String, String> {
    let version_data = api_data.get_version(version).unwrap();
    let plan = plan(version_data);
    let site = Site {
        version,
        version_data,
        plan: &plan,
        common: commonly_used(version_data),
        lang_bar: crate::docgen::render_language_picker_widget(
            &version_data.installation,
            " api-lang-bar",
            "",
        ),
    };

    let mut files = BTreeMap::new();
    files.insert(format!("api/{version}.html"), site.index_page());
    for (n, page) in plan.pages.iter().enumerate() {
        files.insert(
            format!("api/{version}/{}index.html", page.slug),
            site.module_page(n),
        );
    }
    files.insert(format!("api/{version}.pages.json"), site.pages_json());
    files
}

/// The address of the entry of each class of a version, by class name: `/ui/api/0.2.0/dom/#st.Dom`. A class with
/// no entry (a type alias) is not in the map. Other pages link to the reference with these, so a reader lands on
/// the page of the class and not on the index.
pub fn class_hrefs(api_data: &ApiData, version: &str) -> BTreeMap<String, String> {
    let Some(version_data) = api_data.get_version(version) else {
        return BTreeMap::new();
    };
    let links = Links {
        version,
        here: "",
        page_of: &plan(version_data).page_of,
    };
    version_data
        .api
        .values()
        .flat_map(|module| module.classes.keys())
        .filter_map(|class| links.class(class).map(|href| (class.clone(), href)))
        .collect()
}

/// The stylesheet and the two scripts of the reference, by path below the docs root. They are the same for
/// every version and every page.
pub fn api_assets() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    files.insert(
        "api/api.css".to_string(),
        crate::live_templates::join(&[
            ("docs-api.css", include_str!("../../templates/docs-api.css")),
            (
                "docs-guide.css",
                include_str!("../../templates/docs-guide.css"),
            ),
        ]),
    );
    files.insert(
        "api/api-nav.js".to_string(),
        crate::live_templates::get("api-nav.js", include_str!("../../templates/api-nav.js"))
            .into_owned(),
    );
    files.insert(
        "api/api-lang.js".to_string(),
        crate::live_templates::get("api-lang.js", include_str!("../../templates/api-lang.js"))
            .into_owned(),
    );
    files
}

/// What goes into `<head>` of every page of the reference besides the shell's own tags: the stylesheet and the
/// scripts (all shared files), the search, the language picker, and the map that `api-nav.js` reads.
fn head_extra(version: &str) -> String {
    let search_script = crate::docgen::get_search_init(crate::docgen::PageKind::Api);
    let lang_picker_script = crate::docgen::get_language_picker_script();
    format!(
        "<link rel=\"stylesheet\" href=\"{UI_PATH}/api/api.css\">\n\
         <meta name=\"azul-api-pages\" content=\"{UI_PATH}/api/{version}.pages.json\" \
         data-base=\"{UI_PATH}/api/{version}/\">\n\
         {search_script}\n{lang_picker_script}\n\
         <script src=\"{UI_PATH}/api/api-nav.js\" defer></script>\n\
         <script src=\"{UI_PATH}/api/api-lang.js\" defer></script>"
    )
}

impl Site<'_> {
    /// A page in the docs shell: the heading, the content and the sidebar.
    fn shell(&self, title: String, content: &str, rail: &str) -> String {
        let version = self.version;
        let main_html = format!(
            r#"<section class="docs-hero" id="top">
      <div class="container">
        <h1>API v{version}</h1>
      </div>
    </section>
    <section class="docs-body">
      <div class="container">
        <div class="docs-layout">
          <div class="docs-content docs-wide">
{content}
          </div>
          <aside class="docs-search-rail">
            <div id="azul-search-mount" data-azs-inline></div>
{rail}
          </aside>
        </div>
      </div>
    </section>"#
        );
        let page = crate::docgen::AzlinPage {
            title,
            active_nav: "api",
            head_extra: head_extra(version),
            page_css: None,
            main_html,
        };
        crate::docgen::azlin_page(&page, false)
    }

    /// `API / v0.2.0 / widgets`: where the page is, with a way up.
    fn crumbs(&self, module: Option<&str>) -> String {
        let version = self.version;
        let tail = match module {
            Some(m) => format!(" <span aria-hidden=\"true\">/</span> {m}"),
            None => String::new(),
        };
        let version_link = if module.is_some() {
            format!("<a href=\"{UI_PATH}/api/{version}\">v{version}</a>")
        } else {
            format!("v{version}")
        };
        format!(
            "            <nav class=\"api-crumbs\" aria-label=\"Breadcrumb\"><a \
             href=\"{UI_PATH}/api\">API</a> <span aria-hidden=\"true\">/</span> \
             {version_link}{tail}</nav>"
        )
    }

    /// The links to the pages of a long module, the page of the reader marked. Nothing for a module of one page.
    fn pager(&self, module: &ModulePlan, current: usize) -> String {
        if module.pages.len() < 2 {
            return String::new();
        }
        let version = self.version;
        let mut out = format!(
            "            <nav class=\"api-pager\" aria-label=\"Pages of {}\"><span \
             class=\"api-part\">pages</span>",
            module.name
        );
        for &n in &module.pages {
            let page = &self.plan.pages[n];
            let range = match (page.classes.first(), page.classes.last()) {
                (Some(a), Some(b)) if a != b => format!("{a} to {b}"),
                (Some(a), _) => a.clone(),
                _ => String::new(),
            };
            let here = if n == current {
                " aria-current=\"page\""
            } else {
                ""
            };
            out.push_str(&format!(
                " <a href=\"{UI_PATH}/api/{version}/{}\" title=\"{range}\"{here}>{}</a>",
                page.slug, page.part
            ));
        }
        out.push_str("</nav>");
        out
    }

    /// The page of one module, or of one run of the classes of a long one.
    fn module_page(&self, n: usize) -> String {
        let version = self.version;
        let page = &self.plan.pages[n];
        let module = self
            .plan
            .modules
            .iter()
            .find(|m| m.name == page.module)
            .expect("every page has its module");
        let links = Links {
            version,
            here: &page.slug,
            page_of: &self.plan.page_of,
        };
        let listing = self.listing(page, module, &links);
        let pager = self.pager(module, n);
        let mut content = vec![self.lang_bar.clone(), self.crumbs(Some(&page.module))];
        if !pager.is_empty() {
            content.push(pager.clone());
        }
        content.push(format!(
            "            <div id=\"api\">\n            {listing}\n            </div>"
        ));
        if !pager.is_empty() {
            content.push(pager);
        }
        content.push(format!(
            "            <div class=\"api-backlink\"><a href=\"{UI_PATH}/api/{version}\">Back to API index</a></div>"
        ));
        let content = content.join("\n");
        let title = if page.parts > 1 {
            format!(
                "API v{version}: {}, page {} of {}",
                page.module, page.part, page.parts
            )
        } else {
            format!("API v{version}: {}", page.module)
        };
        self.shell(title, &content, &self.sidebar(Some(page), &links))
    }

    /// The module heading and its classes. The first page of a module also carries the anchor `m.<module>` and
    /// the module's docs; a later page says which run of the module it holds.
    fn listing(&self, page: &PagePlan, module: &ModulePlan, links: &Links) -> String {
        let module_data = &self.version_data.api[&page.module];
        let mut body = String::new();
        if page.part == 1 {
            if let Some(doc) = &module_data.doc {
                body.push_str(&render_doc_block("m", doc));
            }
        }
        body.push_str("<ul>");
        for class_name in &page.classes {
            body.push_str(&render_class(
                self.version_data,
                class_name,
                &module_data.classes[class_name],
                links,
            ));
        }
        body.push_str("</ul>");

        let id = if page.part == 1 {
            format!(" id=\"m.{}\"", page.module)
        } else {
            String::new()
        };
        let count = if page.parts > 1 {
            format!(
                "{}, page {} of {}",
                count_label(module.types, "type"),
                page.part,
                page.parts
            )
        } else {
            count_label(module.types, "type")
        };
        let name = &page.module;
        format!(
            "<ul>\n<li class=\"m\"><details class=\"api-mod\"{id} open><summary><h3><span \
             class=\"ak\" data-k=\"mod\">mod</span> <span class=\"an\" data-kind=\"mod\" \
             data-raw=\"{name}\">{name}</span></h3><span \
             class=\"api-n\">{count}</span></summary>{body}</details></li></ul>"
        )
    }

    /// The rail under the search box, the same static list on every page: the types the guide leans on, one
    /// link per module (the module of the page marked), and the way back to the top. On the page of a module,
    /// the types of the module come last, each linked to the page that holds it.
    ///
    /// Lives OUTSIDE `#api` on purpose - the listing resets links and paragraphs to the mono face, which would
    /// repaint these buttons.
    fn sidebar(&self, current: Option<&PagePlan>, links: &Links) -> String {
        let version = self.version;
        let mut out = String::from(
            "            <section class=\"api-jump\" aria-label=\"API reference\">\n",
        );

        let mut common = String::new();
        for name in &self.common {
            if let Some(href) = links.class(name) {
                common.push_str(&format!(
                    "                <a class=\"guide-link at\" data-raw=\"{name}\" href=\"{href}\">{name}</a>\n"
                ));
            }
        }
        if !common.is_empty() {
            out.push_str(
                "              <h2>Commonly used</h2>\n              <div class=\"guide-links\">\n",
            );
            out.push_str(&common);
            out.push_str("              </div>\n");
        }

        out.push_str("              <h2>Modules</h2>\n              <div class=\"guide-links\">\n");
        // Same order as the index, or the list lies about the reference.
        for module in &self.plan.modules {
            let name = &module.name;
            let here = match current {
                Some(page) if page.module == *name => " aria-current=\"page\"",
                _ => "",
            };
            out.push_str(&format!(
                "                <a class=\"guide-link an\" data-kind=\"mod\" data-raw=\"{name}\" href=\"{UI_PATH}/api/{version}/{name}/\"{here}>{name}</a>\n"
            ));
        }
        out.push_str("              </div>\n");

        if let Some(page) = current {
            let name = &page.module;
            out.push_str(&format!(
                "              <h2>Types in <span class=\"an\" data-kind=\"mod\" data-raw=\"{name}\">{name}</span></h2>\n              <ul class=\"api-toc\">\n"
            ));
            if let Some(module) = self.plan.modules.iter().find(|m| m.name == *name) {
                for &n in &module.pages {
                    for class in &self.plan.pages[n].classes {
                        if let Some(href) = links.class(class) {
                            out.push_str(&format!(
                                "                <li><a class=\"at\" data-raw=\"{class}\" href=\"{href}\">{class}</a></li>\n"
                            ));
                        }
                    }
                }
            }
            out.push_str("              </ul>\n");
        }
        out.push_str("            </section>\n");
        // A plain anchor, so it works with the keyboard and without script; the target is the page heading,
        // which is where "top" means. It sits AFTER the scrolling list, not inside it - on a short screen the
        // list scrolls and this stays put.
        out.push_str("            <a class=\"api-top\" href=\"#top\">Scroll to top</a>\n");
        out
    }

    /// The index of a version: every module with the first paragraph of its docs, linked to its page.
    fn index_page(&self) -> String {
        let version = self.version;
        let mut list = String::from("<ul>\n");
        for module in &self.plan.modules {
            let name = &module.name;
            let mut count = count_label(module.types, "type");
            if module.pages.len() > 1 {
                count.push_str(&format!(", {} pages", module.pages.len()));
            }
            let doc = self.version_data.api[name]
                .doc
                .as_deref()
                .map(|doc| render_doc_block("m", doc))
                .unwrap_or_default();
            list.push_str(&format!(
                "<li class=\"m\"><h3><a href=\"{UI_PATH}/api/{version}/{name}/\"><span class=\"ak\" \
                 data-k=\"mod\">mod</span> <span class=\"an\" data-kind=\"mod\" \
                 data-raw=\"{name}\">{name}</span></a></h3><span class=\"api-n\">{count}</span>{doc}</li>\n"
            ));
        }
        list.push_str("</ul>");

        let content = format!(
            "{}\n{}\n            <div class=\"api-lead\">One page for each module. Pick a module, or search for a type, a field or a method.</div>\n            <div id=\"api\" class=\"api-index\">\n            {list}\n            </div>",
            self.lang_bar,
            self.crumbs(None),
        );
        let links = Links {
            version,
            here: "",
            page_of: &self.plan.page_of,
        };
        self.shell(
            format!("API v{version}"),
            &content,
            &self.sidebar(None, &links),
        )
    }

    /// The map from a class to its page, for the search and for `api-nav.js`: `p` lists the pages, `c` gives each
    /// class the index of its page. A class with no entry is mapped to the first page of its module.
    fn pages_json(&self) -> String {
        #[derive(Serialize)]
        struct Pages<'a> {
            v: &'a str,
            p: Vec<&'a str>,
            c: BTreeMap<&'a str, usize>,
        }
        let index_of: BTreeMap<&str, usize> = self
            .plan
            .pages
            .iter()
            .enumerate()
            .map(|(n, page)| (page.slug.as_str(), n))
            .collect();
        let mut c = BTreeMap::new();
        for (module_name, module) in &self.version_data.api {
            let first = self
                .plan
                .modules
                .iter()
                .find(|m| m.name == *module_name)
                .and_then(|m| m.pages.first().copied())
                .unwrap_or(0);
            for class_name in module.classes.keys() {
                let n = self
                    .plan
                    .page_of
                    .get(class_name)
                    .and_then(|slug| index_of.get(slug.as_str()).copied())
                    .unwrap_or(first);
                c.insert(class_name.as_str(), n);
            }
        }
        let pages = Pages {
            v: self.version,
            p: self.plan.pages.iter().map(|p| p.slug.as_str()).collect(),
            c,
        };
        serde_json::to_string(&pages).unwrap_or_default()
    }
}

// ===========================================================================
// What the guide leans on
// ===========================================================================

/// The API types the guide names, ranked by how many CHAPTERS name them.
///
/// Document frequency, not raw count: a chapter that writes `Dom` forty times
/// is one chapter that needs `Dom`, and raw counts would rank whatever the
/// longest page happens to repeat. The curated `default-search-keys` of each
/// page count as a mention, which is how a type a chapter is *about* ranks
/// even when the prose spells it in a code sample.
fn commonly_used(version_data: &VersionData) -> Vec<String> {
    let mut classes: BTreeSet<&str> = BTreeSet::new();
    for module in version_data.api.values() {
        for class_name in module.classes.keys() {
            classes.insert(class_name.as_str());
        }
    }

    let guides = crate::docgen::guide::get_guide_list();
    let mut freq: BTreeMap<&str, usize> = BTreeMap::new();
    for guide in &guides {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for key in &guide.default_search_keys {
            // `Dom` and `Dom.add_callback` both count for `Dom`.
            let head = key.split('.').next().unwrap_or("");
            if let Some(name) = classes.get(head) {
                seen.insert(name);
            }
        }
        for word in identifiers(&guide.content) {
            if let Some(name) = classes.get(word) {
                seen.insert(name);
            }
        }
        for name in seen {
            *freq.entry(name).or_default() += 1;
        }
    }

    let mut ranked: Vec<(&str, usize)> = freq.into_iter().collect();
    // Frequency first, then alphabetical so the row is stable between builds.
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    ranked
        .into_iter()
        .take(COMMON_LIMIT)
        .map(|(name, _)| name.to_string())
        .collect()
}

/// Every CamelCase-ish word in the text. Intersecting these with the real
/// class names is cheaper and more accurate than searching the text once per
/// class (2000 classes x 80 chapters of substring scans).
fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| w.len() >= 3 && w.starts_with(|c: char| c.is_ascii_uppercase()))
}

// ===========================================================================
// The listing
// ===========================================================================

/// api.json order, with whatever declares a `priority` pulled to the front.
///
/// A STABLE sort on the negated priority: everything unmarked keeps the file's
/// own order, so curating a level means naming the handful of entries that
/// belong at the top, not ranking all two hundred. Ordering here is a reading
/// aid only - codegen walks the file itself, where the order is ABI-relevant.
fn by_priority<K, V, P>(map: &indexmap::IndexMap<K, V>, priority: P) -> Vec<(&K, &V)>
where
    P: Fn(&V) -> f32,
{
    let mut entries: Vec<(&K, &V)> = map.iter().collect();
    entries.sort_by(|a, b| {
        priority(b.1)
            .partial_cmp(&priority(a.1))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    entries
}

fn esc_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// How the Python binding names a type in a signature, or `None` for a class that is a class there.
///
/// The Python binding has no class for an option, a vec, a slice or a result. They are plain values:
/// `Optional[T]`, `list[T]` (`bytes` for bytes) and the `Ok` type of a result, which raises the
/// exception of its error type. The shapes are the ones api.json gives its generated containers.
fn python_spelling(version_data: &VersionData, type_name: &str, depth: usize) -> Option<String> {
    if depth > 6 {
        return None;
    }
    let (module, class_name) = search_for_class_by_class_name(version_data, type_name)?;
    let class = version_data.get_class(module, class_name)?;

    if let Some(variants) = &class.enum_fields {
        let find = |name: &str| variants.iter().find_map(|m| m.get(name));
        if class_name.starts_with("Option") {
            let payload = find("Some")?.r#type.as_deref()?;
            find("None")?;
            return Some(format!("Optional[{}]", python_name(version_data, payload, depth + 1)));
        }
        if class_name.starts_with("Result") {
            let ok = find("Ok")?;
            let err = find("Err")?;
            let ok = ok
                .r#type
                .as_deref()
                .map_or_else(|| "None".to_string(), |t| python_name(version_data, t, depth + 1));
            let raises = match err.r#type.as_deref() {
                Some("String") => "AzulError".to_string(),
                Some(e) => format!("{e}Exception"),
                None => format!("{class_name}Exception"),
            };
            return Some(format!("{ok} (raises {raises})"));
        }
        return None;
    }

    let fields = class.struct_fields.as_ref()?;
    let field = |name: &str| fields.iter().find_map(|m| m.get(name));
    let element = field("ptr")?;
    let is_pointer = matches!(
        element.ref_kind,
        crate::api::RefKind::ConstPtr | crate::api::RefKind::MutPtr
    );
    if !is_pointer || field("len").is_none() {
        return None;
    }
    let is_vec = class_name.ends_with("Vec") && field("cap").is_some() && field("destructor").is_some();
    let is_slice = class_name.ends_with("VecSlice") && fields.iter().map(|m| m.len()).sum::<usize>() == 2;
    if !is_vec && !is_slice {
        return None;
    }
    if element.r#type == "u8" {
        return Some("bytes".to_string());
    }
    Some(format!("list[{}]", python_name(version_data, &element.r#type, depth + 1)))
}

/// A type as the Python binding names it: a Python builtin, a collection, or the class itself.
fn python_name(version_data: &VersionData, type_name: &str, depth: usize) -> String {
    match type_name {
        "String" => "str".to_string(),
        "bool" => "bool".to_string(),
        "f32" | "f64" => "float".to_string(),
        t if is_primitive_arg(t) => "int".to_string(),
        t => python_spelling(version_data, t, depth).unwrap_or_else(|| t.to_string()),
    }
}

/// A type reference: the class name links to its entry when the API declares one, and the pointer/reference
/// decoration around it is preserved. A class that has no entry (a type alias) is named without a link.
///
/// The three-branch dance (primitive / known class / unknown) was written out eight times in this file; every
/// call site now shares one.
fn render_type(version_data: &VersionData, ty: &str, links: &Links) -> String {
    let (prefix, type_name, suffix) = analyze_type(ty);
    let ep = esc_attr(&prefix);
    let et = esc_attr(&type_name);
    let es = esc_attr(&suffix);
    let er = esc_attr(ty);
    if is_primitive_arg(&type_name) {
        return format!(
            "<span class=\"ap\" data-p=\"{ep}\" data-t=\"{et}\" data-s=\"{es}\" data-raw=\"{er}\">{er}</span>"
        );
    }
    match search_for_class_by_class_name(version_data, &type_name) {
        Some((_, class_name)) => {
            let ec = esc_attr(class_name);
            let pre = if prefix.is_empty() {
                String::new()
            } else {
                format!("<span class=\"ax\" data-raw=\"{ep}\">{ep}</span>")
            };
            let suf = if suffix.is_empty() {
                String::new()
            } else {
                format!("<span class=\"ax\" data-raw=\"{es}\">{es}</span>")
            };
            // The Python view names a collection by its Python value (`list[Dom]`).
            let py = python_spelling(version_data, &type_name, 0)
                .map(|s| format!(" data-py=\"{}\"", esc_attr(&s)))
                .unwrap_or_default();
            let name = match links.class(class_name) {
                Some(href) => {
                    format!("<a href=\"{href}\" class=\"at\" data-raw=\"{ec}\"{py}>{ec}</a>")
                }
                None => format!("<span class=\"at\" data-raw=\"{ec}\"{py}>{ec}</span>"),
            };
            format!("{pre}{name}{suf}")
        }
        None => format!(
            "<span class=\"ap\" data-p=\"{ep}\" data-t=\"{et}\" data-s=\"{es}\" data-raw=\"{er}\">{er}</span>"
        ),
    }
}

/// `1 variant` / `12 variants`.
fn count_label(n: usize, singular: &str) -> String {
    if n == 1 {
        format!("1 {singular}")
    } else {
        format!("{n} {singular}s")
    }
}

/// A collapsible group inside a class. Open unless told otherwise - the one
/// group that starts closed is an enum's variant list, which for the bigger
/// enums is a hundred lines of names between the reader and the next type.
fn group(summary: &str, body: &str, open: bool, extra_class: &str) -> String {
    if body.is_empty() {
        return String::new();
    }
    let open_attr = if open { " open" } else { "" };
    format!(
        "<details class=\"api-group{extra_class}\"{open_attr}><summary>{summary}</summary><div \
         class=\"api-group-body\">{body}</div></details>"
    )
}

/// One class: the heading is the summary, everything else is a group under it.
fn render_class(
    version_data: &VersionData,
    class_name: &str,
    class_data: &ClassData,
    links: &Links,
) -> String {
    let is_boxed_object = class_data.is_boxed_object;
    let treat_external_as_ptr = class_data.external.is_some() && is_boxed_object;
    let class_has_custom_destructor = class_data.custom_destructor.unwrap_or(false);
    let class_has_recursive_destructor = has_recursive_destructor(version_data, class_data);

    let destructor_warning =
        if class_has_custom_destructor || treat_external_as_ptr || class_has_recursive_destructor {
            "&nbsp;<span class=\"chd\">has destructor</span>"
        } else {
            ""
        };

    // What kind of thing is this, and what does its own body look like?
    let (li_class, kind_class, keyword, kind_key, body) =
        if let Some(enum_fields) = &class_data.enum_fields {
            let (keyword, kind_key) = if enum_is_union(enum_fields) {
                ("union enum", "union")
            } else {
                ("enum", "enum")
            };
            let mut rows = String::new();
            let mut count = 0usize;
            for variant_map in enum_fields {
                for (variant_name, variant_data) in variant_map {
                    count += 1;
                    if let Some(doc) = &variant_data.doc {
                        rows.push_str(&render_doc_block("v", doc));
                    }
                    let id = variant_anchor(class_name, variant_name);
                    let vn_html = format!(
                        "<span class=\"an\" data-kind=\"variant\" data-cls=\"{class_name}\" \
                         data-raw=\"{variant_name}\">{variant_name}</span>"
                    );
                    match &variant_data.r#type {
                        Some(variant_type) => rows.push_str(&format!(
                            "<p class=\"f\" id=\"{id}\">{vn_html}({})</p>",
                            render_type(version_data, variant_type, links)
                        )),
                        None => rows.push_str(&format!("<p class=\"f\" id=\"{id}\">{vn_html}</p>")),
                    }
                }
            }
            // The one group that starts CLOSED: some of these run to a hundred
            // variants, and a reader scrolling for the next type should not have
            // to scroll through all of them. Search still lands inside - the
            // reveal script opens whatever ancestor is holding the anchor.
            let body = group(
                &count_label(count, "variant"),
                &rows,
                false,
                " api-variants",
            );
            ("st e pbi", "api-enum", keyword, kind_key, body)
        } else if let Some(struct_fields) = &class_data.struct_fields {
            let mut rows = String::new();
            let mut count = 0usize;
            for field_map in struct_fields {
                for (field_name, field_data) in field_map {
                    count += 1;
                    if let Some(doc) = &field_data.doc {
                        rows.push_str(&render_doc_block("f", doc));
                    }
                    rows.push_str(&format!(
                        "<p class=\"f\" id=\"f.{class_name}.{field_name}\"><span class=\"an\" \
                         data-kind=\"field\" data-raw=\"{field_name}\">{field_name}</span>: {}</p>",
                        render_type(version_data, &field_data.r#type, links)
                    ));
                }
            }
            let body = group(&count_label(count, "field"), &rows, true, "");
            ("st s pbi", "api-struct", "struct", "struct", body)
        } else if let Some(callback_typedef) = &class_data.callback_typedef {
            let mut rows = String::new();
            for arg in &callback_typedef.fn_args {
                if let Some(doc) = &arg.doc {
                    rows.push_str(&render_doc_block("arg", doc));
                }
                let name_html = match &arg.name {
                    Some(name) => format!(
                        "<span class=\"an\" data-kind=\"arg\" data-raw=\"{name}\">{name}</span>: "
                    ),
                    None => String::new(),
                };
                let ref_prefix = arg.ref_kind.to_rust_prefix();
                let ref_html = if ref_prefix.is_empty() {
                    String::new()
                } else {
                    let ep = esc_attr(ref_prefix);
                    format!("<span class=\"ax\" data-raw=\"{ep}\">{ep}</span> ")
                };
                rows.push_str(&format!(
                    "<p class=\"fnty arg\"><span class=\"ak\" data-k=\"arg\">arg</span> \
                     {name_html}{ref_html}{}</p>",
                    render_type(version_data, &arg.r#type, links)
                ));
            }
            if let Some(returns) = &callback_typedef.returns {
                if let Some(doc) = &returns.doc {
                    rows.push_str(&render_doc_block("ret", doc));
                }
                rows.push_str(&format!(
                    "<p class=\"fnty ret\"><span class=\"ar\" \
                     data-raw=\"-&gt;\">-&gt;</span>&nbsp;{}</p>",
                    render_type(version_data, &returns.r#type, links)
                ));
            }
            let body = group("signature", &rows, true, "");
            ("pbi fnty", "api-fnty", "fnptr", "fnptr", body)
        } else if class_data.constructors.is_some() || class_data.functions.is_some() {
            // Methods only - no fields to show, but the class still gets an entry.
            ("st s pbi", "api-struct", "struct", "struct", String::new())
        } else {
            return String::new();
        };

    let mut inner = String::new();
    if let Some(doc) = &class_data.doc {
        inner.push_str(&render_doc_block("class", doc));
    }
    inner.push_str(&body);

    if let Some(constructors) = &class_data.constructors {
        let mut rows = String::from("<ul>");
        for (ctor_name, ctor) in by_priority(constructors, |c| c.priority.unwrap_or(0.0)) {
            rows.push_str(&render_member(
                version_data,
                class_name,
                ctor_name,
                ctor,
                "cn",
                "constructor",
                links,
            ));
        }
        rows.push_str("</ul>");
        inner.push_str(&group(
            &count_label(constructors.len(), "constructor"),
            &rows,
            true,
            "",
        ));
    }

    if let Some(functions) = &class_data.functions {
        let mut rows = String::from("<ul>");
        for (fn_name, function) in by_priority(functions, |f| f.priority.unwrap_or(0.0)) {
            rows.push_str(&render_member(
                version_data,
                class_name,
                fn_name,
                function,
                "fn",
                "fn",
                links,
            ));
        }
        rows.push_str("</ul>");
        inner.push_str(&group(
            &count_label(functions.len(), "method"),
            &rows,
            true,
            "",
        ));
    }

    // The Python binding has no class for a collection: its view of the page hides the entry.
    let li_class = if python_spelling(version_data, class_name, 0).is_some() {
        format!("{li_class} py-native")
    } else {
        li_class.to_string()
    };
    let class_id = class_anchor(class_name);
    format!(
        "<li class=\"{li_class}\"><details class=\"api-class {kind_class}\" \
         id=\"{class_id}\" open><summary><h4><span class=\"ak\" \
         data-k=\"{kind_key}\">{keyword}</span> <span class=\"at\" \
         data-raw=\"{class_name}\">{class_name}</span></h4>{destructor_warning}</summary>{inner}</details></li>"
    )
}

/// A constructor or a method: signature rows under a linkable header.
fn render_member(
    version_data: &VersionData,
    class_name: &str,
    member_name: &str,
    member: &crate::api::FunctionData,
    css_class: &str,
    keyword: &str,
    links: &Links,
) -> String {
    let mut out = String::new();
    if let Some(doc) = &member.doc {
        out.push_str(&render_doc_block(css_class, doc));
    }
    let member_id = member_anchor(class_name, member_name);
    out.push_str(&format!(
        "<li class=\"{css_class}\" id=\"{member_id}\"><p><span class=\"ak\" \
         data-k=\"{css_class}\">{keyword}</span> <a href=\"#{member_id}\" \
         class=\"am\" data-kind=\"{css_class}\" data-cls=\"{class_name}\" \
         data-raw=\"{member_name}\">{member_name}</a>:</p><ul>"
    ));

    // `self`, when the API declares one, reads first.
    let mut self_arg = String::new();
    let mut self_raw = String::new();
    for arg_map in &member.fn_args {
        for (arg_name, arg_type) in arg_map {
            if arg_name == "self" {
                self_raw = arg_type.clone();
                self_arg = match arg_type.as_str() {
                    "value" => "self".to_string(),
                    "ref" => "&self".to_string(),
                    "refmut" => "&mut self".to_string(),
                    _ => String::new(),
                };
            }
        }
    }
    if !self_arg.is_empty() {
        out.push_str(&format!(
            "<li><p class=\"arg aself\" data-self=\"{self_raw}\" \
             data-cls=\"{class_name}\">{self_arg}</p></li>"
        ));
    }

    for arg_map in &member.fn_args {
        for (arg_name, arg_type) in arg_map {
            if arg_name == "self" {
                continue;
            }
            out.push_str("<li>");
            if let Some(doc) = member.arg_docs.as_ref().and_then(|m| m.get(arg_name)) {
                out.push_str(&render_doc_block("arg", doc));
            }
            out.push_str(&format!(
                "<p class=\"arg\"><span class=\"ak\" data-k=\"arg\">arg</span> <span \
                 class=\"an\" data-kind=\"arg\" data-raw=\"{arg_name}\">{arg_name}</span>: {}</p></li>",
                render_type(version_data, arg_type, links)
            ));
        }
    }

    match &member.returns {
        Some(returns) => {
            out.push_str("<li>");
            if let Some(doc) = &returns.doc {
                out.push_str(&render_doc_block("ret", doc));
            }
            out.push_str(&format!(
                "<p class=\"{css_class} ret\"><span class=\"ar\" \
                 data-raw=\"-&gt;\">-&gt;</span>&nbsp;{}</p>",
                render_type(version_data, &returns.r#type, links)
            ));
            out.push_str("</li>");
        }
        // A constructor with no declared return builds its own class.
        None if css_class == "cn" => out.push_str(&format!(
            "<li><p class=\"ret\"><span class=\"ar\" \
             data-raw=\"-&gt;\">-&gt;</span>&nbsp;<a href=\"#st.{class_name}\" class=\"at\" \
             data-raw=\"{class_name}\">{class_name}</a></p></li>"
        )),
        None => {}
    }

    out.push_str("</ul></li>");
    out
}

// ===========================================================================
// The version selector
// ===========================================================================

/// Generate the API page that lists the versions (`/ui/api`).
pub fn generate_api_index(api_data: &ApiData) -> String {
    let title = "Select API version".to_string();

    let lang_bar = api_data
        .get_latest_version_str()
        .and_then(|v| api_data.get_version(v))
        .map(|vd| {
            crate::docgen::render_language_picker_widget(&vd.installation, " api-lang-bar", "")
        })
        .unwrap_or_default();

    // Version selector: {UI_PATH}/api/<version>, rendered as azlin docs cards.
    // Ordering = get_sorted_versions, unchanged.
    let mut content = String::new();
    for version in api_data.get_sorted_versions() {
        content.push_str(&format!(
            // The version IS the destination, so the whole card is the link -
            // same treatment as the releases overview.
            "<a class=\"guide-card-btn\" href=\"{}/api/{}\">v{}</a>\n",
            UI_PATH, version, version
        ));
    }

    let search_script = crate::docgen::get_search_init(crate::docgen::PageKind::Api);
    let lang_picker_script = crate::docgen::get_language_picker_script();

    let main_html = format!(
        r#"<section class="docs-hero">
      <div class="container">
        <h1>{title}</h1>
      </div>
    </section>
    <section class="docs-body">
      <div class="container">
        <div class="docs-content docs-wide">
{lang_bar}
          <div class="guide-grid api-version-grid">
          {content}
          </div>
        </div>
      </div>
    </section>"#
    );

    let page = crate::docgen::AzlinPage {
        title,
        active_nav: "api",
        head_extra: format!(
            "<link rel=\"stylesheet\" href=\"{UI_PATH}/api/api.css\">\n{search_script}\n{lang_picker_script}"
        ),
        page_css: None,
        main_html,
    };

    crate::docgen::azlin_page(&page, false)
}

#[cfg(test)]
#[path = "apidocs_test.rs"]
mod apidocs_test;
