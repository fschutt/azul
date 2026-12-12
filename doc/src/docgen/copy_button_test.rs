//! The Copy buttons of the site: one script, `copy-button.js`, in the footer of every page.
//!
//! The widgets page, the example blocks and the printed commands copy through it. node runs the
//! real files against a small fake page (`copy_button_harness.js`): every check calls the shared
//! function from the place of one caller, the way a click does.

use super::{
    azlin_footer,
    node_harness_test::{js_code, run_harness, template},
};

const COPY_JS: &str = include_str!("../../templates/copy-button.js");
const BLOCKS_JS: &str = include_str!("../../templates/example-blocks.js");
const WIDGETS_JS: &str = include_str!("../../templates/docs-widgets.js");

/// The number of checks of the harness. A check that is dropped by mistake is seen here.
const CHECKS: usize = 14;

#[test]
fn the_footer_of_a_page_has_the_shared_function_once() {
    let footer = azlin_footer();
    assert_eq!(footer.matches("window.AzulCopy = ").count(), 1, "{footer}");
    assert_eq!(footer.matches("<script>").count(), 2, "the drawer and the Copy buttons");
    assert!(footer.contains(COPY_JS), "the footer has the file as it is");
    assert_eq!(js_code(&footer).matches("Copied!").count(), 1, "one label for every Copy button");
    assert_eq!(footer.matches("writeText(").count(), 1, "one place writes to the clipboard");
}

#[test]
fn only_the_footer_script_writes_to_the_clipboard() {
    // The callers (the example blocks, the widgets page) say nothing about the clipboard or the label.
    for (name, js) in [("example-blocks.js", BLOCKS_JS), ("docs-widgets.js", WIDGETS_JS)] {
        let code = js_code(js);
        for word in ["clipboard", "Copied", "execCommand", "textarea"] {
            assert!(!code.contains(word), "{name} has `{word}`");
        }
        assert!(code.contains("window.AzulCopy.copy("), "{name} does not call the shared function");
    }
    // The commands of the product pages carry `data-copy`, and the pages carry no script for it.
    assert!(COPY_JS.contains("closest('[data-copy]')"));
    let session = super::example_block::terminal_column_html(&["$ azci ls".to_string(), "ok".to_string()]);
    assert!(session.contains("data-copy=\"azci ls\""), "{session}");
    assert!(!session.contains("<script"), "a printed session brings a script of its own: {session}");
}

#[test]
fn every_caller_copies_through_the_shared_function_and_says_the_same_word() {
    let files = [
        ("AZ_COPY_JS", template("copy-button.js")),
        ("AZ_BLOCKS_JS", template("example-blocks.js")),
        ("AZ_WIDGETS_JS", template("docs-widgets.js")),
    ];
    if let Some(out) = run_harness("copy_button_harness.js", &files) {
        assert_eq!(out, format!("ok {CHECKS}"));
    }
}
