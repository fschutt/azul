use super::*;
use crate::docgen::storage_sdk;

fn manifest_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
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
fn every_use_case_has_a_block_a_label_and_a_copy_button() {
    let snippets = storage_sdk::embedded().unwrap();
    let html = sdk::sections(&snippets, "<div class=\"tab-bar\"></div>");
    for case in &snippets.cases {
        assert!(html.contains(&format!("id=\"{}\"", case.id)), "{}", case.id);
        assert!(html.contains(&format!("data-target=\"sp-code-{}\"", case.id)), "{}", case.id);
    }
    assert_eq!(
        html.matches(sdk::STATUS_PLANNED).count(),
        snippets.cases.len(),
        "one label per use case"
    );
    assert_eq!(html.matches("class=\"copy-btn sp-copy\"").count(), snippets.cases.len());
    assert!(html.contains("id=\"sp-snippets\""));
    assert!(html.contains("<link rel=\"stylesheet\" href=\"/storage-pages.css\">"));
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
fn the_sections_go_in_front_of_the_closing_main() {
    let page = "<main>\n<p>x</p>\n</main>\n<footer></footer>";
    let out = splice(page, "<section>s</section>\n", "test").unwrap();
    assert_eq!(out, "<main>\n<p>x</p>\n<section>s</section>\n</main>\n<footer></footer>");
    assert!(splice("<p>no main</p>", "s", "test").is_err());
}

#[test]
fn the_content_file_of_the_server_page_is_valid() {
    let content = server::Content::parse(server::CONTENT).unwrap();
    assert!(content.features.len() >= 5);
    let html = server::sections(&content);
    let planned = content
        .features
        .iter()
        .filter(|f| f.status.as_deref() == Some("planned"))
        .count();
    assert_eq!(html.matches(sdk::STATUS_PLANNED).count(), planned);
    assert!(content.features.iter().all(|f| f.text.iter().all(|t| t.is_ascii())));
    for f in &content.features {
        for sentence in &f.text {
            let n = sentence.split_whitespace().count();
            assert!(n <= 20, "{}: a sentence of {n} words", f.id);
        }
    }
}

#[test]
fn every_picture_exists_and_the_pictures_stay_small() {
    let content = server::Content::parse(server::CONTENT).unwrap();
    let dir = manifest_dir().join("storage_pages").join("img");
    let mut total = 0;
    for image in &content.images {
        let bytes = std::fs::read(dir.join(&image.file))
            .unwrap_or_else(|e| panic!("picture {}: {e}", image.file));
        assert!(bytes.len() <= 120_000, "{} is {} bytes", image.file, bytes.len());
        assert!(!image.alt.trim().is_empty(), "{}: no alt text", image.id);
        total += bytes.len();
    }
    assert!(total <= 600_000, "the pictures are {total} bytes together");
}

#[test]
fn a_content_file_with_a_mistake_is_refused() {
    let twice = "[[feature]]\nid = \"a\"\nname = \"A\"\ntext = [\"One.\"]\n\
                 [[feature]]\nid = \"a\"\nname = \"B\"\ntext = [\"Two.\"]\n";
    assert!(server::Content::parse(twice).unwrap_err().contains("listed twice"));
    let status = "[[feature]]\nid = \"a\"\nname = \"A\"\ntext = [\"One.\"]\nstatus = \"beta\"\n";
    assert!(server::Content::parse(status).unwrap_err().contains("use `planned`"));
    let image = "[[feature]]\nid = \"a\"\nname = \"A\"\ntext = [\"One.\"]\nimage = \"nope\"\n";
    assert!(server::Content::parse(image).unwrap_err().contains("unknown image"));
    let none = "[[feature]]\nid = \"a\"\nname = \"A\"\ntext = []\n";
    assert!(server::Content::parse(none).unwrap_err().contains("one or two sentences"));
}

#[test]
fn the_tabs_of_the_picker_are_the_languages_of_the_printers() {
    use crate::api::{DialectConfig, DialectVariant, Installation, LanguageInstallConfig};
    let mut installation = Installation {
        tab_order: vec!["python".into(), "cpp".into(), "rust".into(), "ada".into()],
        ..Installation::default()
    };
    let lang = |dialect_of: Option<&str>| {
        serde_json::from_value::<LanguageInstallConfig>(serde_json::json!({
            "displayName": "x",
            "dialectOf": dialect_of,
            "install": []
        }))
        .unwrap()
    };
    for l in ["python", "rust", "ada"] {
        installation.languages.insert(l.to_string(), lang(None));
    }
    let mut variants = std::collections::BTreeMap::new();
    for v in ["cpp17", "cpp23"] {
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
    // `ada` is not in the shipped tier, so the bar does not show it
    assert_eq!(picker_ids(&installation), vec!["python", "cpp17", "cpp23", "rust"]);
    assert!(check_languages(&installation).is_ok());
    installation.tab_order.push("c".into());
    installation.languages.insert("c".to_string(), lang(None));
    assert!(check_languages(&installation).is_ok());
}
