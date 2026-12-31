//! The texts of others in the local report: messages of commits and names of tests.

use super::{commit_buttons, commit_picture};

const EVIL: &str = r#"x'); steal(); ('"><script>steal()</script>"#;

/// The scripts of all `onclick` attributes.
fn on_click(html: &str) -> Vec<&str> {
    let mut parts = html.split("onclick=\"");
    let _ = parts.next(); // drop: the text before the first one
    parts.filter_map(|part| part.split('"').next()).collect()
}

#[test]
fn a_text_never_comes_into_the_script_of_a_click() {
    for html in [
        commit_buttons("1a2b3c4d", EVIL),
        commit_picture("1a2b3c4d/x.png", "1a2b3c4d", EVIL),
    ] {
        assert!(!on_click(&html).is_empty());
        for script in on_click(&html) {
            assert!(!script.contains("steal"), "{script}");
        }
        assert!(!html.contains("<script"), "{html}");
        assert!(
            html.contains("x&#039;); steal()"),
            "the text itself is there: {html}"
        );
    }
}

#[test]
fn the_script_gets_the_commit_and_the_test() {
    let html = commit_buttons("1a2b3c4d", "grid-001");
    assert!(html.contains(r#"data-commit="1a2b3c4d" data-test="grid-001""#));
    assert_eq!(on_click(&html).len(), 2);
}
