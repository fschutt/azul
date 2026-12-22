use super::*;
use crate::api::{DialectConfig, DialectVariant, LanguageInstallConfig};
use crate::docgen::sync_sdk;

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
    // /storage has the same price column in its top band as /sdk, and no picture.
    let storage_from = storage_html.find("<section class=\"hero\"").expect("the storage hero");
    let storage_hero = &storage_html[storage_from..storage_from + storage_html[storage_from..].find("</section>").unwrap()];
    assert!(storage_hero.contains("<div class=\"sdk-price-col\">"), "{storage_hero}");
    assert!(!storage_html.contains("<!-- HERO_PICTURE storage -->"), "{storage_html}");
    assert_eq!(storage_html.matches("class=\"sdk-price-box\"").count(), 1, "the prices occur once on /storage");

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
            "<span class=\"sdk-price-cap\">{size}</span><span class=\"sdk-price-mo\" data-num=\"{monthly}\" data-d=\"2\">{monthly}</span>"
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

/// The least page of CI: a head, the top band and one block.
const CI_PAGE: &str = "<html><head></head><body><section class=\"hero\">\n<h1>CI</h1></section>\n<p>rest</p></body></html>";

#[test]
fn the_two_pages_replace_or_join_the_pages() {
    let map = SiteMap::embedded();
    let old = vec![
        ("sdk".to_string(), "old sdk page".to_string()),
        ("ci".to_string(), CI_PAGE.to_string()),
    ];
    let out = extend(old, &map, &installation()).unwrap();
    let get = |p: &str| out.iter().find(|(path, _)| path == p).map(|(_, h)| h.as_str());
    // the page of the sdk is replaced, the page of ci gets its prices under the top band when paid runs are offered
    // (doc/site_hosts.toml), the storage pages join
    assert_ne!(get("sdk"), Some("old sdk page"));
    let ci = get("ci").unwrap();
    assert!(ci.contains("<h1>CI</h1>") && ci.contains(">rest<"), "{ci}");
    let offered = crate::docgen::site_hosts::SiteHosts::embedded().unwrap().offers.cloud_ci;
    assert_eq!(ci.contains("id=\"prices\""), offered, "{ci}");
    for joined in ["storage", "storage/releases", "storage/docs", "sdk/docs"] {
        assert!(get(joined).is_some(), "{joined} joins the pages");
    }
    // every address is written once
    let mut paths: Vec<&str> = out.iter().map(|(path, _)| path.as_str()).collect();
    let all = paths.len();
    paths.sort_unstable();
    paths.dedup();
    assert_eq!(paths.len(), all, "an address is written twice: {paths:?}");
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

