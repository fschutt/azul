use super::*;
use crate::docgen::heading_scale_test::{css_rule, FLORA};

/// A small map with one public product, one product whose only page is planned, and a planned
/// page in the public product.
const SMALL: &str = r#"
[[product]]
id = "alpha"
name = "Alpha"
short = "Alpha"
accent = "blue"
status = "available"
beta = false

[[product.group]]
title = "Start"

[[product.group.page]]
id = "alpha-home"
title = "Overview"
href = "/alpha/"

[[product.group.page]]
id = "alpha-later"
title = "Later"
href = "/alpha/later"
planned = true

[[product.group.page]]
id = "alpha-code"
title = "Code"
href = "https://example.org/alpha"
external = true

[[product]]
id = "beta"
name = "Beta"
short = "Beta"
accent = "green"
status = "planned"
beta = true

[[product.group]]
title = "About"

[[product.group.page]]
id = "beta-home"
title = "Overview"
href = "/beta"
planned = true
"#;

fn small() -> SiteMap {
    SiteMap::parse(SMALL).unwrap_or_else(|p| panic!("the small map is invalid: {p:?}"))
}

/// `SMALL` with one replacement, to break one rule at a time.
fn broken(from: &str, to: &str) -> Vec<String> {
    assert!(
        SMALL.contains(from),
        "the test text `{from}` is not in the small map"
    );
    match SiteMap::parse(&SMALL.replace(from, to)) {
        Ok(_) => Vec::new(),
        Err(problems) => problems,
    }
}

fn mentions(problems: &[String], needle: &str) -> bool {
    problems.iter().any(|p| p.contains(needle))
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

// ---- the real map ----------------------------------------------------------------------------

#[test]
fn the_real_map_is_valid() {
    let problems = SiteMap::parse(EMBEDDED).err().unwrap_or_default();
    assert!(problems.is_empty(), "site_map.toml: {problems:#?}");
}

#[test]
fn the_products_have_the_names_and_the_order_of_the_navigation_and_sharedot_pages_comes_last() {
    let map = SiteMap::embedded();
    let names: Vec<&str> = map.products.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Workspace",
            "UI Framework",
            "Storage Server",
            "Sync SDK",
            "WASM CI",
            "ShareDot Pages"
        ]
    );
}

#[test]
fn each_product_has_its_own_accent() {
    let map = SiteMap::embedded();
    let accents: BTreeSet<&str> = map.products.iter().map(|p| p.accent.as_str()).collect();
    assert_eq!(
        accents.len(),
        map.products.len(),
        "two products share a color"
    );
    let by_name: Vec<(&str, &str)> = map
        .products
        .iter()
        .map(|p| (p.id.as_str(), p.accent.as_str()))
        .collect();
    assert_eq!(
        by_name,
        [
            ("workspace", "green"),
            ("ui", "blue"),
            ("storage", "pink"),
            ("sdk", "red"),
            ("ci", "violet"),
            ("pages", "black"),
        ]
    );
}

#[test]
fn the_ui_framework_pages_the_old_navigation_linked_are_all_listed() {
    let map = SiteMap::embedded();
    let ui = map.product("ui").unwrap();
    let hrefs: BTreeSet<&str> = ui.pages().map(|p| p.href.as_str()).collect();
    for old in [
        "/ui/",
        "/ui/releases",
        "/ui/guide",
        "/ui/api",
        "/ui/reftest",
        "/ui/donate",
        "https://github.com/fschutt/azul",
    ] {
        assert!(
            hrefs.contains(old),
            "the page {old} dropped out of the UI Framework"
        );
    }
}

#[test]
fn the_ui_framework_menu_has_start_reference_and_project_with_code_under_reference() {
    let map = SiteMap::embedded();
    let ui = map.product("ui").unwrap();
    let menu: Vec<(&str, Vec<&str>)> = ui
        .groups
        .iter()
        .map(|g| (g.title.as_str(), g.pages.iter().map(|p| p.title.as_str()).collect()))
        .collect();
    assert_eq!(
        menu,
        vec![
            ("Start", vec!["Overview", "Guide", "Widgets"]),
            ("Reference", vec!["API", "Reftests", "Code"]),
            ("Project", vec!["Releases", "Donate"]),
        ]
    );
    let code = ui.pages().find(|p| p.id == "code").unwrap();
    assert!(code.external && code.href == "https://github.com/fschutt/azul");
}

#[test]
fn the_suite_of_the_workspace_is_overview_workspace_apps_faq_and_blog_and_the_workspace_entry_is_the_app_page() {
    let map = SiteMap::embedded();
    let suite = &map.product("workspace").unwrap().groups[0];
    assert_eq!(suite.title, "Suite");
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
    // the blog is below the FAQ and belongs to no product
    assert!(suite.pages[4].standalone && !suite.pages[3].standalone);
    assert!(map.product_of("blog").is_none());
    assert!(map.page("blog").is_some());
}

#[test]
fn the_three_groups_of_apps_of_the_owner_are_in_the_real_map_in_his_order() {
    let map = SiteMap::embedded();
    let groups: Vec<(&str, Vec<&str>)> = map
        .app_groups
        .iter()
        .map(|g| (g.title.as_str(), g.apps.iter().map(|a| a.name.as_str()).collect()))
        .collect();
    assert_eq!(
        groups,
        vec![
            ("Workspace", vec!["Drive", "Mail", "Meet", "Chat", "Writer", "Sheets", "Present"]),
            ("Collaboration", vec!["Calendar", "Notes", "Tasks", "Contacts", "Passwords"]),
            ("Development", vec!["Code", "Review", "Review Companion", "Builder"]),
        ]
    );
    // the Reader, the Terminal, Maps, News, Player and ERP are in no group (hidden demos), and no entry is switched off:
    // every app of a group is linked
    let hidden = ["AzReader", "AzTerm", "AzMaps", "AzNews", "AzPlayer", "AzERP"];
    assert!(map.app_groups.iter().flat_map(|g| g.apps.iter()).all(|a| a.linked && !hidden.contains(&a.package.as_str())));
    // the app PasswordManager is called Passwords and has its own address, and the old address forwards to it
    let passwords = map.app_groups.iter().flat_map(|g| g.apps.iter()).find(|a| a.package == "AzPasswordManager").unwrap();
    assert_eq!((passwords.name.as_str(), map.app_slug("AzPasswordManager")), ("Passwords", "passwords".to_string()));
    assert!(map.redirects.iter().any(|r| r.from == "/apps/passwordmanager" && r.to == "/apps/passwords"));
    assert!(map.validate().is_empty(), "{:?}", map.validate());
}

#[test]
fn the_beta_banner_is_off_for_the_ui_framework_only() {
    let map = SiteMap::embedded();
    for product in &map.products {
        assert_eq!(product.beta, product.id != "ui", "{}", product.id);
    }
}

// ---- what is public --------------------------------------------------------------------------

#[test]
fn a_planned_page_is_in_no_navigation_group() {
    let map = small();
    let alpha = map.product("alpha").unwrap();
    let titles: Vec<&str> = alpha
        .public_groups()
        .iter()
        .flat_map(|(_, pages)| pages.iter().map(|p| p.title.as_str()))
        .collect();
    assert_eq!(titles, ["Overview", "Code"]);
}

#[test]
fn a_product_with_only_planned_pages_has_no_tab() {
    let map = small();
    let ids: Vec<&str> = map
        .public_products()
        .iter()
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(ids, ["alpha"]);
    assert!(map.product("beta").unwrap().home().is_none());
}

#[test]
fn the_tab_of_a_product_links_to_its_first_public_page() {
    let map = small();
    assert_eq!(
        map.product("alpha").unwrap().home().unwrap().href,
        "/alpha/"
    );
}

#[test]
fn a_planned_page_is_not_in_the_sitemap() {
    let xml = small().sitemap_xml(&[]);
    assert!(xml.contains("<loc>https://azul.rs/alpha/</loc>"), "{xml}");
    assert!(!xml.contains("/alpha/later"), "{xml}");
    assert!(!xml.contains("/beta"), "{xml}");
}

#[test]
fn an_external_page_is_not_in_the_sitemap() {
    assert!(!small().sitemap_xml(&[]).contains("example.org"));
}

#[test]
fn the_sitemap_is_sorted_has_each_address_once_and_adds_the_extra_paths() {
    let extra = vec![
        "/ui/guide/dom".to_string(),
        "/alpha/".to_string(),
        "/blog/x".to_string(),
    ];
    let xml = small().sitemap_xml(&extra);
    let locs: Vec<&str> = xml
        .lines()
        .filter_map(|l| {
            l.trim()
                .strip_prefix("<url><loc>")
                .and_then(|l| l.strip_suffix("</loc></url>"))
        })
        .collect();
    assert_eq!(
        locs,
        [
            "https://azul.rs/alpha/",
            "https://azul.rs/blog/x",
            "https://azul.rs/ui/guide/dom"
        ]
    );
    assert!(
        xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset"),
        "{xml}"
    );
    assert!(xml.ends_with("</urlset>\n"), "{xml}");
}

#[test]
fn the_sitemap_drops_the_fragment_of_a_page() {
    let text = SMALL.replace("href = \"/alpha/\"", "href = \"/alpha/#faq\"");
    let xml = SiteMap::parse(&text).unwrap().sitemap_xml(&[]);
    assert!(xml.contains("<loc>https://azul.rs/alpha/</loc>"), "{xml}");
    assert!(!xml.contains('#'), "{xml}");
}

#[test]
fn robots_allows_everything_and_names_the_sitemap() {
    assert_eq!(
        SiteMap::robots_txt(),
        "User-agent: *\nAllow: /\n\nSitemap: https://azul.rs/sitemap.xml\n"
    );
}

#[test]
fn the_search_index_has_the_shape_the_guide_index_has() {
    let json: serde_json::Value = serde_json::from_str(&small().search_json()).unwrap();
    assert_eq!(json["v"], "site");
    let entries = json["e"].as_array().unwrap();
    assert_eq!(entries.len(), 2, "{entries:?}");
    let home = &entries[0];
    assert_eq!(home["k"], "g");
    assert_eq!(home["n"], "Alpha overview");
    assert_eq!(home["p"], "Alpha");
    assert_eq!(home["a"], "/alpha/");
    assert_eq!(
        home["d"], "",
        "an entry holds a name and an address, no sentence"
    );
}

#[test]
fn a_planned_page_is_not_in_the_search_index() {
    let json = small().search_json();
    assert!(!json.contains("Later"), "{json}");
    assert!(!json.contains("/beta"), "{json}");
}

#[test]
fn a_page_that_is_public_shows_in_the_navigation_the_sitemap_and_the_search_alike() {
    let text = SMALL.replace(
        "planned = true\n\n[[product.group.page]]\nid = \"alpha-code\"",
        "\n[[product.group.page]]\nid = \"alpha-code\"",
    );
    let map = SiteMap::parse(&text).unwrap();
    let in_nav = map
        .product("alpha")
        .unwrap()
        .pages()
        .any(|p| p.is_public() && p.id == "alpha-later");
    assert!(in_nav);
    assert!(map.sitemap_xml(&[]).contains("/alpha/later"));
    assert!(map.search_json().contains("/alpha/later"));
}

/// `SMALL` with the page `alpha-later` public and then unlinked, as `with_apps` makes the entry of an app with `linked = false`.
fn small_with_an_unlinked_page() -> SiteMap {
    let text = SMALL.replace(
        "planned = true\n\n[[product.group.page]]\nid = \"alpha-code\"",
        "\n[[product.group.page]]\nid = \"alpha-code\"",
    );
    let mut map = SiteMap::parse(&text).unwrap_or_else(|p| panic!("{p:?}"));
    for page in map.products[0].groups.iter_mut().flat_map(|g| g.pages.iter_mut()) {
        if page.id == "alpha-later" {
            page.linked = false;
        }
    }
    map
}

#[test]
fn an_unlinked_page_is_still_named_by_the_menus_and_by_no_list_of_addresses() {
    let map = small_with_an_unlinked_page();
    let named: Vec<&str> = map.product("alpha").unwrap().public_groups()[0].1.iter().map(|p| p.title.as_str()).collect();
    assert_eq!(named, ["Overview", "Later", "Code"], "the menus name it, as plain text");
    assert!(!map.sitemap_xml(&[]).contains("/alpha/later"));
    assert!(map.sitemap_xml(&[]).contains("/alpha/<"), "the other pages stay");
    assert!(!map.search_json().contains("Later") && !map.search_json().contains("/alpha/later"));
    assert!(!map.public_paths().contains("/alpha/later") && map.public_paths().contains("/alpha/"));
    // nothing links it, so a build without its file leaves no dead link
    let dir = tree();
    assert!(map.verify_tree(dir.path()).is_empty(), "{:?}", map.verify_tree(dir.path()));
}

// ---- the checks of the map itself ------------------------------------------------------------

#[test]
fn an_unknown_key_is_refused() {
    let problems = broken("accent = \"blue\"", "accent = \"blue\"\nflavour = \"y\"");
    assert!(mentions(&problems, "not readable"), "{problems:?}");
}

/// The map holds names, not sentences. A field for visible text exists when the owner asks for it.
#[test]
fn a_field_for_a_sentence_is_refused() {
    for field in ["tagline", "summary", "blurb"] {
        let at = if field == "blurb" {
            "title = \"Overview\""
        } else {
            "accent = \"blue\""
        };
        let problems = broken(at, &format!("{at}\n{field} = \"A sentence.\""));
        assert!(mentions(&problems, "not readable"), "{field}: {problems:?}");
    }
}

/// `SMALL` with groups of apps added.
fn with_app_groups(groups: &str) -> Vec<String> {
    match SiteMap::parse(&format!("{SMALL}\n{groups}")) {
        Ok(_) => Vec::new(),
        Err(problems) => problems,
    }
}

const ONE_GROUP: &str = r#"
[[app_group]]
title = "One"

[[app_group.app]]
package = "AzA"
name = "A"
"#;

#[test]
fn groups_of_apps_are_valid_when_each_app_is_in_one_group_with_its_own_name() {
    assert!(with_app_groups(ONE_GROUP).is_empty());
    let two = format!("{ONE_GROUP}\n[[app_group]]\ntitle = \"Two\"\n\n[[app_group.app]]\npackage = \"AzB\"\nname = \"B\"\n");
    assert!(with_app_groups(&two).is_empty());
}

#[test]
fn an_app_in_two_groups_is_refused() {
    let two = format!("{ONE_GROUP}\n[[app_group]]\ntitle = \"Two\"\n\n[[app_group.app]]\npackage = \"AzA\"\nname = \"B\"\n");
    assert!(mentions(&with_app_groups(&two), "is in two groups"));
}

#[test]
fn a_group_of_apps_without_a_title_or_apps_or_twice_is_refused() {
    assert!(mentions(&with_app_groups("[[app_group]]\ntitle = \"Empty\"\n"), "has no apps"));
    assert!(mentions(&with_app_groups(&ONE_GROUP.replace("title = \"One\"", "title = \" \"")), "needs a title"));
    let twice = format!("{ONE_GROUP}\n[[app_group]]\ntitle = \"One\"\n\n[[app_group.app]]\npackage = \"AzB\"\nname = \"B\"\n");
    assert!(mentions(&with_app_groups(&twice), "is listed twice"));
}

#[test]
fn two_apps_with_the_same_menu_name_are_refused() {
    let same = ONE_GROUP.to_string() + "\n[[app_group.app]]\npackage = \"AzB\"\nname = \"A\"\n";
    assert!(mentions(&with_app_groups(&same), "needs a name that no other app has"));
}

#[test]
fn an_unknown_field_in_a_group_of_apps_is_refused() {
    let odd = ONE_GROUP.replace("name = \"A\"", "name = \"A\"\nsentence = \"words\"");
    assert!(with_app_groups(&odd).iter().any(|p| p.contains("not readable")));
}

#[test]
fn a_group_of_apps_names_the_motif_of_its_band_and_an_unknown_one_is_refused() {
    let with = ONE_GROUP.replace("title = \"One\"", "title = \"One\"\ntile = \"flame\"");
    let map = SiteMap::parse(&format!("{SMALL}\n{with}")).unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(map.app_tile("a"), "flame");
    assert_eq!(map.app_tile("nothing"), "horns", "an app in no group has the horns");
    let plain = SiteMap::parse(&format!("{SMALL}\n{ONE_GROUP}")).unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(plain.app_tile("a"), "horns", "a group without a tile has the horns");
    for motif in APP_MOTIFS {
        assert!(with_app_groups(&with.replace("flame", motif)).is_empty(), "{motif}");
    }
    for odd in ["fractal", "app-mail", "Flame", "front-cross", ""] {
        let problems = with_app_groups(&with.replace("flame", odd));
        assert!(mentions(&problems, "has the tile"), "{odd}: {problems:?}");
    }
}

#[test]
fn an_app_in_a_group_is_linked_unless_its_entry_says_linked_false() {
    let text = format!("{ONE_GROUP}\n[[app_group.app]]\npackage = \"AzB\"\nname = \"B\"\nlinked = false\n");
    let map = SiteMap::parse(&format!("{SMALL}\n{text}")).unwrap_or_else(|p| panic!("{p:?}"));
    let flags: Vec<(&str, bool)> = map.app_groups[0].apps.iter().map(|a| (a.package.as_str(), a.linked)).collect();
    assert_eq!(flags, [("AzA", true), ("AzB", false)]);
    assert!(map.is_app_linked("AzA") && !map.is_app_linked("AzB"));
    assert!(map.is_app_linked("AzC"), "an app in no group has no entry to unlink");
    let odd = ONE_GROUP.replace("name = \"A\"", "name = \"A\"\nlinked = \"no\"");
    assert!(with_app_groups(&odd).iter().any(|p| p.contains("not readable")), "the switch is true or false");
}

#[test]
fn only_the_entry_of_an_app_has_the_switch_a_page_of_the_file_has_none() {
    let problems = broken("title = \"Overview\"", "title = \"Overview\"\nlinked = false");
    assert!(mentions(&problems, "not readable"), "{problems:?}");
}

fn front(name: &str, slug: &str, extra: &str) -> String {
    format!("\n[[front_app]]\nname = \"{name}\"\npackage = \"Az{name}\"\nslug = \"{slug}\"\n{extra}")
}

#[test]
fn a_front_app_can_be_the_app_of_the_suite_with_a_web_version() {
    let text = front("Hub", "hub", "suite = true\nweb = \"https://hub.azlin.io\"\n") + &front("Docs", "docs", "");
    assert!(with_app_groups(&text).is_empty());
    let map = SiteMap::parse(&format!("{SMALL}\n{text}")).unwrap();
    assert_eq!(map.suite_app().map(|f| f.name.as_str()), Some("Hub"));
    assert_eq!(map.suite_app().and_then(|f| f.web.as_deref()), Some("https://hub.azlin.io"));
    assert!(SiteMap::parse(SMALL).unwrap().suite_app().is_none(), "the map has none by default");
}

#[test]
fn only_one_front_app_is_the_app_of_the_suite() {
    let text = front("Hub", "hub", "suite = true\n") + &front("Other", "other", "suite = true\n");
    assert!(mentions(&with_app_groups(&text), "only one front app is the app of the suite"));
}

#[test]
fn the_web_version_of_a_front_app_is_an_https_address_and_its_slug_lowercase_words() {
    let http = front("Hub", "hub", "web = \"http://hub.example.org\"\n");
    assert!(mentions(&with_app_groups(&http), "is an https:// address"));
    let elsewhere = front("Hub", "hub", "web = \"https://hub.example.org\"\n");
    assert!(mentions(&with_app_groups(&elsewhere), "is `https://hub.azlin.io`"));
    let prefixed = front("Hub", "azhub", "");
    assert!(mentions(&with_app_groups(&prefixed), "has no `az` prefix"));
    let upper = front("Hub", "Hub", "");
    assert!(mentions(&with_app_groups(&upper), "is lowercase words with hyphens"));
    let empty = front("Hub", "", "");
    assert!(mentions(&with_app_groups(&empty), "is lowercase words with hyphens"));
}

#[test]
fn a_repeated_page_id_is_refused() {
    let problems = broken("id = \"alpha-later\"", "id = \"alpha-home\"");
    assert!(
        mentions(&problems, "`alpha-home` is used twice"),
        "{problems:?}"
    );
}

#[test]
fn an_unknown_accent_is_refused() {
    let problems = broken("accent = \"green\"", "accent = \"teal\"");
    assert!(mentions(&problems, "accent `teal`"), "{problems:?}");
}

#[test]
fn an_unknown_status_is_refused() {
    let problems = broken("status = \"planned\"", "status = \"soon\"");
    assert!(mentions(&problems, "status `soon`"), "{problems:?}");
}

#[test]
fn an_available_product_cannot_carry_the_beta_banner() {
    let problems = broken(
        "status = \"available\"\nbeta = false",
        "status = \"available\"\nbeta = true",
    );
    assert!(
        mentions(&problems, "must not carry the beta banner"),
        "{problems:?}"
    );
}

#[test]
fn a_product_that_is_not_available_must_carry_the_beta_banner() {
    let problems = broken(
        "status = \"planned\"\nbeta = true",
        "status = \"planned\"\nbeta = false",
    );
    assert!(
        mentions(&problems, "must carry the beta banner"),
        "{problems:?}"
    );
}

#[test]
fn an_internal_href_is_a_path_without_html() {
    let problems = broken("href = \"/alpha/later\"", "href = \"alpha/later\"");
    assert!(mentions(&problems, "starts with `/`"), "{problems:?}");
    let problems = broken("href = \"/alpha/later\"", "href = \"/alpha/later.html\"");
    assert!(mentions(&problems, "without `.html`"), "{problems:?}");
}

#[test]
fn an_external_href_is_an_https_address_of_another_site() {
    let problems = broken(
        "href = \"https://example.org/alpha\"",
        "href = \"http://example.org/alpha\"",
    );
    assert!(
        mentions(&problems, "must be an https:// address"),
        "{problems:?}"
    );
    let problems = broken(
        "href = \"https://example.org/alpha\"",
        "href = \"https://azul.rs/alpha\"",
    );
    assert!(
        mentions(&problems, "must be an https:// address"),
        "{problems:?}"
    );
}

#[test]
fn a_page_id_is_lowercase_words() {
    let problems = broken("id = \"alpha-later\"", "id = \"Alpha Later\"");
    assert!(mentions(&problems, "lowercase letters"), "{problems:?}");
}

// ---- the finished build ----------------------------------------------------------------------

fn tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "alpha/index.html",
        "<h2 id=\"faq\">Questions</h2>",
    );
    dir
}

#[test]
fn a_build_that_has_the_public_pages_passes() {
    let dir = tree();
    assert!(small().verify_tree(dir.path()).is_empty());
}

#[test]
fn a_missing_page_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let problems = small().verify_tree(dir.path());
    assert!(
        mentions(&problems, "`alpha-home` points to /alpha/"),
        "{problems:?}"
    );
}

#[test]
fn a_page_with_noindex_is_in_the_menus_and_the_search_and_not_in_the_sitemap() {
    let text = SMALL.replace(
        "[[product.group.page]]\nid = \"alpha-later\"",
        "[[product.group.page]]\nid = \"alpha-tool\"\ntitle = \"Tool\"\nhref = \"/alpha/tool\"\nnoindex = true\n\n[[product.group.page]]\nid = \"alpha-later\"",
    );
    let map = SiteMap::parse(&text).unwrap_or_else(|p| panic!("{p:?}"));
    assert!(map.public_paths().contains("/alpha/tool"));
    assert!(!map.sitemap_xml(&[]).contains("/alpha/tool"));
    assert!(map.sitemap_xml(&[]).contains("/alpha/<"), "the other pages stay");
    assert!(map.search_json().contains("\"/alpha/tool\""));
    // its file is needed like the file of any public page
    let dir = tree();
    let problems = map.verify_tree(dir.path());
    assert!(mentions(&problems, "`alpha-tool` points to /alpha/tool"), "{problems:?}");
    write(dir.path(), "alpha/tool/index.html", "");
    assert!(map.verify_tree(dir.path()).is_empty());
}

#[test]
fn a_page_may_be_a_file_or_a_directory() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "alpha.html", "");
    assert!(small().verify_tree(dir.path()).is_empty());
}

#[test]
fn a_planned_page_whose_file_exists_has_a_stale_flag() {
    let dir = tree();
    write(dir.path(), "alpha/later.html", "");
    let problems = small().verify_tree(dir.path());
    assert!(
        mentions(&problems, "`alpha-later` is marked planned"),
        "{problems:?}"
    );
}

#[test]
fn a_fragment_needs_an_element_with_that_id() {
    let text = SMALL.replace("href = \"/alpha/\"", "href = \"/alpha/#faq\"");
    let map = SiteMap::parse(&text).unwrap();
    let dir = tree();
    assert!(map.verify_tree(dir.path()).is_empty());
    write(dir.path(), "alpha/index.html", "<h2>Questions</h2>");
    let problems = map.verify_tree(dir.path());
    assert!(mentions(&problems, "/alpha/#faq"), "{problems:?}");
}

#[test]
fn the_root_page_is_index_html() {
    let text = SMALL.replace("href = \"/alpha/\"", "href = \"/\"");
    let map = SiteMap::parse(&text).unwrap();
    let dir = tempfile::tempdir().unwrap();
    assert!(mentions(&map.verify_tree(dir.path()), "points to /,"));
    write(dir.path(), "index.html", "");
    assert!(map.verify_tree(dir.path()).is_empty());
}

#[test]
fn the_pages_of_the_docs_tree_are_site_paths_with_each_page_once() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "index.html", "");
    write(dir.path(), "guide.html", "");
    write(dir.path(), "guide/index.html", "");
    write(dir.path(), "guide/dom.html", "");
    write(dir.path(), "guide/dom/index.html", "");
    write(dir.path(), "release/0.2.0/index.html", "");
    write(dir.path(), "api/0.2.0.html", "");
    write(dir.path(), "images/photo.png", "");
    write(dir.path(), "llms.txt", "");
    assert_eq!(
        ui_pages_in(dir.path()),
        [
            "/ui/",
            "/ui/api/0.2.0",
            "/ui/guide",
            "/ui/guide/dom",
            "/ui/release/0.2.0"
        ]
    );
}

// ---- the colors of the products ---------------------------------------------------------------
//
// flora.css holds the color sets as `--site-accent-<name>*` tokens. These tests read the file, so
// a product cannot be added without both color values, and no value can fall under WCAG AA.


/// The declarations of one block of flora.css, name to value. A later declaration wins.
fn tokens_of(block: &str) -> std::collections::BTreeMap<String, String> {
    let re = regex::Regex::new(r"--([a-z0-9-]+):\s*([^;]+);").unwrap();
    re.captures_iter(block)
        .map(|c| (c[1].to_string(), c[2].trim().to_string()))
        .collect()
}

/// The text between `open` and the first `close` after it.
fn between<'a>(text: &'a str, open: &str, close: &str) -> &'a str {
    let start = text
        .find(open)
        .unwrap_or_else(|| panic!("flora.css has no `{open}`"))
        + open.len();
    let end = text[start..]
        .find(close)
        .unwrap_or_else(|| panic!("`{open}` is never closed"))
        + start;
    &text[start..end]
}

struct Themes {
    light: std::collections::BTreeMap<String, String>,
    dark_system: std::collections::BTreeMap<String, String>,
    dark_chosen: std::collections::BTreeMap<String, String>,
}

/// flora.css as a visitor gets it: the list of the dark colours is written once in the source and
/// once under each of the two selectors in the file that goes out.
fn shipped_flora() -> String {
    crate::css_palette::expanded(FLORA)
}

fn themes() -> Themes {
    let flora = shipped_flora();
    Themes {
        light: tokens_of(between(&flora, ":root {\n    color-scheme: light;", "\n}\n")),
        dark_system: tokens_of(between(
            &flora,
            "@media (prefers-color-scheme: dark) {\n    :root:not([data-theme=\"light\"]) {",
            "\n    }\n}",
        )),
        dark_chosen: tokens_of(between(
            &flora,
            ":root[data-theme=\"dark\"] {\n    color-scheme: dark;",
            "\n}\n",
        )),
    }
}

/// The `#RRGGBB` colors of a value, in order.
fn hexes(value: &str) -> Vec<[f64; 3]> {
    let re = regex::Regex::new(r"#([0-9A-Fa-f]{6})\b").unwrap();
    re.captures_iter(value)
        .map(|c| {
            let n = u32::from_str_radix(&c[1], 16).unwrap();
            [
                f64::from(n >> 16 & 255),
                f64::from(n >> 8 & 255),
                f64::from(n & 255),
            ]
        })
        .collect()
}

fn luminance(c: [f64; 3]) -> f64 {
    let lin = |v: f64| {
        let v = v / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// The WCAG contrast ratio of two opaque colors.
fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `rgba(r, g, b, a)` laid over an opaque color.
fn over(rgba: &str, ground: [f64; 3]) -> [f64; 3] {
    let inner = between(rgba, "rgba(", ")");
    let n: Vec<f64> = inner
        .split(',')
        .map(|v| v.trim().parse().unwrap())
        .collect();
    let a = n[3];
    [0, 1, 2].map(|i| n[i] * a + ground[i] * (1.0 - a))
}

fn one(value: &str) -> [f64; 3] {
    hexes(value)[0]
}

#[test]
fn every_accent_of_the_map_has_all_its_tokens_in_both_themes() {
    let t = themes();
    for accent in ACCENTS.iter() {
        for suffix in ["", "-deep", "-glow", "-soft", "-band"] {
            let name = format!("site-accent-{accent}{suffix}");
            assert!(
                t.light.contains_key(&name),
                "the light theme lacks --{name}"
            );
        }
        let band = format!("site-accent-{accent}-band");
        let (light, system, chosen) = (
            &t.light[&band],
            &t.dark_system.get(&band),
            &t.dark_chosen.get(&band),
        );
        assert_eq!(
            *system, *chosen,
            "the two dark blocks give --{band} different values"
        );
        let dark = system.unwrap_or_else(|| panic!("the dark theme lacks --{band}"));
        assert_ne!(
            light, dark,
            "--{band} is the same in the light and the dark theme"
        );
        assert_eq!(hexes(light).len(), 3, "--{band} is three stops");
        assert_eq!(hexes(dark).len(), 3, "--{band} is three stops at night");
    }
}

#[test]
fn every_accent_of_the_map_is_mapped_onto_the_stone() {
    for accent in ACCENTS.iter().filter(|a| **a != "blue") {
        let rule = format!(":root[data-accent=\"{accent}\"] {{");
        let body = between(FLORA, &rule, "}");
        for (token, source) in [
            ("fl-acc", format!("var(--site-accent-{accent})")),
            ("fl-deep", format!("var(--site-accent-{accent}-deep)")),
            ("fl-glow", format!("var(--site-accent-{accent}-glow)")),
            ("fl-soft", format!("var(--site-accent-{accent}-soft)")),
            (
                "fl-band",
                format!("linear-gradient(180deg, var(--site-accent-{accent}-band))"),
            ),
        ] {
            assert_eq!(
                tokens_of(body).get(token),
                Some(&source),
                "{accent}: --{token}"
            );
        }
        assert!(FLORA.contains(&format!(
            "[data-accent=\"{accent}\"] {{ --tab-acc: var(--site-accent-{accent}); --tab-deep: var(--site-accent-{accent}-deep); --tab-glow: var(--site-accent-{accent}-glow); --tab-line: var(--site-accent-{accent}); }}"
        )));
    }
}

#[test]
fn the_default_accent_reads_the_blue_set() {
    let t = themes();
    assert_eq!(t.light["fl-acc"], "var(--site-accent-blue)");
    assert_eq!(
        t.light["fl-band"],
        "linear-gradient(180deg, var(--site-accent-blue-band))"
    );
    assert_eq!(
        t.dark_system["fl-band"],
        "linear-gradient(180deg, var(--site-accent-blue-band))"
    );
}

/// WCAG AA for normal text is 4.5. A ring or an edge that has to be seen needs 3.
const AA_TEXT: f64 = 4.5;
const AA_GRAPHIC: f64 = 3.0;

#[test]
fn the_label_on_the_stone_and_on_the_banner_reads_in_every_accent() {
    let t = themes();
    let ink = one(&t.light["fl-on-acc"]);
    for accent in ACCENTS.iter() {
        for suffix in ["", "-deep"] {
            let stone = one(&t.light[&format!("site-accent-{accent}{suffix}")]);
            let ratio = contrast(ink, stone);
            assert!(
                ratio >= AA_TEXT,
                "{accent}{suffix}: the label on the stone is {ratio:.2}:1"
            );
        }
    }
}

// ---- the tabs of the strip --------------------------------------------------------------------
//
// The tab of the product the reader is in is the stone of its product. The tabs of the other
// products are paper with a hint of their color. These tests read flora.css.

/// One `#RRGGBB` token of a block, by its name (`fl-rT`: the name may have capitals).
fn paper(block: &str, name: &str) -> [f64; 3] {
    let re = regex::Regex::new(&format!(r"--{name}:\s*(#[0-9A-Fa-f]{{6}})")).unwrap();
    let hex = re
        .captures(block)
        .unwrap_or_else(|| panic!("no --{name} in the block"))[1]
        .to_string();
    one(&hex)
}

/// The percent of a token such as `--fl-tab-tint: 9%`.
fn percent(name: &str) -> f64 {
    let t = themes();
    let value = &t.light[name];
    value
        .strip_suffix('%')
        .unwrap_or_else(|| panic!("--{name} is `{value}`, not a percent"))
        .parse::<f64>()
        .unwrap()
        / 100.0
}

/// `a` over `b`, `share` of `a`.
fn mix(a: [f64; 3], b: [f64; 3], share: f64) -> [f64; 3] {
    [0, 1, 2].map(|i| a[i] * share + b[i] * (1.0 - share))
}

/// The three blocks that decide a color: the light theme, and the dark theme as the system and as
/// the reader chose it. The hint of a product is its color by day and its light edge at night.
fn tab_grounds() -> Vec<(&'static str, String, bool)> {
    let flora = shipped_flora();
    vec![
        ("light", between(&flora, ":root {\n    color-scheme: light;", "\n}\n").to_string(), false),
        (
            "dark (system)",
            between(
                &flora,
                "@media (prefers-color-scheme: dark) {\n    :root:not([data-theme=\"light\"]) {",
                "\n    }\n}",
            )
            .to_string(),
            true,
        ),
        (
            "dark (chosen)",
            between(&flora, ":root[data-theme=\"dark\"] {\n    color-scheme: dark;", "\n}\n").to_string(),
            true,
        ),
    ]
}

fn hint_of(accent: &str, night: bool) -> [f64; 3] {
    let t = themes();
    one(&t.light[&if night {
        format!("site-accent-{accent}-glow")
    } else {
        format!("site-accent-{accent}")
    }])
}

#[test]
fn the_tab_of_the_current_product_is_the_stone_and_the_others_are_paper() {
    let paper_tab = css_rule(FLORA, ".fl-tab.btn:not([aria-current])");
    assert!(paper_tab.contains("var(--fl-rT)") && paper_tab.contains("var(--fl-rB)"), "{paper_tab}");
    assert!(paper_tab.contains("color: var(--fl-ink)"), "{paper_tab}");
    assert!(
        !paper_tab.contains("--tab-acc") && !paper_tab.contains("--tab-deep"),
        "a tab at rest is not the stone of its product: {paper_tab}"
    );
    let stone = css_rule(FLORA, ".fl-tab[aria-current]");
    assert!(stone.contains("var(--tab-deep)") && stone.contains("var(--tab-acc)"), "{stone}");
    assert!(stone.contains("--fl-gold-t"), "the gold edge stays with the current tab: {stone}");
    let base = css_rule(FLORA, ".fl-tab.btn");
    assert!(
        !base.contains("\n    background:") && !base.contains("\n    border-color:"),
        "the base of a tab has no face of its own: {base}"
    );
}

#[test]
fn paper_has_no_shafts_and_no_bloom() {
    assert!(FLORA.contains(
        ".fl-tab.btn:not([aria-current])::before,\n.fl-tab.btn:not([aria-current])::after { content: none; }"
    ));
}

#[test]
fn the_hint_grows_under_the_pointer_on_focus_and_while_the_flyover_is_open() {
    for selector in [
        ".fl-tab.btn:not([aria-current]):hover",
        ".fl-tab.btn:not([aria-current]):focus-visible",
        ".nav-item[data-open] > .fl-tab.btn:not([aria-current])",
    ] {
        assert!(FLORA.contains(selector), "{selector}");
    }
    let grown = css_rule(FLORA, ".fl-tab.btn:not([aria-current]):hover,\n.fl-tab.btn:not([aria-current]):focus-visible,\n.nav-item[data-open] > .fl-tab.btn:not([aria-current])");
    assert!(grown.contains("--fl-tab-tint-hover") && grown.contains("--fl-tab-edge-hover"), "{grown}");
    assert!(percent("fl-tab-tint-hover") > percent("fl-tab-tint"));
    assert!(percent("fl-tab-edge-hover") > percent("fl-tab-edge"));
    assert!(percent("fl-tab-tint") > 0.0 && percent("fl-tab-tint") <= 0.12, "the tint at rest is faint");
}

#[test]
fn every_product_gives_its_hint_by_day_and_its_light_edge_at_night() {
    assert!(FLORA.contains("[data-accent] { --tab-hint: var(--tab-acc); }"));
    assert!(FLORA.contains(":root[data-theme=\"dark\"] [data-accent] { --tab-hint: var(--tab-glow); }"));
    assert!(FLORA.contains(
        "@media (prefers-color-scheme: dark) {\n    :root:not([data-theme=\"light\"]) [data-accent] { --tab-hint: var(--tab-glow); }"
    ));
}

#[test]
fn the_label_of_a_tab_reads_at_rest_and_under_the_pointer_in_every_product_and_theme() {
    let tint = percent("fl-tab-tint");
    let tint_hover = percent("fl-tab-tint-hover");
    for (theme, block, night) in tab_grounds() {
        let ink = paper(&block, "fl-ink");
        for accent in ACCENTS.iter() {
            let hint = hint_of(accent, night);
            for (stop, share, state) in [
                ("fl-rT", tint, "at rest"),
                ("fl-rB", tint, "at rest"),
                ("fl-hT", tint_hover, "under the pointer"),
                ("fl-hB", tint_hover, "under the pointer"),
            ] {
                let face = mix(hint, paper(&block, stop), share);
                let ratio = contrast(ink, face);
                assert!(
                    ratio >= AA_TEXT,
                    "{accent}, {theme}, {state}, on {stop}: the label is {ratio:.2}:1"
                );
            }
        }
    }
}

#[test]
fn the_edge_under_the_label_is_seen_on_the_strip_in_every_product_and_theme() {
    let edge = percent("fl-tab-edge");
    let edge_hover = percent("fl-tab-edge-hover");
    for (theme, block, night) in tab_grounds() {
        for accent in ACCENTS.iter() {
            let hint = hint_of(accent, night);
            for (stop, share, state) in [("fl-rB", edge, "at rest"), ("fl-hB", edge_hover, "under the pointer")] {
                let ground = paper(&block, stop);
                let ratio = contrast(mix(hint, ground, share), ground);
                assert!(
                    ratio >= AA_GRAPHIC,
                    "{accent}, {theme}, {state}: the edge is {ratio:.2}:1 on the paper"
                );
            }
        }
    }
}

#[test]
fn the_text_on_the_band_reads_in_every_accent_and_theme() {
    let t = themes();
    let ink = one(&t.light["fl-band-ink"]);
    let soft = t.light["fl-band-soft"].clone();
    for accent in ACCENTS.iter() {
        let band = format!("site-accent-{accent}-band");
        for (theme, value) in [("light", &t.light[&band]), ("dark", &t.dark_system[&band])] {
            for (i, stop) in hexes(value).into_iter().enumerate() {
                let ratio = contrast(ink, stop);
                assert!(
                    ratio >= AA_TEXT,
                    "{accent} {theme} stop {i}: the headline is {ratio:.2}:1"
                );
                let ratio = contrast(over(&soft, stop), stop);
                assert!(
                    ratio >= AA_TEXT,
                    "{accent} {theme} stop {i}: the lede is {ratio:.2}:1"
                );
            }
        }
    }
}

#[test]
fn the_focus_ring_and_the_selection_hold_in_every_accent() {
    let t = themes();
    let (light_page, dark_page) = (one(&t.light["fl-pg"]), one(&t.dark_system["fl-pg"]));
    for accent in ACCENTS.iter() {
        let stone = one(&t.light[&format!("site-accent-{accent}")]);
        let glow = one(&t.light[&format!("site-accent-{accent}-glow")]);
        let deep = one(&t.light[&format!("site-accent-{accent}-deep")]);
        let soft = one(&t.light[&format!("site-accent-{accent}-soft")]);
        let ring = contrast(stone, light_page);
        assert!(
            ring >= AA_GRAPHIC,
            "{accent}: the focus ring on the light page is {ring:.2}:1"
        );
        let ring = contrast(glow, dark_page);
        assert!(
            ring >= AA_GRAPHIC,
            "{accent}: the focus ring on the dark page is {ring:.2}:1"
        );
        let selected = contrast(deep, soft);
        assert!(
            selected >= AA_TEXT,
            "{accent}: selected text is {selected:.2}:1"
        );
    }
}

// ---- the old addresses -----------------------------------------------------------------------

#[test]
fn the_old_addresses_forward_to_pages_of_the_map() {
    let map = SiteMap::embedded();
    let forwards: Vec<(&str, &str)> = map
        .redirects
        .iter()
        .map(|r| (r.from.as_str(), r.to.as_str()))
        .collect();
    assert_eq!(forwards, [("/ws", "/"), ("/ui/blog", "/blog"), ("/apps/passwordmanager", "/apps/passwords")]);
}

#[test]
fn a_redirect_cannot_hide_a_page_or_lead_nowhere() {
    let with = |redirect: &str| format!("{SMALL}\n[[redirect]]\n{redirect}\n");
    let problems = SiteMap::parse(&with("from = \"/alpha/\"\nto = \"/beta\"")).unwrap_err();
    assert!(mentions(&problems, "would hide a page"), "{problems:?}");
    let problems = SiteMap::parse(&with("from = \"/old\"\nto = \"/nowhere\"")).unwrap_err();
    assert!(mentions(&problems, "is no page of the map"), "{problems:?}");
    let problems = SiteMap::parse(&with("from = \"old\"\nto = \"/beta\"")).unwrap_err();
    assert!(
        mentions(&problems, "must be a path that starts with `/`"),
        "{problems:?}"
    );
    let twice = format!(
        "{}\n[[redirect]]\nfrom = \"/old\"\nto = \"/beta\"\n",
        with("from = \"/old\"\nto = \"/beta\"")
    );
    let problems = SiteMap::parse(&twice).unwrap_err();
    assert!(mentions(&problems, "redirected twice"), "{problems:?}");
}

#[test]
fn the_build_checks_that_a_redirect_page_exists_and_forwards() {
    let text = format!("{SMALL}\n[[redirect]]\nfrom = \"/old\"\nto = \"/alpha/\"\n");
    let map = SiteMap::parse(&text).unwrap();
    let dir = tree();
    let problems = map.verify_tree(dir.path());
    assert!(
        mentions(&problems, "redirect from /old has no file"),
        "{problems:?}"
    );
    write(
        dir.path(),
        "old.html",
        "<meta http-equiv=\"refresh\" content=\"0; url=/elsewhere\">",
    );
    let problems = map.verify_tree(dir.path());
    assert!(
        mentions(&problems, "does not forward to /alpha/"),
        "{problems:?}"
    );
    write(
        dir.path(),
        "old.html",
        "<meta http-equiv=\"refresh\" content=\"0; url=/alpha/\">",
    );
    assert!(map.verify_tree(dir.path()).is_empty());
}

// ---- the short label of a tab ----------------------------------------------------------------

#[test]
fn every_product_has_a_short_label_of_one_word_and_at_most_ten_characters() {
    let map = SiteMap::embedded();
    let shorts: Vec<&str> = map.products.iter().map(|p| p.short.as_str()).collect();
    assert_eq!(shorts, ["Workspace", "GUI", "Storage", "Sync", "CI", "Pages"]);
    for short in shorts {
        assert!(!short.is_empty() && short.chars().count() <= SHORT_MAX, "{short}");
        assert_eq!(short.split_whitespace().count(), 1, "{short}");
    }
}

#[test]
fn a_missing_short_label_is_a_problem() {
    let problems = broken("short = \"Alpha\"\n", "short = \"\"\n");
    assert!(mentions(&problems, "needs a short label for its tab"), "{problems:?}");
    let problems = broken("short = \"Alpha\"\n", "");
    assert!(mentions(&problems, "missing field `short`"), "{problems:?}");
}

#[test]
fn a_short_label_is_one_word() {
    let problems = broken("short = \"Alpha\"", "short = \"Alpha One\"");
    assert!(mentions(&problems, "it is one word"), "{problems:?}");
    let problems = broken("short = \"Alpha\"", "short = \" Alpha\"");
    assert!(mentions(&problems, "it is one word"), "{problems:?}");
}

#[test]
fn a_short_label_has_at_most_ten_characters() {
    let problems = broken("short = \"Alpha\"", "short = \"Elevenchars\"");
    assert!(mentions(&problems, "at most 10 characters"), "{problems:?}");
    // ten characters are fine
    assert!(broken("short = \"Alpha\"", "short = \"Tencharsok\"\n").is_empty());
}

#[test]
fn two_products_do_not_share_a_short_label() {
    let problems = broken("short = \"Beta\"", "short = \"Alpha\"");
    assert!(mentions(&problems, "which another product has"), "{problems:?}");
}

// ---- the grey box of a platform that has no file -----------------------------------------------

#[test]
fn the_box_of_a_missing_file_is_grey_inert_and_readable_in_every_theme() {
    let grey = css_rule(FLORA, ".docs-card.docs-card-unavailable");
    assert!(grey.contains("background: var(--fl-fld2)") && grey.contains("color: var(--fl-soft1)"), "{grey}");
    assert!(grey.contains("box-shadow: none") && grey.contains("cursor: default"), "{grey}");
    assert!(!grey.contains("pointer"), "{grey}");
    assert!(
        !FLORA.contains("docs-card-unavailable:hover"),
        "a box that is no link has no hover state"
    );
    for (theme, block, _night) in tab_grounds() {
        let ratio = contrast(paper(&block, "fl-soft1"), paper(&block, "fl-fld2"));
        assert!(ratio >= AA_TEXT, "{theme}: the words of the grey box are {ratio:.2}:1");
    }
}
