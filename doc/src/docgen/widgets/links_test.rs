//! The links of the "Wiring up" section against the generated API pages: every link goes to a
//! page that exists, and to an id that is on it.

use regex::Regex;

use indexmap::IndexMap;

use super::{
    events,
    page::{page, BuilderLink, Card},
    related,
    snippets::Language,
};
use crate::{
    api::ApiData,
    docgen::{
        apidocs::{class_hrefs, generate_api_site},
        apps, UI_PATH,
    },
};

fn api() -> ApiData {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("api.json");
    ApiData::from_str(&std::fs::read_to_string(path).expect("api.json")).expect("parses")
}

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

#[test]
fn the_note_at_the_top_says_what_the_builder_does_and_links_its_releases_page() {
    let (name, href) = apps::releases_link("AzBuilder").unwrap_or_else(|e| panic!("{e}"));
    let builder = BuilderLink { name, href: href.clone() };
    let html = page(
        &Vec::<Card>::new(),
        &[],
        &[],
        &languages(),
        &|class| format!("/ui/api/0.2.0#st.{class}"),
        Some(&builder),
    );
    // one note, in the main part, above the sidebar and the sections: the first thing under the title
    assert_eq!(html.matches("id=\"wg-builder-note\"").count(), 1);
    let note_at = html.find("id=\"wg-builder-note\"").unwrap();
    assert!(html.find("<h1>Widgets</h1>").unwrap() < note_at);
    assert!(note_at < html.find("class=\"wg-layout\"").unwrap());
    assert!(note_at < html.find("<aside class=\"wg-side\"").unwrap());
    let note = &html[html[..note_at].rfind("<p").unwrap()..note_at + html[note_at..].find("</p>").unwrap() + 4];
    assert!(note.starts_with("<p class=\"wg-note wg-top-note\""), "the style of the other notes: {note}");
    // two short sentences in plain words, and the link
    let text = note.split('<').filter_map(|part| part.split_once('>').map(|(_, t)| t)).collect::<String>();
    assert_eq!(text.matches(". ").count() + usize::from(text.ends_with('.')), 2, "{text}");
    assert!(text.split_whitespace().count() <= 30, "{text}");
    assert!(text.starts_with("The Azlin Builder shows an interface as a live preview"), "{text}");
    assert_eq!(note.matches("<a href=").count(), 1);
    assert!(note.contains(&format!("<a href=\"{href}\">Download the Azlin Builder</a>")), "{note}");
    // the note claims what the Builder does today, and nothing of a step that does not exist yet
    for word in ["paste", "copy", "clipboard", "drag", "from this page", "these widgets"] {
        assert!(!text.to_lowercase().contains(word), "`{word}` is a claim of a feature that is not built: {text}");
    }
    // the address is the one of a page of the site: the releases page of the Builder is written
    let files = apps::pages("0.2.0", "", std::path::Path::new("."), std::path::Path::new("/nonexistent"), &IndexMap::new());
    let path = href.trim_start_matches('/');
    let (_, releases) = files
        .iter()
        .find(|(p, _)| p == path)
        .unwrap_or_else(|| panic!("the site has no page {path}"));
    assert!(releases.contains("Builder"), "{path} is the page of the Builder");
    // and it is public: the site map links the app, so the page is in the navigation and the sitemap
    let map = apps::site_map();
    assert!(map.page("app-builder").is_some_and(|p| p.href == href.trim_end_matches("/releases")));
    // the address is built from the site map, not typed in the page or in the build
    for (file, source) in PAGE_SOURCES {
        assert!(!source.contains("/apps/builder"), "{file} types the address of the Builder");
    }
    // a page built without the link has no note
    let bare = page(&Vec::<Card>::new(), &[], &[], &languages(), &|class| format!("/ui/api/0.2.0#st.{class}"), None);
    assert!(!bare.contains("wg-builder-note"));
}

#[test]
fn a_package_that_is_no_public_app_has_no_releases_link() {
    assert!(apps::releases_link("AzNothing").unwrap_err().contains("no app"));
    assert_eq!(apps::releases_href("builder"), "/apps/builder/releases");
}
