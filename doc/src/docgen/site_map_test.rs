use super::*;

/// A small map with one public product, one product whose only page is planned, and a planned
/// page in the public product.
const SMALL: &str = r#"
[roadmap]
id = "roadmap"
title = "Roadmap"
href = "/roadmap"
blurb = "The order the products ship in."
planned = true
lede = "A lede."
note = "A note."
news = "News."

[[product]]
id = "alpha"
name = "Alpha"
accent = "blue"
status = "available"
beta = false
step = 1
tagline = "The first product."
summary = "The first product, in one sentence."

[[product.group]]
title = "Start"

[[product.group.page]]
id = "alpha-home"
title = "Overview"
href = "/alpha/"
blurb = "The overview."

[[product.group.page]]
id = "alpha-later"
title = "Later"
href = "/alpha/later"
blurb = "A page that is not built yet."
planned = true

[[product.group.page]]
id = "alpha-code"
title = "Code"
href = "https://example.org/alpha"
blurb = "The code."
external = true

[[product]]
id = "beta"
name = "Beta"
accent = "green"
status = "planned"
beta = true
step = 2
tagline = "The second product."
summary = "The second product, in one sentence."

[[product.group]]
title = "About"

[[product.group.page]]
id = "beta-home"
title = "Overview"
href = "/beta"
blurb = "The overview."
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
fn the_products_have_the_names_and_the_order_of_the_navigation() {
    let map = SiteMap::embedded();
    let names: Vec<&str> = map.products.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Workspace",
            "UI Framework",
            "Storage Server",
            "Storage SDK",
            "WASM CI"
        ]
    );
}

#[test]
fn the_roadmap_ships_the_ui_framework_first_and_wasm_ci_last() {
    let map = SiteMap::embedded();
    let order: Vec<&str> = map.roadmap_order().iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        order,
        [
            "ui",
            "workspace",
            "storage-server",
            "storage-sdk",
            "wasm-ci"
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
        "two products share a colour"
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
            ("storage-server", "pink"),
            ("storage-sdk", "red"),
            ("wasm-ci", "violet"),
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
        "/ui/blog",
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
fn the_beta_banner_is_off_for_the_ui_framework_only() {
    let map = SiteMap::embedded();
    for product in &map.products {
        assert_eq!(product.beta, product.id != "ui", "{}", product.id);
    }
}

#[test]
fn every_sentence_of_the_text_is_short() {
    let map = SiteMap::embedded();
    let mut texts: Vec<String> = vec![
        map.roadmap.blurb.clone(),
        map.roadmap.lede.clone(),
        map.roadmap.note.clone(),
        map.roadmap.news.clone(),
    ];
    for product in &map.products {
        texts.push(product.tagline.clone());
        texts.push(product.summary.clone());
        if let Some(page) = &product.page {
            texts.push(page.lede.clone());
            texts.push(page.status.clone());
            texts.extend(page.what.iter().cloned());
            texts.extend(page.who.iter().cloned());
        }
        texts.extend(product.pages().map(|p| p.blurb.clone()));
    }
    for text in texts {
        for sentence in text.split(". ") {
            let words = sentence.split_whitespace().count();
            assert!(words <= 20, "{words} words in one sentence: {sentence}");
        }
    }
}

/// The wording is public. These are the kinds of words that belong to private planning notes.
#[test]
fn the_public_text_names_no_price_no_security_design_and_no_internal_name() {
    let map = SiteMap::embedded();
    let mut text = String::new();
    for product in &map.products {
        text.push_str(&format!("{} {} ", product.tagline, product.summary));
        if let Some(page) = &product.page {
            text.push_str(&format!("{} {} ", page.lede, page.status));
            text.push_str(&page.what.join(" "));
            text.push_str(&page.who.join(" "));
        }
        for page in product.pages() {
            text.push_str(&format!("{} {} ", page.title, page.blurb));
        }
    }
    text.push_str(&format!(
        "{} {} {}",
        map.roadmap.lede, map.roadmap.note, map.roadmap.news
    ));
    let text = text.to_lowercase();
    let words: BTreeSet<&str> = text
        .split(|c: char| !c.is_alphanumeric() && c != '/')
        .filter(|w| !w.is_empty())
        .collect();
    for word in [
        "price",
        "prices",
        "pricing",
        "euro",
        "eur",
        "raft",
        "quic",
        "wireguard",
        "azlin/1",
        "azlinfs",
        "libazlinfs",
        "sharedot",
        "azmeet",
        "sev",
        "snp",
        "gbit",
        "terabyte",
        "tb",
    ] {
        assert!(!words.contains(word), "the public text contains `{word}`");
    }
    for phrase in ["$", "€", "per month", "zero-knowledge"] {
        assert!(
            !text.contains(phrase),
            "the public text contains `{phrase}`"
        );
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
    assert!(!xml.contains("/roadmap"), "{xml}");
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
        "/ui/blog/x".to_string(),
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
            "https://azul.rs/ui/blog/x",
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
    assert!(home["d"].as_str().unwrap().contains("The first product."));
}

#[test]
fn a_planned_page_is_not_in_the_search_index() {
    let json = small().search_json();
    assert!(!json.contains("Later"), "{json}");
    assert!(!json.contains("/beta"), "{json}");
    assert!(!json.contains("Roadmap"), "{json}");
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

// ---- the checks of the map itself ------------------------------------------------------------

#[test]
fn an_unknown_key_is_refused() {
    let problems = broken(
        "tagline = \"The first product.\"",
        "tagline = \"The first product.\"\nflavour = \"y\"",
    );
    assert!(mentions(&problems, "not readable"), "{problems:?}");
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
fn the_roadmap_steps_must_be_one_to_n_once_each() {
    let problems = broken("step = 2", "step = 1");
    assert!(mentions(&problems, "roadmap step 1"), "{problems:?}");
    let problems = broken("step = 2", "step = 3");
    assert!(mentions(&problems, "steps must be 1 to 2"), "{problems:?}");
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
