use std::collections::{BTreeMap, BTreeSet};

use regex::Regex;

use super::*;

// ---- the limits ---------------------------------------------------------------------------------
//
// The reference was one page of 12,969,341 bytes with 273,376 elements, and the page was barely usable. These
// are the limits of the pages that replace it, set from what the generator measured (the numbers printed by
// `the_pages_stay_inside_their_budgets`).

/// No page of the reference is longer than this. A page of this length still parses in a blink; the old page
/// was thirteen times longer.
const MAX_PAGE_BYTES: usize = 1_000_000;

/// The index of a version is a list of modules and no more.
const MAX_INDEX_BYTES: usize = 200_000;

/// No page has more elements than this. [`PART_BYTES`] of listing is about 9,500 elements (the listing is 21 elements
/// for each KB: 273,376 elements in 12,884,255 bytes). The chrome of the page is about 540 elements, and the
/// sidebar has two elements for each type of the module: 1,340 for the 667 widgets. That is 11,400 for the
/// longest page; the first build measured 11,822 (the 6th page of the widgets). The limit is a fifth above that.
/// The old page had 273,376.
const MAX_ELEMENTS: usize = 14_000;

fn api() -> ApiData {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("api.json");
    let text = std::fs::read_to_string(&path).expect("api.json");
    ApiData::from_str(&text).expect("api.json parses")
}

/// The generated reference of the latest version: the version, and the files by path below the docs root.
fn site() -> (ApiData, String, BTreeMap<String, String>) {
    let api = api();
    let version = api
        .get_latest_version_str()
        .expect("a version")
        .to_string();
    let files = generate_api_site(&api, &version);
    (api, version, files)
}

/// The elements of a page: its opening tags, outside the scripts and the styles.
fn elements(html: &str) -> usize {
    let skip = Regex::new(r"(?s)<script.*?</script>|<style.*?</style>").unwrap();
    let text = skip.replace_all(html, "");
    text.as_bytes()
        .windows(2)
        .filter(|w| w[0] == b'<' && w[1].is_ascii_alphabetic())
        .count()
}

fn ids_of(html: &str) -> BTreeSet<String> {
    Regex::new(r#"\sid="([^"]+)""#)
        .unwrap()
        .captures_iter(html)
        .map(|c| c[1].to_string())
        .collect()
}

/// The pages of the reference (not the index twin, not the map), by slug: `dom/`, `widgets/2/`.
fn pages<'a>(version: &str, files: &'a BTreeMap<String, String>) -> BTreeMap<String, &'a String> {
    let prefix = format!("api/{version}/");
    files
        .iter()
        .filter_map(|(path, html)| {
            let slug = path.strip_prefix(&prefix)?.strip_suffix("index.html")?;
            Some((slug.to_string(), html))
        })
        .collect()
}

/// Every anchor the old page had, and the class each belongs to (`None` for a module): `m.<module>`,
/// `st.<Class>`, `f.<Class>.<field>`, `v.<Class>.<Variant>` and `<Class>.<member>`. Only a class that has an
/// entry has anchors.
fn old_anchors(api: &ApiData, version: &str) -> Vec<(String, Option<String>)> {
    let version_data = api.get_version(version).unwrap();
    let mut out = Vec::new();
    for (module_name, module) in &version_data.api {
        out.push((format!("m.{module_name}"), None));
        for (class_name, class) in &module.classes {
            if !has_entry(class) {
                continue;
            }
            let c = Some(class_name.clone());
            out.push((format!("st.{class_name}"), c.clone()));
            for field in class.struct_fields.iter().flatten().flat_map(|m| m.keys()) {
                out.push((format!("f.{class_name}.{field}"), c.clone()));
            }
            for variant in class.enum_fields.iter().flatten().flat_map(|m| m.keys()) {
                out.push((format!("v.{class_name}.{variant}"), c.clone()));
            }
            for member in class.constructors.iter().flat_map(|m| m.keys()) {
                out.push((format!("{class_name}.{member}"), c.clone()));
            }
            for member in class.functions.iter().flat_map(|m| m.keys()) {
                out.push((format!("{class_name}.{member}"), c.clone()));
            }
        }
    }
    out
}

/// The map of `<version>.pages.json`, parsed.
struct PagesMap {
    p: Vec<String>,
    c: BTreeMap<String, usize>,
}

fn pages_map(files: &BTreeMap<String, String>, version: &str) -> PagesMap {
    let text = &files[&format!("api/{version}.pages.json")];
    let json: serde_json::Value = serde_json::from_str(text).expect("pages.json is JSON");
    PagesMap {
        p: json["p"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_string())
            .collect(),
        c: json["c"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.as_u64().unwrap() as usize))
            .collect(),
    }
}

// ---- the split --------------------------------------------------------------------------------------

#[test]
fn a_list_of_sizes_is_cut_into_runs_that_fit() {
    // Fits: one run.
    assert_eq!(split_sizes(&[100, 200, 50], 450), vec![0..3]);
    // Nothing: one empty run, the module still has its page.
    assert_eq!(split_sizes(&[], 450), vec![0..0]);
    // Ten items of 100 against a limit of 450: three runs of about equal length, none above the limit.
    let runs = split_sizes(&[100; 10], 450);
    assert_eq!(runs.len(), 3);
    assert_eq!(runs.first().unwrap().start, 0);
    assert_eq!(runs.last().unwrap().end, 10);
    for pair in runs.windows(2) {
        assert_eq!(pair[0].end, pair[1].start, "the runs follow each other");
    }
    for run in &runs {
        assert!([100usize; 10][run.clone()].iter().sum::<usize>() <= 450);
    }
    // An item above the limit is a run of its own; it is never cut.
    let runs = split_sizes(&[10, 600, 10], 450);
    assert_eq!(runs, vec![0..1, 1..2, 2..3]);
    // The sum of the runs is the list.
    let sizes: Vec<usize> = (1..200).map(|i| (i * 37) % 900 + 1).collect();
    let runs = split_sizes(&sizes, 2000);
    let covered: usize = runs.iter().map(|r| r.len()).sum();
    assert_eq!(covered, sizes.len());
    for run in &runs {
        let sum: usize = sizes[run.clone()].iter().sum();
        assert!(run.len() == 1 || sum <= 2000, "run {run:?} is {sum} long");
    }
}

#[test]
fn the_class_names_of_the_api_are_unique() {
    // The plan names the page of a class; two modules with one class name would share an anchor.
    let api = api();
    let version = api.get_latest_version_str().unwrap();
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    for (module_name, module) in &api.get_version(version).unwrap().api {
        for class_name in module.classes.keys() {
            if let Some(first) = seen.insert(class_name, module_name) {
                panic!("{class_name} is in {first} and in {module_name}");
            }
        }
    }
}

#[test]
fn every_module_has_a_page_and_the_index_lists_it() {
    let (api, version, files) = site();
    let version_data = api.get_version(&version).unwrap();
    let pages = pages(&version, &files);
    let index = &files[&format!("api/{version}.html")];
    for module_name in version_data.api.keys() {
        let slug = format!("{module_name}/");
        assert!(
            pages.contains_key(&slug),
            "the module {module_name} has no page {slug}"
        );
        assert!(
            index.contains(&format!("href=\"/ui/api/{version}/{module_name}/\"")),
            "the index does not link to the module {module_name}"
        );
        // Whatever the slug looks like, it is one piece of a path.
        assert!(
            module_name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "the module name {module_name} is not safe in a path"
        );
    }
    // A page is a module or the run of a module; every other page of the tree is the index.
    let module_names: BTreeSet<&str> = version_data.api.keys().map(String::as_str).collect();
    for slug in pages.keys() {
        let module = slug.split('/').next().unwrap();
        assert!(module_names.contains(module), "the page {slug} has no module");
    }
}

#[test]
fn a_long_module_is_split_in_pages_that_cover_it_once() {
    let (api, version, files) = site();
    let version_data = api.get_version(&version).unwrap();
    let pages = pages(&version, &files);
    let mut split = 0;
    for (module_name, module) in &version_data.api {
        let wanted: Vec<&str> = module
            .classes
            .iter()
            .filter(|(_, c)| has_entry(c))
            .map(|(n, _)| n.as_str())
            .collect();
        // The pages of the module: `<module>/`, `<module>/2/`, ... in order.
        let mut found: Vec<&str> = Vec::new();
        let mut part = 1;
        loop {
            let slug = if part == 1 {
                format!("{module_name}/")
            } else {
                format!("{module_name}/{part}/")
            };
            let Some(html) = pages.get(&slug) else { break };
            for class in &wanted {
                if html.contains(&format!("id=\"st.{class}\"")) {
                    found.push(class);
                }
            }
            part += 1;
        }
        if part > 2 {
            split += 1;
        }
        let mut found_sorted = found.clone();
        found_sorted.sort_unstable();
        let mut wanted_sorted = wanted.clone();
        wanted_sorted.sort_unstable();
        assert_eq!(
            found_sorted, wanted_sorted,
            "the pages of {module_name} hold every class of it, each once"
        );
    }
    assert!(
        split >= 3,
        "the widgets, the vecs and the css are longer than one page; {split} modules were split"
    );
    // The long ones.
    for module in ["widgets", "vec", "css"] {
        assert!(
            pages.contains_key(&format!("{module}/2/")),
            "the module {module} is longer than one page and has no second page"
        );
    }
}

// ---- the budgets ------------------------------------------------------------------------------------

#[test]
fn the_pages_stay_inside_their_budgets() {
    let (api, version, files) = site();
    let version_data = api.get_version(&version).unwrap();
    let mut largest = (0usize, String::new());
    let mut most = (0usize, String::new());
    let mut total = 0usize;
    for (path, html) in &files {
        total += html.len();
        if !path.ends_with(".html") {
            continue;
        }
        let n = elements(html);
        if html.len() > largest.0 {
            largest = (html.len(), path.clone());
        }
        if n > most.0 {
            most = (n, path.clone());
        }
        assert!(
            html.len() <= MAX_PAGE_BYTES,
            "{path} is {} bytes long, above {MAX_PAGE_BYTES}",
            html.len()
        );
        assert!(
            n <= MAX_ELEMENTS,
            "{path} has {n} elements, above {MAX_ELEMENTS}"
        );
        // The sidebar is in the HTML of the page, with every module.
        assert!(html.contains("class=\"api-jump\""), "{path} has no sidebar");
        for module_name in version_data.api.keys() {
            assert!(
                html.contains(&format!(
                    "href=\"/ui/api/{version}/{module_name}/\""
                )),
                "the sidebar of {path} does not list the module {module_name}"
            );
        }
        // The stylesheet and the scripts are files, not copies in every page.
        assert!(!html.contains("docs-api.css - API reference"), "{path} inlines the stylesheet");
        assert!(html.contains("href=\"/ui/api/api.css\""), "{path} does not link the stylesheet");
    }
    let index = &files[&format!("api/{version}.html")];
    assert!(
        index.len() <= MAX_INDEX_BYTES,
        "the index is {} bytes long, above {MAX_INDEX_BYTES}",
        index.len()
    );
    eprintln!(
        "[api] {} files, {total} bytes; the largest page {} is {} bytes; the page with the most elements {} has {}; the index is {} bytes and {} elements",
        files.len(),
        largest.1,
        largest.0,
        most.1,
        most.0,
        index.len(),
        elements(index)
    );
}

#[test]
fn the_sidebar_lists_every_module_and_marks_the_page_of_the_reader() {
    let (api, version, files) = site();
    let version_data = api.get_version(&version).unwrap();
    let pages = pages(&version, &files);
    let current = Regex::new(r#"<a class="guide-link an"[^>]*aria-current="page">([^<]*)</a>"#).unwrap();
    let toc_item = Regex::new(r#"<li><a class="at" data-raw="([^"]+)" href="([^"]+)">"#).unwrap();
    for (slug, html) in &pages {
        let module_name = slug.split('/').next().unwrap();
        let marked: Vec<String> = current
            .captures_iter(html)
            .map(|c| c[1].to_string())
            .collect();
        assert_eq!(marked, vec![module_name.to_string()], "{slug}: the module of the page is marked, and only it");
        // Below the list, the types of the module: all of the module, on every one of its pages.
        let module = &version_data.api[module_name];
        let wanted = module.classes.values().filter(|c| has_entry(c)).count();
        let listed = toc_item.captures_iter(html).count();
        assert_eq!(listed, wanted, "{slug}: the list of the types of {module_name}");
    }
    // The index marks no module.
    let index = &files[&format!("api/{version}.html")];
    assert!(!current.is_match(index));
    assert!(!index.contains("api-toc"));
}

// ---- the old links ----------------------------------------------------------------------------------

#[test]
fn every_old_anchor_is_on_exactly_one_new_page() {
    let (api, version, files) = site();
    let pages = pages(&version, &files);
    let ids: BTreeMap<&String, BTreeSet<String>> = pages
        .iter()
        .map(|(slug, html)| (slug, ids_of(html)))
        .collect();
    let map = pages_map(&files, &version);
    let anchors = old_anchors(&api, &version);
    assert!(anchors.len() > 20_000, "{} anchors", anchors.len());

    let mut problems = Vec::new();
    for (anchor, class) in &anchors {
        let holding: Vec<&String> = ids
            .iter()
            .filter(|(_, set)| set.contains(anchor))
            .map(|(slug, _)| *slug)
            .collect();
        if holding.len() != 1 {
            problems.push(format!("{anchor}: on {} pages {holding:?}", holding.len()));
            continue;
        }
        // The map names that page, from the class (or the module).
        let expected = match class {
            Some(class) => map.c.get(class).map(|&n| map.p[n].as_str()),
            None => Some(holding[0].as_str()),
        };
        if expected != Some(holding[0].as_str()) {
            problems.push(format!(
                "{anchor}: on {} but the map says {expected:?}",
                holding[0]
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "{} anchors do not map to one page, the first ones:\n{}",
        problems.len(),
        problems.iter().take(20).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn the_map_has_every_class_and_names_only_pages_that_exist() {
    let (api, version, files) = site();
    let version_data = api.get_version(&version).unwrap();
    let pages = pages(&version, &files);
    let map = pages_map(&files, &version);
    for module in version_data.api.values() {
        for class_name in module.classes.keys() {
            let n = *map
                .c
                .get(class_name)
                .unwrap_or_else(|| panic!("the map has no class {class_name}"));
            assert!(
                pages.contains_key(&map.p[n]),
                "the map sends {class_name} to {}, which is no page",
                map.p[n]
            );
        }
    }
    for slug in &map.p {
        assert!(pages.contains_key(slug), "the page {slug} of the map does not exist");
    }
    // A class without an entry (a type alias) is sent to the first page of its module.
    let alias = version_data
        .api
        .iter()
        .flat_map(|(m, module)| module.classes.iter().map(move |(c, d)| (m, c, d)))
        .find(|(_, _, d)| !has_entry(d))
        .expect("api.json has a type alias");
    assert_eq!(map.p[map.c[alias.1]], format!("{}/", alias.0));
}

#[test]
fn an_old_link_arrives_and_is_sent_on() {
    let (_, version, files) = site();
    // The old address /ui/api/<version> is the index, in both forms the build writes (the page and its twin).
    let index = &files[&format!("api/{version}.html")];
    assert!(
        !files.contains_key(&format!("api/{version}/index.html")),
        "the generator writes the index once; the build adds the twin"
    );
    // The index names the map and the folder the script moves the reader into.
    assert!(index.contains(&format!(
        "<meta name=\"azul-api-pages\" content=\"/ui/api/{version}.pages.json\" data-base=\"/ui/api/{version}/\">"
    )));
    assert!(index.contains("src=\"/ui/api/api-nav.js\""));
    // The script knows the five forms of an anchor.
    let assets = api_assets();
    let nav = &assets["api/api-nav.js"];
    for needle in [
        "meta[name=\"azul-api-pages\"]",
        "'m'",
        "'st'",
        "'f'",
        "'v'",
        "location.replace",
        "pages.c[what.cls]",
        "behavior: 'auto'",
    ] {
        assert!(nav.contains(needle), "api-nav.js lacks {needle}");
    }
    assert!(!nav.contains("behavior: 'smooth'"));
    // The script is a file of the site, and the stylesheet.
    assert!(assets["api/api.css"].contains("#api.api-index"));
    assert!(assets["api/api-lang.js"].contains("applyLanguageSyntax"));
}

// ---- the links of the pages ---------------------------------------------------------------------------

#[test]
fn no_link_between_the_api_pages_is_broken() {
    let (_, version, files) = site();
    let prefix = format!("/ui/api/{version}");
    let ids: BTreeMap<String, BTreeSet<String>> = files
        .iter()
        .filter(|(path, _)| path.ends_with(".html"))
        .map(|(path, html)| (path.clone(), ids_of(html)))
        .collect();
    let href = Regex::new(r#"href="([^"]*)""#).unwrap();
    let mut checked = 0usize;
    let mut broken = Vec::new();
    for (path, html) in files.iter().filter(|(p, _)| p.ends_with(".html")) {
        for capture in href.captures_iter(html) {
            let link = &capture[1];
            let (target, fragment) = match link.split_once('#') {
                Some((t, f)) => (t, Some(f)),
                None => (link, None),
            };
            // The file the link points to, inside the reference of this version.
            let file = if target.is_empty() {
                path.clone()
            } else if target == prefix {
                format!("api/{version}.html")
            } else if let Some(rest) = target.strip_prefix(&format!("{prefix}/")) {
                format!("api/{version}/{rest}index.html")
            } else {
                continue;
            };
            checked += 1;
            let Some(set) = ids.get(&file) else {
                broken.push(format!("{path}: {link} -> no page {file}"));
                continue;
            };
            if let Some(f) = fragment {
                if !set.contains(f) {
                    broken.push(format!("{path}: {link} -> no element {f} on {file}"));
                }
            }
        }
    }
    assert!(checked > 10_000, "only {checked} links were checked");
    assert!(
        broken.is_empty(),
        "{} of {checked} links are broken, the first ones:\n{}",
        broken.len(),
        broken.iter().take(20).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn a_link_to_a_type_goes_to_the_page_that_holds_it() {
    let (_, version, files) = site();
    let pages = pages(&version, &files);
    let map = pages_map(&files, &version);
    // A type of the css module, named on a widgets page, links across: `/ui/api/<v>/<page>#st.<Class>`.
    let widgets = pages["widgets/"];
    let across = Regex::new(&format!(r##"href="/ui/api/{version}/([a-z_0-9/]+)#st\.([A-Za-z0-9_]+)""##)).unwrap();
    let mut n = 0;
    for c in across.captures_iter(widgets) {
        n += 1;
        assert_eq!(
            map.p[map.c[&c[2]]],
            c[1],
            "the link to {} on the widgets page",
            &c[2]
        );
        assert_ne!(&c[1], "widgets/", "a type of this page is a bare fragment");
    }
    assert!(n > 100, "{n} links across pages on the first widgets page");
    // A type on the page itself is a bare fragment.
    assert!(widgets.contains("href=\"#st."));
}

#[test]
fn other_pages_link_to_the_page_of_a_class_and_not_to_the_index() {
    let (api, version, files) = site();
    let pages = pages(&version, &files);
    let hrefs = class_hrefs(&api, &version);
    let version_data = api.get_version(&version).unwrap();
    let with_entry = version_data
        .api
        .values()
        .flat_map(|module| module.classes.values())
        .filter(|class| has_entry(class))
        .count();
    assert_eq!(hrefs.len(), with_entry, "one link for every class that has an entry");
    assert!(
        hrefs["CheckBox"].starts_with(&format!("/ui/api/{version}/widgets/")),
        "{}",
        hrefs["CheckBox"]
    );
    // Each link names a page that exists and an element that is on it.
    let shape = Regex::new(&format!(r"^/ui/api/{version}/([a-z_0-9/]+)#(st\.[A-Za-z0-9_]+)$")).unwrap();
    for (class, href) in &hrefs {
        let c = shape.captures(href).unwrap_or_else(|| panic!("{class}: {href}"));
        assert_eq!(&c[2], format!("st.{class}"));
        let page = pages.get(&c[1]).unwrap_or_else(|| panic!("{class}: no page {}", &c[1]));
        assert!(page.contains(&format!("id=\"{}\"", &c[2])), "{class}: no element {}", &c[2]);
    }
    // A class with no entry (a type alias) has no link.
    let alias = version_data
        .api
        .values()
        .flat_map(|module| module.classes.iter())
        .find(|(_, class)| !has_entry(class))
        .map(|(name, _)| name)
        .expect("api.json has a type alias");
    assert!(!hrefs.contains_key(alias));
}

// ---- the search --------------------------------------------------------------------------------------

#[test]
fn every_search_entry_points_to_a_page_and_an_element_that_exist() {
    let (api, version, files) = site();
    let version_data = api.get_version(&version).unwrap();
    let pages = pages(&version, &files);
    let map = pages_map(&files, &version);
    let ids: BTreeMap<&String, BTreeSet<String>> = pages
        .iter()
        .map(|(slug, html)| (slug, ids_of(html)))
        .collect();

    let text = crate::docgen::search::generate_search_index(&version, version_data);
    let index: serde_json::Value = serde_json::from_str(&text).expect("the index is JSON");
    assert_eq!(index["pg"], format!("/ui/api/{version}.pages.json"));
    let entries = index["e"].as_array().unwrap();
    assert!(entries.len() > 20_000, "{} entries", entries.len());

    let mut problems = Vec::new();
    for entry in entries {
        let kind = entry["k"].as_str().unwrap();
        let name = entry["n"].as_str().unwrap();
        let anchor = entry["a"].as_str().unwrap();
        // The page, the way azul-search.js finds it.
        let slug = if kind == "m" {
            format!("{name}/")
        } else {
            let class = entry["p"].as_str().unwrap_or(name);
            match map.c.get(class) {
                Some(&n) => map.p[n].clone(),
                None => {
                    problems.push(format!("{kind} {name}: the map has no class {class}"));
                    continue;
                }
            }
        };
        let Some(set) = ids.get(&slug) else {
            problems.push(format!("{kind} {name}: no page {slug}"));
            continue;
        };
        // A type alias has no entry in the listing, and the search shows it; it lands on the page of its module.
        let class = entry["p"].as_str().unwrap_or(name);
        let aliased = version_data
            .api
            .values()
            .find_map(|m| m.classes.get(class))
            .is_some_and(|c| !has_entry(c));
        if !aliased && !set.contains(anchor) {
            problems.push(format!("{kind} {name}: no element {anchor} on {slug}"));
        }
    }
    assert!(
        problems.is_empty(),
        "{} entries do not point anywhere, the first ones:\n{}",
        problems.len(),
        problems.iter().take(20).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn the_guide_index_is_untouched_by_the_pages_map() {
    // The guide and the site index carry absolute links and name no map.
    let guides = crate::docgen::guide::get_guide_list();
    let text = crate::docgen::search::generate_guide_index(&guides);
    let index: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(index.get("pg").is_none());
}

// ---- the shell ---------------------------------------------------------------------------------------

#[test]
fn api_pages_render_shared_language_picker_and_syntax_tokens() {
    let json = serde_json::json!({
        "0.2.0": {
            "apiversion": 1,
            "git": "",
            "date": "",
            "installation": {
                "languages": {
                    "rust": {"displayName": "Rust"},
                    "python": {"displayName": "Python"},
                    "csharp": {"displayName": "C#"}
                }
            },
            "api": {
                "dom": {
                    "classes": {
                        "Dom": {
                            "constructors": {
                                "create_body": {
                                    "fn_args": []
                                }
                            },
                            "functions": {
                                "with_child": {
                                    "fn_args": [{"self": "value"}, {"child": "Dom"}],
                                    "returns": {"type": "Dom"}
                                }
                            }
                        }
                    }
                }
            }
        }
    });
    let api_data: ApiData = serde_json::from_value(json).expect("sample api parses");

    let files = generate_api_site(&api_data, "0.2.0");
    let api_html = &files["api/0.2.0/dom/index.html"];
    assert!(api_html.contains("class=\"tab-bar api-lang-bar\""));
    assert!(api_html.contains("onclick=\"selectLanguage('csharp')\""));
    assert!(api_html.contains("localStorage.getItem('azul-lang')"));
    assert!(api_html.contains("data-k=\"fn\""));
    assert!(api_html.contains("data-raw=\"with_child\""));
    // The language script and the deep-link script are files of the reference, linked by the page.
    assert!(api_html.contains("src=\"/ui/api/api-lang.js\""));
    assert!(api_html.contains("src=\"/ui/api/api-nav.js\""));
    for (path, text) in api_assets() {
        if path.ends_with(".js") {
            assert!(!text.contains("behavior: 'smooth'"), "{path}");
        }
    }
    assert!(api_assets()["api/api-nav.js"].contains("behavior: 'auto'"));

    // The module is on one page, the class links to itself with a bare fragment.
    assert!(api_html.contains("id=\"m.dom\""));
    assert!(api_html.contains("href=\"#st.Dom\""));
    assert!(files.contains_key("api/0.2.0.html"));
    assert!(files.contains_key("api/0.2.0.pages.json"));
    assert!(!files.contains_key("api/0.2.0/dom/2/index.html"));

    let index_html = generate_api_index(&api_data);
    assert!(index_html.contains("class=\"tab-bar api-lang-bar\""));
    assert!(index_html.contains("selectLanguage"));
}

#[test]
fn a_type_without_an_entry_is_named_and_not_linked() {
    // A type alias has no entry, so a link to it would end nowhere.
    let json = serde_json::json!({
        "0.2.0": {
            "apiversion": 1, "git": "", "date": "",
            "installation": {"languages": {"rust": {"displayName": "Rust"}}},
            "api": {
                "dom": {
                    "classes": {
                        "Dom": {
                            "functions": {
                                "tint": {"fn_args": [{"self": "ref"}], "returns": {"type": "ColorValue"}}
                            }
                        },
                        "ColorValue": {
                            "doc": ["Type alias."],
                            "type_alias": {"target": "usize"}
                        }
                    }
                }
            }
        }
    });
    let api_data: ApiData = serde_json::from_value(json).expect("sample api parses");
    let files = generate_api_site(&api_data, "0.2.0");
    let page = &files["api/0.2.0/dom/index.html"];
    assert!(page.contains("<span class=\"at\" data-raw=\"ColorValue\">ColorValue</span>"));
    assert!(!page.contains("#st.ColorValue"));
    let map: serde_json::Value = serde_json::from_str(&files["api/0.2.0.pages.json"]).unwrap();
    assert_eq!(map["p"][map["c"]["ColorValue"].as_u64().unwrap() as usize], "dom/");
}
