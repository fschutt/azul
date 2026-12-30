//! What the test takes for a code.

use super::*;

#[test]
fn a_code_is_there_when_its_file_is_and_not_before() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("shown.json");
    assert_eq!(shown_in(&file), Ok(None));
    std::fs::write(&file, r#"{"code": "azlin", "words": "one two three"}"#).unwrap();
    let shown = shown_in(&file).unwrap().unwrap();
    assert_eq!(shown.other_words(), Ok("three two one".to_string()));
    for broken in [r#"{"code": "", "words": "one two"}"#, r#"{"code": "az"#, ""] {
        std::fs::write(&file, broken).unwrap();
        assert!(shown_in(&file).is_err(), "{broken:?}");
    }
}

/// Without words the person has nothing to compare, and then the test must not go on as if she had.
#[test]
fn no_words_are_a_fault() {
    for words in ["", "one", "one one"] {
        let shown = Shown {
            code: "azlin".to_string(),
            words: words.to_string(),
        };
        assert!(shown.other_words().is_err(), "{words:?}");
    }
}
