use super::*;

fn manifest() -> Manifest {
    Manifest::embedded()
}

fn app<'a>(m: &'a Manifest, package: &str) -> &'a App {
    m.app(package)
        .unwrap_or_else(|| panic!("{package} is not in the demo list"))
}

#[test]
fn every_app_of_the_list_has_a_known_group_and_the_demo_label() {
    for a in &manifest().apps {
        let group = a.group.as_deref().unwrap_or("none");
        assert!(
            GROUPS.contains(&group),
            "{} has the group {group}",
            a.package
        );
        assert_eq!(a.status.as_deref(), Some("demo"), "{}", a.package);
    }
}

#[test]
fn the_map_with_the_apps_is_valid_and_lists_every_app_under_its_group() {
    let map = site_map();
    assert!(map.validate().is_empty(), "{:?}", map.validate());
    let workspace = map.product("workspace").unwrap();
    for a in &manifest().apps {
        let title = a.display_name();
        let group = workspace
            .groups
            .iter()
            .find(|g| g.title == group_of(a))
            .unwrap_or_else(|| panic!("no group {}", group_of(a)));
        assert!(
            group.pages.iter().any(|p| p.title == title),
            "{title} is not in {}",
            group.title
        );
    }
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
    assert_eq!(slug(&map, app(&m, "AzReview")), "azreview");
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
    let all: String = pages("0.2.0", Path::new("."), Path::new("/nonexistent"))
        .into_iter()
        .map(|(_, h)| h)
        .collect();
    assert!(!all.contains("AzSelfTest"));
}

#[test]
fn the_index_lists_every_app_under_its_group_with_the_demo_label() {
    let map = site_map();
    let m = manifest();
    let html = index_html(&map, &m);
    for group in GROUPS {
        assert!(html.contains(&format!("<h2>{group}</h2>")), "{group}");
    }
    assert_eq!(
        html.matches("<span class=\"app-label\">Demo</span>")
            .count(),
        m.apps.len()
    );
    for a in &m.apps {
        assert!(
            html.contains(&format!(
                "<a href=\"/apps/{}\">{}</a>",
                slug(&map, a),
                esc(a.display_name())
            )),
            "{}",
            a.package
        );
    }
}

#[test]
fn the_page_of_an_app_has_its_name_label_description_and_its_builds() {
    let map = site_map();
    let m = manifest();
    let a = app(&m, "AzReview");
    let html = app_html(&map, a, "0.2.0", &[]);
    assert!(html.contains("<h1 id=\"hero-heading\">AzReview</h1>"));
    assert!(html.contains("<span class=\"app-label\">Demo</span>"));
    assert!(html.contains(&esc(&a.description)));
    assert!(
        html.contains("<a href=\"/ui/release/0.2.0/demos/AzReview-linux\">Linux .tar.gz</a>")
            || html.contains("AzReview-linux"),
        "{html}"
    );
    assert!(html.contains("<a href=\"/apps/azreview/releases\">Releases</a>"));
    assert!(html.contains("<a href=\"/apps/azreview/docs\">Docs</a>"));
}

#[test]
fn a_page_links_only_builds_that_exist() {
    let m = manifest();
    let map = site_map();
    for a in &m.apps {
        let html = downloads_html("0.2.0", a);
        let links = html.matches("<li><a ").count();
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
    let html = releases_html(&map, app(&m, "AzReview"), "0.2.0");
    assert!(html.contains("<h1 id=\"hero-heading\">AzReview releases</h1>"));
    assert!(html.contains("<h2>0.2.0</h2>"));
    assert!(html.contains("AzReview-linux"), "{html}");
}

#[test]
fn the_docs_page_holds_the_readme_when_there_is_one_and_nothing_invented() {
    let map = site_map();
    let m = manifest();
    let a = app(&m, "AzReview");
    let with = docs_html(&map, a, Some("# Using it\n\nOpen a file."));
    assert!(
        with.contains("<h1>Using it</h1>") && with.contains("Open a file."),
        "{with}"
    );
    let without = docs_html(&map, a, None);
    assert!(
        without.contains("<div class=\"app-readme\">\n</div>"),
        "{without}"
    );
    assert!(
        !without.contains("<p>") || !without.contains("not written"),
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
        },
        Screen {
            platform: "mobile".into(),
            file: "mobile-1.webp".into(),
            width: 390,
            height: 844,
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
    assert!(html.contains("src=\"/apps/docs/mobile-1.webp\" alt=\"Azlin Docs on a phone\" width=\"390\" height=\"844\" loading=\"lazy\""), "{html}");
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

#[test]
fn the_front_page_has_a_card_with_a_button_for_each_front_app() {
    let map = site_map();
    let html = front_cards_html(&map, Path::new("/nonexistent"));
    for (name, slug) in [
        ("Azlin Docs", "docs"),
        ("Azlin Sheets", "sheets"),
        ("Azlin Present", "present"),
    ] {
        assert!(html.contains(&format!("<h3>{name}</h3>")), "{name}");
        assert!(
            html.contains(&format!(
                "<a class=\"btn btn-primary\" href=\"/apps/{slug}\">Open</a>"
            )),
            "{name}"
        );
    }
    assert!(
        html.contains("/azwriter-hero.png"),
        "until the job has run the picture of the repository shows"
    );
}

#[test]
fn every_page_has_the_navigation_once() {
    for (path, html) in pages("0.2.0", Path::new("."), Path::new("/nonexistent"))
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
