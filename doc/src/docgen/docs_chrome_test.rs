use super::*;

#[test]
fn a_page_has_a_hero_with_the_title_and_a_body_with_the_content() {
    let html = sections("Title", &Frame::default(), "<p>text</p>\n");
    assert_eq!(
        html,
        "<section class=\"docs-hero\">\n<div class=\"container\">\n<h1>Title</h1>\n</div>\n</section>\n\
         <section class=\"docs-body\">\n<div class=\"container\">\n<p>text</p>\n</div>\n</section>"
    );
}

#[test]
fn the_id_of_the_hero_the_class_of_the_containers_and_the_lines_below_the_title_are_the_ones_of_the_frame() {
    let frame = Frame { hero_id: Some("top"), container_class: Some("wg-container"), hero_extra: "<p class=\"docs-meta\">by</p>\n", centred: false };
    let html = sections("T", &frame, "x\n");
    assert!(html.starts_with("<section class=\"docs-hero\" id=\"top\">\n<div class=\"container wg-container\">\n<h1>T</h1>\n<p class=\"docs-meta\">by</p>\n</div>\n</section>\n"), "{html}");
    assert!(html.ends_with("<section class=\"docs-body\">\n<div class=\"container wg-container\">\nx\n</div>\n</section>"), "{html}");
    assert_eq!(html.matches("wg-container").count(), 2);
}

#[test]
fn a_centred_title_block_is_a_class_of_the_hero_and_the_body_is_the_same() {
    let frame = Frame { centred: true, hero_extra: "<p class=\"docs-meta\">by</p>\n", ..Frame::default() };
    let html = sections("T", &frame, "x\n");
    assert!(html.starts_with("<section class=\"docs-hero docs-hero-centred\">\n<div class=\"container\">\n<h1>T</h1>\n<p class=\"docs-meta\">by</p>\n</div>\n</section>\n"), "{html}");
    assert!(html.ends_with("<section class=\"docs-body\">\n<div class=\"container\">\nx\n</div>\n</section>"), "{html}");
    assert!(!sections("T", &Frame::default(), "").contains("docs-hero-centred"));
    // the rule centres the title, the line under it and a lede over the measure
    let docs = include_str!("../../templates/azul-docs.css");
    assert!(docs.contains(".docs-hero-centred :is(h1, .docs-meta, .docs-lede) {\n    max-width: var(--docs-measure);\n    text-align: center;"), "the rule of the title block");
}

#[test]
fn a_chapter_of_the_guide_has_the_centred_title_block_and_the_index_of_the_guide_has_not() {
    let chapter = crate::docgen::guide::get_guide_list().into_iter().next().expect("a chapter");
    let html = crate::docgen::guide::generate_guide_html(&chapter, "0.2.0");
    assert!(html.contains("<section class=\"docs-hero docs-hero-centred\">"), "{}", chapter.file_name);
    assert!(!crate::docgen::guide::generate_guide_mainpage("0.2.0").contains("docs-hero-centred"));
}

#[test]
fn the_title_is_written_as_it_is_given() {
    assert!(sections("A &amp; B", &Frame::default(), "").contains("<h1>A &amp; B</h1>"));
}

#[test]
fn no_generator_writes_the_hero_of_a_docs_page_by_hand() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let by_hand = ["class=\\\"docs-hero\\\"", "class=\"docs-hero\"", "class='docs-hero'"];
    let mut files = 0;
    for folder in ["docgen", "dllgen"] {
        for entry in walkdir::WalkDir::new(root.join(folder)).into_iter().filter_map(Result::ok) {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !name.ends_with(".rs") || name.ends_with("_test.rs") || name == "docs_chrome.rs" {
                continue;
            }
            let text = std::fs::read_to_string(path).unwrap();
            files += 1;
            for needle in by_hand {
                // The index of the releases is written with single quotes. It is on the ledger, so its quotes stay.
                if needle.contains('\'') && name == "deploy.rs" {
                    continue;
                }
                assert!(!text.contains(needle), "{}: write the hero with docs_chrome::sections", path.display());
            }
        }
    }
    assert!(files > 40, "only {files} generators read");
}
