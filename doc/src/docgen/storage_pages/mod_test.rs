use super::*;
use crate::api::{DialectConfig, DialectVariant, LanguageInstallConfig};
use crate::docgen::sync_sdk;
use crate::docgen::heading_scale_test::rule_of;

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

/// The article of a use case starts with its title as the label. This is where the first one starts.
fn first_use_case_at(html: &str) -> usize {
    let title = &sync_sdk::embedded().unwrap().cases[0].title;
    html.find(&format!("<article class=\"sdk-use-case\" aria-label=\"{}\"", esc(title)))
        .unwrap()
}

/// The one section that holds the grid of all use cases.
fn use_cases_part(html: &str) -> &str {
    let start = html
        .find("<section class=\"pf-section sdk-use-cases\" aria-label=\"Use cases\">")
        .unwrap();
    &html[start..start + html[start..].find("</section>").unwrap()]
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
        assert!(case.text.is_empty() || part.contains(&esc(&case.text)), "{}", case.id);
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
        assert!(case.text.is_empty() || html.contains(&esc(&case.text)), "{}", case.id);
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
    let end = part.find("</article>").unwrap();
    let (first, rest) = part.split_at(end);
    assert!(first.contains(&format!("id=\"example-code-{}\"", real.id)), "{first}");
    assert!(!first.contains("<pre></pre>"), "the page does not open on an empty panel: {first}");
    let rust = &real.programs.iter().find(|(lang, _)| lang == "rust").unwrap().1;
    let first_line = esc(rust.lines().next().unwrap());
    assert!(first.contains(&format!("<pre>{first_line}\n")), "the Rust program shows first: {first}");
    assert!(rest.contains("<pre>"), "the other blocks have a code box of their own");
}

#[test]
fn every_use_case_is_the_words_and_a_code_box_in_one_card_of_the_two_column_masonry() {
    // Two columns of complete examples from 650 px (flora.css, `.masonry`); the title and sentence stay above their own code.
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let html = sdk_page(map.product(SDK_PRODUCT).unwrap(), &snippets, &installation(), &[]).unwrap();
    let part = use_cases_part(&html);
    let real = sdk::real_examples();
    assert_eq!(real.len(), snippets.cases.len(), "a program for every use case");
    assert_eq!(part.matches("class=\"sdk-use-case-grid masonry\"").count(), 1, "one grid, not one section per example");
    assert_eq!(part.matches("<article class=\"sdk-use-case\"").count(), snippets.cases.len());
    // the columns, their number and the break rule are the masonry of flora.css; this sheet only sets the two gaps
    let rule = rule_of(CSS, ".sdk-use-case-grid {");
    assert!(!rule.contains("grid-template") && !rule.contains("grid-auto") && !rule.contains("display"), "no grid of rows: a card is as tall as its words and its code: {rule}");
    assert!(rule.contains("--fl-masonry-col-gap: 48px;") && rule.contains("--fl-masonry-row-gap: 40px;"), "the gaps of the cards: {rule}");
    let mut previous = 0;
    for case in &snippets.cases {
        let start = part[previous..]
            .find(&format!("<article class=\"sdk-use-case\" aria-label=\"{}\"", esc(&case.title)))
            .map(|at| previous + at)
            .unwrap_or_else(|| panic!("{}: no article, or articles out of order", case.id));
        let article = &part[start..start + part[start..].find("</article>").unwrap()];
        // the sentence under the title for a use case that has one, and no empty description for one that has none
        if case.text.is_empty() {
            assert!(!article.contains("class=\"description\"") && !article.contains("<p></p>"), "{}: {article}", case.id);
        } else {
            assert!(article.contains(&format!("<div class=\"description\">\n<p>{}</p>\n</div>", esc(&case.text))), "{}", case.id);
        }
        assert!(real.iter().any(|e| e.id == case.id), "{}: no example", case.id);
        assert!(article.contains("feature-code"), "{}", case.id);
        assert!(article.contains("<pre>"), "{}: no code box", case.id);
        previous = start + article.len();
    }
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
fn the_sdk_page_shows_the_plans_of_storage_azlin_io_in_the_hero_two_big_sizes_and_the_link_and_tape_only_in_the_note() {
    let installation = installation();
    let map = SiteMap::embedded();
    let pages = extend(Vec::new(), &map, &installation).unwrap();
    let html = &pages.iter().find(|(p, _)| p == "sdk").unwrap().1;
    let head = &html[..html.find("</head>").expect("head")];
    assert!(head.contains("<link rel=\"stylesheet\" href=\"/storage-pages.css\">"), "{head}");
    let storage_html = &pages.iter().find(|(p, _)| p == "storage").unwrap().1;
    let storage_head = &storage_html[..storage_html.find("</head>").expect("storage head")];
    assert!(storage_head.contains("<link rel=\"stylesheet\" href=\"/storage-pages.css\">"), "{storage_head}");
    assert!(storage_html.contains("<!-- HERO_PICTURE storage -->"), "the storage hero is unchanged");

    let from = html.find("<section class=\"hero\"").expect("the hero");
    let hero = &html[from..from + html[from..].find("</section>").unwrap()];
    // The plans are the media in the right column of the band, not a block below it.
    let box_at = hero.find("class=\"sdk-price-box\"").expect("pricing box in the band");
    assert!(hero.find("hero-content").unwrap() < box_at, "the pricing follows the hero copy: {hero}");
    assert!(!html.contains("<!-- HERO_PICTURE sdk -->"), "the SDK has no product picture marker");
    assert!(!html.contains("<section class=\"pf-hero-media\">"), "no old media block below the band");
    assert_eq!(html.matches("class=\"sdk-price-box\"").count(), 1, "the pricing box occurs once");

    let price_box = &hero[box_at..];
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
    assert!(price_box.contains("<span class=\"sdk-price-meta\">€ / mo</span>"), "{price_box}");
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
    assert!(!price_box.contains("EUR") && price_box.matches('€').count() == 1, "the currency is named once, in the head, as the sign: {price_box}");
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
fn every_use_case_has_a_program_for_every_language_of_the_bar() {
    let snippets = sync_sdk::embedded().unwrap();
    let examples = sdk::real_examples();
    assert_eq!(examples.len(), snippets.cases.len(), "one example for each use case");
    let want: Vec<&str> = snippets.rows.iter().map(|r| r.0).collect();
    for (example, case) in examples.iter().zip(&snippets.cases) {
        assert_eq!(example.id, case.id, "the order of the use cases");
        let have: Vec<&str> = example.programs.iter().map(|(lang, _)| lang.as_str()).collect();
        assert_eq!(have, want, "{}: one program for each language, in the order of the bar", case.id);
        for (lang, program) in &example.programs {
            assert!(program.lines().count() >= 4, "{}/{lang} has a program", case.id);
        }
    }
}

/// The files of the languages other than Rust, under `examples/sync-sdk`, are the programs of the
/// printers for the first use case. With `SYNC_SDK_WRITE_EXAMPLES=1` the test writes them instead
/// of checking them, after a change of `api.txt`, `use_cases.txt` or a printer.
#[test]
fn the_files_of_the_other_languages_are_what_the_printers_print() {
    let snippets = sync_sdk::embedded().unwrap();
    let id = snippets.cases[0].id.clone();
    let write = std::env::var("SYNC_SDK_WRITE_EXAMPLES").is_ok();
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/sync-sdk");
    let mut stale = Vec::new();
    for (lang, ext, programs) in &snippets.rows {
        if *lang == "rust" {
            continue;
        }
        let printed = &programs[0];
        let file = root.join(lang).join(format!("{id}.{ext}"));
        if write {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, printed).unwrap();
        } else if std::fs::read_to_string(&file).ok().as_ref() != Some(printed) {
            stale.push(*lang);
        }
    }
    assert!(
        stale.is_empty(),
        "these files are not what the printer prints, run this test with SYNC_SDK_WRITE_EXAMPLES=1: {stale:?}"
    );
}

#[test]
fn the_rust_example_is_the_printed_program_and_has_the_calls_of_the_use_case_in_order() {
    let example = sdk::real_examples().remove(0);
    let rust = example.programs.iter().find(|(lang, _)| lang.as_str() == "rust").map(|(_, p)| p.as_str()).unwrap();
    assert!(rust.contains("fn main() -> Result<(), SyncError>"));
    assert!(!rust.contains("cargo run"), "no instructions in the program");
    // A call may stand on several lines, one argument on each: the calls are compared without blanks
    // and without the comma that ends a broken argument list.
    let squash = |text: &str| text.split_whitespace().collect::<String>().replace(",)", ")");
    let flat = squash(rust);
    let mut from = 0;
    for call in [
        "SyncClient::connect(\"storage.azlin.io\",\"demo-0000-0000\")",
        "client.open_space(\"notes\")",
        "space.add_sync_folder(",
        "folder.status()",
        "folder.sync_now()",
        "space.add_sync_folder(",
        "phone.sync_now()",
    ] {
        let found = flat[from..].find(call).unwrap_or_else(|| panic!("`{call}` is missing or out of order"));
        from += found + call.len();
    }
    assert_eq!(rust.matches("storage.azlin.io").count(), 1, "the service is set once");
    assert_eq!(rust.matches("demo-0000-0000").count(), 1, "the login is set once");
}

/// The longest line of the code of every language on the page, in columns, from the data the
/// script of the page reads: (language, width, use case of the line).
fn longest_lines_of_the_page(html: &str) -> Vec<(String, usize, String)> {
    let at = html.find("var examples = ").expect("the data of the examples") + "var examples = ".len();
    let value: serde_json::Value = serde_json::Deserializer::from_str(&html[at..])
        .into_iter()
        .next()
        .expect("json")
        .expect("the data of the examples is json");
    let mut longest: std::collections::BTreeMap<String, (usize, String)> = std::collections::BTreeMap::new();
    for (id, langs) in value.as_object().expect("an object") {
        for (key, text) in langs.as_object().expect("an object") {
            let lang = key.strip_prefix("code_").expect("a program of a language").to_string();
            let widest = text
                .as_str()
                .expect("a program")
                .lines()
                .map(|l| l.replace('\t', "    ").chars().count())
                .max()
                .unwrap_or(0);
            let entry = longest.entry(lang).or_insert((0, id.clone()));
            if widest > entry.0 {
                *entry = (widest, id.clone());
            }
        }
    }
    longest.into_iter().map(|(lang, (w, id))| (lang, w, id)).collect()
}

#[test]
fn no_line_of_the_code_on_the_sdk_page_is_wider_than_the_box() {
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let html = sdk_page(map.product(SDK_PRODUCT).unwrap(), &snippets, &installation(), &[]).unwrap();
    let longest = longest_lines_of_the_page(&html);
    assert_eq!(longest.len(), sync_sdk::lang::LANGS.len(), "every language has programs on the page");
    for (lang, width, id) in &longest {
        println!("longest line {lang:8} {width:3} columns ({id})");
    }
    let limit = sync_sdk::lang::text::WIDTH;
    let wide: Vec<String> = longest
        .iter()
        .filter(|(_, w, _)| *w > limit)
        .map(|(l, w, id)| format!("{l}: {w} columns in {id}"))
        .collect();
    assert!(wide.is_empty(), "lines wider than {limit} columns:\n{}", wide.join("\n"));
}

#[test]
fn no_program_on_the_sdk_page_has_a_try_block_or_names_the_ui_library() {
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let html = sdk_page(map.product(SDK_PRODUCT).unwrap(), &snippets, &installation(), &[]).unwrap();
    let at = html.find("var examples = ").unwrap() + "var examples = ".len();
    let value: serde_json::Value =
        serde_json::Deserializer::from_str(&html[at..]).into_iter().next().unwrap().unwrap();
    let mut bad = Vec::new();
    for (id, langs) in value.as_object().unwrap() {
        for (key, text) in langs.as_object().unwrap() {
            let text = text.as_str().unwrap();
            for word in ["try:", "except ", "} catch", "rescue", "pcall("] {
                let starts_a_name = |at: usize| {
                    text[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_')
                };
                if text.match_indices(word).any(|(at, _)| !starts_a_name(at)) {
                    bad.push(format!("{id}/{key}: `{word}`"));
                }
            }
            let without_helpers = text
                .replace("azul_string_from", "")
                .replace("azul_string_to", "")
                .replace("azul_try_get_ok", "")
                .replace("azul_try_get_err", "");
            if without_helpers.to_lowercase().contains("azul") {
                bad.push(format!("{id}/{key}: names `azul`, the full UI library"));
            }
        }
    }
    assert!(bad.is_empty(), "{} programs\n{}", bad.len(), bad.join("\n"));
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
    assert!(docs.contains("Login and storage") && docs.contains("One call replaces a leaked login: it rotates space keys"));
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

#[test]
fn the_examples_import_the_library_the_subset_tool_names_and_not_the_ui_library() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../api.json");
    let text = std::fs::read_to_string(path).expect("api.json");
    let api: serde_json::Value = serde_json::from_str(&text).expect("json");
    let library = api
        .as_object()
        .and_then(|versions| versions.values().find_map(|v| v.pointer("/subsets/sync/library")))
        .and_then(|v| v.as_str())
        .expect("api.json names the library of the sync subset");
    assert_eq!(library, sync_sdk::lang::LIBRARY, "the examples import the library the subset tool builds");
    assert_ne!(library, "azul", "azul is the whole UI library");
}

/// A table does not fit a phone. The pages of the Storage Server and the Sync SDK have none: the files of a release are the tiles of
/// the apps, the facts of the docs are lists and code blocks.
#[test]
fn no_page_the_storage_pages_write_has_a_table() {
    let map = SiteMap::embedded();
    let pages = extend(Vec::new(), &map, &installation()).unwrap();
    let paths: Vec<&str> = pages.iter().map(|(p, _)| p.as_str()).collect();
    for path in ["sdk", "sdk/docs", "storage", "storage/docs", "storage/releases"] {
        assert!(paths.contains(&path), "the page {path} is written: {paths:?}");
    }
    for (path, html) in &pages {
        for tag in ["<table", "<thead", "<tbody", "<tr>", "<tr ", "<td>", "<td ", "<th>", "<th "] {
            assert!(!html.contains(tag), "`{tag}` on /{path}");
        }
        assert!(!html.contains("sp-files"), "the rows of the old list are on /{path}");
    }
}
