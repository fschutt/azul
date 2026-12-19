//! The words of the first line of the band, and the block each one names.

use azul::widgets::RichTextDoc;

use super::*;

const TEXT: &str = "# Plan\n\nIntro.\n\n## Budget\n\nNumbers.\n\n## Risks\n\nMore.\n";

#[test]
fn a_page_is_a_number_with_or_without_the_word_for_it() {
    for text in ["3", " 3 ", "p3", "p. 3", "P. 3", "page 3", "page 3 / 5", "3/5"] {
        assert_eq!(parse(text), Some(Jump::Page(3)), "{text:?}");
    }
}

#[test]
fn a_heading_is_a_hash_with_its_number_or_its_words() {
    assert_eq!(parse("#2"), Some(Jump::Heading(2)));
    assert_eq!(parse("# 2"), Some(Jump::Heading(2)));
    assert_eq!(parse("#Budget"), Some(Jump::Words("budget".to_string())));
    assert_eq!(parse("#risks and more"), Some(Jump::Words("risks and more".to_string())));
    assert_eq!(parse("#q3/q4"), Some(Jump::Words("q3/q4".to_string())), "a slash in the words of a heading stays");
}

#[test]
fn a_line_is_a_colon_or_an_l_with_its_number() {
    for text in [":40", ": 40", "l40", "line 40", "L 40"] {
        assert_eq!(parse(text), Some(Jump::Line(40)), "{text:?}");
    }
}

#[test]
fn what_is_no_place_is_no_jump() {
    for text in ["", "  ", "0", "p", "page", "#", ":", "go home", "12 apples"] {
        assert_eq!(parse(text), None, "{text:?}");
    }
}

#[test]
fn each_form_names_a_block_of_the_document() {
    let doc = RichTextDoc::create_from_markdown(TEXT);
    let starts = [(0, 0), (4, 0)];
    assert_eq!(target(&doc, &starts, &Jump::Page(2)), Some(4));
    assert_eq!(target(&doc, &starts, &Jump::Page(3)), None, "the document has two pages");
    let blocks = doc.blocks.as_slice();
    let budget = blocks.iter().position(|b| b.get_text().as_str() == "Budget").expect("the heading is there");
    assert_eq!(target(&doc, &starts, &Jump::Heading(2)), Some(budget));
    assert_eq!(target(&doc, &starts, &Jump::Heading(9)), None);
    assert_eq!(target(&doc, &starts, &Jump::Words("risk".to_string())), Some(budget + 2));
    assert_eq!(target(&doc, &starts, &Jump::Line(1)), Some(0));
    assert_eq!(target(&doc, &starts, &Jump::Line(blocks.len())), Some(blocks.len() - 1));
    assert_eq!(target(&doc, &starts, &Jump::Line(blocks.len() + 1)), None);
}

#[test]
fn the_line_says_the_page_and_how_many_there_are() {
    assert_eq!(place_text(1, 5), "2:5pp");
    assert_eq!(place_text(0, 0), "1:1pp", "a document nobody paginated has one page");
    assert_eq!(parse("2:5pp"), Some(Jump::Page(2)));
    assert_eq!(parse("3"), Some(Jump::Page(3)));
    assert_eq!(parse(":40"), Some(Jump::Line(40)));
}
