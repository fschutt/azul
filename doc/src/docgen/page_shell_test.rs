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
fn the_theme_script_is_written_in_one_place_and_the_two_templates_carry_its_marker() {
    for (name, template) in &TEMPLATES[1..] {
        assert!(template.contains("<!-- THEME-BOOT -->"), "{name} has no marker for the theme script");
        assert!(!template.contains("flora-theme"), "{name} carries its own theme script");
    }
    let product = product_page::shell("T", "green", "workspace", "<p>x</p>");
    assert_eq!(product.matches(THEME_SCRIPT).count(), 1);
    assert!(!product.contains("THEME-BOOT"));
    assert!(product.contains(get_theme_boot_script()));
    for head in [get_landing_head_tags(false), get_docs_head_tags(false, None, "guide")] {
        assert_eq!(head.matches(THEME_SCRIPT).count(), 1);
        assert!(head.contains(get_theme_boot_script()));
    }
}

#[test]
fn the_head_of_the_landing_page_and_the_head_of_the_docs_share_their_tags_up_to_the_stylesheets() {
    let landing = get_landing_head_tags(false);
    let docs = get_docs_head_tags(false, None, "overview");
    let end = |head: &str| head.find("<link rel='stylesheet' type='text/css' href='/flora.css'>").expect("the stylesheet of the site");
    assert_eq!(&landing[..end(&landing)], &docs[..end(&docs)]);
    for head in [&landing, &docs] {
        assert_eq!(head.matches(&review_tags(UI_PATH)).count(), 1);
        assert!(head.contains("<meta charset='utf-8'/>") && head.contains("rel='preload' as='font'"));
    }
    assert!(docs.contains("docs-justify.js") && !landing.contains("docs-justify.js"));
    assert!(landing.contains("/ui-landing.css") && docs.contains("/azul-docs.css"));
    assert!(landing.ends_with("\n    ") && docs.ends_with("\n    "));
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
