use super::*;
use crate::dllgen::demo_apps::{cell, columns_of, release_name, Cell, Platform};
use crate::docgen::heading_scale_test::{rule_of, APPS, FLORA};

fn manifest() -> Manifest {
    Manifest::embedded()
}

fn app<'a>(m: &'a Manifest, package: &str) -> &'a App {
    m.app(package)
        .unwrap_or_else(|| panic!("{package} is not in the demo list"))
}

/// The apps of the demo list that are in no group of the site map: the hidden demos.
const HIDDEN: [&str; 18] = [
    "AzWidgets",
    "AzMaps",
    "AzPaint",
    "AzCalculator",
    "AzClock",
    "AzDashboard",
    "AzERP",
    "AzWorkspace",
    "AzMonitor",
    "AzMusic",
    "AzNews",
    "AzPdf",
    "AzPhoto",
    "AzPlayer",
    "AzReader",
    "AzSetup",
    "AzTerm",
    "AzVideoCut",
];

#[test]
fn every_app_of_a_group_is_an_app_of_the_demo_list_and_stands_in_one_group() {
    let map = site_map();
    let m = manifest();
    let mut seen = Vec::new();
    for group in &map.app_groups {
        for listed in &group.apps {
            assert!(m.app(&listed.package).is_some(), "{} is no app of the demo list", listed.package);
            assert!(!seen.contains(&listed.package), "{} is in two groups", listed.package);
            seen.push(listed.package.clone());
        }
    }
}

#[test]
fn the_menu_has_the_groups_and_the_apps_of_the_owner_in_his_order() {
    let map = site_map();
    assert!(map.validate().is_empty(), "{:?}", map.validate());
    let workspace = map.product("workspace").unwrap();
    let menu: Vec<(&str, Vec<&str>)> = workspace
        .groups
        .iter()
        .map(|g| (g.title.as_str(), g.pages.iter().map(|p| p.title.as_str()).collect()))
        .collect();
    assert_eq!(
        menu,
        vec![
            ("Suite", vec!["Overview", "Workspace", "Apps", "FAQ", "Blog"]),
            ("Workspace", vec!["Drive", "Mail", "Meet", "Chat", "Writer", "Sheets", "Present"]),
            ("Collaboration", vec!["Calendar", "Notes", "Tasks", "Contacts", "Passwords"]),
            ("Development", vec!["Code", "Review", "Review Companion", "Builder"]),
        ]
    );
}

#[test]
fn the_entries_of_the_suite_go_to_the_home_page_the_app_of_the_suite_the_apps_the_faq_and_the_blog() {
    let map = site_map();
    let suite = &map.product("workspace").unwrap().groups[0];
    let hrefs: Vec<&str> = suite.pages.iter().map(|p| p.href.as_str()).collect();
    assert_eq!(hrefs, ["/", "/apps/workspace", "/apps", "/#faq", "/blog"]);
    // The entry Workspace is the page of the app of the suite and stands where that page marks itself.
    let own = map.suite_app().expect("the map names the app of the suite");
    let workspace = &suite.pages[1];
    assert_eq!(workspace.href, format!("/apps/{}", own.slug));
    assert_eq!(workspace.id, format!("app-{}", own.slug));
}

#[test]
fn the_names_of_the_menu_map_to_these_apps() {
    let map = site_map();
    let m = manifest();
    let pages: Vec<(String, String)> = map
        .app_groups
        .iter()
        .flat_map(|g| g.apps.iter())
        .map(|a| (a.name.clone(), slug(&map, app(&m, &a.package))))
        .collect();
    let want = |name: &str, slug: &str| {
        assert!(pages.contains(&(name.to_string(), slug.to_string())), "{name} -> {slug}: {pages:?}");
    };
    want("Writer", "docs");
    want("Sheets", "sheets");
    want("Present", "present");
    want("Review Companion", "companion");
    want("Passwords", "passwords");
    want("Drive", "drive");
    want("Chat", "chat");
    assert!(!pages.iter().any(|(name, _)| name == "Reader" || name == "Show"), "the Reader is a hidden demo and Present is no Show: {pages:?}");
}

#[test]
fn an_app_in_no_group_is_a_hidden_demo_and_nothing_names_it() {
    let map = site_map();
    let m = manifest();
    let hidden: Vec<&str> = m
        .apps
        .iter()
        .filter(|a| !is_listed(&map, a))
        .map(|a| a.package.as_str())
        .collect();
    // The app of the suite, once the map has one, is listed and not hidden.
    let expected: Vec<&str> = HIDDEN
        .iter()
        .copied()
        .filter(|p| map.suite_app().is_none_or(|s| s.package != *p))
        .collect();
    assert_eq!(hidden, expected, "the apps that are not in a group");
    let index = index_html(&map, &m);
    let menu = crate::docgen::azlin_nav("workspace");
    let paths = hidden_paths();
    // the apps that stand in a group with `linked = false` have no link either: their addresses are hidden too
    let unlinked: Vec<&str> = map
        .app_groups
        .iter()
        .flat_map(|g| g.apps.iter())
        .filter(|a| !a.linked)
        .map(|a| a.package.as_str())
        .collect();
    assert_eq!(paths.len(), expected.len() + unlinked.len());
    for package in expected {
        let path = format!("/apps/{}", slug(&map, app(&m, package)));
        assert!(paths.contains(&path), "{path}");
        assert!(!index.contains(&format!("href=\"{path}\"")), "the list of apps names {path}");
        assert!(!menu.contains(&format!("href=\"{path}\"")), "the menu or the drawer names {path}");
        assert!(map.product_of(&format!("app-{}", slug(&map, app(&m, package)))).is_none(), "{package} is in the site map");
    }
}

#[test]
fn every_listed_app_is_in_the_menu_the_drawer_and_the_list() {
    let map = site_map();
    let m = manifest();
    let index = index_html(&map, &m);
    let menu = crate::docgen::azlin_nav("workspace");
    for a in map.app_groups.iter().flat_map(|g| g.apps.iter()) {
        let path = format!("/apps/{}", slug(&map, app(&m, &a.package)));
        if a.linked {
            assert!(index.contains(&format!("href=\"{path}\"")), "{path} is not in the list");
            assert!(menu.contains(&format!("href=\"{path}\"")), "{path} is not in the menu");
        } else {
            // an app that is not linked has its name in both, as plain text
            let plain = format!("<li><span class=\"fl-plain\">{}</span></li>", esc(&a.name));
            assert!(index.contains(&plain), "{} is not in the list as plain text", a.name);
            assert_eq!(menu.matches(&plain).count(), 2, "{} is in the flyover and the drawer as plain text", a.name);
            assert!(!index.contains(&path) && !menu.contains(&path), "{path} is linked");
        }
    }
}

#[test]
fn the_pages_of_a_hidden_demo_are_written_with_noindex_and_the_others_are_not() {
    let all = pages("0.2.0", "", Path::new("."), Path::new("/nonexistent"), &IndexMap::new());
    let get = |name: &str| all.iter().find(|(p, _)| p == name).map(|(_, h)| h.as_str()).unwrap_or_else(|| panic!("{name} is not written"));
    for name in ["apps/paint", "apps/paint/releases", "apps/paint/docs", "apps/widgets", "apps/reader", "apps/reader/releases", "apps/reader/docs", "apps/erp", "apps/term", "apps/maps"] {
        let html = get(name);
        assert!(html.contains(NOINDEX), "{name} has no noindex");
        assert!(html.contains("<h1"), "{name} is a real page");
    }
    for name in ["apps/review", "apps/review/releases", "apps/review/docs", "apps/docs", "apps", "apps/builder", "apps/builder/releases", "apps/builder/docs", "apps/present", "apps/present/releases", "apps/passwords"] {
        assert!(!get(name).contains("noindex"), "{name} must stay indexable");
    }
}

#[test]
fn a_hidden_demo_is_recognised_by_its_address_and_the_pages_below_it() {
    let hidden = vec!["/apps/paint".to_string()];
    assert!(is_hidden_path(&hidden, "/apps/paint"));
    assert!(is_hidden_path(&hidden, "/apps/paint/releases"));
    assert!(!is_hidden_path(&hidden, "/apps/paintbrush"), "only an address that is the same or below it");
    assert!(!is_hidden_path(&hidden, "/apps/review"));
}

#[test]
fn the_slugs_are_unique_and_the_front_page_apps_have_their_own() {
    let map = site_map();
    let m = manifest();
    let mut slugs: Vec<String> = m.apps.iter().map(|a| slug(&map, a)).collect();
    slugs.sort();
    let before = slugs.len();
    slugs.dedup();
    assert_eq!(slugs.len(), before, "two apps share a slug");
    assert_eq!(slug(&map, app(&m, "AzWriter")), "docs");
    assert_eq!(slug(&map, app(&m, "AzSheets")), "sheets");
    assert_eq!(slug(&map, app(&m, "AzShow")), "present");
    assert_eq!(slug(&map, app(&m, "AzReview")), "review");
}

#[test]
fn the_front_page_apps_are_apps_of_the_demo_list() {
    let m = manifest();
    for f in &site_map().front_apps {
        assert!(
            m.app(&f.package).is_some(),
            "{} is no app of the demo list",
            f.package
        );
    }
}

#[test]
fn an_app_that_exists_only_as_a_qa_build_is_on_no_page() {
    let all: String = pages("0.2.0", "", Path::new("."), Path::new("/nonexistent"), &IndexMap::new())
        .into_iter()
        .map(|(_, h)| h)
        .collect();
    assert!(!all.contains("AzSelfTest"));
}

#[test]
fn the_index_lists_the_apps_of_every_group_and_shows_no_label() {
    let map = site_map();
    let m = manifest();
    let html = index_html(&map, &m);
    for group in &map.app_groups {
        assert!(html.contains(&format!("<h2>{}</h2>", group.title)), "{}", group.title);
        for listed in group.apps.iter().filter(|a| a.linked) {
            assert!(
                html.contains(&format!(
                    "<a href=\"/apps/{}\">{}</a>",
                    slug(&map, app(&m, &listed.package)),
                    esc(&listed.name)
                )),
                "{}",
                listed.package
            );
        }
        for listed in group.apps.iter().filter(|a| !a.linked) {
            assert!(html.contains(&format!("<li><span class=\"fl-plain\">{}</span></li>", esc(&listed.name))), "{}", listed.package);
        }
    }
    assert!(!html.contains("app-label") && !html.contains(">Demo<"), "no chip beside an app");
}

#[test]
fn the_page_of_an_app_has_the_title_the_main_button_the_links_and_the_full_list_in_that_order() {
    let map = site_map();
    let m = manifest();
    let a = app(&m, "AzReview");
    let mut c = copy();
    c.web = Some("https://review.azlin.io".to_string());
    let html = app_html(&map, a, "0.2.0", &[], Some(&c));
    assert!(html.contains("<h1 id=\"hero-heading\">Review</h1>"));
    assert!(html.contains("<title>Review - Azlin</title>"));
    assert!(!html.contains("app-label") && !html.contains(">Demo<"), "the title has no chip");
    let at = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("{needle} in {html}"));
    assert!(at("</h1>") < at("A description of the app."), "the description is under the title");
    assert!(at("A description of the app.") < at("class=\"btn btn-primary app-main\""), "the main button is under the description");
    assert!(at("class=\"btn btn-primary app-main\"") < at("<a class=\"app-web\""), "the Web link follows the button");
    assert!(at("<a class=\"app-web\"") < at("<p class=\"app-links\">"), "the links come after the Web link");
    assert_eq!(html.matches("class=\"btn btn-primary app-main\"").count(), 1, "one download button");
    assert!(at("<p class=\"app-links\">") < at("<h2 id=\"downloads\">Downloads</h2>"), "the full list comes after the links");
    assert!(
        html.contains("<p class=\"app-links\"><a href=\"/apps/review/releases\">Releases</a> <a href=\"/apps/review/docs\">Documentation</a></p>"),
        "{html}"
    );
    assert!(
        html.contains("<h4>Linux</h4><p class=\"docs-card-file\">AzReview-linux.tar.gz</p></a>"),
        "the list has every file: {html}"
    );
    assert!(!html.contains("app-dl-row") && !html.contains("<select"), "no row and no dropdown: {html}");
    assert!(!html.contains(">Docs</a>"), "the link says Documentation");
}

#[test]
fn a_page_links_only_builds_that_exist() {
    let m = manifest();
    let map = site_map();
    for a in &m.apps {
        let html = downloads_html("0.2.0", a);
        let links = html.matches("<a class=\"docs-card\" ").count();
        let built = columns_of(a)
            .into_iter()
            .filter(|c| matches!(cell(a, *c), Cell::Download { .. }))
            .count();
        assert_eq!(links, built, "{}", a.package);
        let _ = slug(&map, a);
    }
}

#[test]
fn the_releases_page_lists_the_version_and_the_builds_and_no_other_text() {
    let map = site_map();
    let m = manifest();
    let html = releases_html(&map, app(&m, "AzReview"), "0.2.0", None, "");
    assert!(html.contains("<h1 id=\"hero-heading\">Review releases</h1>"));
    assert!(html.contains("<h2>Downloads</h2>"));
    assert!(html.contains("AzReview-linux"), "{html}");
}

#[test]
fn the_docs_page_holds_the_readme_when_there_is_one_and_nothing_invented() {
    let map = site_map();
    let m = manifest();
    let a = app(&m, "AzReview");
    let with = docs_html(&map, a, Some("# Using it\n\nOpen a file."), &[], None);
    assert!(
        with.contains("<h1>Review</h1>") && with.contains("<title>Review - Azlin</title>"),
        "{with}"
    );
    assert!(!with.contains("Review documentation"), "{with}");
    assert!(
        with.contains("<h1>Using it</h1>") && with.contains("pen a file."),
        "{with}"
    );
    let without = docs_html(&map, a, None, &[], None);
    assert!(
        without.contains("<div class=\"app-readme\">\n</div>"),
        "{without}"
    );
}

#[test]
fn the_strip_shows_the_phone_first_then_the_desktop_in_one_focusable_scroller() {
    let screens = vec![
        Screen {
            platform: "desktop".into(),
            file: "desktop-1.webp".into(),
            width: 1280,
            height: 800,
            alt: "A document on the desktop".into(),
            name: String::new(),
            key: None,
            strip: true,
        },
        Screen {
            platform: "mobile".into(),
            file: "mobile-1.webp".into(),
            width: 390,
            height: 844,
            alt: "A document on a phone".into(),
            name: String::new(),
            key: None,
            strip: true,
        },
    ];
    let html = strip_html("Azlin Docs", "docs", &screens);
    assert!(
        html.starts_with(
            "<div class=\"shots\" tabindex=\"0\" role=\"region\" aria-label=\"Azlin Docs\">"
        ),
        "{html}"
    );
    let phone = html.find("mobile-1.webp").unwrap();
    let desktop = html.find("desktop-1.webp").unwrap();
    assert!(phone < desktop, "{html}");
    assert!(html.contains("src=\"/apps/docs/mobile-1.webp\" alt=\"A document on a phone\" width=\"390\" height=\"844\" loading=\"lazy\""), "{html}");
}

#[test]
fn without_screens_there_is_no_strip() {
    assert_eq!(strip_html("A", "a", &[]), "");
}

#[test]
fn the_app_hero_uses_the_first_real_mobile_and_desktop_screens_with_their_own_metadata() {
    let mut mobile = screen("mobile", "mobile-1.webp", "notes", false);
    mobile.alt = "Notes on a phone".to_string();
    let mut desktop = screen("desktop", "desktop-1.webp", "chart", false);
    desktop.alt = "A chart on a desktop".to_string();
    let other_desktop = screen("desktop", "desktop-2.webp", "other", true);
    let mut screens = placeholder_screens();
    screens.extend([desktop, mobile, other_desktop]);

    let html = app_hero_html("Review", "review", &screens);
    assert!(html.starts_with("<figure class=\"hero-devices hero-devices-pair\">\n"), "{html}");
    assert_eq!(html.matches("<img class=\"hero-devices-img ").count(), 2, "{html}");
    assert!(html.contains(
        "<img class=\"hero-devices-img hero-devices-img-mobile\" src=\"/apps/review/mobile-1.webp\" alt=\"Notes on a phone\" width=\"412\" height=\"891\" loading=\"eager\" decoding=\"async\">"
    ), "{html}");
    assert!(html.contains(
        "<img class=\"hero-devices-img hero-devices-img-desktop\" src=\"/apps/review/desktop-1.webp\" alt=\"A chart on a desktop\" width=\"1280\" height=\"800\" loading=\"eager\" fetchpriority=\"high\" decoding=\"async\">"
    ), "{html}");
    assert!(html.find("mobile-1.webp").unwrap() < html.find("desktop-1.webp").unwrap(), "the phone stands first: {html}");
    assert!(!html.contains("placeholder-") && !html.contains("desktop-2.webp"), "{html}");
}

#[test]
fn the_app_hero_is_desktop_only_without_a_real_mobile_screen() {
    let mut screens = vec![placeholder_screens().remove(0)];
    let mut desktop = screen("desktop", "desktop-1.webp", "layouts", false);
    desktop.alt = "Drive layouts on a desktop".to_string();
    screens.push(desktop);

    let html = app_hero_html("Drive", "drive", &screens);
    assert_eq!(html.matches("<img class=\"hero-devices-img ").count(), 1, "{html}");
    assert!(html.contains("hero-devices-img-desktop") && html.contains("Drive layouts on a desktop"), "{html}");
    assert!(html.contains("loading=\"eager\" fetchpriority=\"high\""), "{html}");
    assert!(!html.contains("hero-devices-img-mobile") && !html.contains("hero-devices-empty"), "{html}");
}

#[test]
fn the_app_hero_keeps_the_empty_panel_without_real_screens() {
    for screens in [Vec::new(), placeholder_screens()] {
        let html = app_hero_html("Review", "review", &screens);
        assert_eq!(html, super::super::hero_devices::placeholder_html());
        assert!(!html.contains("<img"), "{html}");
    }
}

#[test]
fn the_app_hero_falls_back_to_a_semantic_escaped_alt_text() {
    let mut desktop = screen("desktop", "desktop.webp", "home", true);
    desktop.alt.clear();
    let html = app_hero_html("Review & Notes", "review", &[desktop]);
    assert!(html.contains("alt=\"Review &amp; Notes on desktop\""), "{html}");
}

#[test]
fn the_responsive_app_hero_stylesheet_is_loaded_and_sizes_the_pair() {
    let map = site_map();
    let m = manifest();
    let html = app_html(&map, app(&m, "AzReview"), "0.2.0", &job_screens(), None);
    assert!(html.contains("<style>") && html.contains(".hero .hero-devices-pair"), "{html}");
    let css = APPS;
    for rule in [
        "display: flex",
        "align-items: flex-end",
        ".hero-devices-pair .hero-devices-img-mobile { flex: var(--fl-shot-mobile); }",
        ".hero-devices-pair .hero-devices-img-desktop { flex: var(--fl-shot-desktop); }",
        "@media (max-width: 520px)",
        ".hero-devices-pair .hero-devices-img-mobile:not(:only-child) { display: none; }",
    ] {
        assert!(css.contains(rule), "apps.css lost `{rule}`");
    }
    // the share of the two pictures is written once, in flora.css, and the pair of the feature sections reads it too
    assert!(FLORA.contains("--fl-shot-mobile: 489 1 0;"), "flora.css lost the share of the phone picture");
    assert!(FLORA.contains("--fl-shot-desktop: 1600 1 0;"), "flora.css lost the share of the desktop picture");
    assert!(FLORA.contains(".app-feature-shots-pair .app-feature-shot-mobile { flex: var(--fl-shot-mobile); }"));
    assert!(FLORA.contains(".app-feature-shots-pair .app-feature-shot-desktop { flex: var(--fl-shot-desktop); }"));
}

#[test]
fn the_screens_file_of_the_job_is_read_and_a_missing_one_is_no_screens() {
    let dir = tempfile::tempdir().unwrap();
    assert!(screens_of(dir.path(), "docs").is_empty());
    std::fs::create_dir_all(dir.path().join("docs")).unwrap();
    std::fs::write(
        dir.path().join("docs/screens.json"),
        r#"{"schema":1,"slug":"docs","screens":[{"id":"a","platform":"mobile","name":"x","alt":"y","file":"mobile-1.webp","width":390,"height":844,"scale":2}]}"#,
    )
    .unwrap();
    let screens = screens_of(dir.path(), "docs");
    assert_eq!(screens.len(), 1);
    assert_eq!((screens[0].width, screens[0].height), (390, 844));
}

fn cards(text: &dyn Fn(&str) -> String) -> String {
    front_cards_html(&site_map(), Path::new("/nonexistent"), "0.2.0", text, &|_| None)
}

fn cards_with_screens(text: &dyn Fn(&str) -> String) -> String {
    let map = site_map();
    let dir = tempfile::tempdir().unwrap();
    for f in map.front_apps.iter().filter(|f| !f.suite) {
        let app_dir = dir.path().join(&f.slug);
        std::fs::create_dir_all(&app_dir).unwrap();
        std::fs::write(
            app_dir.join("screens.json"),
            r#"{"screens":[{"id":"mobile-1","platform":"mobile","file":"mobile-1.webp","width":412,"height":891}]}"#,
        )
        .unwrap();
    }
    front_cards_html(&map, dir.path(), "0.2.0", text, &|_| None)
}

/// The heading of a card: the name and the Beta marker of the product.
fn heading(name: &str) -> String {
    format!("<h3>{name} <span class=\"pill\">Beta</span></h3>")
}

#[test]
fn an_entry_of_the_front_page_is_one_card_with_its_buttons_at_the_end_of_it() {
    let html = cards(&|_| String::new());
    for (name, slug) in [
        ("Azlin Docs", "docs"),
        ("Azlin Sheets", "sheets"),
        ("Azlin Present", "present"),
    ] {
        assert!(html.contains(&heading(name)), "{name}");
        let entry = html
            .split("<div class=\"app-entry\">")
            .find(|e| e.contains(&heading(name)))
            .unwrap();
        let card_end = entry.find("</article>").unwrap();
        let (card, below) = entry.split_at(card_end);
        assert!(card.contains("class=\"shots\""), "the strip is in the card: {name}");
        // The row stands in the box of the name, under the strip: the same left edge as the name and the text, by construction.
        assert!(
            card.contains(&format!(
                "<a class=\"btn btn-primary\" href=\"/apps/{slug}\">Download</a>"
            )),
            "{name}: the buttons are in the card: {card}"
        );
        assert!(
            card.find("<h3>").unwrap() < card.find("class=\"shots\"").unwrap()
                && card.find("class=\"shots\"").unwrap() < card.find("class=\"app-actions\"").unwrap(),
            "{name}: the name, the strip, then the buttons"
        );
        assert!(!below.contains("Download") && !below.contains("app-actions"), "{name}: nothing of the buttons is outside the card: {below}");
    }
}

#[test]
fn the_row_of_buttons_of_a_card_has_no_left_edge_of_its_own() {
    // A row that has a margin or a padding at its left stands off the name above it. The one rule of the row may not set one, and
    // no rule of a card does.
    let css = FLORA;
    for selector in [".app-actions {", ".app-card .app-actions {", ".app-card .shots {"] {
        let rule = rule_of(css, selector);
        for forbidden in ["margin-left", "padding-left", "padding:", "left:", "transform"] {
            assert!(!rule.contains(forbidden), "{selector} sets `{forbidden}`: {rule}");
        }
        assert!(!rule.contains("margin: 14px 0 0 ") && !rule.contains("margin: 0 0 0 "), "{rule}");
    }
    // The card pads its content once, with one padding that the name, the text, the strip and the row all share.
    assert!(rule_of(css, ".feature-card {").contains("padding: 32px"));
}

#[test]
fn the_text_of_a_card_stands_above_its_strip() {
    let html = cards_with_screens(&|package| format!("<p>text of {package}</p>"));
    for package in ["AzWriter", "AzSheets", "AzShow"] {
        let text = format!("<p>text of {package}</p>");
        let entry = html
            .split("<div class=\"app-entry\">")
            .find(|e| e.contains(&text))
            .unwrap_or_else(|| panic!("{package}"));
        assert!(
            entry.find(&text).unwrap() < entry.find("class=\"shots\"").unwrap(),
            "{package}"
        );
        assert!(
            entry.find("<h3>").unwrap() < entry.find(&text).unwrap(),
            "{package}: the name comes first"
        );
    }
}

/// The address of the web version by the rule of the data: `https://<name>.azlin.io`.
fn web_of_package(map: &SiteMap, package: &str) -> Option<String> {
    Some(crate::docgen::app_copy::web_address(map, package))
}

#[test]
fn every_app_that_exists_has_a_card_with_the_beta_marker_its_page_and_its_web_link() {
    let map = site_map();
    let html = front_cards_html(
        &map,
        Path::new("/nonexistent"),
        "0.2.0",
        &|_| String::new(),
        &|package| web_of_package(&map, package),
    );
    let names: Vec<&str> = map.front_apps.iter().map(|f| f.name.as_str()).collect();
    for name in [
        "Azlin Docs", "Azlin Sheets", "Azlin Present", "Meet", "Calendar", "Drive", "Mail", "Notes",
        "Tasks", "Contacts",
    ] {
        assert!(names.contains(&name), "{name} has no card");
    }
    // The app of the suite has a section above the cards, not a card.
    let cards: Vec<&FrontApp> = map.front_apps.iter().filter(|f| !f.suite).collect();
    assert_eq!(html.matches("<div class=\"app-entry\">").count(), cards.len());
    for front in cards {
        let entry = html
            .split("<div class=\"app-entry\">")
            .find(|e| e.contains(&heading(&front.name)))
            .unwrap_or_else(|| panic!("{}: no card", front.name));
        assert!(
            entry.contains(&format!(
                "<a class=\"btn btn-primary\" href=\"/apps/{}\">Download</a>",
                front.slug
            )),
            "{}: the link to its page",
            front.name
        );
        let href = crate::docgen::app_copy::web_address(&map, &front.package);
        assert!(
            entry.contains(&format!(
                "<a class=\"app-web\" href=\"{href}\" target=\"_blank\" rel=\"noopener\" aria-label=\"Open {} on the web (external link)\"",
                front.name
            )),
            "{}: the Web link to {href}",
            front.name
        );
        assert!(!entry.contains("Coming soon"), "{}", front.name);
    }
    assert!(html.contains("href=\"https://meet.azlin.io\""));
}

/// The Web link is an external link, it has an accessible name and a tooltip, and its arrow is an
/// icon: the screen reader skips it and no arrow letter stands in the text.
#[test]
fn the_web_link_is_external_has_a_name_and_a_tooltip_and_its_arrow_is_an_icon() {
    let link = crate::docgen::app_copy::web_link_html("Meet", "https://meet.azlin.io");
    assert!(link.contains("href=\"https://meet.azlin.io\""), "{link}");
    assert!(link.contains("target=\"_blank\" rel=\"noopener\""), "{link}");
    assert!(
        link.contains("aria-label=\"Open Meet on the web (external link)\""),
        "{link}"
    );
    assert!(link.contains("title=\"Open Meet on the web (external link)\""), "{link}");
    assert!(link.contains(">Web<svg"), "the word, then the icon: {link}");
    assert!(link.contains("<svg class=\"app-web-icon\"") && link.contains("aria-hidden=\"true\""));
    assert!(!link.contains('\u{2197}') && !link.contains("&#8599;") && !link.contains("&uarr;"));
}

#[test]
fn the_main_page_of_an_app_carries_the_web_link_and_its_docs_its_releases_and_the_list_do_not() {
    let map = site_map();
    let m = manifest();
    let a = app(&m, "AzReview");
    let mut c = copy();
    c.web = Some("https://review.azlin.io".to_string());
    let link = "<a class=\"app-web\" href=\"https://review.azlin.io\"";
    let page = app_html(&map, a, "0.2.0", &[], Some(&c));
    assert!(page.contains(link), "{page}");
    assert!(
        page.find(link).unwrap() < page.find("<section class=\"app-section\">").unwrap(),
        "the link is in the header, above the page"
    );
    // the docs and the releases have no Web link, whatever the address: the Download button is not there
    for (name, html) in [
        ("releases", releases_html(&map, a, "0.2.0", Some(&c), "")),
        ("docs", docs_html(&map, a, None, &[], Some(&c))),
    ] {
        assert!(!html.contains("app-web") && !html.contains("review.azlin.io"), "{name}: {html}");
    }
    // the list names the apps and links their pages: it has no Web link, for an app with an address either
    let list = index_html(&map, &m);
    assert!(!list.contains("app-web"), "{list}");
    assert!(list.contains("<li><a href=\"/apps/review\">Review</a></li>"), "{list}");
    // no address, no link
    assert!(!app_html(&map, a, "0.2.0", &[], None).contains("app-web"));
}

/// The cards are made from the data. The hand-written cards, the Coming soon pill and its style
/// are gone from the template, and the FAQ says that the apps are in beta.
#[test]
fn the_template_of_the_front_page_holds_no_hand_written_cards_and_no_coming_soon() {
    // the words of the template are keys: the page as English reads them
    let template = crate::l10n::fill(include_str!("../../templates/azlin-index.template.html"));
    assert_eq!(template.matches("<!-- APP_CARDS -->").count(), 1);
    for old in [
        "pill-soon",
        "Coming soon",
        "feature-media",
        "aria-label=\"Video\"",
        "Notes and Contacts",
        "are in development",
        "Video",
    ] {
        assert!(!template.contains(old), "the template still has `{old}`");
    }
    assert!(template.contains("<p>Azlin Workspace and its apps (Office, Meet, Calendar, Drive, Mail, and more) are in beta on the"));
    assert!(!FLORA.contains(".pill-soon"));
}

/// An app has one web link: the external `Web` link to its address. The Docker commands of the
/// release page are no button on a card or a page (the anchors on the release page stay).
#[test]
fn no_card_and_no_page_of_an_app_has_a_web_version_button() {
    let map = site_map();
    let m = manifest();
    let cards = front_cards_html(
        &map,
        Path::new("/nonexistent"),
        "0.2.0",
        &|_| String::new(),
        &|package| Some(format!("https://{}.azlin.io", package.to_lowercase())),
    );
    assert!(!cards.contains("Web version"), "{cards}");
    assert!(cards.contains("class=\"app-web\""), "the one Web link stays");
    for a in &m.apps {
        let html = app_html(&map, a, "0.2.0", &[], None);
        assert!(!html.contains("Web version"), "{}", a.package);
        assert!(!html.contains("#demo-web-"), "{}: no link into the Docker rows", a.package);
    }
}

// ---- the names -------------------------------------------------------------------------------

#[test]
fn the_pages_show_a_name_without_the_az_and_keep_the_technical_names() {
    assert_eq!(short_name("AzMeet"), "Meet");
    assert_eq!(short_name("AzPdf"), "Pdf");
    assert_eq!(short_name("AzERP"), "ERP");
    assert_eq!(short_name("AzReview Companion"), "Review Companion");
    assert_eq!(short_name("Azlin Docs"), "Azlin Docs");
    assert_eq!(short_name("Az"), "Az");
    let map = site_map();
    let m = manifest();
    let a = app(&m, "AzReview");
    let html = app_html(&map, a, "0.2.0", &[], None);
    assert!(
        html.contains("AzReview-linux.tar.gz"),
        "the name of the file is technical"
    );
    assert!(html.contains("href=\"/apps/review/docs\""), "the address is technical");
    assert!(!html.contains(">AzReview<"), "{html}");
}

#[test]
fn a_name_without_the_az_is_still_unique_in_the_list() {
    let m = manifest();
    let mut names: Vec<&str> = m.apps.iter().map(|a| short_name(a.display_name())).collect();
    names.sort();
    let before = names.len();
    names.dedup();
    assert_eq!(names.len(), before, "two apps read alike without the Az");
}

// ---- the placeholders ------------------------------------------------------------------------

#[test]
fn an_app_without_pictures_has_no_screens_and_no_strip() {
    let screens = screens_of(Path::new("/nonexistent"), "docs");
    assert!(screens.is_empty());
    assert_eq!(strip_html("Azlin Docs", "docs", &screens), "");
}


#[test]
fn an_app_without_pictures_shows_properly_sized_placeholder_pictures() {
    let screens = screens_or_placeholders(Path::new("/nonexistent"), "docs");
    assert_eq!(screens.len(), 2);
    assert_eq!((screens[0].width, screens[0].height), PHONE_SIZE);
    assert_eq!((screens[1].width, screens[1].height), DESKTOP_SIZE);
    let map = site_map();
    let m = manifest();
    let with_sections = copy_with_sections();
    for a in &m.apps {
        let html = app_html(&map, a, "0.2.0", &[], Some(&with_sections));
        assert!(html.contains("/apps/placeholder-desktop.svg"), "{}", a.package);
        assert!(html.contains("width=\"1280\" height=\"800\""), "{}", a.package);
    }
    let cards = front_cards_html(&map, Path::new("/nonexistent"), "0.2.0", &|_| String::new(), &|_| None);
    assert!(cards.contains("/apps/placeholder-mobile.svg") && cards.contains("/apps/placeholder-desktop.svg"), "{cards}");
}
#[test]
fn every_page_has_the_navigation_once() {
    for (path, html) in pages("0.2.0", "", Path::new("."), Path::new("/nonexistent"), &IndexMap::new())
        .iter()
        .take(12)
    {
        assert_eq!(
            html.matches("<ul class=\"nav-links\">").count(),
            1,
            "{path}"
        );
    }
}

// ---- the copy of the apps ---------------------------------------------------------------------

fn copy() -> AppCopy {
    AppCopy {
        card: vec!["A card text.".to_string()],
        description: vec!["A description of the app.".to_string(), "".to_string(), "- one thing it does".to_string()],
        web: None,
        sections: Vec::new(),
        docs: vec!["## Getting started".to_string(), "Open a file.".to_string()],
        changelog: vec![
            crate::api::ChangelogEntry {
                version: "0.2.0".to_string(),
                date: None,
                notes: vec!["- the first demo".to_string()],
            },
            crate::api::ChangelogEntry {
                version: "0.1.0".to_string(),
                date: Some("2026-01-02".to_string()),
                notes: vec!["- older".to_string()],
            },
        ],
    }
}

#[test]
fn the_title_carries_the_short_description_and_no_list_and_the_list_is_the_points_of_an_app_without_sections() {
    let map = site_map();
    let m = manifest();
    let c = copy();
    let screens = screens_of(Path::new("/nonexistent"), "review");
    let html = app_html(&map, app(&m, "AzReview"), "0.2.0", &screens, Some(&c));
    assert!(html.contains("<p class=\"hero-subtitle\">A description of the app.</p>"), "{html}");
    let from = html.find("<section class=\"hero\"").expect("the hero");
    let top = &html[from..from + html[from..].find("</section>").unwrap()];
    assert!(top.find("</h1>").unwrap() < top.find("hero-subtitle").unwrap(), "under the title");
    assert!(!top.contains("<li>") && !top.contains("<ul"), "no bullet list at the top: {top}");
    assert!(html.contains("<div class=\"app-point\">\n<p>one thing it does</p>"), "{html}");
    let without = app_html(&map, app(&m, "AzReview"), "0.2.0", &screens, None);
    assert!(!without.contains("hero-subtitle"), "no copy, no invented text: {without}");
}

#[test]
fn the_card_of_the_front_page_shows_the_card_text_of_the_copy() {
    let c = copy();
    let html = cards(&|package| {
        if package == "AzWriter" {
            crate::docgen::app_copy::card_html(Some(&c), "writer")
        } else {
            String::new()
        }
    });
    let entry = html
        .split("<div class=\"app-entry\">")
        .find(|e| e.contains(&heading("Azlin Docs")))
        .unwrap();
    assert!(entry.contains("<p>A card text.</p>"), "{entry}");
}

#[test]
fn the_releases_page_has_the_changelog_of_the_copy_and_the_date_of_the_release() {
    let map = site_map();
    let m = manifest();
    let c = copy();
    let html = releases_html(&map, app(&m, "AzReview"), "0.2.0", Some(&c), "2026-12-05");
    let head = |version: &str, date: &str| format!("<h2 class=\"app-release-head\">{version} <time class=\"app-release-date\" datetime=\"{date}\">{date}</time></h2>");
    assert!(html.contains(&head("0.2.0", "2026-12-05")) && html.contains(&head("0.1.0", "2026-01-02")), "{html}");
    assert!(
        html.find("<h2>Downloads</h2>").unwrap() < html.find(&head("0.2.0", "2026-12-05")).unwrap(),
        "the builds come first: {html}"
    );
}

#[test]
fn the_docs_page_has_the_docs_of_the_copy_before_the_readme() {
    let map = site_map();
    let m = manifest();
    let c = copy();
    let html = docs_html(&map, app(&m, "AzReview"), Some("# Readme\n\nOld."), &[], Some(&c));
    assert!(
        html.contains("<h2 id=\"getting-started\">Getting started</h2>") && html.contains("pen a file."),
        "{html}"
    );
    assert!(!html.contains("Old."), "{html}");
}

#[test]
fn the_docs_page_uses_the_product_docs_sidebar_layout_and_clean_title() {
    let map = site_map();
    let m = manifest();
    let mut c = copy();
    c.docs = vec![
        "## Getting started".to_string(),
        "Open a file.".to_string(),
        "".to_string(),
        "## Keyboard shortcuts".to_string(),
        "- Press Ctrl+S to save.".to_string(),
    ];
    let html = docs_html(&map, app(&m, "AzReview"), None, &[], Some(&c));
    assert!(html.contains("<title>Review - Azlin</title>"), "{html}");
    assert!(html.contains("<h1>Review</h1>"), "{html}");
    assert!(!html.contains("Review documentation"), "{html}");
    assert!(html.contains("<body class=\"docs\">"), "{html}");
    assert!(html.contains("href='/azul-docs.css'"), "{html}");
    assert!(html.contains(".pd-layout"), "{html}");
    assert!(html.contains("<nav class=\"pd-toc\" aria-label=\"Contents\">"), "{html}");
    assert!(html.contains("<li><a href=\"#getting-started\">Getting started</a></li>"), "{html}");
    assert!(html.contains("<li><a href=\"#keyboard-shortcuts\">Keyboard shortcuts</a></li>"), "{html}");
    assert!(html.contains("<h2 id=\"getting-started\">Getting started</h2>"), "{html}");
    assert!(html.contains("<h2 id=\"keyboard-shortcuts\">Keyboard shortcuts</h2>"), "{html}");
    assert!(html.contains("IntersectionObserver"), "{html}");
    // no link with the name of the app trails the text: the flyover of the navigation lists the app and lights it
    assert!(!html.contains("<p><a href=\"/apps/review\">Review</a></p>"), "{html}");
    assert!(html.contains("<a href=\"/apps/review\" aria-current=\"page\">Review</a>"), "{html}");
    // the first paragraph has the initial, in the color of the Workspace
    assert!(
        html.contains("<p class=\"has-dropcap dc-O\" data-accent=\"green\"><span class=\"dropcap\">O</span>pen a file.</p>"),
        "{html}"
    );
}

#[test]
fn the_docs_page_renders_shot_markers_with_real_screens_or_placeholders() {
    let map = site_map();
    let m = manifest();
    let mut c = copy_with_sections();
    c.docs = vec![
        "## Overview".to_string(),
        "See the chart view.".to_string(),
        "<!-- shot:desktop:chart -->".to_string(),
        "<!-- shot:mobile:notes -->".to_string(),
    ];
    let with_screens = docs_html(&map, app(&m, "AzReview"), None, &job_screens(), Some(&c));
    assert!(
        with_screens.contains(
            "<figure class=\"pd-figure\"><img src=\"/apps/review/desktop-1.webp\" alt=\"chart on a desktop\" width=\"1280\" height=\"800\" loading=\"lazy\"></figure>"
        ),
        "{with_screens}"
    );
    assert!(
        with_screens.contains(
            "<figure class=\"pd-figure\"><img src=\"/apps/review/mobile-1.webp\" alt=\"notes on a mobile\" width=\"412\" height=\"891\" loading=\"lazy\"></figure>"
        ),
        "{with_screens}"
    );
    assert!(!with_screens.contains("<!-- shot:"), "{with_screens}");

    let without_screens = docs_html(&map, app(&m, "AzReview"), None, &placeholder_screens(), Some(&c));
    assert!(
        without_screens.contains(
            "<figure class=\"pd-figure\"><img src=\"/apps/placeholder-desktop.svg\" alt=\"\" width=\"1280\" height=\"800\" loading=\"lazy\"></figure>"
        ),
        "{without_screens}"
    );
    assert!(
        without_screens.contains(
            "<figure class=\"pd-figure\"><img src=\"/apps/placeholder-mobile.svg\" alt=\"\" width=\"412\" height=\"891\" loading=\"lazy\"></figure>"
        ),
        "{without_screens}"
    );
}

#[test]
fn the_docs_page_falls_back_gracefully_without_section_headings() {
    let map = site_map();
    let m = manifest();
    let mut c = copy();
    c.docs = vec!["Just a plain paragraph.".to_string()];
    let html = docs_html(&map, app(&m, "AzReview"), None, &[], Some(&c));
    assert!(!html.contains("<nav class=\"pd-toc\""), "{html}");
    assert!(html.contains("<div class=\"docs-content pd-content\">"), "{html}");
    assert!(html.contains("ust a plain paragraph."), "{html}");
    // no link with the name of the app trails the text: the flyover of the navigation lists the app and lights it
    assert!(!html.contains("<p><a href=\"/apps/review\">Review</a></p>"), "{html}");
    assert!(html.contains("<a href=\"/apps/review\" aria-current=\"page\">Review</a>"), "{html}");
    // the first paragraph has the initial, in the color of the Workspace
    assert!(
        html.contains("<p class=\"has-dropcap dc-J\" data-accent=\"green\"><span class=\"dropcap\">J</span>ust a plain paragraph.</p>"),
        "{html}"
    );
}

// ---- the screenshot job -------------------------------------------------------------------------

fn scenes() -> toml::Value {
    toml::from_str(include_str!("../../../scripts/site_screens.toml"))
        .expect("scripts/site_screens.toml is valid")
}

/// The job writes its pictures to `<slug>/`, and the pages of the apps read them from there. The
/// slug of an app of the front page is the same in the site map and in the scenes.
#[test]
fn the_slugs_of_the_front_page_apps_are_those_of_the_screenshot_job() {
    let scenes = scenes();
    let apps = scenes["app"].as_array().expect("[[app]] in site_screens.toml");
    for front in &site_map().front_apps {
        // An app the job has no scenes for yet has no picture on its card.
        let Some(scene) = apps
            .iter()
            .find(|a| a["package"].as_str() == Some(front.package.as_str()))
        else {
            continue;
        };
        assert_eq!(scene["slug"].as_str(), Some(front.slug.as_str()), "{}", front.package);
    }
}

#[test]
fn the_sizes_of_the_pictures_are_those_of_the_job() {
    let scenes = scenes();
    let size = |platform: &str| {
        let p = &scenes["platform"][platform];
        let get = |key: &str| p.get(key).and_then(|v| v.as_integer()).unwrap_or(0) as u32;
        (
            get("width"),
            get("height") - get("crop_top") - get("crop_bottom"),
        )
    };
    assert_eq!(size("mobile"), PHONE_SIZE);
    assert_eq!(size("desktop"), DESKTOP_SIZE);
}
// ---- the feature sections ---------------------------------------------------------------------

fn screen(platform: &str, file: &str, key: &str, strip: bool) -> Screen {
    let (width, height) = if platform == "mobile" { PHONE_SIZE } else { DESKTOP_SIZE };
    Screen {
        platform: platform.to_string(),
        file: file.to_string(),
        width,
        height,
        alt: "alt of the job".to_string(),
        name: key.to_string(),
        key: Some(key.to_string()),
        strip,
    }
}

fn shot(scene: &str, device: crate::api::Device) -> crate::api::SectionShot {
    crate::api::SectionShot {
        scene: scene.to_string(),
        device,
        alt: format!("{scene} on a {}", device.name()),
    }
}

fn copy_with_sections() -> AppCopy {
    let mut c = copy();
    c.sections = vec![
        crate::api::AppSection {
            title: "First feature".to_string(),
            text: vec!["The text of the first feature.".to_string()],
            shots: vec![shot("chart", crate::api::Device::Desktop)],
            cta: None,
        },
        crate::api::AppSection {
            title: "Second feature".to_string(),
            text: vec!["The text of the second feature.".to_string()],
            shots: vec![shot("notes", crate::api::Device::Mobile), shot("notes", crate::api::Device::Desktop)],
            cta: Some(crate::api::SectionLink { label: "Read more".to_string(), href: "/apps/review/docs".to_string() }),
        },
    ];
    c
}

fn job_screens() -> Vec<Screen> {
    vec![
        screen("desktop", "desktop-1.webp", "chart", false),
        screen("mobile", "mobile-1.webp", "notes", false),
        screen("desktop", "desktop-2.webp", "notes", false),
        screen("desktop", "desktop-3.webp", "home", true),
    ]
}

#[test]
fn the_sections_come_last_after_the_list_of_downloads_and_take_the_place_of_the_strip() {
    let map = site_map();
    let m = manifest();
    let c = copy_with_sections();
    let html = app_html(&map, app(&m, "AzReview"), "0.2.0", &job_screens(), Some(&c));
    let at = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("{needle} in {html}"));
    assert!(at("A description of the app.") < at("app-main"), "{html}");
    assert!(at("<h2 id=\"downloads\">") < at("class=\"app-features\""), "{html}");
    assert!(at("First feature") < at("Second feature"));
    assert!(at("<figure class=\"hero-devices hero-devices-pair\">") < at("<p class=\"app-links\">"), "the screenshots are in the top band: {html}");
    assert!(html.contains("app-feature-text-left") && html.contains("app-feature-text-right"));
    assert!(!html.contains("class=\"shots\""), "the strip is left out: {html}");
    assert!(html.contains("src=\"/apps/review/desktop-1.webp\"") && html.contains("src=\"/apps/review/mobile-1.webp\""));
    assert!(!html.contains("app-points"), "an app with sections has no points: {html}");
}

#[test]
fn an_app_without_sections_keeps_its_strip_and_the_hero_adds_only_the_first_screens() {
    let map = site_map();
    let m = manifest();
    let c = copy();
    let html = app_html(&map, app(&m, "AzReview"), "0.2.0", &job_screens(), Some(&c));
    assert!(html.contains("class=\"shots\"") && !html.contains("app-features"), "{html}");
    assert!(html.contains("<figure class=\"hero-devices hero-devices-pair\">"), "{html}");
    assert!(html.contains("desktop-1.webp") && html.contains("mobile-1.webp"), "the first screens are the hero: {html}");
    assert!(html.contains("desktop-3.webp"), "the strip keeps its own picture: {html}");
    assert!(!html.contains("desktop-2.webp"), "the second desktop section picture is not added: {html}");
    let only = vec![screen("desktop", "desktop-1.webp", "chart", false)];
    assert_eq!(strip_html("A", "a", &only), "");
}

#[test]
fn a_scene_with_no_picture_uses_a_properly_sized_placeholder() {
    let map = site_map();
    let m = manifest();
    let c = copy_with_sections();
    let html = app_html(&map, app(&m, "AzReview"), "0.2.0", &[], Some(&c));
    assert!(html.contains("First feature") && html.contains("/apps/placeholder-desktop.svg"), "{html}");
    assert!(html.contains("/apps/placeholder-mobile.svg") && html.contains("width=\"412\" height=\"891\""), "{html}");
}
// ---- the system of the visitor ------------------------------------------------------------------

#[test]
fn every_tile_names_its_system_and_stays_a_plain_link_in_the_order_of_the_list() {
    let m = manifest();
    let html = downloads_html("0.2.0", app(&m, "AzReview"));
    for (os, heading) in [("linux", "Linux"), ("macos", "macOS Apple Silicon"), ("macos", "macOS Intel"), ("windows", "Windows")] {
        assert!(
            html.contains(&format!("data-os=\"{os}\" href=\"")) && html.contains(&format!("<h4>{heading}</h4>")),
            "{os} {heading}: {html}"
        );
    }
    let at = |n: &str| html.find(n).unwrap_or_else(|| panic!("{n}"));
    assert!(at("<h4>Linux</h4>") < at("<h4>macOS Apple Silicon</h4>") && at("<h4>macOS Intel</h4>") < at("<h4>Windows</h4>"));
    assert!(html.matches("<a class=\"docs-card\" ").count() >= 4);
}

#[test]
fn one_script_after_the_grid_moves_the_tiles_of_the_visitors_system_to_the_front() {
    let m = manifest();
    let html = downloads_html("0.2.0", app(&m, "AzReview"));
    assert_eq!(html.matches("<script>").count(), 1, "{html}");
    assert!(html.find("</div>").unwrap() < html.find("<script>").unwrap(), "the script follows the grid");
    let script = &html[html.find("<script>").unwrap()..];
    for needle in ["previousElementSibling", "navigator.userAgentData", "data-os=", "insertBefore", "Android", "iPhone", "Win", "Mac"] {
        assert!(script.contains(needle), "{needle}");
    }
    assert!(script.find("Android").unwrap() < script.find("Linux").unwrap(), "an Android phone is not taken for Linux");
    assert!(script.find("iPhone").unwrap() < script.find("/Mac/").unwrap(), "an iPhone is not taken for a Mac");
}

// ---- the builds for phones ----------------------------------------------------------------------

#[test]
fn an_app_with_phone_builds_has_a_tile_for_each_and_a_tile_has_the_platform_and_the_file_only() {
    let m = manifest();
    let html = downloads_html("0.2.0", app(&m, "AzCalendar"));
    let tile = |file: &str| {
        let at = html.find(&format!("-{file}\"")).unwrap_or_else(|| panic!("no tile for {file}: {html}"));
        let end = html[at..].find("</a>").unwrap() + at;
        &html[html[..at].rfind("<a ").unwrap()..end]
    };
    let arm64 = tile("android-arm64.apk");
    assert!(arm64.contains("data-os=\"android\"") && arm64.contains("<h4>Android arm64 APK</h4>"), "{arm64}");
    assert!(arm64.ends_with("<p class=\"docs-card-file\">AzCalendar-android-arm64.apk</p>"), "nothing under the file: {arm64}");
    let emulator = tile("android-x86_64.apk");
    assert!(emulator.contains("<h4>Android emulator APK</h4>") && !emulator.contains("emulator."), "{emulator}");
    let device = tile("ios-device.app.zip");
    assert!(device.contains("data-os=\"ios\"") && device.contains("<h4>iOS device</h4>"), "{device}");
    let sim = tile("ios-sim.app.zip");
    assert!(sim.contains("data-os=\"ios\"") && sim.contains("<h4>iOS Simulator .app</h4>"), "{sim}");
    assert_eq!(html.matches("<p").count(), html.matches("<p class=\"docs-card-file\">").count(), "a tile has the platform and the file only: {html}");
}
#[test]
fn a_desktop_app_has_no_phone_tile_and_no_card_has_a_subtitle_anywhere() {
    let m = manifest();
    let html = downloads_html("0.2.0", app(&m, "AzReview"));
    assert!(!html.contains("data-os=\"android\"") && !html.contains("data-os=\"ios\""), "{html}");
    for a in &m.apps {
        let html = downloads_html("0.2.0", a);
        assert!(!html.contains("docs-card-note"), "{}: a card has the platform and the file only", a.package);
        for words in ["emulator.", "Simulator only", "sideloading", "You install the file", "Unsigned build"] {
            assert!(!html.contains(words), "{}: `{words}` is no card text", a.package);
        }
    }
    assert!(!FLORA.contains("docs-card-note"), "the style is gone too");
}
#[test]
fn every_phone_build_of_the_demo_list_that_is_built_has_its_tile_and_no_store_is_claimed() {
    let m = manifest();
    let mut phone_apps = 0;
    for a in &m.apps {
        let html = downloads_html("0.2.0", a);
        for column in columns_of(a) {
            if !matches!(cell(a, column), Cell::Download { .. }) {
                continue;
            }
            let file = release_name(a, column);
            assert!(html.contains(&format!("/{file}\"")), "{} has no tile for {file}", a.package);
            phone_apps += usize::from(matches!(
                column,
                Column::AndroidArm64 | Column::AndroidX86_64 | Column::IosDevice | Column::IosSim
            ));
        }
        for store in ["App Store", "Play Store", "Google Play", "TestFlight"] {
            assert!(!html.contains(store), "{} claims {store}", a.package);
        }
    }
    assert!(phone_apps > 0, "the demo list has apps for phones");
}
// ---- the downloads are one list -----------------------------------------------------------------
//
// Every page that lists the downloads of an app takes the list from `builds_of`: desktop and phone,
// in the order of the columns. The visitor's system moves a tile to the top and hides nothing.

/// The files of the tiles of an app page, in the order of the page.
fn tile_files(html: &str) -> Vec<String> {
    const FILE: &str = "<p class=\"docs-card-file\">";
    html.split("<a class=\"docs-card\" ")
        .skip(1)
        .map(|tile| {
            let from = tile.find(FILE).unwrap_or_else(|| panic!("a tile has no file: {tile}")) + FILE.len();
            tile[from..][..tile[from..].find("</p>").unwrap()].to_string()
        })
        .collect()
}

fn files_of(package: &str) -> Vec<String> {
    let m = manifest();
    tile_files(&downloads_html("0.2.0", app(&m, package)))
}

/// What release 0.2.0 holds for an app, read from the asset list of the release on 2026-12-08, in
/// the order of the list of the release (by name).
const RELEASE_AZREVIEW: [&str; 4] =
    ["AzReview-linux.tar.gz", "AzReview-macos-intel.tar.gz", "AzReview-macos.tar.gz", "AzReview-windows.exe.tar.gz"];
const RELEASE_AZCALENDAR: [&str; 8] = [
    "AzCalendar-android-arm64.apk",
    "AzCalendar-android-x86_64.apk",
    "AzCalendar-ios-device.app.zip",
    "AzCalendar-ios-sim.app.zip",
    "AzCalendar-linux.tar.gz",
    "AzCalendar-macos-intel.tar.gz",
    "AzCalendar-macos.tar.gz",
    "AzCalendar-windows.exe.tar.gz",
];
const RELEASE_AZCOMPANION: [&str; 4] = [
    "AzCompanion-android-arm64.apk",
    "AzCompanion-android-x86_64.apk",
    "AzCompanion-ios-device.app.zip",
    "AzCompanion-ios-sim.app.zip",
];

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[test]
fn an_app_for_desktops_only_lists_its_four_files_in_the_one_order() {
    assert_eq!(
        files_of("AzReview"),
        ["AzReview-linux.tar.gz", "AzReview-macos.tar.gz", "AzReview-macos-intel.tar.gz", "AzReview-windows.exe.tar.gz"]
    );
    assert_eq!(sorted(files_of("AzReview")), RELEASE_AZREVIEW, "the page lists what the release holds");
}

#[test]
fn an_app_for_desktops_and_phones_lists_all_eight_files_in_the_one_order() {
    assert_eq!(
        files_of("AzCalendar"),
        [
            "AzCalendar-linux.tar.gz",
            "AzCalendar-macos.tar.gz",
            "AzCalendar-macos-intel.tar.gz",
            "AzCalendar-windows.exe.tar.gz",
            "AzCalendar-android-arm64.apk",
            "AzCalendar-android-x86_64.apk",
            "AzCalendar-ios-device.app.zip",
            "AzCalendar-ios-sim.app.zip",
        ]
    );
    assert_eq!(sorted(files_of("AzCalendar")), RELEASE_AZCALENDAR, "the page lists what the release holds");
}

#[test]
fn an_app_for_phones_only_has_its_four_tiles_and_a_main_button_and_no_desktop_tile() {
    // No app of the list is built for phones only any more: AzCompanion ships on desktop as well.
    // It stands in here with its phone platforms alone.
    let m = manifest();
    let mut phone = app(&m, "AzCompanion").clone();
    phone.platforms = vec![Platform::Android, Platform::Ios];
    let files = tile_files(&downloads_html("0.2.0", &phone));
    assert_eq!(
        files,
        [
            "AzCompanion-android-arm64.apk",
            "AzCompanion-android-x86_64.apk",
            "AzCompanion-ios-device.app.zip",
            "AzCompanion-ios-sim.app.zip",
        ]
    );
    assert_eq!(sorted(files), RELEASE_AZCOMPANION, "the page lists what the release holds");
    let html = downloads_html("0.2.0", &phone);
    assert!(!html.contains("data-os=\"linux\"") && !html.contains("data-os=\"macos\"") && !html.contains("data-os=\"windows\""), "{html}");
    assert!(!html.contains("docs-card-unavailable"), "a phone-only app is not missing a desktop build: {html}");
    assert!(main_button_html(&phone, "").contains("app-main"), "it has a main button");
}
#[test]
fn an_app_that_ships_on_desktop_and_phones_lists_the_desktop_files_first_for_every_app_alike() {
    // AzCompanion has the files of every platform, like AzCalendar: the same eight, in the same order.
    let companion: Vec<String> = files_of("AzCompanion").iter().map(|f| f.replacen("AzCompanion", "AzX", 1)).collect();
    let calendar: Vec<String> = files_of("AzCalendar").iter().map(|f| f.replacen("AzCalendar", "AzX", 1)).collect();
    assert_eq!(companion, calendar);
    assert_eq!(companion.len(), 8);
}
#[test]
fn a_build_that_fails_is_a_grey_box_in_its_place_and_the_other_files_stay() {
    let m = manifest();
    let mail = app(&m, "AzMail");
    assert_eq!(unavailable_of(mail), [Column::Linux, Column::Windows]);
    let html = downloads_html("0.2.0", mail);
    assert_eq!(
        tile_files(&html),
        [
            "AzMail-macos.tar.gz",
            "AzMail-macos-intel.tar.gz",
            "AzMail-android-arm64.apk",
            "AzMail-android-x86_64.apk",
            "AzMail-ios-device.app.zip",
            "AzMail-ios-sim.app.zip",
        ]
    );
    // every platform keeps its place in the one order, a box stands where a tile is missing
    let headings: Vec<&str> = html.split("<h4>").skip(1).map(|t| t.split("</h4>").next().unwrap()).collect();
    assert_eq!(
        headings,
        [
            "Linux",
            "macOS Apple Silicon",
            "macOS Intel",
            "Windows",
            "Android arm64 APK",
            "Android emulator APK",
            "iOS device",
            "iOS Simulator .app",
        ]
    );
    for platform in ["Linux", "Windows"] {
        let box_html = format!(
            "<div class=\"docs-card docs-card-unavailable\" role=\"group\" aria-disabled=\"true\"><h4>{platform}</h4><p class=\"docs-card-file\">Not yet available</p></div>"
        );
        assert!(html.contains(&box_html), "{platform}: {html}");
    }
    assert_eq!(html.matches("docs-card docs-card-unavailable").count(), 2, "{html}");
    // the box is no link and the script never moves it: it has no system of its own
    assert!(!html.contains("data-os=\"linux\"") && !html.contains("data-os=\"windows\""), "{html}");
    assert!(!html.contains("No file for"), "no sentence, no reason: {html}");
    let first_box = html.find("docs-card-unavailable").unwrap();
    assert!(html[..first_box].rfind("<a ").map_or(true, |a| html[a..first_box].contains("</a>")), "the box is not inside a link");
    // an app with every build has no box
    assert!(!downloads_html("0.2.0", app(&m, "AzCalendar")).contains("docs-card-unavailable"));
}

#[test]
fn the_words_of_the_box_are_the_one_phrase_of_the_site() {
    assert_eq!(crate::dllgen::demo_apps::NOT_YET_AVAILABLE, "Not yet available");
    // the Storage Server page says it the same way: the deploy hands the phrase to the script
    let workflow = include_str!("../../../.github/workflows/rust.yml");
    assert!(workflow.contains("--missing-label \"Not yet available\""));
    assert!(!workflow.contains("--missing-label \"Coming soon\""));
}

#[test]
fn the_tiles_of_every_page_and_the_release_page_list_the_same_files_for_every_app() {
    use crate::dllgen::{demo_apps::demos_section_html, deploy};
    let m = manifest();
    let release = demos_section_html("0.2.0", &m, deploy::asset_url);
    for a in &m.apps {
        let builds = builds_of(a);
        assert!(!builds.is_empty(), "{} has no download", a.package);
        // one list: the order of the columns, no column twice, nothing left out
        let order: Vec<usize> = builds
            .iter()
            .map(|b| crate::dllgen::demo_apps::COLUMNS.iter().position(|c| *c == b.column).unwrap())
            .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{}: {order:?}", a.package);
        assert_eq!(
            builds.len() + unavailable_of(a).len(),
            columns_of(a).len(),
            "{}: every column is a file or is named as failing",
            a.package
        );
        // the tiles of the app page
        let html = downloads_html("0.2.0", a);
        let files: Vec<String> = builds.iter().map(|b| b.file.clone()).collect();
        assert_eq!(tile_files(&html), files, "{}", a.package);
        assert_eq!(html.matches("<a class=\"docs-card\" data-os=\"").count(), builds.len(), "{}", a.package);
        // the same links are on the release page
        for b in &builds {
            let href = esc(&asset_url("0.2.0", &b.path));
            assert!(release.contains(&format!("href='{href}'")), "{}: the release page has no link for {}", a.package, b.file);
        }
    }
    // the front page lists every build of its app as a tile, in the same order, and its main button
    // goes to that list
    let map = suite_map(suite_entry("Azlin Workspace", "workspace", None));
    let html = suite_section(&map, Some(&suite_copy(true)));
    let want: Vec<String> = builds_of(app(&m, "AzWorkspace")).iter().map(|b| b.file.clone()).collect();
    assert_eq!(tile_files(&html), want, "{html}");
    assert!(html.contains("<a class=\"btn btn-primary app-main\" href=\"#downloads\">Download</a>"), "{html}");
    assert!(!html.contains("data-file=") && !html.contains("ws-main"), "no panel and no option list: {html}");
}

#[test]
fn the_script_moves_the_tiles_and_points_the_main_button_and_never_hides_a_platform() {
    for hide in ["display", "hidden", "remove", ".style", "innerHTML", "visibility", "classList", "setAttribute", "createElement", "cloneNode"] {
        assert!(!OS_FIRST.contains(hide), "the script must not touch what shows: {hide}");
    }
    assert!(OS_FIRST.contains("insertBefore") && OS_FIRST.contains("'.app-main'"), "it moves tiles and finds the main button");
    assert!(OS_FIRST.contains("m.href=f.href;"), "the button goes to the file of the visitor's system");
    assert!(
        !OS_FIRST.contains("textContent") && !OS_FIRST.contains("Download for"),
        "the label of the button never names a system"
    );
    // an unknown system leaves the list and the button as they are
    assert!(OS_FIRST.contains("if(!g||!os)return;"));
    // the list keeps its tiles: the same count of tiles with and without the script
    let m = manifest();
    let html = downloads_html("0.2.0", app(&m, "AzCalendar"));
    assert_eq!(html.matches("<a class=\"docs-card\" data-os=\"").count(), 8);
    assert_eq!(html.matches(" data-os=\"").count(), 8, "every tile names its system family for the script");
    assert!(!html.contains("data-label="), "no tile carries a label for the button");
}

// ---- the app of the suite ---------------------------------------------------------------------
//
// These tests put one front app with `suite = true` in the place of the one of the map: it gives
// the name, the address, the words, the picture and the downloads.

use crate::api::{AppSection, Device, SectionShot};

fn suite_entry(name: &str, slug: &str, web: Option<&str>) -> FrontApp {
    FrontApp {
        name: name.to_string(),
        package: "AzWorkspace".to_string(),
        slug: slug.to_string(),
        suite: true,
        web: web.map(str::to_string),
    }
}

fn suite_map(entry: FrontApp) -> SiteMap {
    let mut map = SiteMap::embedded();
    // the map of the site names the app of the suite now: the fixture stands in its place
    map.front_apps.retain(|f| !f.suite);
    map.front_apps.push(entry);
    with_apps(map, &manifest())
}

fn suite_copy(with_picture: bool) -> AppCopy {
    AppCopy {
        card: vec!["Install and update the Azlin apps, and later set up your own servers.".to_string()],
        web: None,
        description: vec!["Install and update the Azlin apps, and later set up your own servers.".to_string()],
        sections: if with_picture {
            vec![AppSection {
                title: "The window".to_string(),
                text: vec!["The table of the installed apps.".to_string()],
                shots: vec![SectionShot {
                    scene: "desktop-1".to_string(),
                    device: Device::Desktop,
                    alt: "The window of Azlin Workspace with the table of installed apps".to_string(),
                }],
                cta: None,
            }]
        } else {
            Vec::new()
        },
        docs: Vec::new(),
        changelog: Vec::new(),
    }
}

fn suite_section(map: &SiteMap, copy: Option<&AppCopy>) -> String {
    suite_section_html(map, &manifest(), Path::new("/nonexistent"), "0.2.0", copy)
}

fn build_count(package: &str) -> usize {
    let m = manifest();
    let app = app(&m, package);
    columns_of(app)
        .into_iter()
        .filter(|c| matches!(cell(app, *c), Cell::Download { .. }))
        .count()
}

#[test]
fn the_map_of_the_site_has_at_most_one_app_of_the_suite_and_it_is_an_app_of_the_demo_list() {
    let map = site_map();
    assert!(map.front_apps.iter().filter(|f| f.suite).count() <= 1);
    if let Some(suite) = map.suite_app() {
        assert!(manifest().app(&suite.package).is_some(), "{} is no app of the demo list", suite.package);
    }
}

#[test]
fn a_map_without_an_app_of_the_suite_draws_no_section_and_no_entry() {
    let mut map = SiteMap::embedded();
    map.front_apps.retain(|f| !f.suite);
    let map = with_apps(map, &manifest());
    assert_eq!(suite_section(&map, Some(&suite_copy(true))), "");
    let suite = &map.product("workspace").unwrap().groups[0];
    let titles: Vec<&str> = suite.pages.iter().map(|p| p.title.as_str()).collect();
    assert_eq!(titles, ["Overview", "Workspace", "Apps", "FAQ", "Blog"]);
    assert_eq!(suite_front_html(&map, &manifest(), Path::new("/nonexistent"), Some(&suite_copy(true))), "");
    // The menu of every page has a group of that name, so the list is what has to leave it out.
    let list = index_html(&map, &manifest());
    assert!(!list.contains("<h2>Suite</h2>"), "{list}");
    assert!(!list.contains("Azlin Workspace"), "{list}");
}

#[test]
fn the_front_page_section_of_the_suite_has_the_head_the_description_the_button_and_the_sections_of_its_page_and_no_list() {
    let map = suite_map(suite_entry("Azlin Workspace", "workspace", None));
    let c = suite_copy(true);
    let m = manifest();
    let html = suite_front_html(&map, &m, Path::new("/nonexistent"), Some(&c));
    assert!(html.starts_with("<section class=\"app-section suite-section first-content-section\""), "{html}");
    // the heading is the name as plain text: the button leads to the page of the app
    assert!(html.contains("<h2 class=\"suite-title\">Azlin Workspace <span class=\"pill\">Beta</span></h2>"), "{html}");
    let heading = &html[html.find("<h2").unwrap()..html.find("</h2>").unwrap()];
    assert!(!heading.contains("<a "), "the heading of a block of the front page is no link: {heading}");
    assert!(html.contains("Install and update the Azlin apps") && html.contains("class=\"app-features\""), "{html}");
    // the description is the lede of the block, then the Download button, then the sections: the order of a card
    let button = "<p class=\"app-actions\"><a class=\"btn btn-primary\" href=\"/apps/workspace\">Download</a></p>";
    assert_eq!(html.matches("class=\"btn ").count(), 1, "one button: {html}");
    let at = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("{needle} in {html}"));
    assert!(at("<div class=\"app-copy app-description\">") < at(button), "{html}");
    assert!(at(button) < at("class=\"app-features\""), "{html}");
    for absent in ["app-main", "app-links", "id=\"downloads\"", "docs-card", "<script>", "app-web"] {
        assert!(!html.contains(absent), "the front page has no `{absent}`: {html}");
    }
    // the same sections, with the same pictures and words, as the page of the app
    let shots = screens_or_placeholders(Path::new("/nonexistent"), "workspace");
    let page = app_html(&map, app(&m, "AzWorkspace"), "0.2.0", &shots, Some(&c));
    let block = |h: &str| h[h.find("<div class=\"app-features\">").unwrap()..].split("</section>").next().unwrap().to_string();
    assert_eq!(block(&html), block(&page));
    // an app without a package in the demo list draws nothing
    let mut other = map.clone();
    other.front_apps.iter_mut().filter(|f| f.suite).for_each(|f| f.package = "AzNoSuchApp".to_string());
    assert_eq!(suite_front_html(&other, &m, Path::new("/nonexistent"), Some(&c)), "");
}

#[test]
fn the_section_of_the_suite_has_the_top_of_an_app_page_the_beta_marker_and_the_full_list_before_the_sections() {
    let map = suite_map(suite_entry("Azlin Workspace", "workspace", None));
    let html = suite_section(&map, Some(&suite_copy(true)));
    assert!(html.contains("<h2 class=\"suite-title\">Azlin Workspace <span class=\"pill\">Beta</span></h2>"), "{html}");
    let at = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("{needle} in {html}"));
    assert!(at("Install and update the Azlin apps") < at("class=\"btn btn-primary app-main\""), "{html}");
    assert!(at("class=\"btn btn-primary app-main\"") < at("<p class=\"app-links\">"), "{html}");
    assert!(at("<p class=\"app-links\">") < at("<h2 id=\"downloads\">Downloads</h2>"), "{html}");
    assert!(at("<h2 id=\"downloads\">Downloads</h2>") < at("class=\"app-features\""), "{html}");
    for old in ["ui-example-grid", "feature-code", "<select", "More about", "ws-main", "app-dl-row"] {
        assert!(!html.contains(old), "the old panel is gone, `{old}`: {html}");
    }
    assert!(!html.contains("Status:"), "no status label: {html}");
}
#[test]
fn the_sections_of_the_suite_show_real_screens_or_properly_sized_placeholders() {
    let map = suite_map(suite_entry("Azlin Workspace", "workspace", None));
    let m = manifest();
    let suite = map.suite_app().unwrap();
    let c = suite_copy(true);
    let made = vec![screen("desktop", "desktop-1.webp", "desktop-1", false)];
    let html = suite_section_with(suite, app(&m, "AzWorkspace"), &made, "0.2.0", Some(&c));
    assert!(html.contains("src=\"/apps/workspace/desktop-1.webp\"") && html.contains("width=\"1280\" height=\"800\""), "{html}");
    let html = suite_section_with(suite, app(&m, "AzWorkspace"), &[], "0.2.0", Some(&c));
    assert!(html.contains("/apps/placeholder-desktop.svg") && html.contains("width=\"1280\" height=\"800\""), "{html}");
    let html = suite_section(&map, Some(&suite_copy(false)));
    assert!(!html.contains("app-features") && html.contains("<h2 id=\"downloads\">"), "no sections, the list stays: {html}");
}
#[test]
fn the_downloads_of_the_suite_are_one_list_of_tiles_with_one_main_button_and_no_dropdown() {
    let map = suite_map(suite_entry("Azlin Workspace", "workspace", None));
    let html = suite_section(&map, Some(&suite_copy(true)));
    assert_eq!(html.matches("<a class=\"docs-card\" data-os=\"").count(), build_count("AzWorkspace"), "{html}");
    assert!(build_count("AzWorkspace") > 0);
    assert_eq!(html.matches("class=\"btn btn-primary app-main\"").count(), 1, "one main button: {html}");
    assert_eq!(html.matches("<a class=\"btn btn-").count(), 1, "no other button: {html}");
    assert!(html.contains(">Download</a>") && !html.contains("<select"), "the fallback text, no dropdown: {html}");
    assert!(html.contains("<h4>Linux</h4>") && html.contains("<h4>Windows</h4>"), "{html}");
    assert!(html.contains("<p class=\"docs-card-file\">AzWorkspace-linux.tar.gz</p>"), "{html}");
    assert!(!html.contains("docs-card-note"), "no subtitle: {html}");
    assert!(html.contains("<script>") && html.contains("data-os=\""), "{html}");
}
#[test]
fn the_web_link_is_there_only_when_the_entry_names_the_web_version() {
    let with = suite_map(suite_entry("Azlin Workspace", "workspace", Some("https://workspace.azlin.io")));
    let html = suite_section(&with, Some(&suite_copy(true)));
    assert!(
        html.contains("<a class=\"app-web\" href=\"https://workspace.azlin.io\" target=\"_blank\" rel=\"noopener\" aria-label=\"Open Azlin Workspace on the web (external link)\""),
        "{html}"
    );
    let without = suite_map(suite_entry("Azlin Workspace", "workspace", None));
    let html = suite_section(&without, Some(&suite_copy(true)));
    assert!(!html.contains("app-web") && !html.contains("workspace.azlin.io"), "{html}");
}

#[test]
fn the_name_and_the_address_follow_the_one_entry() {
    let map = suite_map(suite_entry("Hub", "hub", None));
    let html = suite_section(&map, Some(&suite_copy(true)));
    assert!(html.contains("<h2 class=\"suite-title\">Hub <span"), "{html}");
    assert!(!html.contains("/apps/workspace") && !html.contains("Azlin Workspace"), "{html}");
    let m = manifest();
    let page = app_html(&map, app(&m, "AzWorkspace"), "0.2.0", &[], Some(&suite_copy(true)));
    assert!(page.contains("<h1 id=\"hero-heading\">Hub</h1>"), "{page}");
    assert!(page.contains("<title>Hub - Azlin</title>"), "{page}");
    assert!(page.contains("href=\"/apps/hub/releases\"") && page.contains("href=\"/apps/hub/docs\""), "{page}");
    assert!(!page.contains("noindex"), "the app of the suite is listed");
    assert_eq!(slug(&map, app(&m, "AzWorkspace")), "hub");
}

#[test]
fn the_app_of_the_suite_is_the_workspace_entry_of_the_suite_listed_first_and_not_hidden() {
    let map = suite_map(suite_entry("Azlin Workspace", "workspace", None));
    let suite = &map.product("workspace").unwrap().groups[0];
    let pages: Vec<(&str, &str)> = suite.pages.iter().map(|p| (p.title.as_str(), p.href.as_str())).collect();
    assert_eq!(
        pages,
        [
            ("Overview", "/"),
            ("Workspace", "/apps/workspace"),
            ("Apps", "/apps"),
            ("FAQ", "/#faq"),
            ("Blog", "/blog")
        ]
    );
    let m = manifest();
    assert!(is_listed(&map, app(&m, "AzWorkspace")));
    let index = index_html(&map, &m);
    let suite_at = index.find("<h2>Suite</h2>").expect("the list has the suite first");
    assert!(suite_at < index.find("<h2>Workspace</h2>").unwrap(), "{index}");
    assert!(index.contains("<a href=\"/apps/workspace\">Azlin Workspace</a>"), "{index}");
    assert!(map.validate().is_empty(), "{:?}", map.validate());
}

#[test]
fn the_app_of_the_suite_has_no_card_on_the_front_page() {
    let map = suite_map(suite_entry("Azlin Workspace", "workspace", None));
    let cards = front_cards_html(&map, Path::new("/nonexistent"), "0.2.0", &|_| String::new(), &|_| None);
    assert!(!cards.contains("Azlin Workspace") && !cards.contains("/apps/workspace"), "{cards}");
    assert!(cards.contains("app-entry"), "the others keep their cards");
}

// ---- an app that is not linked ----------------------------------------------------------------
//
// `linked = false` on the entry of an app in its group is the one switch. The app keeps its name in the
// menus as plain text, and no page links its address. The real map holds no such entry now: the Reader is
// in no group, a hidden demo that no menu names. The tests of the switch turn it off for the Builder.

/// The real map with the entry of `package` in its group switched, and the apps added.
fn with_link(package: &str, linked: bool) -> SiteMap {
    let mut map = SiteMap::embedded();
    for entry in map.app_groups.iter_mut().flat_map(|g| g.apps.iter_mut()) {
        if entry.package == package {
            entry.linked = linked;
        }
    }
    with_apps(map, &manifest())
}

/// The real map with the Reader added to the group Development, as an entry that is linked.
fn with_the_reader_in_development() -> SiteMap {
    let mut map = SiteMap::embedded();
    let group = map.app_groups.iter_mut().find(|g| g.title == "Development").expect("the group Development");
    group.apps.push(GroupApp { package: "AzReader".to_string(), name: "Reader".to_string(), linked: true, slug: None });
    with_apps(map, &manifest())
}

/// The lists of the group `title` in a menu: the one of the flyover and the one of the drawer.
fn lists_of<'a>(menu: &'a str, title: &str) -> Vec<&'a str> {
    let open = format!("<ul aria-label=\"{title}\">");
    menu.match_indices(&open)
        .map(|(at, _)| {
            let rest = &menu[at..];
            &rest[..rest.find("</ul>").expect("the list ends") + "</ul>".len()]
        })
        .collect()
}

/// The list of the group Development in the list of the apps.
fn development_of_the_index(map: &SiteMap) -> String {
    let index = index_html(map, &manifest());
    let development = &index[index.find("<h2>Development</h2>").expect("the group is in the list")..];
    development[..development.find("</ul>").unwrap()].to_string()
}

/// Every page of the apps, with the web version of the Reader in its copy.
fn pages_with_the_web_version_of_the_reader() -> Vec<(String, String)> {
    let mut reader = copy();
    reader.web = Some("https://reader.azlin.io".to_string());
    let mut all = IndexMap::new();
    all.insert("AzReader".to_string(), reader);
    pages("0.2.0", "2026-12-12", Path::new("."), Path::new("/nonexistent"), &all)
}

#[test]
fn no_entry_of_the_real_map_is_switched_off_and_the_reader_is_a_hidden_demo() {
    let map = site_map();
    let m = manifest();
    assert!(map.app_groups.iter().flat_map(|g| g.apps.iter()).all(|a| a.linked), "every entry of a group is linked");
    for package in ["AzCode", "AzReview", "AzCompanion", "AzBuilder", "AzDrive", "AzShow"] {
        assert!(map.is_app_linked(package), "{package}");
        assert!(is_linked(&map, app(&m, package)), "{package}");
    }
    // The Reader is in no group: nothing names it, and its pages are written as the pages of a hidden demo.
    let reader = app(&m, "AzReader");
    assert!(!is_listed(&map, reader) && !is_linked(&map, reader));
    assert!(map.product_of("app-reader").is_none());
    assert!(!is_linked(&map, app(&m, "AzPaint")), "a hidden demo is not linked either");
    let development = map.product("workspace").unwrap().groups.iter().find(|g| g.title == "Development").unwrap();
    let entries: Vec<(&str, bool)> = development.pages.iter().map(|p| (p.title.as_str(), p.linked)).collect();
    assert_eq!(entries, [("Code", true), ("Review", true), ("Review Companion", true), ("Builder", true)]);
}

#[test]
fn no_page_of_the_apps_has_a_link_to_the_reader_and_its_pages_are_still_written() {
    let all = pages_with_the_web_version_of_the_reader();
    for (path, html) in &all {
        assert!(!html.contains("href=\"/apps/reader"), "{path} links the Reader");
        assert!(!html.contains("reader.azlin.io"), "{path} links the web version of the Reader");
    }
    // The pages of the Reader are written as the pages of a hidden demo are: an address typed by hand works.
    let get = |name: &str| {
        all.iter()
            .find(|(p, _)| p == name)
            .map(|(_, h)| h.as_str())
            .unwrap_or_else(|| panic!("{name} is not written"))
    };
    for name in ["apps/reader", "apps/reader/releases", "apps/reader/docs"] {
        let html = get(name);
        assert!(html.contains(NOINDEX), "{name} has no noindex");
        assert!(html.contains("<h1"), "{name} is a real page");
    }
    // The downloads stay on them, and the page names no other page of the app.
    assert!(get("apps/reader").contains("<h2 id=\"downloads\">Downloads</h2>"));
    assert!(get("apps/reader/releases").contains("<h2>Downloads</h2>"));
    assert!(!get("apps/reader").contains("class=\"app-links\""));
    assert!(!get("apps/reader").contains("class=\"app-web\""));
    assert!(!get("apps/reader/releases").contains("&larr;") && !get("apps/reader/releases").contains("<p>Reader</p>"));
    // The other apps stay as they are.
    assert!(get("apps/review").contains("<p class=\"app-links\"><a href=\"/apps/review/releases\">Releases</a>"));
    assert!(!get("apps/review").contains(NOINDEX));
    assert!(get("apps/builder").contains("<p class=\"app-links\"><a href=\"/apps/builder/releases\">Releases</a>"));
    assert!(!get("apps/builder").contains(NOINDEX));
}

#[test]
fn the_group_development_lists_its_apps_in_order_and_no_menu_names_the_reader() {
    let menu = crate::docgen::azlin_nav("workspace");
    let lists = lists_of(&menu, "Development");
    assert_eq!(lists.len(), 2, "the flyover and the drawer");
    for list in lists {
        assert!(!list.contains("Reader") && !list.contains("fl-plain"), "{list}");
        let mut at = 0;
        for (slug, name) in [("code", "Code"), ("review", "Review"), ("companion", "Review Companion"), ("builder", "Builder")] {
            let entry = format!("<li><a href=\"/apps/{slug}\">{name}</a></li>");
            let found = list.find(&entry).unwrap_or_else(|| panic!("{entry} is not in {list}"));
            assert!(found >= at, "the order of the group: {list}");
            at = found;
        }
    }
    // the list of the apps names Builder in the place of the Reader
    let development = development_of_the_index(&site_map());
    assert!(development.contains("<li><a href=\"/apps/builder\">Builder</a></li>"), "{development}");
    assert!(development.contains("<li><a href=\"/apps/review\">Review</a></li>"), "{development}");
    assert!(!development.contains("Reader") && !development.contains("fl-plain"), "{development}");
    assert!(!index_html(&site_map(), &manifest()).contains("/apps/reader"));
}

#[test]
fn builder_is_linked_in_the_menu_the_drawer_the_list_the_sitemap_and_the_search_and_its_pages_are_indexed() {
    let map = site_map();
    let m = manifest();
    let builder = app(&m, "AzBuilder");
    assert!(is_listed(&map, builder) && is_linked(&map, builder));
    assert_eq!(slug(&map, builder), "builder");
    assert!(!hidden_paths().contains(&"/apps/builder".to_string()), "{:?}", hidden_paths());
    assert!(map.public_paths().contains("/apps/builder"));
    assert!(map.sitemap_xml(&[]).contains("/apps/builder</loc>"));
    assert!(map.search_json().contains("\"n\":\"Builder\"") && map.search_json().contains("\"a\":\"/apps/builder\""));
    // the page of the app has no noindex and its links, as the pages of every listed app
    let page = app_html(&map, builder, "0.2.0", &[], Some(&copy()));
    assert!(!page.contains(NOINDEX), "{page}");
    assert!(page.contains("<p class=\"app-links\"><a href=\"/apps/builder/releases\">Releases</a>"), "{page}");
    assert!(page.contains("<li><a href=\"/apps/builder\" aria-current=\"page\">Builder</a></li>"), "the menu lights its entry: {page}");
    assert!(!releases_html(&map, builder, "0.2.0", Some(&copy()), "").contains(NOINDEX));
    assert!(!docs_html(&map, builder, None, &[], Some(&copy())).contains(NOINDEX));
}

#[test]
fn the_menu_of_a_page_of_the_reader_lights_the_apps_entry_as_for_a_hidden_demo() {
    let all = pages_with_the_web_version_of_the_reader();
    let (_, html) = all.iter().find(|(p, _)| p == "apps/reader/docs").unwrap();
    assert!(html.contains("<li><a href=\"/apps\" aria-current=\"page\">Apps</a></li>"), "{html}");
    assert!(!html.contains("fl-plain"), "no entry of the menu is plain text: {html}");
}

#[test]
fn the_sitemap_and_the_search_leave_the_reader_out_and_keep_the_others() {
    let map = site_map();
    let xml = map.sitemap_xml(&[]);
    assert!(!xml.contains("/apps/reader"), "{xml}");
    assert!(xml.contains("/apps/review</loc>") && xml.contains("/apps</loc>"), "{xml}");
    let json = map.search_json();
    assert!(!json.contains("/apps/reader") && !json.contains("\"n\":\"Reader\""), "{json}");
    assert!(json.contains("\"n\":\"Review\"") && json.contains("\"a\":\"/apps/review\""), "{json}");
    assert!(!map.public_paths().contains("/apps/reader") && map.public_paths().contains("/apps/review"));
    // The build adds the pages it finds below /apps, minus the hidden addresses. The pages of the Reader are
    // written, and they are hidden.
    let hidden = hidden_paths();
    assert!(hidden.contains(&"/apps/reader".to_string()), "{hidden:?}");
    let mut found: Vec<String> =
        ["/apps", "/apps/review", "/apps/builder", "/apps/reader", "/apps/reader/releases", "/apps/reader/docs"]
            .iter()
            .map(|p| p.to_string())
            .collect();
    found.retain(|path| !is_hidden_path(&hidden, path));
    assert_eq!(found, ["/apps", "/apps/review", "/apps/builder"]);
    assert!(!map.sitemap_xml(&found).contains("/apps/reader"));
}

#[test]
fn with_the_switch_off_an_app_is_plain_text_in_the_menus_and_the_list_and_its_pages_name_no_link() {
    let map = with_link("AzBuilder", false);
    let m = manifest();
    let builder_app = app(&m, "AzBuilder");
    assert!(!map.is_app_linked("AzBuilder") && !is_linked(&map, builder_app));
    assert!(is_listed(&map, builder_app), "the entry stays in its group");
    let plain = "<li><span class=\"fl-plain\">Builder</span></li>";
    for menu in [crate::docgen::site_nav::tabs_html(&map, "workspace"), crate::docgen::site_nav::drawer_html(&map, "workspace")] {
        let lists = lists_of(&menu, "Development");
        assert_eq!(lists.len(), 1, "{menu}");
        assert!(lists[0].contains(plain) && !lists[0].contains("/apps/builder"), "{}", lists[0]);
        assert!(lists[0].contains("<li><a href=\"/apps/review\">Review</a></li>"), "{}", lists[0]);
        assert!(lists[0].contains("<li><a href=\"/apps/code\">Code</a></li>"), "{}", lists[0]);
    }
    let development = development_of_the_index(&map);
    assert!(development.contains(plain) && !development.contains("/apps/builder"), "{development}");
    // its pages are written like those of a hidden demo, with no link of their own
    let mut c = copy();
    c.web = Some("https://builder.azlin.io".to_string());
    let page = app_html(&map, builder_app, "0.2.0", &[], Some(&c));
    assert!(page.contains(NOINDEX) && !page.contains("class=\"app-links\"") && !page.contains("class=\"app-web\""), "{page}");
    let releases = releases_html(&map, builder_app, "0.2.0", Some(&c), "");
    assert!(releases.contains(NOINDEX) && !releases.contains("&larr;") && !releases.contains("class=\"app-links\""), "{releases}");
    assert!(docs_html(&map, builder_app, None, &[], Some(&c)).contains(NOINDEX));
    // the sitemap and the search leave it out and keep the others
    let xml = map.sitemap_xml(&[]);
    assert!(!xml.contains("/apps/builder") && xml.contains("/apps/review</loc>") && xml.contains("/apps/code</loc>"), "{xml}");
    let json = map.search_json();
    assert!(!json.contains("/apps/builder") && !json.contains("\"n\":\"Builder\""), "{json}");
    assert!(!map.public_paths().contains("/apps/builder"));
}

#[test]
fn a_page_that_is_not_linked_needs_no_file_in_the_finished_site() {
    let dir = tempfile::tempdir().unwrap();
    let off = with_link("AzBuilder", false).verify_tree(dir.path());
    assert!(!off.iter().any(|p| p.contains("app-builder")), "{off:?}");
    assert!(off.iter().any(|p| p.contains("app-review")), "the other pages are still checked: {off:?}");
    let on = with_link("AzBuilder", true).verify_tree(dir.path());
    assert!(on.iter().any(|p| p.contains("app-builder")), "{on:?}");
}

#[test]
fn the_card_of_a_front_page_app_that_is_not_linked_has_its_name_and_no_buttons() {
    let text = |_: &str| "<p class=\"card-text\">The words of the card.</p>\n".to_string();
    let web = |package: &str| Some(format!("https://{}.azlin.io", package.to_lowercase()));
    let cards = |map: &SiteMap| front_cards_html(map, Path::new("/nonexistent"), "0.2.0", &text, &web);
    let on = cards(&with_link("AzDrive", true));
    assert!(on.contains("href=\"/apps/drive\">Download</a>") && on.contains("class=\"app-web\""), "{on}");
    let off = cards(&with_link("AzDrive", false));
    assert!(off.contains("<h3>Drive <span class=\"pill\">Beta</span></h3>"), "the card stays: {off}");
    assert!(!off.contains("href=\"/apps/drive\"") && !off.contains("https://azdrive.azlin.io"), "{off}");
    // the cards of the other apps keep their buttons
    assert!(off.contains("href=\"/apps/mail\">Download</a>"), "{off}");
}

#[test]
fn an_app_added_to_a_group_is_linked_everywhere() {
    let map = with_the_reader_in_development();
    let m = manifest();
    let reader = app(&m, "AzReader");
    assert!(is_linked(&map, reader));
    let entry = "<li><a href=\"/apps/reader\">Reader</a></li>";
    // the shell of the page has the menu of the real map, so only the list of the group is looked at
    let development = development_of_the_index(&map);
    assert!(development.contains(entry) && !development.contains("fl-plain"), "{development}");
    for menu in [crate::docgen::site_nav::tabs_html(&map, "workspace"), crate::docgen::site_nav::drawer_html(&map, "workspace")] {
        let list = lists_of(&menu, "Development");
        assert_eq!(list.len(), 1, "{menu}");
        assert!(list[0].contains(entry) && !list[0].contains("fl-plain"), "{}", list[0]);
    }
    // its pages link each other and its web version, and are indexed
    let mut c = copy();
    c.web = Some("https://reader.azlin.io".to_string());
    let page = app_html(&map, reader, "0.2.0", &[], Some(&c));
    assert!(
        page.contains("<p class=\"app-links\"><a href=\"/apps/reader/releases\">Releases</a> <a href=\"/apps/reader/docs\">Documentation</a></p>"),
        "{page}"
    );
    assert!(page.contains("class=\"app-web\"") && !page.contains(NOINDEX), "{page}");
    assert!(releases_html(&map, reader, "0.2.0", Some(&c), "").contains("<p class=\"app-links\"><a href=\"/apps/reader\">&larr; Reader</a></p>"));
    assert!(!docs_html(&map, reader, None, &[], Some(&c)).contains(NOINDEX));
    // the sitemap and the search name it
    assert!(map.sitemap_xml(&[]).contains("/apps/reader</loc>"));
    assert!(map.search_json().contains("\"a\":\"/apps/reader\""));
    assert!(map.public_paths().contains("/apps/reader"));
    // and the page needs its file in the finished site
    let dir = tempfile::tempdir().unwrap();
    assert!(map.verify_tree(dir.path()).iter().any(|p| p.contains("app-reader")));
}

// ---- the names of the apps --------------------------------------------------------------------
//
// The menu and the pages of an app call it one thing: the name of its entry in the site map.

#[test]
fn every_listed_app_has_the_name_of_its_menu_entry_in_its_titles_headings_and_releases() {
    let map = site_map();
    let m = manifest();
    let mut seen = 0;
    for entry in map.app_groups.iter().flat_map(|g| g.apps.iter()) {
        let a = app(&m, &entry.package);
        let name = esc(&entry.name);
        let page = app_html(&map, a, "0.2.0", &[], None);
        assert!(page.contains(&format!("<title>{name} - Azlin</title>")), "{}: {page}", entry.package);
        assert!(page.contains(&format!("<h1 id=\"hero-heading\">{name}</h1>")), "{}: {page}", entry.package);
        let releases = releases_html(&map, a, "0.2.0", None, "");
        assert!(releases.contains(&format!("<title>{name} releases - Azlin</title>")), "{}", entry.package);
        assert!(releases.contains(&format!("<h1 id=\"hero-heading\">{name} releases</h1>")), "{}", entry.package);
        assert!(releases.contains(&format!("&larr; {name}</a></p>")), "{}: the way back names the app", entry.package);
        let docs = docs_html(&map, a, None, &[], None);
        assert!(docs.contains(&format!("<title>{name} - Azlin</title>")), "{}", entry.package);
        assert!(docs.contains(&format!("<h1>{name}</h1>")), "{}", entry.package);
        seen += 1;
    }
    assert!(seen >= 12, "the check saw {seen} apps");
}

#[test]
fn the_presentation_app_is_called_present_on_every_page_the_package_stays_azshow() {
    let map = site_map();
    let m = manifest();
    let show = app(&m, "AzShow");
    assert_eq!(slug(&map, show), "present");
    assert_eq!(show.package, "AzShow", "the package is the technical name");
    // the front card, the menu, the drawer and the list
    let cards = front_cards_html(&map, Path::new("/nonexistent"), "0.2.0", &|_| String::new(), &|_| None);
    assert!(cards.contains("<h3>Azlin Present <span class=\"pill\">Beta</span></h3>"), "{cards}");
    let entry = "<li><a href=\"/apps/present\">Present</a></li>";
    let menu = crate::docgen::azlin_nav("workspace");
    assert_eq!(menu.matches(entry).count(), 2, "the flyover and the drawer");
    assert!(index_html(&map, &m).contains(entry));
    for html in [&menu, &index_html(&map, &m)] {
        assert!(!html.contains(">Show<"), "no entry is called Show: {html}");
    }
    // the three pages of the app
    let page = app_html(&map, show, "0.2.0", &[], Some(&copy()));
    assert!(page.contains("<title>Present - Azlin</title>") && page.contains("<h1 id=\"hero-heading\">Present</h1>"), "{page}");
    assert!(page.contains("<li><a href=\"/apps/present\" aria-current=\"page\">Present</a></li>"), "{page}");
    assert!(!page.contains(">Show<") && !page.contains("Show - Azlin") && !page.contains("Show releases"), "{page}");
    let releases = releases_html(&map, show, "0.2.0", Some(&copy()), "");
    assert!(releases.contains("<title>Present releases - Azlin</title>") && releases.contains("&larr; Present</a>"), "{releases}");
    assert!(releases.contains("AzShow-linux.tar.gz"), "the name of the file is technical");
    assert!(docs_html(&map, show, None, &[], Some(&copy())).contains("<h1>Present</h1>"));
}

#[test]
fn no_page_of_an_app_has_a_paragraph_that_holds_only_the_name_of_an_app_or_a_link_to_one() {
    // The releases page once ended with `<p><a href="/apps/<slug>">Name</a></p>`, and `<p>Name</p>` for an app that is not linked.
    // The way back is a link of the row under the title now, and the page ends with its last block.
    let map = site_map();
    let m = manifest();
    let all = pages("0.2.0", "2026-12-12", Path::new("/nonexistent"), Path::new("/nonexistent"), &IndexMap::new());
    assert_eq!(all.len(), 1 + 3 * m.apps.len(), "the list and three pages for every app");
    for (path, html) in &all {
        let main = &html[..html.find("</main>").unwrap_or(html.len())];
        assert!(!main.contains("<p><a href=\"/apps/"), "{path} has a paragraph that holds only a link to an app");
        for app in &m.apps {
            let name = esc(name_of(&map, app));
            assert!(!main.contains(&format!("<p>{name}</p>")), "{path} has a paragraph that holds only the name {name}");
        }
    }
    // the releases page of every app that is linked has the way back in the row under the title, once
    for app in m.apps.iter().filter(|a| is_linked(&map, a)) {
        let slug = slug(&map, app);
        let (_, html) = all.iter().find(|(p, _)| *p == format!("apps/{slug}/releases")).expect("the releases page");
        let back = format!("<p class=\"app-links\"><a href=\"/apps/{slug}\">&larr; {}</a></p>", esc(name_of(&map, app)));
        assert_eq!(html.matches(&back).count(), 1, "{slug}: {html}");
        let title = html.find("</h1>").expect("the title");
        assert!(title < html.find(&back).unwrap(), "{slug}: the way back is under the title");
    }
}
