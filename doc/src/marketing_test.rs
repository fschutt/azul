use super::*;

#[test]
fn no_argument_leaves_both_folders_to_the_defaults() {
    assert_eq!(parse_args(&[]).unwrap(), Options::default());
}

#[test]
fn the_site_and_the_checkout_are_read_in_any_order() {
    let options = parse_args(&["--checkout", "/work/azul", "--site", "/work/site"]).unwrap();
    assert_eq!(options.site, Some(PathBuf::from("/work/site")));
    assert_eq!(options.checkout, Some(PathBuf::from("/work/azul")));
}

#[test]
fn an_unknown_argument_is_refused_with_the_usage() {
    let problem = parse_args(&["--out", "x"]).unwrap_err();
    assert!(problem.contains("unknown argument `--out`"), "{problem}");
    assert!(problem.contains("usage: azul-doc marketing"), "{problem}");
}

#[test]
fn a_flag_without_its_folder_is_refused() {
    let problem = parse_args(&["--site"]).unwrap_err();
    assert!(problem.contains("`--site` needs a folder"), "{problem}");
}

#[test]
fn a_flag_given_twice_is_refused() {
    let problem = parse_args(&["--site", "a", "--site", "b"]).unwrap_err();
    assert!(problem.contains("`--site` is given twice"), "{problem}");
}

/// The checkout the tests run in, and the site written from it.
fn written_site() -> (tempfile::TempDir, Vec<PathBuf>) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let api_data = crate::load_api_json(&root.join("api.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let pages = write_site(&root, dir.path(), &api_data, &settings::ToolSettings::default()).unwrap();
    (dir, pages)
}

#[test]
fn the_home_page_and_the_pages_of_the_products_are_written() {
    let (dir, pages) = written_site();
    for name in ["index.html", "ci/index.html", "sdk/index.html", "storage/index.html", "pages/index.html"] {
        let file = dir.path().join(name);
        assert!(pages.contains(&file), "{name} is not in the list of the pages written");
        assert!(file.is_file(), "{name} is not written");
    }
    // the files that are only copied
    for name in ["flora.css", "site-nav.js", "logo.svg", "favicon.ico", "notify.js", "storage-pages.css"] {
        assert!(dir.path().join(name).is_file(), "{name} is not copied");
    }
}

#[test]
fn the_icons_of_the_products_are_written_and_the_pages_link_them() {
    let (dir, _) = written_site();
    for product in docgen::apps::site_map().products.iter().map(|p| p.id.clone()) {
        assert!(dir.path().join(format!("favicons/{product}.svg")).is_file(), "{product}.svg");
        for size in docgen::favicon::SIZES {
            let file = dir.path().join(format!("favicons/{product}-{size}.png"));
            assert!(fs::read(&file).unwrap().starts_with(b"\x89PNG"), "{}", file.display());
        }
    }
    assert!(dir.path().join("favicon.ico").is_file(), "the default icon stays for a page of no product");
    for (name, product) in [("index.html", "workspace"), ("ci/index.html", "ci"), ("pages/index.html", "pages"), ("storage/index.html", "storage")] {
        let html = fs::read_to_string(dir.path().join(name)).unwrap();
        assert!(html.contains(&format!("href=\"/favicons/{product}.svg\"")), "{name}");
        assert!(!html.contains("favicon.ico"), "{name}");
    }
}

#[test]
fn the_pages_of_the_tools_are_written_at_both_addresses_with_noindex() {
    let (dir, pages) = written_site();
    for path in ["ci/ctl", "pages/proxy", "storage/ctl", "apps/drive/server"] {
        for name in [format!("{path}.html"), format!("{path}/index.html")] {
            let file = dir.path().join(&name);
            assert!(pages.contains(&file), "{name} is not in the list of the pages written");
            let html = fs::read_to_string(&file).unwrap();
            assert!(html.contains("<meta name=\"robots\" content=\"noindex\">"), "{name}");
        }
    }
}

#[test]
fn no_page_keeps_a_marker_of_its_template() {
    let (_dir, pages) = written_site();
    assert!(!pages.is_empty());
    for page in pages {
        let html = fs::read_to_string(&page).unwrap();
        for marker in ["<!-- NAV -->", "<!-- FOOTER -->", "<!-- APP_CARDS -->", "<!-- HEAD -->", "<!-- FAVICON -->", "@FAVICON@"] {
            assert!(!html.contains(marker), "{} keeps {marker}", page.display());
        }
    }
}

#[test]
fn every_page_is_written_at_both_addresses_with_the_same_bytes() {
    let (_dir, pages) = written_site();
    assert!(!pages.is_empty());
    for page in pages.iter().filter(|p| p.extension().is_some_and(|e| e == "html")) {
        let name = page.file_name().unwrap().to_string_lossy().to_string();
        if name == "index.html" {
            continue;
        }
        let twin = page.with_extension("").join("index.html");
        assert!(pages.contains(&twin), "{} has no twin in the list", page.display());
        assert_eq!(fs::read(page).unwrap(), fs::read(&twin).unwrap(), "{}", page.display());
    }
}

#[test]
fn the_list_of_what_is_not_done_names_the_ui_pages_and_the_code() {
    let all = NOT_DONE.join("\n");
    assert!(all.contains("/ui"), "{all}");
    assert!(all.contains("code"), "{all}");
    assert!(all.contains("codegen"), "{all}");
}

#[test]
fn a_relative_folder_is_relative_to_where_the_command_was_started() {
    let start = Path::new("/work/azul");
    assert_eq!(resolve(Path::new("doc/target/local-site"), Some(start)), Path::new("/work/azul/doc/target/local-site"));
    assert_eq!(resolve(Path::new("/other/site"), Some(start)), Path::new("/other/site"), "an absolute folder stays");
    assert_eq!(resolve(Path::new("site"), None), Path::new("site"), "no start folder: as given");
}

#[test]
fn the_home_template_has_the_hero_actions_marker_and_no_inlined_workspace_section() {
    let template = include_str!("../templates/azlin-index.template.html");
    assert_eq!(template.matches("<!-- HERO_ACTIONS -->").count(), 1);
    assert!(!template.contains("<!-- WORKSPACE_APP -->"), "the workspace page is not inlined on the front page");
    assert!(template.find("class=\"hero\"").unwrap() < template.find("<!-- HERO_ACTIONS -->").unwrap());
    assert!(template.find("<!-- HERO_ACTIONS -->").unwrap() < template.find("id=\"apps\"").unwrap());
}

#[test]
fn the_home_page_links_the_workspace_app_from_the_hero_and_does_not_inline_it() {
    let (dir, _) = written_site();
    let html = std::fs::read_to_string(dir.path().join("index.html")).unwrap();
    assert!(!html.contains("<!-- HEAD -->") && !html.contains("<!-- HERO_ACTIONS -->") && !html.contains("<!-- WORKSPACE_APP -->"), "a marker is left");
    assert!(!html.contains("suite-section"), "the workspace product page is not inlined on /");
    let hero_from = html.find("<section class=\"hero\"").unwrap();
    let hero_end = hero_from + html[hero_from..].find("</section>").unwrap();
    let hero = &html[hero_from..hero_end];
    if let Some(suite) = docgen::apps::site_map().suite_app() {
        assert!(hero.contains(&format!("href=\"/apps/{}\"", suite.slug)), "{hero}");
        assert!(hero.contains("class=\"app-web\""), "the hero carries the Web link: {hero}");
        assert!(!hero.contains("Get notified"), "hero links the product page instead of Get notified: {hero}");
    }
    assert!(dir.path().join("apps/placeholder-mobile.svg").is_file());
    assert!(dir.path().join("apps/placeholder-desktop.svg").is_file());
}

#[test]
fn a_site_written_without_hero_pictures_names_none_of_them_and_the_check_of_the_site_passes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    if docgen::hero_devices::input_dir(&root).is_dir() {
        return; // a checkout that holds the pictures of the screenshot job writes them into its pages
    }
    let (dir, pages) = written_site();
    for page in pages.iter().filter(|p| p.extension().is_some_and(|e| e == "html")) {
        let text = std::fs::read_to_string(page).unwrap_or_default();
        assert!(!text.contains("/heroes/"), "{} names a hero picture of a build that has none", page.display());
    }
    assert_eq!(docgen::hero_devices::verify_tree(dir.path()), Vec::<String>::new());
}
