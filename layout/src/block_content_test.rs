//! The carets an app names are the carets the engine names: the end of a text is one place.

use azul_core::selection::{CursorAffinity, GraphemeClusterId, TextCursor};

use super::BlockContent;
use crate::text3::cache::{InlineContent, StyledRun};

fn content(text: &str) -> BlockContent {
    BlockContent::new(
        vec![InlineContent::Text(StyledRun {
            text: alloc::sync::Arc::from(text),
            style: alloc::sync::Arc::new(Default::default()),
            logical_start_byte: 0,
            source_node_id: None,
        })],
        0,
    )
}

fn caret(byte: u32, affinity: CursorAffinity) -> TextCursor {
    TextCursor {
        cluster_id: GraphemeClusterId {
            source_run: 0,
            start_byte_in_run: byte,
        },
        affinity,
    }
}

#[test]
fn a_caret_at_the_end_of_the_text_is_trailing_on_its_last_grapheme() {
    let hello = content("hello world");
    let end = caret(10, CursorAffinity::Trailing);
    assert_eq!(hello.canonical_caret(&caret(11, CursorAffinity::Leading)), end);
    assert_eq!(hello.canonical_caret(&caret(11, CursorAffinity::Trailing)), end);
    assert_eq!(hello.canonical_caret(&caret(4000, CursorAffinity::Leading)), end, "past the end is the end");
    assert_eq!(hello.canonical_caret(&end), end, "the end the engine names is left as it is");
}

#[test]
fn a_caret_before_the_end_is_left_as_it_is_inside_a_grapheme_too() {
    let hello = content("hello world");
    for affinity in [CursorAffinity::Leading, CursorAffinity::Trailing] {
        let at = caret(4, affinity);
        assert_eq!(hello.canonical_caret(&at), at);
    }
    // "cafe" and an acute accent on the e: bytes 3..6 are one grapheme. A caret at byte 4 stands inside it.
    let cafe = content("cafe\u{301} ok");
    let inside = caret(4, CursorAffinity::Leading);
    assert_eq!(cafe.canonical_caret(&inside), inside);
}

#[test]
fn a_caret_on_an_empty_text_or_a_run_that_is_no_text_is_left_as_it_is() {
    let empty = content("");
    assert_eq!(empty.canonical_caret(&caret(0, CursorAffinity::Leading)), caret(0, CursorAffinity::Leading));
    let hello = content("hello");
    let other_run = TextCursor {
        cluster_id: GraphemeClusterId {
            source_run: 5,
            start_byte_in_run: 99,
        },
        affinity: CursorAffinity::Leading,
    };
    assert_eq!(hello.canonical_caret(&other_run), other_run);
}

/// A document with everything that reads otherwise than it is written: collapsed and kept spaces, kept breaks, letters
/// in another case, a `<br>`, a marker, a box in the line, a piece that is not edited.
fn document() -> crate::window::LayoutWindow {
    use azul_core::dom::{AttributeType, Dom, IdOrClass, IdOrClassVec, NodeType};
    let text = |words: &str| Dom::create_text_do_not_use_without_block_level_wrapper(words);
    let with = |mut dom: Dom, class: &str, children: Vec<Dom>| {
        dom = dom.with_ids_and_classes(IdOrClassVec::from(vec![IdOrClass::Class(class.to_string().into())]));
        for child in children {
            dom.add_child(child);
        }
        dom
    };
    let div = Dom::create_div;
    let item = with(Dom::create_node(NodeType::Li), "item", vec![text("an item")]);
    let island = with(div(), "island", vec![text("not edited")])
        .with_attribute(AttributeType::ContentEditable(false));
    let host = with(
        div(),
        "host",
        vec![
            with(div(), "collapsed", vec![text("a   b")]),
            with(div(), "kept", vec![text("a   b\nDear\n")]),
            with(div(), "large kept", vec![text("stra\u{df}e  one")]),
            with(div(), "large", vec![text("two")]),
            with(div(), "broken", vec![text("x"), Dom::create_node(NodeType::Br), text("y")]),
            with(Dom::create_node(NodeType::Ul), "list", vec![item]),
            with(div(), "mixed", vec![text("a "), with(div(), "box", vec![text("inner")]), text(" b")]),
            island,
        ],
    )
    .with_contenteditable(true);
    let mut dom = Dom::create_body().with_child(host);
    let (css, _) = azul_css::parser2::new_from_str(
        ".kept { white-space: pre-wrap; } .large { text-transform: uppercase; } .box { display: inline-block; }",
    );
    let mut window = crate::window::LayoutWindow::new(rust_fontconfig::FcFontCache::build()).expect("a window");
    let mut state = crate::window_state::FullWindowState::default();
    state.size.dimensions = azul_core::geom::LogicalSize::new(800.0, 600.0);
    window.current_window_state = state.clone();
    window
        .layout_and_generate_display_list(
            azul_core::styled_dom::StyledDom::create(&mut dom, css),
            &state,
            &azul_core::resources::RendererResources::default(),
            &crate::callbacks::ExternalSystemCallbacks::rust_internal(),
            &mut Some(Vec::new()),
        )
        .expect("a layout pass");
    window
}

/// A long document is read for every letter that is typed (the old text of the edit, the value a screen reader reads):
/// it is read without its styles, and as the same text.
#[test]
fn a_text_is_read_without_its_styles_as_the_same_text() {
    use azul_core::dom::{DomId, NodeId};

    use super::RunStyles;
    let window = document();
    let nodes = window.layout_results[&DomId::ROOT_ID].styled_dom.node_data.len();
    let mut read = 0;
    for node in (0..nodes).map(NodeId::new) {
        let edited = window.get_text_before_textinput(DomId::ROOT_ID, node);
        let written = crate::overlay::flatten_inline_content(&edited);
        assert_eq!(window.text_of(DomId::ROOT_ID, node), written, "node {node:?}");
        read += usize::from(!written.is_empty());
    }
    assert!(read > 10, "premise: the document has text");

    let one = alloc::sync::Arc::default();
    let blocks = window.text_block_roots(DomId::ROOT_ID, crate::text_block::BlockFilter::ALL);
    assert!(blocks.len() >= 8, "premise: a block for each paragraph");
    let mut plain_runs = 0;
    for (block, _) in blocks {
        let (own, plain) = (window.block_content(block), window.block_content_in(block, RunStyles::One(&one)));
        assert_eq!(plain.flat_text(), own.flat_text());
        assert_eq!((plain.items().len(), plain.generated()), (own.items().len(), own.generated()));
        plain_runs += plain
            .items()
            .iter()
            .filter(|item| matches!(item, InlineContent::Text(run) if alloc::sync::Arc::ptr_eq(&run.style, &one)))
            .count();
    }
    assert!(plain_runs >= 8, "the runs carry the one style, only the kept text in other letters its own: {plain_runs}");
}

/// Of a new text only the paragraphs that read otherwise are written again: at least one, and every one of its lines.
#[cfg(feature = "a11y")]
#[test]
fn a_new_text_changes_the_paragraphs_that_read_otherwise() {
    use super::{changed_paragraphs, ChangedParagraphs};

    let cases: [(&[&str], &str, core::ops::Range<usize>, &str); 10] = [
        (&["one", "two", "three"], "one\nTWO\nthree", 1..2, "TWO"),
        (&["one", "two", "three"], "ONE\ntwo\nthree", 0..1, "ONE"),
        (&["one", "two", "three"], "one\ntwo\nTHREE", 2..3, "THREE"),
        (&["one", "two"], "one\nand\ntwo", 1..2, "and\ntwo"),
        (&["one", "two", "three"], "one\nthree", 1..3, "three"),
        (&["one", "two"], "", 0..2, ""),
        (&["", "two"], "one\ntwo", 0..1, "one"),
        // A line break inside a paragraph is a part of it.
        (&["a\nb", "c"], "a\nb\nd", 1..2, "d"),
        // The beginning of a paragraph is not the paragraph.
        (&["one", "two"], "ones\ntwo", 0..1, "ones"),
        (&[], "one", 0..0, "one"),
    ];
    for (paragraphs, whole, which, text) in cases {
        assert_eq!(changed_paragraphs(paragraphs, whole), ChangedParagraphs { which, text }, "{paragraphs:?} -> {whole:?}");
    }
}
