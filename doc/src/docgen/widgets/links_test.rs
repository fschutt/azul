//! The links of the "Wiring up" section against the generated API pages: every link goes to a
//! page that exists, and to an id that is on it.

use regex::Regex;

use indexmap::IndexMap;

use super::{
    events,
    page::{page, BuilderLink, Card, BUILDER_NOTE},
    related,
    snippets::Language,
    BUILDER_GUIDE, BUILDER_PACKAGE,
};
use crate::{
    api::ApiData,
    docgen::{
        apidocs::{class_hrefs, generate_api_site},
        apps, guide, UI_PATH,
    },
};
use crate::docgen::test_support::api;

fn languages() -> Vec<Language> {
    vec![Language {
        id: "rust".to_string(),
        name: "Rust".to_string(),
        highlight: "rust".to_string(),
        dom: true,
        format: false,
        note: String::new(),
    }]
}

/// The events part of the page, built the way `widgets::build` builds it: the groups of
/// `events.toml`, the lists of `related.toml`, the class map of the API pages.
fn events_part(api: &ApiData, version: &str) -> (Vec<events::Section>, String) {
    let data = api.get_version(version).expect("version");
    let related = related::resolve(
        data,
        &related::load(&related::path()).unwrap_or_else(|e| panic!("{e}")),
        &events::event_names(data),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let sections = events::sections(
        data,
        &events::load(&events::path()).unwrap_or_else(|e| panic!("{e}")),
        &related,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let hrefs = class_hrefs(api, version);
    let class_href = |class: &str| {
        hrefs
            .get(class)
            .cloned()
            .unwrap_or_else(|| panic!("no address for {class}"))
    };
    let html = page(&Vec::<Card>::new(), &[], &sections, &languages(), &class_href, None);
    (sections, html)
}

#[test]
fn every_link_of_the_events_resolves_to_an_existing_page_and_an_id_on_it() {
    let api = api();
    let version = api.get_latest_version_str().expect("a version").to_string();
    let (sections, html) = events_part(&api, &version);
    let files = generate_api_site(&api, &version);
    let start = html.find("id=\"g-wiring-up\"").expect("the Wiring up section");
    let end = html[start..].find("</main>").expect("the main element ends");
    let section = &html[start..start + end];
    let href = Regex::new(r#"<a href="([^"]+)""#).unwrap();
    let (mut variants, mut methods, mut filter_links) = (0, 0, 0);
    let mut seen = std::collections::BTreeSet::new();
    for c in href.captures_iter(section) {
        let link = &c[1];
        let (path, id) = link
            .split_once('#')
            .unwrap_or_else(|| panic!("`{link}` has no id"));
        // the page: `/ui/api/0.2.0/css/` is the file `api/0.2.0/css/index.html`
        let key = format!(
            "{}index.html",
            path.strip_prefix(&format!("{UI_PATH}/"))
                .unwrap_or_else(|| panic!("`{link}` is not below {UI_PATH}"))
        );
        let page = files
            .get(&key)
            .unwrap_or_else(|| panic!("`{link}`: there is no page {key}"));
        assert!(
            page.contains(&format!(" id=\"{id}\"")),
            "`{link}`: page {key} has no id `{id}`"
        );
        if id.starts_with("v.") {
            filter_links += 1;
        }
        if seen.insert(link.to_string()) {
            if id.starts_with("v.") {
                variants += 1;
            } else if id.starts_with("CallbackInfo.") {
                methods += 1;
            } else {
                panic!("`{link}` is neither a variant nor a method");
            }
        }
    }
    // a link for each filter name and each method of the page
    let filters: usize = sections
        .iter()
        .flat_map(|s| s.bullets.iter())
        .map(|b| b.filters.len())
        .sum();
    assert_eq!(filter_links, filters, "one link for each filter");
    assert!(variants >= 200, "{variants} different variant links");
    assert!(methods >= 100, "{methods} different method links");
    println!("links: {variants} different variant links, {methods} different method links, all resolved");
}

#[test]
fn the_pages_come_from_the_class_map_of_the_api_pages() {
    let api = api();
    let version = api.get_latest_version_str().expect("a version").to_string();
    let (sections, html) = events_part(&api, &version);
    let files = generate_api_site(&api, &version);
    let map: serde_json::Value = serde_json::from_str(&files[&format!("api/{version}.pages.json")])
        .expect("pages.json is JSON");
    let slug_of = |class: &str| -> String {
        let n = map["c"][class]
            .as_u64()
            .unwrap_or_else(|| panic!("{class} is not in the class map")) as usize;
        map["p"][n].as_str().expect("a slug").to_string()
    };
    // a filter links to the page the map gives its enum, a method to the page of CallbackInfo
    let prefix = format!("{UI_PATH}/api/{version}/");
    for f in sections
        .iter()
        .flat_map(|s| s.bullets.iter())
        .flat_map(|b| b.filters.iter())
    {
        let link = format!(
            "{prefix}{}#v.{}.{}\"",
            slug_of(&f.class),
            f.class,
            f.variant
        );
        assert!(html.contains(&link), "no link {link}");
    }
    let method = format!("{prefix}{}#CallbackInfo.get_pen_pressure\"", slug_of("CallbackInfo"));
    assert!(html.contains(&method), "no link {method}");
}

const PAGE_SOURCES: [(&str, &str); 2] = [
    ("page.rs", include_str!("page.rs")),
    ("mod.rs", include_str!("mod.rs")),
];

/// The note, built the way `widgets::build` builds it: the addresses come from the two helpers.
fn builder_link() -> BuilderLink {
    BuilderLink {
        releases_href: apps::releases_link(BUILDER_PACKAGE).unwrap_or_else(|e| panic!("{e}")),
        guide_href: guide::guide_link(BUILDER_GUIDE).unwrap_or_else(|e| panic!("{e}")),
    }
}

/// The text of some html: what is between the tags.
fn text_of(html: &str) -> String {
    html.split('<').filter_map(|part| part.split_once('>').map(|(_, t)| t)).collect()
}

#[test]
fn the_helpers_that_give_the_addresses_refuse_a_page_that_is_not_there() {
    assert!(apps::releases_link("AzNothing").unwrap_err().contains("no app"));
    assert_eq!(apps::releases_href("builder"), "/apps/builder/releases");
    assert_eq!(apps::releases_link(BUILDER_PACKAGE).unwrap(), "/apps/builder/releases");
    assert!(guide::guide_link("architecture/nothing-here").unwrap_err().contains("no page"));
    assert_eq!(guide::guide_link(BUILDER_GUIDE).unwrap(), guide::page_href(BUILDER_GUIDE));
    assert_eq!(guide::page_href("hello-world/rust"), format!("{UI_PATH}/guide/hello-world/rust"));
}
