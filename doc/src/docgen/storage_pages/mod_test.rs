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

/// The use cases part of a page: from the heading of the section to its end.
fn use_cases_part(html: &str) -> &str {
    let from = html.find("aria-label=\"Use cases\"").unwrap();
    let to = html[from..].find("</section>").unwrap();
    &html[from..from + to]
}

#[test]
fn the_sdk_page_has_a_block_with_the_tabs_and_a_panel_for_every_use_case() {
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let product = map.product(SDK_PRODUCT).unwrap();
    let html = sdk_page(product, &snippets, &installation(), &[]).unwrap();
    let part = use_cases_part(&html);
    for case in &snippets.cases {
        assert!(part.contains(&format!("id=\"example-code-{}\"", case.id)), "{}", case.id);
        assert!(part.contains(&case.title), "{}", case.id);
    }
    let n = snippets.cases.len();
    assert_eq!(part.matches("class=\"tab-bar example-toolbar\"").count(), n, "tabs in every block");
    assert_eq!(part.matches("class=\"code-panel\"").count(), n);
    assert_eq!(part.matches("data-lang=\"python\"").count(), n);
    assert_eq!(part.matches("data-lang=\"rust\"").count(), n);
    assert_eq!(part.matches("data-lang=\"cpp\"").count(), n, "C++ is one dropdown of its standards");
    assert!(part.contains("cpp23"), "the C++ standards are on the page");
}

#[test]
fn a_use_case_without_a_real_example_has_an_empty_panel_and_no_label() {
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let html =
        sdk_page_with(map.product(SDK_PRODUCT).unwrap(), &snippets, &installation(), &[], &[]).unwrap();
    let part = use_cases_part(&html);
    assert!(!part.contains("Status:"), "no label on a use case");
    assert!(!part.contains("copy-btn"), "nothing to copy");
    assert_eq!(part.matches("<pre></pre>").count(), snippets.cases.len(), "every panel is empty");
    assert!(!html.contains("sp-code") && !html.contains("sp-snippets"), "the old panel is gone");
}

#[test]
fn a_use_case_with_a_real_example_shows_it_and_the_other_blocks_stay_empty() {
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
    assert_eq!(part.matches("<pre></pre>").count(), snippets.cases.len() - 1);
    assert!(html.contains("\"code_rust\":\"fn main() { a < b; }\""), "the script has the program");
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
fn the_content_file_of_the_server_page_is_valid() {
    let content = server::Content::parse(server::CONTENT).unwrap();
    assert!(content.features.len() >= 5);
    let map = SiteMap::embedded();
    let html = server_page(map.product(SERVER_PRODUCT).unwrap(), &content);
    let planned = content
        .features
        .iter()
        .filter(|f| f.status.as_deref() == Some("planned"))
        .count();
    assert_eq!(html.matches("Status: planned").count(), planned);
    for f in &content.features {
        assert!(f.text.is_ascii() && f.name.is_ascii(), "{}: not ASCII", f.name);
    }
}

#[test]
fn every_picture_exists_and_the_pictures_stay_small() {
    let content = server::Content::parse(server::CONTENT).unwrap();
    let dir = manifest_dir().join("storage_pages").join("img");
    let mut total = 0;
    for image in content.features.iter().filter_map(|f| f.image.as_ref()) {
        let bytes = std::fs::read(dir.join(&image.file))
            .unwrap_or_else(|e| panic!("picture {}: {e}", image.file));
        assert!(bytes.len() <= 120_000, "{} is {} bytes", image.file, bytes.len());
        total += bytes.len();
    }
    assert!(total <= 600_000, "the pictures are {total} bytes together");
}

#[test]
fn a_content_file_with_a_mistake_is_refused() {
    let twice = "[[feature]]\nname = \"A\"\ntext = \"One.\"\n[[feature]]\nname = \"A\"\ntext = \"Two.\"\n";
    assert!(server::Content::parse(twice).unwrap_err().contains("listed twice"));
    let status = "[[feature]]\nname = \"A\"\ntext = \"One.\"\nstatus = \"beta\"\n";
    assert!(server::Content::parse(status).unwrap_err().contains("use `planned`"));
    let two = "[[feature]]\nname = \"A\"\ntext = \"One. Two.\"\n";
    assert!(server::Content::parse(two).is_ok(), "two short sentences are fine");
    let three = "[[feature]]\nname = \"A\"\ntext = \"One. Two. Three.\"\n";
    assert!(server::Content::parse(three).unwrap_err().contains("two sentences"));
    let long = format!("[[feature]]\nname = \"A\"\ntext = \"{}\"\n", vec!["word"; 41].join(" "));
    assert!(server::Content::parse(&long).unwrap_err().contains("40 words"));
    let alt = "[[feature]]\nname = \"A\"\ntext = \"One.\"\nimage = { file = \"a.webp\", alt = \"\", width = 1, height = 1 }\n";
    assert!(server::Content::parse(alt).unwrap_err().contains("alt text"));
}

#[test]
fn a_block_may_carry_a_list_and_a_flag() {
    let ok = "[[feature]]\nname = \"A\"\ntext = \"One.\"\nflag = \"Preliminary\"\nitems = [\"First line\", \"Second line\"]\n";
    let content = server::Content::parse(ok).unwrap();
    let feature = &content.features()[0];
    assert_eq!(feature.items, ["First line", "Second line"]);
    assert_eq!(feature.flag.as_deref(), Some("Preliminary"));
    let nine = format!(
        "[[feature]]\nname = \"A\"\ntext = \"One.\"\nitems = [{}]\n",
        vec!["\"x\""; 9].join(", ")
    );
    assert!(server::Content::parse(&nine).unwrap_err().contains("at most 8 items"));
    let long = format!(
        "[[feature]]\nname = \"A\"\ntext = \"One.\"\nitems = [\"{}\"]\n",
        vec!["word"; 15].join(" ")
    );
    assert!(server::Content::parse(&long).unwrap_err().contains("at most 14 words"));
    let flag = "[[feature]]\nname = \"A\"\ntext = \"One.\"\nflag = \"Not yet final\"\n";
    assert!(server::Content::parse(flag).unwrap_err().contains("one or two words"));
}

#[test]
fn the_prices_are_listed_under_the_flag_preliminary() {
    let content = server::Content::parse(server::CONTENT).unwrap();
    let prices = content.features.iter().find(|f| f.name == "Prices").unwrap();
    assert_eq!(prices.flag.as_deref(), Some("Preliminary"));
    assert_eq!(prices.items.len(), 8, "one line for each size");
    let map = SiteMap::embedded();
    let html = server_page(map.product(SERVER_PRODUCT).unwrap(), &content);
    assert!(html.contains("<h2>Prices <span class=\"pf-flag\">Preliminary</span></h2>"), "{html}");
    assert_eq!(html.matches("pf-flag").count(), 1, "no other block is flagged");
}

#[test]
fn the_two_pages_replace_or_join_the_pages_of_the_product_page() {
    let map = SiteMap::embedded();
    let old = vec![
        ("sdk".to_string(), "old sdk page".to_string()),
        ("ci".to_string(), "the ci page".to_string()),
    ];
    let out = extend(old, &map, &installation()).unwrap();
    let get = |p: &str| out.iter().find(|(path, _)| path == p).map(|(_, h)| h.as_str());
    assert!(get("sdk").unwrap().contains("example-code-"));
    assert!(get("storage").unwrap().contains("pf-list"));
    assert_eq!(get("ci"), Some("the ci page"));
    assert_eq!(out.len(), 3);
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
        status: Some("planned".to_string()),
        image: None,
        code: None,
        ..Feature::default()
    }];
    let html = sdk_page(product, &snippets, &installation(), &about).unwrap();
    let first = html.find("What the Sync SDK is").unwrap();
    let cases = html.find("aria-label=\"Use cases\"").unwrap();
    assert!(first < cases, "the blocks of the page come before the use cases");
    assert_eq!(html.matches("Status: planned").count(), 1, "only the block of the data file has the label");
}

#[test]
fn the_sdk_blocks_of_the_product_page_data_reach_the_page() {
    let installation = installation();
    let map = SiteMap::embedded();
    let pages = extend(Vec::new(), &map, &installation).unwrap();
    let sdk = map.product(SDK_PRODUCT).unwrap().pages().next().unwrap().path();
    let html = &pages.iter().find(|(p, _)| p == sdk.trim_matches('/')).unwrap().1;
    assert!(html.contains("What the Sync SDK is"), "the data file has the block");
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
            let dir = manifest_dir().join("../examples/sync-sdk").join(id);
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
    assert!(rust.contains("cargo run -p azcloud-kit --example sync-folder"), "it says how to run it");
    assert!(rust.contains("fn main() -> Result<(), SyncError>"));
    // the calls of the use case, in its order
    let mut from = 0;
    for call in [
        "SyncClient::connect(SERVICE, DEMO_LOGIN)",
        "client.open_space(\"notes\")",
        "space.add_sync_folder(",
        "folder.status()",
        "folder.sync()",
        "space.add_sync_folder(",
        "phone.sync()",
    ] {
        let found = rust[from..].find(call).unwrap_or_else(|| panic!("`{call}` is missing or out of order"));
        from += found + call.len();
    }
    assert_eq!(rust.matches("storage.azlin.io").count(), 1, "the service is set once");
    assert_eq!(rust.matches("demo-0000-0000").count(), 1, "the login is set once");
    assert!(!rust.contains("DownloadOnly"), "the mode is not in the API list");
}
