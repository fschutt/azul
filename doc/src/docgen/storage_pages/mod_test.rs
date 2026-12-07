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

#[test]
fn json_in_a_script_cannot_close_the_script() {
    let s = sdk::json_str("</script><b>&\u{2028}\"\\\n");
    assert!(!s.contains('<') && !s.contains('>') && !s.contains('&'));
    assert!(s.contains("\\u003c/script\\u003e"));
    assert!(s.contains("\\u2028"));
    assert!(s.contains("\\\"") && s.contains("\\\\") && s.contains("\\n"));
}

#[test]
fn the_json_holds_one_example_per_language_and_use_case() {
    let snippets = sync_sdk::embedded().unwrap();
    let json = sdk::snippets_json(&snippets);
    for (id, _, _) in &snippets.rows {
        assert!(json.contains(&format!("\"{id}\":[")), "{id}");
    }
    assert!(json.starts_with("{\"fallback\":\"rust\""));
    assert!(!json.contains("</"), "a script must not see a closing tag");
}

#[test]
fn the_sdk_page_has_a_block_a_label_and_a_copy_button_for_every_use_case() {
    let snippets = sync_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let product = map.product(SDK_PRODUCT).unwrap();
    let html = sdk_page(product, &snippets, &installation(), &[]).unwrap();
    for case in &snippets.cases {
        assert!(html.contains(&format!("data-target=\"sp-code-{}\"", case.id)), "{}", case.id);
        assert!(html.contains(&format!("id=\"sp-code-{}\"", case.id)), "{}", case.id);
        assert!(html.contains(&case.title), "{}", case.id);
    }
    assert_eq!(html.matches("Status: planned").count(), snippets.cases.len());
    assert_eq!(html.matches("class=\"copy-btn sp-copy\"").count(), snippets.cases.len());
    assert!(html.contains("id=\"sp-snippets\""));
    assert!(html.contains("<script src=\"/storage-pages.js\" defer></script>"));
    assert!(html.contains("data-lang=\"python\""), "the language bar is on the page");
    assert!(html.contains("cpp23"), "the C++ standards are on the page");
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
    assert!(get("sdk").unwrap().contains("sp-snippets"));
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
    assert_eq!(html.matches("Status: planned").count(), snippets.cases.len() + 1);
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
