//! The type, the bands and the motion of the site (doc/templates/flora.css and azul-docs.css).
use super::*;
use crate::docgen::heading_scale_test::{DOCS, FLORA};


fn templates() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("templates")
}

#[test]
fn a_docs_page_loads_the_line_breaker_and_the_deploy_ships_it() {
    let head = get_docs_head_tags(false, None, "guide");
    assert!(head.contains("/ui/docs-justify.js"), "{head}");
    let root = templates();
    assert!(root.join("docs-justify.js").exists());
    for f in ["tex-linebreak.js", "hyphens_en-us.js"] {
        assert!(root.join("third-party").join(f).exists(), "{f}");
    }
    let js = std::fs::read_to_string(root.join("docs-justify.js")).unwrap();
    assert!(js.contains("/ui/vendor/tex-linebreak.js") && js.contains("/ui/vendor/hyphens_en-us.js"));
    // a page that has no long text does nothing
    assert!(js.contains(".docs-content"));
}

