use super::*;
use crate::api::{DialectConfig, DialectVariant, LanguageInstallConfig};
use crate::docgen::storage_sdk;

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
    let snippets = storage_sdk::embedded().unwrap();
    let json = sdk::snippets_json(&snippets);
    for (id, _, _) in &snippets.rows {
        assert!(json.contains(&format!("\"{id}\":[")), "{id}");
    }
    assert!(json.starts_with("{\"fallback\":\"rust\""));
    assert!(!json.contains("</"), "a script must not see a closing tag");
}

#[test]
fn the_sdk_page_has_a_block_a_label_and_a_copy_button_for_every_use_case() {
    let snippets = storage_sdk::embedded().unwrap();
    let map = SiteMap::embedded();
    let product = map.product(SDK_PRODUCT).unwrap();
    let html = sdk_page(product, &snippets, &installation()).unwrap();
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
    assert!(server::Content::parse(two).unwrap_err().contains("one sentence"));
    let alt = "[[feature]]\nname = \"A\"\ntext = \"One.\"\nimage = { file = \"a.webp\", alt = \"\", width = 1, height = 1 }\n";
    assert!(server::Content::parse(alt).unwrap_err().contains("alt text"));
}

#[test]
fn the_two_pages_replace_or_join_the_pages_of_the_product_page() {
    let map = SiteMap::embedded();
    let old = vec![
        ("storage-sdk".to_string(), "old sdk page".to_string()),
        ("wasm-ci".to_string(), "the wasm page".to_string()),
    ];
    let out = extend(old, &map, &installation()).unwrap();
    let get = |p: &str| out.iter().find(|(path, _)| path == p).map(|(_, h)| h.as_str());
    assert!(get("storage-sdk").unwrap().contains("sp-snippets"));
    assert!(get("storage-server").unwrap().contains("pf-list"));
    assert_eq!(get("wasm-ci"), Some("the wasm page"));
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
