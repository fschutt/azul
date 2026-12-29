//! A screen reader reads, and sets, a selection in an editing host that holds
//! paragraphs, in ONE text: the host's paragraphs in document order, one
//! line break between two of them.
//!
//! The offsets an accessibility `SetTextSelection` carries are character
//! indices into the text the tree published for the node. On a host with
//! paragraphs they were resolved against its FIRST paragraph alone (and as
//! bytes): an offset in the second paragraph clamped to the end of the first.
//! The tree itself published no value and no selection for such a host at
//! all - the caret sits in a paragraph, and the offsets it did publish were the
//! raw `start_byte_in_run` of the caret's cluster, without its run or its
//! affinity.

use azul_core::{
    dom::{AccessibilityAction, Dom, DomId, DomNodeId, IdOrClass, NodeId, TextSelectionStartEnd},
    geom::LogicalSize,
    resources::RendererResources,
    selection::TextBlock,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    task::Instant,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const CSS: &str = r#"
    * { margin: 0; padding: 0; }
    body { font-size: 14px; width: 600px; }
    .p { display: block; }
"#;

/// `body(0) > div.p[contenteditable](1) > [div.p(2) > "one"(3),
/// div.p(4) > "two"(5)]` - the host's text is "one\ntwo".
const HOST: usize = 1;
const ONE: usize = 2;
const TWO: usize = 4;

fn class(name: &str) -> azul_core::dom::IdOrClassVec {
    vec![IdOrClass::Class(name.into())].into()
}

fn para(s: &str) -> Dom {
    Dom::create_div()
        .with_ids_and_classes(class("p"))
        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(s))
}

fn host_with_two_paragraphs() -> LayoutWindow {
    window_of(host_of(vec![para("one"), para("two")]))
}

fn host_of(paragraphs: Vec<Dom>) -> Dom {
    let host = Dom::create_div().with_ids_and_classes(class("p")).with_contenteditable(true);
    paragraphs.into_iter().fold(host, Dom::with_child)
}

fn window_of(content: Dom) -> LayoutWindow {
    let mut dom = Dom::create_body().with_child(content);
    let (css, _) = azul_css::parser2::new_from_str(CSS);
    let styled_dom = StyledDom::create(&mut dom, css);
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(800.0, 600.0);
    lw.current_window_state = ws.clone();
    let rr = RendererResources::default();
    let sc = ExternalSystemCallbacks::rust_internal();
    let mut dbg = Some(Vec::new());
    lw.layout_and_generate_display_list(styled_dom, &ws, &rr, &sc, &mut dbg)
        .unwrap();
    lw.focus_manager.set_focused_node(Some(dnid(HOST)));
    lw
}

fn dnid(n: usize) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(n))),
    }
}

fn block_of(lw: &LayoutWindow, n: usize) -> TextBlock {
    lw.text_block_of(dnid(n))
        .unwrap_or_else(|| panic!("node {n} is in a text block"))
}

fn select_by_a11y(lw: &mut LayoutWindow, n: usize, selection_start: usize, selection_end: usize) {
    let _ = lw.process_accessibility_action(
        DomId::ROOT_ID,
        NodeId::new(n),
        AccessibilityAction::SetTextSelection(TextSelectionStartEnd {
            selection_start,
            selection_end,
        }),
        Instant::from(std::time::Instant::now()),
    );
}

#[test]
fn a_selection_on_the_host_lands_in_the_paragraph_its_offsets_name() {
    let mut lw = host_with_two_paragraphs();

    // "one\ntwo": characters 5..6 are the "w" of "two".
    select_by_a11y(&mut lw, HOST, 5, 6);

    assert_eq!(
        lw.text_edit_manager.get_editing_block(),
        Some(block_of(&lw, TWO)),
        "offsets past the first paragraph are in the second"
    );
    assert_eq!(lw.focused_selection_byte_range(), Some((1, 2)));
}

#[test]
fn a_selection_on_the_host_across_its_paragraphs_selects_both() {
    let mut lw = host_with_two_paragraphs();

    // "o|ne\ntw|o"
    select_by_a11y(&mut lw, HOST, 1, 6);

    let ends = lw
        .text_edit_manager
        .get_cross_block_selection()
        .map(|cb| (cb.anchor.block, cb.focus.block));
    assert_eq!(
        ends,
        Some((block_of(&lw, ONE), block_of(&lw, TWO))),
        "the selection runs from the first paragraph into the second"
    );
    assert_eq!(
        lw.get_selected_content_for_clipboard(&DomId::ROOT_ID)
            .map(|c| c.plain_text.as_str().to_string())
            .as_deref(),
        Some("ne\ntw")
    );
}

#[cfg(feature = "a11y")]
#[test]
fn the_host_publishes_its_paragraphs_and_the_caret_in_them() {
    use azul_core::selection::{CursorAffinity, GraphemeClusterId, TextCursor};

    let mut lw = host_with_two_paragraphs();
    // "t|wo": the caret after the "t" of "two", character 5 of "one\ntwo".
    assert!(lw.start_editing_at(
        TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: 0,
                start_byte_in_run: 0,
            },
            affinity: CursorAffinity::Trailing,
        },
        DomId::ROOT_ID,
        NodeId::new(TWO),
    ));

    lw.update_a11y_tree();
    let update = lw
        .a11y_manager
        .take_pending()
        .expect("the tree update is published");
    // An a11y id is `(dom << 32) | (index + 1)`; the host is in the root dom.
    let host_id = accesskit::NodeId(((DomId::ROOT_ID.inner as u64) << 32) | (HOST as u64 + 1));
    let host = update
        .nodes
        .iter()
        .find(|(id, _)| *id == host_id)
        .map(|(_, node)| node)
        .expect("the host is in the tree");

    assert_eq!(host.value(), Some("one\ntwo"));
    let selection = host
        .text_selection()
        .expect("the host carries the caret");
    assert_eq!(selection.anchor.character_index, 5);
    assert_eq!(selection.focus.character_index, 5);
}

/// The whole text of the host is written: of three paragraphs `one`, `two` and `three` (nodes 2, 4 and 6).
#[cfg(feature = "a11y")]
fn write_by_a11y(lw: &mut LayoutWindow, n: usize, text: &str) {
    let _ = lw.process_accessibility_action(
        DomId::ROOT_ID,
        NodeId::new(n),
        AccessibilityAction::SetValue(text.into()),
        Instant::from(std::time::Instant::now()),
    );
}

#[cfg(feature = "a11y")]
fn words(dom: &Dom) -> String {
    let own = match dom.root.get_node_type() {
        azul_core::dom::NodeType::Text(text) => text.as_str().to_string(),
        _ => String::new(),
    };
    dom.children.as_ref().iter().fold(own, |all, child| all + &words(child))
}

/// What the app is asked for: the children of the host that go, and what stands in their place.
#[cfg(feature = "a11y")]
fn asked_for(lw: &LayoutWindow) -> Option<(u32, u32, Vec<Dom>)> {
    use azul_layout::managers::changeset::DocumentOperation;

    match &lw.get_pending_document_edit()?.operation {
        DocumentOperation::ReplaceChildren(r) => {
            assert_eq!(r.parent, dnid(HOST));
            Some((r.start, r.end, r.content.children.as_ref().to_vec()))
        }
        other => panic!("expected ReplaceChildren, got {other:?}"),
    }
}

#[cfg(feature = "a11y")]
fn three_paragraphs() -> LayoutWindow {
    window_of(host_of(vec![para("one"), para("two"), para("three")]))
}

/// A text that differs in one paragraph is written into that one: the others are not touched, and no paragraph is
/// taken apart.
#[cfg(feature = "a11y")]
#[test]
fn a_whole_text_that_differs_in_one_paragraph_is_written_there() {
    let mut lw = three_paragraphs();
    write_by_a11y(&mut lw, HOST, "one\n2\nthree");
    assert_eq!(lw.scope_text(dnid(HOST)).text(), "one\n2\nthree");
    assert!(lw.get_pending_document_edit().is_none(), "the edit is one of text");
    assert_eq!(lw.take_text_edit_notifications().len(), 1, "the app hears of it");
}

/// (It went in at the caret, in the middle of the old text.)
#[cfg(feature = "a11y")]
#[test]
fn a_whole_text_of_other_paragraphs_takes_the_place_of_those_that_changed() {
    let mut lw = three_paragraphs();
    write_by_a11y(&mut lw, HOST, "one\nzwei\ndrei\nvier");
    let (start, end, blocks) = asked_for(&lw).expect("the app is asked for the edit");
    assert_eq!((start, end), (1, 3), "the first paragraph stays");
    assert_eq!(blocks.iter().map(words).collect::<Vec<_>>(), ["zwei", "drei", "vier"]);
    assert!(blocks.iter().all(|block| block.root.has_class("p")), "one more is like the last of them");
}

#[cfg(feature = "a11y")]
#[test]
fn an_empty_text_leaves_one_empty_paragraph() {
    let mut lw = three_paragraphs();
    write_by_a11y(&mut lw, HOST, "");
    let (start, end, blocks) = asked_for(&lw).expect("the app is asked for the edit");
    assert_eq!((start, end), (0, 3));
    assert_eq!(blocks.iter().map(words).collect::<Vec<_>>(), [""]);
}

/// After a heading comes a paragraph, and an id stays the name of one block.
#[cfg(feature = "a11y")]
#[test]
fn one_more_line_after_a_heading_is_a_paragraph() {
    let text = |s: &str| Dom::create_text_do_not_use_without_block_level_wrapper(s);
    let named: azul_core::dom::IdOrClassVec =
        vec![IdOrClass::Id("title".into()), IdOrClass::Class("p".into())].into();
    let title = Dom::create_h1().with_ids_and_classes(named).with_child(text("Title"));
    let mut lw = window_of(host_of(vec![para("one"), title]));
    write_by_a11y(&mut lw, HOST, "one\nTitle\nbody");
    let (start, end, blocks) = asked_for(&lw).expect("the app is asked for the edit");
    assert_eq!((start, end), (1, 2));
    assert_eq!(blocks.iter().map(words).collect::<Vec<_>>(), ["Title", "body"]);
    assert!(blocks[0].root.has_id("title") && matches!(blocks[0].root.get_node_type(), azul_core::dom::NodeType::H1));
    assert!(!blocks[1].root.has_id("title") && matches!(blocks[1].root.get_node_type(), azul_core::dom::NodeType::P));
}

/// The value of an inline host is its own part of the paragraph it stands in. (The whole paragraph was written over.)
#[cfg(feature = "a11y")]
#[test]
fn the_text_of_an_inline_host_leaves_the_rest_of_its_paragraph() {
    let text = |s: &str| Dom::create_text_do_not_use_without_block_level_wrapper(s);
    // body (0) > p (1) > ["Name: " (2), span (3) > "Bob" (4)]
    let host = Dom::create_span().with_contenteditable(true).with_child(text("Bob"));
    let mut lw = window_of(para("Name: ").with_child(host));
    write_by_a11y(&mut lw, 3, "Eve");
    assert_eq!(lw.scope_text(dnid(1)).text(), "Name: Eve");
    assert_eq!(lw.scope_text(dnid(3)).text(), "Eve", "the value of the host");
}

/// Typing `by` after `Bob` in `<p>Name: <span contenteditable>Bob</span></p>` gives `Name: Bobby`. The caret is a position
/// in the text of the whole paragraph.
#[test]
fn a_letter_typed_into_an_inline_host_lands_in_it() {
    let text = |s: &str| Dom::create_text_do_not_use_without_block_level_wrapper(s);
    let host = Dom::create_span().with_contenteditable(true).with_child(text("Bob"));
    let mut lw = window_of(para("Name: ").with_child(host));
    let place = lw.scope_text(dnid(3));
    let (block, caret) = place.caret_at(place.flat_byte_at_char(3)).expect("a caret behind the name");
    lw.focus_manager.set_focused_node(Some(dnid(3)));
    lw.open_session(block, azul_core::selection::SelectionRange { start: caret, end: caret });
    let _ = lw.record_text_input("by");
    let _ = lw.apply_text_changeset();
    assert_eq!(lw.scope_text(dnid(1)).text(), "Name: Bobby");
}

/// Who writes in another text goes on there, also when the app applied the edit.
#[cfg(feature = "a11y")]
#[test]
fn the_caret_stays_with_who_writes_elsewhere() {
    // body (0) > div (1) > [host (2) > [p (3) > "one" (4), p (5) > "two" (6)], field (7) > "mine" (8)]
    let field = para("mine").with_contenteditable(true);
    let mut lw = window_of(Dom::create_div().with_child(host_of(vec![para("one"), para("two")])).with_child(field));
    let start = azul_core::selection::TextCursor {
        cluster_id: azul_core::selection::GraphemeClusterId { source_run: 0, start_byte_in_run: 0 },
        affinity: azul_core::selection::CursorAffinity::Leading,
    };
    assert!(lw.start_editing_at(start, DomId::ROOT_ID, NodeId::new(7)));
    let mine = lw.text_edit_manager.get_editing_block();

    write_by_a11y(&mut lw, 2, "eins\nzwei");
    let edit = lw.get_pending_document_edit().map(|edit| edit.id).expect("the app is asked for the edit");
    assert_eq!(lw.text_edit_manager.get_editing_block(), mine);
    assert!(lw.mark_document_edit_applied(edit));
    let page = lw.layout_results[&DomId::ROOT_ID].styled_dom.clone();
    let window_state = lw.current_window_state.clone();
    lw.layout_and_generate_display_list(
        page,
        &window_state,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the next page lays out");
    assert_eq!(lw.text_edit_manager.get_editing_block(), mine);
}
