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
fn the_note_at_the_top_is_the_words_of_the_owner_with_the_download_button_and_the_guide_under_it() {
    let builder = builder_link();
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
    let note = &html[html[..note_at].rfind("<div").unwrap()..];
    let note = &note[..note.find("\n        </div>").unwrap() + "\n        </div>".len()];
    assert!(note.starts_with("<div class=\"wg-top-note\" id=\"wg-builder-note\">"), "{note}");
    // the words of the owner, exactly, in a paragraph of their own; the old sentence is gone
    let line = "<p class=\"wg-top-note-text\">Note: Copy the JSON definitions and get a live preview with code exporting in AzBuilder</p>";
    assert_eq!(note.matches(line).count(), 1, "{note}");
    assert_eq!(BUILDER_NOTE, "Note: Copy the JSON definitions and get a live preview with code exporting in AzBuilder");
    for old in ["shows an interface", "lets it be changed", "Download the Azlin", "wg-note wg-top-note"] {
        assert!(!html.contains(old), "the old sentence is still there: `{old}`");
    }
    // under the line, the row of the buttons of the app pages: the primary one downloads, the other one opens the guide
    let row_at = note.find("<p class=\"app-actions\">").expect("the row of the buttons");
    assert!(note.find(line).unwrap() + line.len() < row_at, "the buttons are under the note");
    let row = &note[row_at..note[row_at..].find("</p>").unwrap() + row_at];
    assert_eq!(row.matches("<a ").count(), 2, "{row}");
    let primary = format!("<a class=\"btn btn-primary\" href=\"{}\">Download</a>", builder.releases_href);
    let secondary = format!("<a class=\"btn btn-secondary\" href=\"{}\">AzBuilder Guide</a>", builder.guide_href);
    assert!(row.find(&primary).unwrap() < row.find(&secondary).unwrap(), "download first, the guide beside it: {row}");
    // (the two buttons touch in the markup; the row puts a gap between them)
    let spaced = text_of(&note.replace("</a>", "</a> "));
    assert_eq!(spaced.split_whitespace().collect::<Vec<_>>().join(" "), format!("{BUILDER_NOTE} Download AzBuilder Guide"));
    // the download address is the one the helper gives for the package, the guide address the one of the guide
    assert_eq!(builder.releases_href, apps::releases_href("builder"));
    assert_eq!(builder.guide_href, guide::page_href("architecture/gui-builder"));
    // both are pages of the site. The releases page of the Builder is written by the build of the apps
    let files = apps::pages("0.2.0", "", std::path::Path::new("."), std::path::Path::new("/nonexistent"), &IndexMap::new());
    let path = builder.releases_href.trim_start_matches('/');
    let (_, releases) = files
        .iter()
        .find(|(p, _)| p == path)
        .unwrap_or_else(|| panic!("the site has no page {path}"));
    assert!(releases.contains("Builder"), "{path} is the page of the Builder");
    let map = apps::site_map();
    assert!(map.page("app-builder").is_some_and(|p| p.href == builder.releases_href.trim_end_matches("/releases")));
    // and the guide has the page, in a file that is there: the address is the one the guide gives its own pages
    let pages = guide::get_guide_list();
    let page_of = pages
        .iter()
        .find(|g| guide::page_href(&g.file_name) == builder.guide_href)
        .unwrap_or_else(|| panic!("the guide has no page at {}", builder.guide_href));
    assert!(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("guide/en").join(format!("{}.md", page_of.file_name)).is_file(),
        "{}",
        page_of.file_name
    );
    // the addresses are built by the helpers, not written in the page or in the build
    for (file, source) in PAGE_SOURCES {
        for typed in ["/apps/builder", "/ui/guide"] {
            assert!(!source.contains(typed), "{file} types an address: `{typed}`");
        }
    }
    // a page built without the link has no note
    let bare = page(&Vec::<Card>::new(), &[], &[], &languages(), &|class| format!("/ui/api/0.2.0#st.{class}"), None);
    assert!(!bare.contains("wg-builder-note") && !bare.contains("AzBuilder Guide"));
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
