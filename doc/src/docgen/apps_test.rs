use super::*;

fn manifest() -> Manifest {
    Manifest::embedded()
}

fn app<'a>(m: &'a Manifest, package: &str) -> &'a App {
    m.app(package)
        .unwrap_or_else(|| panic!("{package} is not in the demo list"))
}

/// The apps of the demo list that are in no group of the site map: the hidden demos.
const HIDDEN: [&str; 13] = [
    "AzWidgets",
    "AzPaint",
    "AzCalculator",
    "AzClock",
    "AzDashboard",
    "AzWorkspace",
    "AzMonitor",
    "AzMusic",
    "AzPdf",
    "AzPhoto",
    "AzSetup",
    "AzShells",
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
            ("The suite", vec!["Overview", "Workspace", "Apps", "FAQ"]),
            ("Workspace", vec!["Drive", "Mail", "Meet", "Writer", "Sheets", "Show", "ERP"]),
            ("Collaboration", vec!["Calendar", "Notes", "Tasks", "Contacts", "PasswordManager"]),
            ("Development", vec!["Code", "Review", "ReviewCompanion", "Builder", "Terminal"]),
            ("Personal", vec!["Maps", "News", "Player", "Reader"]),
        ]
    );
}

#[test]
fn the_entries_of_the_suite_go_to_the_home_page_the_app_of_the_suite_the_apps_and_the_faq() {
    let map = site_map();
    let suite = &map.product("workspace").unwrap().groups[0];
    let hrefs: Vec<&str> = suite.pages.iter().map(|p| p.href.as_str()).collect();
    assert_eq!(hrefs, ["/", "/apps/workspace", "/apps", "/#faq"]);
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
    want("Show", "present");
    want("Terminal", "term");
    want("ReviewCompanion", "companion");
    want("PasswordManager", "passwordmanager");
    want("Drive", "drive");
    want("ERP", "erp");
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
    let index = index_html(&map, &m, &IndexMap::new());
    let menu = crate::docgen::azlin_nav("workspace");
    let paths = hidden_paths();
    assert_eq!(paths.len(), expected.len());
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
    let index = index_html(&map, &m, &IndexMap::new());
    let menu = crate::docgen::azlin_nav("workspace");
    for a in map.app_groups.iter().flat_map(|g| g.apps.iter()) {
        let path = format!("/apps/{}", slug(&map, app(&m, &a.package)));
        assert!(index.contains(&format!("href=\"{path}\"")), "{path} is not in the list");
        assert!(menu.contains(&format!("href=\"{path}\"")), "{path} is not in the menu");
    }
}

#[test]
fn the_pages_of_a_hidden_demo_are_written_with_noindex_and_the_others_are_not() {
    let all = pages("0.2.0", "", Path::new("."), Path::new("/nonexistent"), &IndexMap::new());
    let get = |name: &str| all.iter().find(|(p, _)| p == name).map(|(_, h)| h.as_str()).unwrap_or_else(|| panic!("{name} is not written"));
    for name in ["apps/paint", "apps/paint/releases", "apps/paint/docs", "apps/widgets"] {
        let html = get(name);
        assert!(html.contains(NOINDEX), "{name} has no noindex");
        assert!(html.contains("<h1"), "{name} is a real page");
    }
    for name in ["apps/review", "apps/review/releases", "apps/review/docs", "apps/docs", "apps"] {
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
    let html = index_html(&map, &m, &IndexMap::new());
    for group in &map.app_groups {
        assert!(html.contains(&format!("<h2>{}</h2>", group.title)), "{}", group.title);
        for listed in &group.apps {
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
    }
    assert!(!html.contains("app-label") && !html.contains(">Demo<"), "no chip beside an app");
}

#[test]
fn the_page_of_an_app_has_its_name_description_and_its_builds() {
    let map = site_map();
    let m = manifest();
    let a = app(&m, "AzReview");
    let html = app_html(&map, a, "0.2.0", &[], None);
    assert!(html.contains("<h1 id=\"hero-heading\">Review</h1>"));
    assert!(html.contains("<title>Review - Azlin</title>"));
    assert!(!html.contains("app-label") && !html.contains(">Demo<"), "the title has no chip");
    assert!(
        html.contains("<h4>Linux</h4><p class=\"docs-card-file\">AzReview-linux.tar.gz</p></a>"),
        "{html}"
    );
    assert!(html.contains("<a href=\"/apps/review/releases\">Releases</a>"));
    assert!(html.contains("<a href=\"/apps/review/docs\">Docs</a>"));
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
    let with = docs_html(&map, a, Some("# Using it\n\nOpen a file."), None);
    assert!(
        with.contains("<h1>Using it</h1>") && with.contains("Open a file."),
        "{with}"
    );
    let without = docs_html(&map, a, None, None);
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

/// The heading of a card: the name and the Beta marker of the product.
fn heading(name: &str) -> String {
    format!("<h3>{name} <span class=\"pill\">Beta</span></h3>")
}

#[test]
fn an_entry_of_the_front_page_is_one_card_and_its_buttons_below_it() {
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
        assert!(
            below.contains(&format!(
                "<a class=\"btn btn-primary\" href=\"/apps/{slug}\">Download</a>"
            )),
            "{name}: {below}"
        );
        assert!(!card.contains("Download"), "the buttons are below the card: {name}");
    }
}

#[test]
fn the_text_of_a_card_stands_above_its_strip() {
    let html = cards(&|package| format!("<p>text of {package}</p>"));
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
fn the_page_header_the_list_and_the_other_pages_of_an_app_carry_the_web_link() {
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
    assert!(releases_html(&map, a, "0.2.0", Some(&c), "").contains(link));
    assert!(docs_html(&map, a, None, Some(&c)).contains(link));
    let mut copies = IndexMap::new();
    copies.insert("AzReview".to_string(), c.clone());
    let list = index_html(&map, &m, &copies);
    assert_eq!(list.matches("class=\"app-web\"").count(), 1, "{list}");
    assert!(list.contains(link));
    // no address, no link
    assert!(!app_html(&map, a, "0.2.0", &[], None).contains("app-web"));
    assert!(!index_html(&map, &m, &IndexMap::new()).contains("app-web"));
}

/// The cards are made from the data. The hand-written cards, the Coming soon pill and its style
/// are gone from the template, and the FAQ says that the apps are in beta.
#[test]
fn the_template_of_the_front_page_holds_no_hand_written_cards_and_no_coming_soon() {
    let template = include_str!("../../templates/azlin-index.template.html");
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
    assert!(template.contains("<p>Partly - Azlin Workspace and its apps (Office, Meet, Calendar, Drive, Mail and more) are in beta"));
    assert!(!include_str!("../../templates/flora.css").contains(".pill-soon"));
}

/// The only web build the pipeline has is the Docker image of an app with `docker = true`. The
/// button shows only there.
#[test]
fn the_web_version_button_shows_only_for_an_app_with_a_web_build() {
    let html = cards(&|_| String::new());
    let m = manifest();
    for (package, name) in [
        ("AzWriter", "Azlin Docs"),
        ("AzSheets", "Azlin Sheets"),
        ("AzShow", "Azlin Present"),
    ] {
        let entry = html
            .split("<div class=\"app-entry\">")
            .find(|e| e.contains(&heading(name)))
            .unwrap();
        let has_web = entry.contains(">Web version</a>");
        assert_eq!(has_web, app(&m, package).docker, "{package}");
        if has_web {
            assert!(
                entry.contains(&format!(
                    "<a class=\"btn btn-secondary\" href=\"/ui/release/0.2.0#demo-web-{package}\">Web version</a>"
                )),
                "{entry}"
            );
        }
    }
}

/// The button goes to `#demo-web-<Package>` of the release page. It shows only when the release
/// page has that anchor, and the address ends in the anchor the page has.
#[test]
fn the_web_version_button_shows_only_for_an_app_whose_anchor_the_release_page_has() {
    let map = site_map();
    let m = manifest();
    let release = crate::dllgen::demo_apps::demos_section_html("0.2.0", &m, asset_url);
    let mut with_button = 0;
    for a in &m.apps {
        let anchor = format!("id='demo-web-{}'", a.package);
        let html = app_html(&map, a, "0.2.0", &[], None);
        assert_eq!(html.contains(">Web version</a>"), release.contains(&anchor), "{}", a.package);
        if release.contains(&anchor) {
            with_button += 1;
            assert!(
                html.contains(&format!("href=\"/ui/release/0.2.0#demo-web-{}\">Web version</a>", a.package)),
                "{}",
                a.package
            );
        }
    }
    assert!(with_button > 0, "some app has a web build");
}

#[test]
fn the_page_of_an_app_has_the_web_version_button_only_with_a_web_build() {
    let map = site_map();
    let m = manifest();
    for a in &m.apps {
        let html = app_html(&map, a, "0.2.0", &[], None);
        assert_eq!(html.contains(">Web version</a>"), a.docker, "{}", a.package);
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
fn an_app_without_pictures_shows_a_phone_and_a_desktop_placeholder_of_the_size_of_the_job() {
    let screens = screens_or_placeholders(Path::new("/nonexistent"), "docs");
    assert_eq!(screens.len(), 2);
    assert_eq!(screens[0].platform, "mobile");
    assert_eq!((screens[0].width, screens[0].height), (412, 891));
    assert_eq!(screens[1].platform, "desktop");
    assert_eq!((screens[1].width, screens[1].height), (1280, 800));
    let html = strip_html("Azlin Docs", "docs", &screens);
    assert!(
        html.contains("src=\"/apps/placeholder-mobile.svg\" alt=\"\" width=\"412\" height=\"891\""),
        "{html}"
    );
    assert!(
        html.contains("src=\"/apps/placeholder-desktop.svg\" alt=\"\" width=\"1280\" height=\"800\""),
        "{html}"
    );
    assert!(!html.contains("azwriter-hero"), "not the picture of the repository");
}

#[test]
fn a_placeholder_is_a_flat_surface_of_the_exact_size_with_no_text() {
    for (path, svg) in placeholder_files() {
        assert!(path.starts_with("apps/placeholder-") && path.ends_with(".svg"), "{path}");
        assert!(!svg.contains("<text"), "{svg}");
        assert_eq!(svg.matches("<rect").count(), 1, "{svg}");
        assert!(svg.contains(PLACEHOLDER_TINT), "{svg}");
    }
    let phone = placeholder_svg(PHONE_SIZE);
    assert!(phone.contains("width=\"412\" height=\"891\" viewBox=\"0 0 412 891\""), "{phone}");
    let desktop = placeholder_svg(DESKTOP_SIZE);
    assert!(desktop.contains("width=\"1280\" height=\"800\" viewBox=\"0 0 1280 800\""), "{desktop}");
}

#[test]
fn the_tint_of_the_placeholders_is_the_green_of_the_workspace() {
    let css = include_str!("../../templates/flora.css");
    assert!(
        css.contains(&format!("--site-accent-green: {PLACEHOLDER_TINT};")),
        "the placeholders and flora.css name different greens"
    );
}

#[test]
fn the_page_of_an_app_shows_the_placeholders_until_the_job_has_run() {
    let map = site_map();
    let m = manifest();
    let a = app(&m, "AzReview");
    let screens = screens_or_placeholders(Path::new("/nonexistent"), "review");
    let html = app_html(&map, a, "0.2.0", &screens, None);
    assert!(html.contains("placeholder-mobile.svg") && html.contains("placeholder-desktop.svg"));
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
fn the_description_of_the_page_is_the_copy_of_the_app_and_stands_above_the_pictures() {
    let map = site_map();
    let m = manifest();
    let c = copy();
    let screens = screens_or_placeholders(Path::new("/nonexistent"), "review");
    let html = app_html(&map, app(&m, "AzReview"), "0.2.0", &screens, Some(&c));
    let text = html.find("A description of the app.").expect("the description");
    assert!(text < html.find("class=\"shots\"").unwrap(), "{html}");
    assert!(html.contains("<li>one thing it does</li>"), "{html}");
    let without = app_html(&map, app(&m, "AzReview"), "0.2.0", &screens, None);
    assert!(!without.contains("app-description"), "no copy, no invented text: {without}");
}

#[test]
fn the_card_of_the_front_page_shows_the_card_text_of_the_copy() {
    let c = copy();
    let html = cards(&|package| {
        if package == "AzWriter" {
            crate::docgen::app_copy::card_html(Some(&c))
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
    assert!(html.contains("<h2>0.2.0</h2>") && html.contains("<h2>0.1.0</h2>"), "{html}");
    assert!(html.contains("<time datetime=\"2026-12-05\">2026-12-05</time>"), "{html}");
    assert!(html.contains("<time datetime=\"2026-01-02\">2026-01-02</time>"), "{html}");
    assert!(
        html.find("<h2>Downloads</h2>").unwrap() < html.find("<h2>0.2.0</h2>").unwrap(),
        "the builds come first: {html}"
    );
}

#[test]
fn the_docs_page_has_the_docs_of_the_copy_before_the_readme() {
    let map = site_map();
    let m = manifest();
    let c = copy();
    let html = docs_html(&map, app(&m, "AzReview"), Some("# Readme\n\nOld."), Some(&c));
    assert!(html.contains("<h2>Getting started</h2>") && html.contains("Open a file."), "{html}");
    assert!(!html.contains("Old."), "{html}");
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
        // An app the job has no scenes for yet shows the placeholders on its card.
        let Some(scene) = apps
            .iter()
            .find(|a| a["package"].as_str() == Some(front.package.as_str()))
        else {
            continue;
        };
        assert_eq!(scene["slug"].as_str(), Some(front.slug.as_str()), "{}", front.package);
    }
}

/// The placeholders have the size of the pictures of the job: the window of a platform in points,
/// less the bands the picture cuts off.
#[test]
fn the_placeholders_have_the_size_of_the_pictures_of_the_job() {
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
fn the_sections_stand_between_the_description_and_the_downloads_and_take_the_place_of_the_strip() {
    let map = site_map();
    let m = manifest();
    let c = copy_with_sections();
    let html = app_html(&map, app(&m, "AzReview"), "0.2.0", &job_screens(), Some(&c));
    let at = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("{needle} in {html}"));
    assert!(at("A description of the app.") < at("class=\"app-features\""), "{html}");
    assert!(at("class=\"app-features\"") < at("<h2>Downloads</h2>"), "{html}");
    assert!(at("First feature") < at("Second feature"));
    assert!(html.contains("app-feature-text-left") && html.contains("app-feature-text-right"));
    assert!(!html.contains("class=\"shots\""), "the strip is left out: {html}");
    assert!(html.contains("src=\"/apps/review/desktop-1.webp\"") && html.contains("src=\"/apps/review/mobile-1.webp\""));
}

#[test]
fn an_app_without_sections_keeps_its_strip_and_leaves_out_the_pictures_of_the_sections() {
    let map = site_map();
    let m = manifest();
    let c = copy();
    let html = app_html(&map, app(&m, "AzReview"), "0.2.0", &job_screens(), Some(&c));
    assert!(html.contains("class=\"shots\"") && !html.contains("app-features"), "{html}");
    assert!(html.contains("desktop-3.webp"));
    for left_out in ["desktop-1.webp", "mobile-1.webp", "desktop-2.webp"] {
        assert!(!html.contains(left_out), "{left_out} is for a section only: {html}");
    }
    let only = vec![screen("desktop", "desktop-1.webp", "chart", false)];
    assert_eq!(strip_html("A", "a", &only), "");
}

#[test]
fn a_scene_that_has_no_picture_yet_shows_the_placeholder_of_its_device_at_the_size_of_the_job() {
    let map = site_map();
    let m = manifest();
    let c = copy_with_sections();
    let html = app_html(&map, app(&m, "AzReview"), "0.2.0", &[], Some(&c));
    assert!(
        html.contains("src=\"/apps/placeholder-desktop.svg\" alt=\"\" width=\"1280\" height=\"800\""),
        "{html}"
    );
    assert!(
        html.contains("src=\"/apps/placeholder-mobile.svg\" alt=\"\" width=\"412\" height=\"891\""),
        "{html}"
    );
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
fn an_app_with_phone_builds_has_a_tile_for_each_and_each_tile_says_what_the_file_is() {
    let m = manifest();
    let html = downloads_html("0.2.0", app(&m, "AzCalendar"));
    let tile = |file: &str| {
        let at = html.find(&format!("-{file}\"")).unwrap_or_else(|| panic!("no tile for {file}: {html}"));
        let end = html[at..].find("</a>").unwrap() + at;
        &html[html[..at].rfind("<a ").unwrap()..end]
    };
    let arm64 = tile("android-arm64.apk");
    assert!(arm64.contains("data-os=\"android\"") && arm64.contains("<h4>Android arm64 APK</h4>"), "{arm64}");
    assert!(arm64.contains("<p class=\"docs-card-note\">For Android phones. You install the file yourself.</p>"), "{arm64}");
    let emulator = tile("android-x86_64.apk");
    assert!(emulator.contains("data-os=\"android\"") && emulator.contains("For the Android emulator."), "{emulator}");
    let device = tile("ios-device.app.zip");
    assert!(device.contains("data-os=\"ios\"") && device.contains("<h4>iOS device</h4>"), "{device}");
    assert!(device.contains("<p class=\"docs-card-note\">Unsigned build. It needs sideloading.</p>"), "{device}");
    let sim = tile("ios-sim.app.zip");
    assert!(sim.contains("data-os=\"ios\"") && sim.contains("For the iOS Simulator only."), "{sim}");
    assert_eq!(html.matches("docs-card-note").count(), 4, "a desktop tile has no line: {html}");
}

#[test]
fn a_desktop_app_has_no_phone_tile_and_no_line() {
    let m = manifest();
    let html = downloads_html("0.2.0", app(&m, "AzReview"));
    assert!(!html.contains("data-os=\"android\"") && !html.contains("data-os=\"ios\""), "{html}");
    assert!(!html.contains("docs-card-note"), "{html}");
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
            let phone = matches!(
                column,
                Column::AndroidArm64 | Column::AndroidX86_64 | Column::IosDevice | Column::IosSim
            );
            assert!(html.contains(&format!("/{file}\"")), "{} has no tile for {file}", a.package);
            assert_eq!(note_of(column).is_some(), phone, "{column:?}");
            phone_apps += usize::from(phone);
        }
        for store in ["App Store", "Play Store", "Google Play", "TestFlight"] {
            assert!(!html.contains(store), "{} claims {store}", a.package);
        }
    }
    assert!(phone_apps > 0, "the demo list has apps for phones");
}

// ---- the app of the suite ---------------------------------------------------------------------
//
// These tests put one front app with `suite = true` in the place of the one of the map: it gives
// the name, the address, the words, the picture and the downloads.

use crate::api::{AppSection, SectionShot};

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
        description: vec!["Azlin Workspace installs the apps.".to_string()],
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

fn builds_of(package: &str) -> usize {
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
    assert_eq!(titles, ["Overview", "Workspace", "Apps", "FAQ"]);
    // The menu of every page has a group of that name, so the list is what has to leave it out.
    let list = index_html(&map, &manifest(), &IndexMap::new());
    assert!(!list.contains("<h2>The suite</h2>"), "{list}");
    assert!(!list.contains("Azlin Workspace"), "{list}");
}

#[test]
fn the_section_of_the_suite_is_the_two_column_block_with_the_name_the_beta_marker_and_the_card() {
    let map = suite_map(suite_entry("Azlin Workspace", "workspace", None));
    let html = suite_section(&map, Some(&suite_copy(true)));
    assert!(html.contains("<div class=\"ui-example-grid\">"), "{html}");
    assert!(
        html.contains("<h2 class=\"feature-title\">Azlin Workspace <span class=\"pf-flag\">Beta</span></h2>"),
        "{html}"
    );
    assert!(html.contains("Install and update the Azlin apps, and later set up your own servers."), "{html}");
    assert!(html.contains("<div class=\"feature-image\">") && html.contains("<div class=\"feature-code\">"), "{html}");
    assert!(!html.contains("Status:"), "no status label: {html}");
}

#[test]
fn the_picture_is_the_first_desktop_picture_of_the_copy_and_the_slot_is_left_out_without_one() {
    let map = suite_map(suite_entry("Azlin Workspace", "workspace", None));
    let html = suite_section(&map, Some(&suite_copy(true)));
    // the screenshot job has not run: the flat placeholder of the device, with its size and no description
    assert!(html.contains("src=\"/apps/placeholder-desktop.svg\" alt=\"\" width=\"1280\" height=\"800\""), "{html}");
    let html = suite_section(&map, Some(&suite_copy(false)));
    assert!(!html.contains("feature-image") && !html.contains("<img"), "{html}");
    assert!(html.contains("feature-code"), "the download panel stays: {html}");
}

#[test]
fn the_download_panel_has_the_main_button_one_option_for_each_build_and_the_link_to_the_page() {
    let map = suite_map(suite_entry("Azlin Workspace", "workspace", None));
    let html = suite_section(&map, Some(&suite_copy(true)));
    assert!(html.contains("<select class=\"ws-other\" aria-label=\"Other platforms\""), "{html}");
    assert_eq!(html.matches("data-label=\"").count(), builds_of("AzWorkspace"), "{html}");
    assert!(builds_of("AzWorkspace") > 0);
    assert_eq!(html.matches("class=\"btn btn-primary ws-main\"").count(), 1, "{html}");
    assert!(html.contains(">Download for "), "{html}");
    assert!(html.contains("<a class=\"ws-more\" href=\"/apps/workspace\">More about Azlin Workspace</a>"), "{html}");
    // the script that picks the build of the visitor's system, and the options it reads
    assert!(html.contains("data-os=\"") && html.contains("data-label=\"") && html.contains("<script>"), "{html}");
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
    assert!(html.contains("<h2 class=\"feature-title\">Hub "), "{html}");
    assert!(html.contains("href=\"/apps/hub\">More about Hub</a>"), "{html}");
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
            ("FAQ", "/#faq")
        ]
    );
    let m = manifest();
    assert!(is_listed(&map, app(&m, "AzWorkspace")));
    let index = index_html(&map, &m, &IndexMap::new());
    let suite_at = index.find("<h2>The suite</h2>").expect("the list has the suite first");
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
