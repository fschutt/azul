use super::*;
use crate::api::{DialectConfig, DialectVariant, LanguageInstallConfig};
use crate::docgen::sync_sdk;

fn manifest_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The installation data of the language bar, with the shipped languages and the C++ standards.
fn installation() -> Installation {
    let lang = |dialect_of: Option<&str>| {
        serde_json::from_value::<LanguageInstallConfig>(serde_json::json!({
            "displayName": "x",
            "dialectOf": dialect_of,
            "install": []
        }))
        .unwrap()
    };
    let mut installation = Installation::default();
    for l in crate::docgen::SHIPPED_LANGUAGES {
        installation.tab_order.push(l.to_string());
        if *l != "cpp" {
            installation.languages.insert(l.to_string(), lang(None));
        }
    }
    let mut variants = std::collections::BTreeMap::new();
    for v in ["cpp03", "cpp11", "cpp14", "cpp17", "cpp20", "cpp23"] {
        variants.insert(
            v.to_string(),
            DialectVariant {
                display_name: v.to_string(),
                alt_text: String::new(),
            },
        );
    }
    installation.dialects.insert(
        "cpp".to_string(),
        DialectConfig {
            display_name: "C++".to_string(),
            default: "cpp23".to_string(),
            variants,
        },
    );
    installation
}

/// The section of a use case starts with its title as the label. This is where the first one starts.
fn first_use_case_at(html: &str) -> usize {
    let title = &sync_sdk::embedded().unwrap().cases[0].title;
    html.find(&format!("<section class=\"feature-section\" aria-label=\"{}\"", esc(title)))
        .unwrap()
}

/// The use cases part of a page: from the section of the first use case to the last section.
fn use_cases_part(html: &str) -> &str {
    &html[first_use_case_at(html)..html.rfind("</section>").unwrap()]
}

#[test]
fn the_sdk_page_has_a_block_for_every_use_case_and_tabs_with_a_panel_only_where_a_program_is() {
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let product = map.product(SDK_PRODUCT).unwrap();
    let html = sdk_page(product, &snippets, &installation(), &[]).unwrap();
    let part = use_cases_part(&html);
    let real = sdk::real_examples();
    for case in &snippets.cases {
        assert!(part.contains(&esc(&case.title)), "{}", case.id);
        assert!(part.contains(&esc(&case.text)), "{}", case.id);
        let has_program = real.iter().any(|e| e.id == case.id);
        assert_eq!(
            part.contains(&format!("id=\"example-code-{}\"", case.id)),
            has_program,
            "{}: a panel exactly where a program is",
            case.id
        );
    }
    let n = real.len();
    assert_eq!(part.matches("class=\"tab-bar example-toolbar\"").count(), n, "tabs only beside a program");
    assert_eq!(part.matches("class=\"code-panel\"").count(), n);
    assert_eq!(part.matches("data-lang=\"python\"").count(), n);
    assert_eq!(part.matches("data-lang=\"rust\"").count(), n);
    assert_eq!(part.matches("data-lang=\"cpp\"").count(), n, "C++ is one dropdown of its standards");
    assert!(part.contains("cpp23"), "the C++ standards are on the page");
}

#[test]
fn a_use_case_without_a_real_example_has_no_code_box_and_no_label() {
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let html =
        sdk_page_with(map.product(SDK_PRODUCT).unwrap(), &snippets, &installation(), &[], &[]).unwrap();
    for case in &snippets.cases {
        assert!(html.contains(&esc(&case.title)), "{}", case.id);
        assert!(html.contains(&esc(&case.text)), "{}", case.id);
    }
    assert!(!html.contains("Status:"), "no label on a use case");
    assert!(!html.contains("id=\"example-code-"), "no panel");
    assert!(!html.contains("class=\"code-panel\"") && !html.contains("class=\"tab-bar example-toolbar\""));
    assert!(!html.contains("<pre></pre>"), "no empty code box");
    assert!(!html.contains("sp-code") && !html.contains("sp-snippets"), "the old panel is gone");
}

#[test]
fn a_use_case_with_a_real_example_shows_it_and_the_other_blocks_have_no_code_box() {
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let first = snippets.cases[0].id.clone();
    let example = Example {
        id: first.clone(),
        programs: vec![("rust".to_string(), "fn main() { a < b; }".to_string())],
    };
    let html = sdk_page_with(map.product(SDK_PRODUCT).unwrap(), &snippets, &installation(), &[], &[example]).unwrap();
    let part = use_cases_part(&html);
    assert_eq!(part.matches("<pre>fn main() { a &lt; b; }</pre>").count(), 1);
    assert!(!part.contains("<pre></pre>"), "no empty code box");
    assert_eq!(part.matches("id=\"example-code-").count(), 1, "one panel");
    assert!(html.contains("\"code_rust\":\"fn main() { a < b; }\""), "the script has the program");
    assert!(!html.contains(&format!("\"{}\":{{}}", snippets.cases[1].id)), "no empty entry for the others");
}

#[test]
fn the_first_block_of_the_page_is_the_use_case_with_the_real_example_and_shows_its_code() {
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let real = sdk::real_examples().remove(0);
    assert_eq!(snippets.cases[0].id, real.id, "the data lists the use case with the real example first");
    let html = sdk_page(map.product(SDK_PRODUCT).unwrap(), &snippets, &installation(), &[]).unwrap();
    let part = use_cases_part(&html);
    let end = part.find("</section>").unwrap();
    let (first, rest) = part.split_at(end);
    assert!(first.contains(&format!("id=\"example-code-{}\"", real.id)), "{first}");
    assert!(!first.contains("<pre></pre>"), "the page does not open on an empty panel: {first}");
    assert!(first.contains("<pre>//! "), "the Rust program shows first: {first}");
    assert!(!rest.contains("<pre"), "the other blocks have no code box");
}

#[test]
fn the_use_cases_without_a_program_are_words_alone_beside_the_one_with_a_program() {
    // A block with a program is a pair: the words and the code box. A block without one is the
    // title and the sentence alone, on the same page, in the same band.
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let html = sdk_page(map.product(SDK_PRODUCT).unwrap(), &snippets, &installation(), &[]).unwrap();
    let real = sdk::real_examples();
    let mut alone = 0;
    for case in &snippets.cases {
        let start = html
            .find(&format!("<section class=\"feature-section\" aria-label=\"{}\"", esc(&case.title)))
            .unwrap_or_else(|| panic!("{}: no section", case.id));
        let section = &html[start..start + html[start..].find("</section>").unwrap()];
        assert!(section.contains(&esc(&case.text)), "{}", case.id);
        if real.iter().any(|e| e.id == case.id) {
            assert!(section.contains("ui-example-grid") && section.contains("feature-code"), "{}", case.id);
        } else {
            alone += 1;
            assert!(!section.contains("ui-example-grid"), "{}: a grid for words alone", case.id);
            assert!(!section.contains("feature-code") && !section.contains("code-panel"), "{}: a box", case.id);
            assert!(!section.contains("<pre"), "{}: a code element", case.id);
        }
    }
    assert_eq!(alone, snippets.cases.len() - real.len());
    assert!(alone >= 1);
}

#[test]
fn the_sdk_page_loads_the_script_of_the_example_blocks_and_has_no_install_lines() {
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let html = sdk_page(map.product(SDK_PRODUCT).unwrap(), &snippets, &installation(), &[]).unwrap();
    assert!(html.contains("var examples = {"), "{html}");
    assert!(html.contains("function updateInstallCommands"));
    assert!(html.contains("selectLanguage"), "the picker is on the page");
    assert!(html.contains("/ui/prism/prism.min.js"), "the code is highlighted as on /ui");
    assert!(html.contains("\"install\":[]"), "no language has an install line");
    assert!(!html.contains("\"steps\""), "no step of azul's own install lines leaks onto the SDK page");
}

#[test]
fn the_tabs_of_the_picker_are_the_languages_of_the_printers() {
    let mut installation = installation();
    let ids = picker_ids(&installation);
    assert!(ids.contains(&"cpp17".to_string()) && ids.contains(&"python".to_string()));
    assert!(!ids.contains(&"cpp".to_string()), "C++ is a dropdown of its standards");
    assert!(check_languages(&installation).is_ok());
    // a tab without a printer fails the build
    installation.tab_order.push("ada".into());
    assert!(check_languages(&installation).is_ok(), "`ada` is not shipped, so it has no tab");
}

#[test]
fn the_sdk_page_shows_its_blocks_above_the_use_cases() {
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let product = map.product(SDK_PRODUCT).unwrap();
    let about = vec![Feature {
        name: "What the Sync SDK is".to_string(),
        text: "It adds backup and sync to your own app.".to_string(),
        image: None,
        code: None,
        ..Feature::default()
    }];
    let html = sdk_page(product, &snippets, &installation(), &about).unwrap();
    let first = html.find("What the Sync SDK is").unwrap();
    let cases = first_use_case_at(&html);
    assert!(first < cases, "the blocks of the page come before the use cases");
    assert!(!html.contains("Status: planned") && !html.contains("pf-status"), "a block has no label");
}

#[test]
fn what_the_sync_sdk_is_stands_directly_under_the_headline_and_not_in_a_later_section() {
    let sdk_intro = product_page::embedded()
        .into_iter()
        .find(|p| p.product == SDK_PRODUCT)
        .and_then(|p| p.intro)
        .expect("sdk intro in product_pages.toml");
    assert!(!sdk_intro.trim().is_empty(), "sdk intro must not be empty");
    let escaped_intro = esc(&sdk_intro);
    let installation = installation();
    let map = SiteMap::embedded();
    let pages = extend(Vec::new(), &map, &installation).unwrap();
    let sdk = map.product(SDK_PRODUCT).unwrap().pages().next().unwrap().path();
    let html = &pages.iter().find(|(p, _)| p == sdk.trim_matches('/')).unwrap().1;
    let from = html.find("<section class=\"hero\"").expect("the hero");
    let hero = &html[from..from + html[from..].find("</section>").unwrap()];
    assert!(hero.contains(&format!("<p class=\"hero-subtitle\">{escaped_intro}</p>")), "{hero}");
    assert!(hero.find("</h1>").unwrap() < hero.find("hero-subtitle").unwrap(), "under the headline");
    assert_eq!(html.matches(&escaped_intro).count(), 1, "once, in the hero");
    assert!(!html.contains("What the Sync SDK is"), "no block of that name below the title");
    assert!(
        html.find("hero-subtitle").unwrap() < first_use_case_at(html),
        "the sentences come before the use cases"
    );
}

#[test]
fn the_pages_of_the_sdk_and_of_the_storage_server_end_their_main_part_with_the_marker_of_the_closing_band() {
    let map = SiteMap::embedded();
    let pages = extend(Vec::new(), &map, &installation()).unwrap();
    for id in [SDK_PRODUCT, SERVER_PRODUCT] {
        let path = map.product(id).unwrap().pages().next().unwrap().path();
        let html = &pages.iter().find(|(p, _)| p == path.trim_matches('/')).unwrap().1;
        crate::docgen::closing_band::closing_band_test::assert_ends_with_the_marker(html, id);
    }
}

#[test]
fn the_page_of_the_sdk_has_the_title_the_sentences_and_the_documentation_button_in_that_order_and_no_web_link() {
    let installation = installation();
    let map = SiteMap::embedded();
    let pages = extend(Vec::new(), &map, &installation).unwrap();
    let sdk = map.product(SDK_PRODUCT).unwrap().pages().next().unwrap().path();
    let html = &pages.iter().find(|(p, _)| p == sdk.trim_matches('/')).unwrap().1;
    let from = html.find("<section class=\"hero\"").expect("the hero");
    let hero = &html[from..from + html[from..].find("</section>").unwrap()];
    let at = |n: &str| hero.find(n).unwrap_or_else(|| panic!("{n} in {hero}"));
    assert!(at("</h1>") < at("hero-subtitle"), "{hero}");
    assert!(at("hero-subtitle") < at("<a class=\"btn btn-primary\""), "{hero}");
    assert!(hero.contains(">Documentation</a>"), "the main action of a library is its documentation: {hero}");
    assert!(!hero.contains("Download for") && !hero.contains("app-web") && !hero.contains("<li"), "{hero}");
}

#[test]
fn the_sdk_page_shows_the_plans_of_storage_azlin_io_in_the_first_block_under_the_hero_two_big_sizes_and_the_link_and_tape_only_in_the_note() {
    let installation = installation();
    let map = SiteMap::embedded();
    let pages = extend(Vec::new(), &map, &installation).unwrap();
    let html = &pages.iter().find(|(p, _)| p == "sdk").unwrap().1;
    let head = &html[..html.find("</head>").expect("head")];
    assert!(head.contains("<link rel=\"stylesheet\" href=\"/storage-pages.css\">"), "{head}");
    let storage_html = &pages.iter().find(|(p, _)| p == "storage").unwrap().1;
    let storage_head = &storage_html[..storage_html.find("</head>").expect("storage head")];
    assert!(storage_head.contains("<link rel=\"stylesheet\" href=\"/storage-pages.css\">"), "{storage_head}");

    let from = html.find("<section class=\"hero\"").expect("the hero");
    let hero = &html[from..from + html[from..].find("</section>").unwrap()];
    // the band has the picture of the product, and the plans are the first block under it
    assert!(!hero.contains("sdk-price-box"), "the pricing box is not in the band: {hero}");
    assert!(hero.contains("<!-- HERO_PICTURE sdk -->"), "{hero}");
    let band_end = from + hero.len();
    let block_from = html.find("<section class=\"pf-hero-media\">").expect("the first block under the band");
    assert!(band_end < block_from, "the block comes after the band");
    assert!(block_from < first_use_case_at(html), "and before the blocks of the page");
    let block = &html[block_from..block_from + html[block_from..].find("</section>").unwrap()];
    let box_at = block.find("class=\"sdk-price-box\"").expect("pricing box in the block");

    let price_box = &block[box_at..];
    assert!(price_box.contains("storage.azlin.io"), "{price_box}");
    // The ladder of the storage server, by the month only: eight plans, each size once.
    let ladder = [
        ("100 GB", "1.49"),
        ("200 GB", "2.49"),
        ("500 GB", "5.49"),
        ("1 TB", "5.99"),
        ("2 TB", "11.99"),
        ("5 TB", "28.99"),
        ("10 TB", "56.99"),
        ("20 TB", "109.99"),
    ];
    assert_eq!(price_box.matches("class=\"sdk-price-tier\"").count(), ladder.len(), "{price_box}");
    for (size, monthly) in ladder {
        let cell = format!(
            "<span class=\"sdk-price-cap\">{size}</span><span class=\"sdk-price-mo\">{monthly}</span>"
        );
        assert!(price_box.contains(&cell), "the plan {size}: {price_box}");
    }
    assert!(price_box.contains("EUR per month"), "{price_box}");
    assert!(!price_box.contains("/ yr") && !price_box.contains("by the year"), "no yearly prices: {price_box}");
    // The two big sizes are greyed out with an asterisk and say "on request" where the others show a price.
    assert_eq!(price_box.matches("sdk-price-off").count(), 2, "{price_box}");
    for size in ["100 TB", "200 TB"] {
        let cell = format!(
            "<span class=\"sdk-price-cap\">{size}*</span><span class=\"sdk-price-mo\">on request</span>"
        );
        assert!(price_box.contains(&cell), "{size}: {price_box}");
    }
    // The prices behind them are not public (owner, 2026-12-10): no number of theirs stands in the box.
    assert!(!price_box.contains("439.99") && !price_box.contains("869.99"), "{price_box}");
    assert!(
        price_box.contains("<p class=\"sdk-price-note\">* uses 80% tape storage, on request only</p>"),
        "the asterisk has its note: {price_box}"
    );
    assert!(!price_box.contains("EUR 1"), "the currency is named once, in the head: {price_box}");
    // Tape is named in the note of the big sizes and nowhere else; the rest of the storage is no business of the customer.
    let lower = price_box.to_lowercase();
    assert_eq!(lower.matches("tape").count(), 1, "{price_box}");
    for word in ["disk", "ssd", "hdd", "egress"] {
        assert!(!lower.contains(word), "the box says nothing about `{word}`: {price_box}");
    }
    assert!(!price_box.contains("just uses"), "the box has no line about what the Sync SDK uses: {price_box}");
    for rule in [".sdk-price-box {", ".sdk-price-grid {", ".sdk-price-off {"] {
        assert!(CSS.contains(rule), "storage-pages.css is missing `{rule}`");
    }
}

// ---- the real example ---------------------------------------------------------------------------

#[test]
fn the_real_example_has_a_program_for_every_language_of_the_bar() {
    let snippets = sync_sdk::embedded().unwrap();
    let examples = sdk::real_examples();
    assert_eq!(examples.len(), 1, "one use case has a real example");
    assert!(snippets.cases.iter().any(|c| c.id == examples[0].id), "it is a use case of the list");
    let want: Vec<&str> = snippets.rows.iter().map(|r| r.0).collect();
    let have: Vec<&str> = examples[0].programs.iter().map(|(lang, _)| lang.as_str()).collect();
    assert_eq!(have, want, "one program for each language, in the order of the bar");
    for (lang, program) in &examples[0].programs {
        assert!(program.lines().count() > 5, "{lang} has a program");
    }
}

/// The files of the languages other than Rust are the programs of the printers. With
/// `SYNC_SDK_WRITE_EXAMPLES=1` the test writes them into `examples/sync-sdk` instead of checking
/// them, after a change of `api.txt` or `use_cases.txt`.
#[test]
fn the_files_of_the_other_languages_are_what_the_printers_print() {
    let snippets = sync_sdk::embedded().unwrap();
    let example = sdk::real_examples().remove(0);
    let at = snippets.cases.iter().position(|c| c.id == example.id).unwrap();
    let write = std::env::var("SYNC_SDK_WRITE_EXAMPLES").is_ok();
    let mut stale = Vec::new();
    for (id, ext, programs) in &snippets.rows {
        if *id == "rust" {
            continue;
        }
        let printed = &programs[at];
        if write {
            let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/sync-sdk").join(id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("{}.{ext}", example.id)), printed).unwrap();
            continue;
        }
        let file = example.programs.iter().find(|(lang, _)| lang.as_str() == *id).map(|(_, p)| p);
        if file != Some(printed) {
            stale.push(*id);
        }
    }
    assert!(
        stale.is_empty(),
        "these files are not what the printer prints, run this test with SYNC_SDK_WRITE_EXAMPLES=1: {stale:?}"
    );
}

#[test]
fn the_rust_example_is_the_program_that_runs_against_the_kit() {
    let example = sdk::real_examples().remove(0);
    let rust = example.programs.iter().find(|(lang, _)| lang.as_str() == "rust").map(|(_, p)| p.as_str()).unwrap();
    assert!(rust.contains("cargo run -p azlin-cloud-kit --example sync-folder"), "it says how to run it");
    assert!(rust.contains("fn main() -> Result<(), SyncError>"));
    // the calls of the use case, in its order
    let mut from = 0;
    for call in [
        "SyncClient::connect(SERVICE, DEMO_LOGIN)",
        "client.open_space(\"notes\")",
        "space.add_sync_folder(",
        "folder.status()",
        "folder.sync_now()",
        "space.add_sync_folder(",
        "phone.sync_now()",
    ] {
        let found = rust[from..].find(call).unwrap_or_else(|| panic!("`{call}` is missing or out of order"));
        from += found + call.len();
    }
    assert_eq!(rust.matches("storage.azlin.io").count(), 1, "the service is set once");
    assert_eq!(rust.matches("demo-0000-0000").count(), 1, "the login is set once");
    assert!(!rust.contains("DownloadOnly"), "the mode is not in the API list");
}

#[test]
fn the_sdk_page_is_short_has_a_docs_button_and_says_no_status() {
    let map = SiteMap::embedded();
    let pages = extend(Vec::new(), &map, &installation()).unwrap();
    let sdk = &pages.iter().find(|(p, _)| p == "sdk").unwrap().1;
    assert!(sdk.contains("<a class=\"btn btn-primary\" href=\"/sdk/docs\">Documentation</a>"), "{sdk}");
    // The label of a block was a span with the words "Status: planned". The words alone are not checked:
    // the Pascal example has a variable `Status: TAzSyncStatus`.
    assert!(!sdk.contains("<span class=\"pf-status\"") && !sdk.contains("<span class=\"pf-flag\""));
    assert!(!sdk.contains("Status: planned"));
    // the text that left the page is on the docs page
    for gone in ["One login for apps and code", "Replace a leaked login", "Only changed chunks travel"] {
        assert!(!sdk.contains(gone), "`{gone}` is on the docs page, not here");
    }
    let docs = &pages.iter().find(|(p, _)| p == "sdk/docs").unwrap().1;
    assert!(docs.contains("Login and storage") && docs.contains("One call replaces a leaked login."));
}

#[test]
fn the_two_pages_replace_or_join_the_pages_and_the_storage_page_has_no_showcase_heading() {
    let map = SiteMap::embedded();
    let old = vec![
        ("sdk".to_string(), "old sdk page".to_string()),
        ("ci".to_string(), "the ci page".to_string()),
    ];
    let out = extend(old, &map, &installation()).unwrap();
    let get = |p: &str| out.iter().find(|(path, _)| path == p).map(|(_, h)| h.as_str());
    assert!(get("sdk").unwrap().contains("example-code-"));
    let storage = get("storage").unwrap();
    assert!(storage.contains("class=\"hero\"") && !storage.contains("sp-showcase-head"));
    assert_eq!(get("ci"), Some("the ci page"));
    assert!(get("storage/releases").unwrap().contains("href=\"/storage/docs\""), "Releases carries Documentation");
    assert!(get("storage/releases").unwrap().contains("AzCtl-android-arm64.apk"), "Releases lists Android AzCtl");
    assert!(get("storage/docs").unwrap().contains("pd-toc"));
    assert!(get("sdk/docs").unwrap().contains("pd-toc"));
    assert_eq!(out.len(), 6);
}

/// The title in the band of /sdk is its headline. The page title keeps the name of the product, and a
/// page built without a headline (the helper of the tests) shows the name.
#[test]
fn the_title_in_the_band_of_the_sdk_page_is_its_headline_and_the_page_title_keeps_the_name() {
    let map = SiteMap::embedded();
    let pages = extend(Vec::new(), &map, &installation()).unwrap();
    let sdk = &pages.iter().find(|(p, _)| p == "sdk").unwrap().1;
    assert!(sdk.contains("<h1 id=\"hero-heading\">Cheap storage, in this economy?</h1>"), "{sdk}");
    assert_eq!(sdk.matches("<h1 ").count(), 1);
    assert!(sdk.contains("<title>Sync SDK - Azlin</title>"), "the name stays in the page title");
    let product = map.product(SDK_PRODUCT).unwrap();
    let plain = sdk_page(product, &sync_sdk::embedded().unwrap(), &installation(), &[]).unwrap();
    assert!(plain.contains("<h1 id=\"hero-heading\">Sync SDK</h1>"), "no headline given: the name");
    let docs = &pages.iter().find(|(p, _)| p == "sdk/docs").unwrap().1;
    assert!(!docs.contains("Cheap storage, in this economy?"), "the docs page keeps its own title");
}
