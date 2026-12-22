// Tests of the shell of every page in mod.rs: the head, the theme script and the footer. This file is the body of
// the module `page_shell_test`.
use super::*;

/// The script that registers the drawer-close handler.
const DRAWER_SCRIPT: &str = "document.querySelectorAll('.mobile-menu a, .nav-links a')";

/// The script that reads the stored theme.
const THEME_SCRIPT: &str = "localStorage.getItem('flora-theme')";

const TEMPLATES: [(&str, &str); 3] = [
    ("index.template.html", include_str!("../../templates/index.template.html")),
    ("azlin-index.template.html", include_str!("../../templates/azlin-index.template.html")),
    ("product.template.html", include_str!("../../templates/product.template.html")),
];

#[test]
fn the_footer_holds_the_one_script_that_closes_the_drawer_and_no_template_has_a_second() {
    assert_eq!(azlin_footer().matches(DRAWER_SCRIPT).count(), 1);
    for (name, template) in TEMPLATES {
        assert!(!template.contains(DRAWER_SCRIPT), "{name} carries its own script that closes the drawer");
        let page = template.replace("<!-- FOOTER -->", &azlin_footer());
        assert_eq!(page.matches(DRAWER_SCRIPT).count(), 1, "{name}");
    }
}

#[test]
fn a_page_of_the_docs_shell_has_one_footer_and_so_one_script_that_closes_the_drawer() {
    let page = azlin_page(
        &AzlinPage { title: "T".to_string(), active_nav: "guide", head_extra: String::new(), page_css: None, main_html: String::new() },
        false,
    );
    assert_eq!(page.matches(DRAWER_SCRIPT).count(), 1);
    assert_eq!(page.matches(THEME_SCRIPT).count(), 1);
}

#[test]
fn the_pair_of_links_to_the_default_icon_takes_its_quote_its_folder_and_its_joint() {
    assert_eq!(
        default_icon_links("", '"', "    "),
        "<link rel=\"icon\" type=\"image/x-icon\" href=\"/favicon.ico\">\n    <link rel=\"shortcut icon\" type=\"image/x-icon\" href=\"/favicon.ico\">"
    );
    assert_eq!(
        default_icon_links(UI_PATH, '\'', "      "),
        "<link rel='icon' type='image/x-icon' href='/ui/favicon.ico'>\n      <link rel='shortcut icon' type='image/x-icon' href='/ui/favicon.ico'>"
    );
    assert_eq!(default_favicon(UI_PATH), default_icon_links(UI_PATH, '\'', "      "));
}

#[test]
fn no_page_carries_the_words_of_another_product_or_the_comment_tool() {
    let page = azlin_page(
        &AzlinPage { title: "T".to_string(), active_nav: "guide", head_extra: String::new(), page_css: None, main_html: String::new() },
        false,
    );
    for head in [&page, &get_landing_head_tags(false)] {
        assert!(!head.contains("name='description'") && !head.contains("name=\"description\""), "page_meta.rs writes the description");
        assert!(!head.contains(REVIEW_TOOL), "the comment tool is only in a build with AZUL_DOC_REVIEW=1");
    }
}

#[test]
fn the_build_for_a_reading_puts_the_comment_tool_into_every_page_once() {
    let dir = tempfile::tempdir().unwrap();
    let page = "<html><head><title>T</title></head><body><main>x</main></body></html>";
    std::fs::write(dir.path().join("a.html"), page).unwrap();
    std::fs::write(dir.path().join("stub.html"), "<html><head></head><body>Moved</body></html>").unwrap();
    assert_eq!(add_review_tool(dir.path()).unwrap(), 1);
    assert_eq!(add_review_tool(dir.path()).unwrap(), 0, "a second run adds nothing");
    let html = std::fs::read_to_string(dir.path().join("a.html")).unwrap();
    assert_eq!(html.matches("azul-review.js").count(), 1, "{html}");
    assert!(dir.path().join("ui/azul-review.js").is_file());
}
