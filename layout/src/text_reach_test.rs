//! A letter lays the page out only when it can move a box, and a line that wraps moves the ones below it. Every
//! window here checks itself (`AZ_PATCH_VERIFY`): an edit that asked for no layout is held against one.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, IdOrClass, NodeId},
    geom::{LogicalRect, LogicalSize},
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use rust_fontconfig::FcFontCache;

use crate::{callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState};

fn state() -> FullWindowState {
    let mut state = FullWindowState::default();
    state.size.dimensions = LogicalSize::new(800.0, 600.0);
    state
}

fn boxed(class: &str, children: Vec<Dom>) -> Dom {
    let ids: azul_core::dom::IdOrClassVec = vec![IdOrClass::Class(class.to_string().into())].into();
    let mut dom = Dom::create_div().with_ids_and_classes(ids);
    for child in children {
        dom.add_child(child);
    }
    dom
}

fn text(content: &str) -> Dom {
    Dom::create_text_do_not_use_without_block_level_wrapper(content)
}

/// `.around > .edit` (the editing host) `> .line, .next`, and `.beside` next to the host. `words`: the first line.
fn styled(css: &str, words: &str) -> StyledDom {
    let host = boxed("edit", vec![boxed("line", vec![text(words)]), boxed("next", vec![text("below")])])
        .with_contenteditable(true);
    let mut dom = Dom::create_body().with_child(boxed("around", vec![host, boxed("beside", vec![text("beside")])]));
    let css = format!("* {{ margin: 0; padding: 0; }} body {{ font-size: 14px; width: 800px; }} {css}");
    let (css, _) = azul_css::parser2::new_from_str(&css);
    StyledDom::create(&mut dom, css)
}

fn page(css: &str) -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a window");
    lw.settings.window.patch_verify = true;
    lw.current_window_state = state();
    // A caret that glides is at another place in every list.
    lw.set_system_animations(false);
    lay_out(&mut lw, styled(css, "some words"));
    lw
}

fn lay_out(lw: &mut LayoutWindow, page: StyledDom) {
    lw.layout_and_generate_display_list(
        page,
        &state(),
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut Some(Vec::new()),
    )
    .expect("a layout pass");
}

fn node(lw: &LayoutWindow, class: &str) -> DomNodeId {
    let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
    let has = |n: &NodeId| nodes[*n].get_ids_and_classes().iter().any(|c| c.as_class() == Some(class));
    let id = (0..nodes.len()).map(NodeId::new).find(has).expect("the node");
    DomNodeId { dom: DomId::ROOT_ID, node: NodeHierarchyItemId::from_crate_internal(Some(id)) }
}

fn rect(lw: &LayoutWindow, class: &str) -> LogicalRect {
    lw.get_node_layout_rect(node(lw, class)).expect("laid out")
}

/// The engine's own text field in the form of AzWidgets: a caption over it, columns side by side that go one under
/// the other where there is no room, a card around them.
fn form(columns: &str) -> LayoutWindow {
    let field = |text: &str| {
        let input = crate::widgets::text_input::TextInput::create().with_text(text.to_string().into()).dom();
        boxed("captioned", vec![boxed("caption", vec![self::text("Full name")]), input])
    };
    let mut dom = Dom::create_body().with_child(boxed(
        "card",
        vec![boxed("columns", vec![boxed("column", vec![field("some words")]), boxed("column", vec![field("others")])])],
    ));
    let css = format!(
        "* {{ margin: 0; padding: 0; }} body {{ font-size: 14px; width: 800px; }} \
         .card, .captioned {{ display: flex; flex-direction: column; padding: 18px; }} .columns {{ {columns} }} \
         .column {{ display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 1; flex-basis: 260px; min-width: 0px; }}"
    );
    let (css, _) = azul_css::parser2::new_from_str(&css);
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a window");
    lw.settings.window.patch_verify = true;
    lw.current_window_state = state();
    lw.set_system_animations(false);
    lay_out(&mut lw, StyledDom::create(&mut dom, css));
    lw
}

/// Fifty letters in the first field of the form, far more than it is wide: not one lays the page out. (The first ones
/// may: the line becomes one that scrolls.)
#[test]
fn a_letter_in_the_engines_own_field_lays_nothing_out() {
    use crate::widgets::text_input::{TEXT_INPUT_CONTAINER_CLASS, TEXT_INPUT_LABEL_CLASS};
    for columns in [
        "display: flex; flex-direction: row; flex-wrap: wrap; gap: 32px;",
        "display: flex; flex-direction: row; gap: 32px;",
        "display: flex; flex-direction: column;",
        "",
    ] {
        let mut lw = form(columns);
        let host = node(&lw, TEXT_INPUT_CONTAINER_CLASS);
        let line = node(&lw, TEXT_INPUT_LABEL_CLASS).node.into_crate_internal().expect("a node");
        lw.focus_manager.set_focused_node(Some(host));
        let end = azul_core::selection::TextCursor {
            cluster_id: azul_core::selection::GraphemeClusterId { source_run: 0, start_byte_in_run: 9 },
            affinity: azul_core::selection::CursorAffinity::Trailing,
        };
        assert!(lw.start_editing_at(end, DomId::ROOT_ID, line), "premise: a caret in the field");
        let laid_out: Vec<usize> = (0..100).filter(|i| types(&mut lw, ["a", "W", " "][i % 3])).collect();
        assert!(laid_out.len() <= 1, "{columns:?}: the letters {laid_out:?} lay the page out");
    }
}

/// Types `content` at the end of the first line, as a shell does; answers whether the page is laid out for it, and
/// lays it out then.
fn types(lw: &mut LayoutWindow, content: &str) -> bool {
    let asked = types_only(lw, content);
    if asked {
        let page = lw.layout_results.remove(&DomId::ROOT_ID).map(|shown| shown.styled_dom).expect("a page");
        lay_out(lw, page);
    }
    asked
}

/// [`types`] without the layout that may be asked for.
fn types_only(lw: &mut LayoutWindow, content: &str) -> bool {
    if lw.text_edit_manager.multi_cursor.is_none() {
        let host = node(lw, "edit");
        lw.focus_manager.set_focused_node(Some(host));
        let line = node(lw, "line").node.into_crate_internal().expect("a node");
        let end = azul_core::selection::TextCursor {
            cluster_id: azul_core::selection::GraphemeClusterId { source_run: 0, start_byte_in_run: 9 },
            affinity: azul_core::selection::CursorAffinity::Trailing,
        };
        assert!(lw.start_editing_at(end, DomId::ROOT_ID, line), "premise: a caret at the end of the line");
    }
    assert!(!lw.process_text_input(content).is_empty(), "premise: the text goes to the field");
    let landed = lw.apply_pending_text_and_reveal();
    assert!(landed.landed(), "premise: {content:?} is typed");
    landed.needs_relayout
}

/// Takes the letter before the caret away, and says whether the page has to be laid out for it (and lays it out then).
fn deletes(lw: &mut LayoutWindow) -> bool {
    let back = azul_core::events::SelectionOp::new(
        azul_core::events::SelectionDirection::Backward,
        azul_core::events::SelectionStep::Character,
        azul_core::events::SelectionMode::Delete,
    );
    let host = node(lw, "edit");
    assert!(lw.apply_selection_op(host, &back), "premise: a letter goes");
    let asked = lw.content_overlay.any_text_needs_ancestor_relayout();
    if asked {
        let page = lw.layout_results.remove(&DomId::ROOT_ID).map(|shown| shown.styled_dom).expect("a page");
        lay_out(lw, page);
    }
    asked
}

/// The pages of the programs: nothing is laid out while the line has room.
#[test]
fn a_letter_in_a_line_with_room_lays_nothing_out() {
    for (name, css) in [
        ("a field with a width", ".edit { width: 300px; }"),
        ("as wide as the page", ""),
        ("in a column", ".around { display: flex; flex-direction: column; }"),
        (
            "a page beside a bar",
            ".around { display: flex; flex-direction: row; } .edit { flex-grow: 1; min-width: 0px; } \
             .beside { width: 200px; flex-shrink: 0; }",
        ),
        (
            "with a basis of its own",
            ".around { display: flex; flex-direction: row; } .edit { flex-basis: 0px; flex-grow: 1; min-width: 0px; } \
             .beside { flex-basis: 0px; flex-grow: 1; min-width: 0px; }",
        ),
        ("a line that scrolls", ".edit { width: 120px; } .line { overflow-x: auto; white-space: pre; }"),
        // (Too long already, and in a flex box: the field has the width it says.)
        (
            "a long line in a field in a row",
            ".around { display: flex; flex-direction: row; } .edit { width: 40px; } .line { overflow-x: hidden; white-space: pre; }",
        ),
        (
            "a long line in a field in a column",
            ".around { display: flex; flex-direction: column; } .edit { width: 40px; } .line { overflow-x: hidden; white-space: pre; }",
        ),
    ] {
        let mut lw = page(css);
        for letter in ["a", "b", " ", "c"] {
            assert!(!types(&mut lw, letter), "{name}: {letter:?} lays the page out");
        }
    }
}

/// A box that takes its width from the text, and what stands beside it, move with every letter.
#[test]
fn a_letter_in_a_box_as_wide_as_its_text_lays_the_page_out() {
    for (name, css) in [
        ("beside", ".around { display: flex; flex-direction: row; }"),
        ("centred in a column", ".around { display: flex; flex-direction: column; align-items: center; }"),
        ("on a line", ".edit { display: inline-block; }"),
        ("in a row that wraps, as wide as its text", ".around { display: flex; flex-direction: row; flex-wrap: wrap; }"),
        ("floating", ".edit { float: left; white-space: nowrap; }"),
        ("max-content", ".edit { width: max-content; }"),
    ] {
        let mut lw = page(css);
        let before = rect(&lw, "edit").size.width;
        for _ in 0..3 {
            assert!(types(&mut lw, "wide "), "{name}");
        }
        assert!(rect(&lw, "edit").size.width > before + 5.0, "{name}: the box is wider");
    }
}

/// A line that wraps makes its paragraph taller, and the next one stands below it. (It stood where it was, and the
/// second line was written over it.)
#[test]
fn a_line_that_wraps_moves_the_paragraph_below() {
    let mut lw = page(".edit { width: 150px; }");
    let (line, next) = (rect(&lw, "line"), rect(&lw, "next"));
    let mut laid_out = 0;
    for _ in 0..12 {
        laid_out += usize::from(types(&mut lw, "word "));
    }
    let (tall, moved) = (rect(&lw, "line"), rect(&lw, "next"));
    assert!(tall.size.height > line.size.height * 2.5, "several lines: {tall:?}");
    assert!((moved.origin.y - (tall.origin.y + tall.size.height)).abs() < 1.0, "right below: {tall:?}, {moved:?}, was {next:?}");
    assert!((2..12).contains(&laid_out), "once for each new line, not for each word: {laid_out}");
}

/// A page laid out with typed text goes back to its own text when the app keeps it: the DOM did not change, and
/// says so, but the boxes were laid out with another text.
#[test]
fn a_text_the_app_does_not_take_leaves_no_trace() {
    let mut lw = page(".edit { width: 150px; }");
    let (line, next) = (rect(&lw, "line"), rect(&lw, "next"));
    for _ in 0..12 {
        let _ = types(&mut lw, "word ");
    }
    assert!(rect(&lw, "next").origin.y > next.origin.y + 10.0, "premise: the typed lines moved it");
    let edited: Vec<NodeId> = lw.content_overlay.iter_text().map(|((_, node), _)| *node).collect();
    for node in edited {
        drop(lw.content_overlay.remove_text(DomId::ROOT_ID, node));
    }
    let shown = lw.layout_results.remove(&DomId::ROOT_ID).map(|shown| shown.styled_dom).expect("a page");
    lw.layout_cache.dom_diff_clean = Some(vec![true; shown.node_data.as_ref().len()]);
    lay_out(&mut lw, shown);
    assert_eq!((rect(&lw, "line"), rect(&lw, "next")), (line, next));
}

/// The app answers the typing with a text of its own: the page is laid out with that one, not with the typed one the
/// answer retires.
#[test]
fn the_text_the_app_sets_is_the_one_that_is_laid_out() {
    const CSS: &str = ".edit { width: 150px; }";
    let mut lw = page(CSS);
    let (line, next) = (rect(&lw, "line"), rect(&lw, "next"));
    for _ in 0..12 {
        let _ = types(&mut lw, "word ");
    }
    assert!(rect(&lw, "next").origin.y > next.origin.y + 10.0, "premise: the typed lines moved it");
    lw.layout_new_generation(
        styled(CSS, "bye"),
        &state(),
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("a layout pass");
    assert_eq!(lw.content_overlay.text_len(), 0, "premise: the answer retires the typed text");
    assert_eq!((rect(&lw, "line"), rect(&lw, "next")), (line, next), "one line again");
}

/// The layout an edit asked for is owed until a pass has run, whatever is typed in between.
#[test]
fn a_layout_that_is_owed_is_not_forgotten() {
    let mut lw = page(".edit { width: 150px; }");
    let mut asked = false;
    for _ in 0..12 {
        asked = types_only(&mut lw, "word ");
        if asked {
            break;
        }
    }
    assert!(asked, "premise: the line wrapped");
    assert!(types_only(&mut lw, "a"), "the next letter wraps nothing, and the page still has its old height");
    let shown = lw.layout_results.remove(&DomId::ROOT_ID).map(|shown| shown.styled_dom).expect("a page");
    lay_out(&mut lw, shown);
    assert!(!types_only(&mut lw, "b"), "laid out: nothing is owed");
}

/// A cell says its width and its column is as wide as the longest word in it all the same; and a box inside a
/// paragraph that is on no line stands where the lines end.
#[test]
fn what_a_table_or_a_placed_box_makes_of_a_text_is_laid_out() {
    let mut lw = page(".around { display: table; } .edit { display: table-cell; width: 100px; white-space: nowrap; }");
    assert!(types(&mut lw, "w"), "a cell");

    let host = boxed("edit", vec![boxed("line", vec![text("some words"), boxed("mark", vec![text("!")])]), boxed("next", vec![])])
        .with_contenteditable(true);
    let (css, _) = azul_css::parser2::new_from_str(".edit { width: 300px; } .mark { position: absolute; }");
    let mut lw = page("");
    let _ = lw.layout_results.remove(&DomId::ROOT_ID);
    lay_out(&mut lw, StyledDom::create(&mut Dom::create_body().with_child(host), css));
    assert!(types(&mut lw, "w"), "a placed box in the paragraph");
}

/// A line whose text is deleted is still a line: the caret stands on it, and what is below stays below. So it is with
/// a line of spaces.
#[test]
fn an_emptied_line_keeps_its_place() {
    let mut lw = page(".edit { width: 300px; }");
    let (line, next) = (rect(&lw, "line"), rect(&lw, "next"));
    assert!(!types(&mut lw, "x"), "premise: one line");
    let host = node(&lw, "edit");
    let back = azul_core::events::SelectionOp::new(
        azul_core::events::SelectionDirection::Backward,
        azul_core::events::SelectionStep::Character,
        azul_core::events::SelectionMode::Delete,
    );
    for _ in 0.."some wordsx".len() {
        assert!(lw.apply_selection_op(host, &back), "premise: a letter goes");
    }
    for typed in ["", " "] {
        if !typed.is_empty() {
            let _ = types_only(&mut lw, typed);
        }
        let shown = lw.layout_results.remove(&DomId::ROOT_ID).map(|shown| shown.styled_dom).expect("a page");
        lay_out(&mut lw, shown);
        let (empty, below) = (rect(&lw, "line"), rect(&lw, "next"));
        assert!((empty.size.height - line.size.height).abs() < 2.0, "{typed:?}: one line high: {empty:?}, was {line:?}");
        assert!((below.origin.y - next.origin.y).abs() < 2.0, "{typed:?}: {below:?}, was {next:?}");
    }
}

/// In a row without room a box gives way as far as its text lets it: with a shorter text it gives way further, though
/// it had the width it says before.
#[test]
fn a_deletion_in_a_box_that_has_to_give_way_lays_the_page_out() {
    let mut lw = page(
        ".around { display: flex; flex-direction: row; width: 160px; } .edit { width: 100px; white-space: nowrap; } \
         .beside { width: 150px; white-space: nowrap; }",
    );
    for _ in 0..3 {
        let _ = types(&mut lw, "wwww");
    }
    // (The window holds every deletion that asks for no layout against one.)
    let laid_out = (0..18).filter(|_| deletes(&mut lw)).count();
    assert!(laid_out > 0, "the box became narrower with its text");
}

/// The app takes a letter and answers with the page it had: nothing in its page says that anything changed, and the
/// letter goes from the screen all the same.
#[test]
fn a_letter_the_app_refuses_goes_from_the_screen() {
    const CSS: &str = ".edit { width: 300px; }";
    let glyphs = |lw: &LayoutWindow| -> usize {
        let list = &lw.layout_results[&DomId::ROOT_ID].display_list;
        list.items
            .iter()
            .map(|item| match item {
                crate::solver3::display_list::DisplayListItem::Text { glyphs, .. } => glyphs.len(),
                _ => 0,
            })
            .sum()
    };
    let mut lw = page(CSS);
    let own = glyphs(&lw);
    assert!(!types(&mut lw, "x"), "premise: no layout");
    assert_eq!(glyphs(&lw), own + 1, "premise: the letter is shown");
    lw.mark_text_revision_synced(u64::MAX);
    lw.layout_new_generation(
        styled(CSS, "some words"),
        &state(),
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("a layout pass");
    assert_eq!(lw.content_overlay.text_len(), 0, "premise: the answer retires it");
    assert_eq!(glyphs(&lw), own);
}

/// A typed letter is not in the DOM, so the page counts as the one the last pass laid out; a text the app writes into it
/// is, also over a typed one.
#[test]
fn a_typed_letter_does_not_write_the_page_and_a_text_of_the_app_does() {
    let mut lw = page(".edit { width: 300px; }");
    assert!(!lw.dom_written_since_its_pass(DomId::ROOT_ID), "premise: just laid out");
    assert!(!types(&mut lw, "x"), "premise: no layout");
    assert!(!lw.dom_written_since_its_pass(DomId::ROOT_ID), "a typed letter");
    let line = node(&lw, "line").node.into_crate_internal().expect("a node");
    assert!(lw.set_node_text(DomId::ROOT_ID, NodeId::new(line.index() + 1), &"of the app".into()), "premise: another text");
    assert!(lw.dom_written_since_its_pass(DomId::ROOT_ID), "a text of the app");
}

/// Pages where the text inside an item is only a part of what gives it its width: beside a neighbour in a row inside it,
/// or with a basis in a unit of the window. The window holds every letter that asks for no layout against one.
#[test]
fn a_no_is_right_where_the_text_is_not_all_there_is() {
    let pages = [
        (
            "a row that wraps and grows",
            ".outer { display: flex; flex-direction: row; } \
             .form { display: flex; flex-direction: row; flex-wrap: wrap; flex-grow: 1; } \
             .edit { flex-grow: 1; flex-shrink: 1; flex-basis: 100px; min-width: 0px; white-space: nowrap; } \
             .beside { width: 200px; } .side { width: 300px; }",
        ),
        (
            "a row that grows",
            ".outer { display: flex; flex-direction: row; } .form { display: flex; flex-direction: row; flex-grow: 1; } \
             .edit { flex-grow: 1; flex-shrink: 1; flex-basis: 100px; min-width: 0px; white-space: nowrap; } \
             .beside { width: 200px; } .side { width: 300px; }",
        ),
        (
            "a row with a width",
            ".outer { display: flex; flex-direction: row; } .form { display: flex; flex-direction: row; width: 500px; } \
             .edit { flex-grow: 1; white-space: nowrap; } .beside { width: 300px; } .side { width: 700px; }",
        ),
        (
            "a basis of the window",
            ".form { display: flex; flex-direction: row; flex-wrap: wrap; } \
             .edit { flex-basis: 20vw; min-width: 0px; white-space: nowrap; } .beside { width: 300px; }",
        ),
        (
            "padding on the item that grows",
            ".outer { display: block; } .form { display: flex; flex-direction: row; width: 650px; } \
             .edit { flex-grow: 1; padding: 0px 50px; } .beside { width: 300px; }",
        ),
        (
            "half of the room",
            ".outer { display: block; } .form { display: flex; flex-direction: row; width: 650px; } \
             .edit { flex-grow: 0.5; } .beside { width: 100px; }",
        ),
        (
            "half of what is missing",
            ".outer { display: block; } .form { display: flex; flex-direction: row; width: 300px; } \
             .edit { flex-grow: 1; flex-shrink: 0.5; min-width: 0px; white-space: nowrap; } \
             .beside { width: 200px; flex-shrink: 0; }",
        ),
        (
            "an indent",
            ".outer { display: block; } .form { display: flex; flex-direction: row; width: 400px; } \
             .edit { flex-grow: 1; flex-shrink: 1; flex-basis: 0px; white-space: nowrap; text-indent: 40px; } \
             .beside { flex-grow: 1; flex-shrink: 1; flex-basis: 0px; }",
        ),
        (
            "edges between two pixels",
            ".outer { display: block; } .form { display: flex; flex-direction: row; width: 400px; } \
             .edit { display: flex; flex-direction: column; flex-grow: 1; flex-shrink: 1; flex-basis: 0px; \
             padding: 0px 4.04px; white-space: nowrap; } \
             .beside { flex-grow: 1; flex-shrink: 1; flex-basis: 0px; }",
        ),
        (
            "a basis in the place of a width",
            ".outer { display: flex; flex-direction: row; } .form { display: flex; flex-direction: row; } \
             .edit { display: flex; flex-direction: column; width: 300px; flex-basis: 100px; flex-grow: 1; min-width: 0px; \
             white-space: nowrap; } \
             .beside { width: 50px; } .side { width: 100px; }",
        ),
        ("a page as wide as its content", "body { width: max-content; } .edit { white-space: nowrap; }"),
    ];
    let types_and_deletes = |css: &str| {
        let host = boxed("edit", vec![boxed("line", vec![text("some words")]), boxed("next", vec![text("below")])])
            .with_contenteditable(true);
        let form = boxed("form", vec![host, boxed("beside", vec![text("beside")])]);
        let mut dom = Dom::create_body().with_child(boxed("outer", vec![form, boxed("side", vec![text("at the side")])]));
        let css = format!("* {{ margin: 0; padding: 0; }} body {{ font-size: 14px; width: 800px; }} {css}");
        let (css, _) = azul_css::parser2::new_from_str(&css);
        let mut lw = page("");
        let _ = lw.layout_results.remove(&DomId::ROOT_ID);
        lw.layout_cache.reset_incremental();
        lay_out(&mut lw, StyledDom::create(&mut dom, css));
        for letter in 0..90 {
            let _ = types(&mut lw, ["w", "a", " "][letter % 3]);
        }
        for _ in 0..40 {
            let _ = deletes(&mut lw);
        }
        assert!(rect(&lw, "form").size.width > 0.0, "premise: the page is laid out");
    };
    // (Every page is tried, so one run names all that are wrong.)
    let is_wrong = |css: &str| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| types_and_deletes(css))).is_err();
    let wrong: Vec<&str> = pages.into_iter().filter(|(_, css)| is_wrong(css)).map(|(name, _)| name).collect();
    assert!(wrong.is_empty(), "a letter asked for no layout and a layout moves a box: {wrong:?}");
}

/// The page of the text apps (AzNotes, AzWriter): the engine's rich text on a paper as wide as the canvas, or as wide as
/// it may be and centred there, beside a sidebar. The boxes are those of azlin-appkit's canvas.
#[test]
fn a_letter_on_the_paper_of_a_text_app_lays_nothing_out() {
    use crate::widgets::{
        rich_text::doc::{RichBlock, RichTextDoc},
        rich_text_editor::{RichTextEditor, RichTextEditorState},
    };
    for paper in [
        "display: flex; flex-direction: column; position: relative; flex-grow: 1; flex-shrink: 0; box-sizing: border-box; \
         width: 100%; padding: 6px 6px 40px;",
        "display: flex; flex-direction: column; position: relative; flex-grow: 1; flex-shrink: 0; box-sizing: border-box; \
         width: 100%; max-width: 400px; padding: 6px 6px 40px;",
        "display: block; position: relative; flex-shrink: 0; box-sizing: border-box; width: 420px; padding: 30px;",
    ] {
        let words = |text: &str| RichBlock::paragraph(text);
        let doc = RichTextDoc::from_blocks(vec![words("a first one"), words("some words"), words("a last one")]);
        let host = RichTextEditor::create(RichTextEditorState::create(doc)).content_dom();
        let mut dom = Dom::create_body().with_child(boxed(
            "window",
            vec![
                boxed("side", vec![text("a sidebar")]),
                boxed("pane", vec![boxed("canvas", vec![boxed("paper", vec![host])])]),
            ],
        ));
        let css = format!(
            "* {{ margin: 0; }} body {{ font-size: 14px; width: 800px; height: 600px; }} \
             .window {{ display: flex; flex-direction: row; height: 600px; }} .side {{ width: 200px; flex-shrink: 0; }} \
             .pane {{ display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px; }} \
             .canvas {{ display: flex; flex-direction: column; align-items: center; flex-grow: 1; flex-shrink: 1; \
             min-height: 0px; min-width: 0px; overflow-y: auto; overflow-x: hidden; }} .paper {{ {paper} }}"
        );
        let (css, _) = azul_css::parser2::new_from_str(&css);
        let mut lw = page("");
        let _ = lw.layout_results.remove(&DomId::ROOT_ID);
        lw.layout_cache.reset_incremental();
        lay_out(&mut lw, StyledDom::create(&mut dom, css));
        let host = node(&lw, crate::widgets::rich_text_editor::RICH_TEXT_HOST_CLASS);
        let lines: Vec<NodeId> = {
            let nodes = lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data.as_container();
            let is_line = |n: &NodeId| matches!(nodes[*n].get_node_type(), azul_core::dom::NodeType::P);
            (0..nodes.len()).map(NodeId::new).filter(is_line).collect()
        };
        lw.focus_manager.set_focused_node(Some(host));
        let end = azul_core::selection::TextCursor {
            cluster_id: azul_core::selection::GraphemeClusterId { source_run: 0, start_byte_in_run: 9 },
            affinity: azul_core::selection::CursorAffinity::Trailing,
        };
        assert!(lw.start_editing_at(end, DomId::ROOT_ID, lines[1]), "premise: a caret in the second paragraph");
        let laid_out = (0..120).filter(|i| types(&mut lw, ["a", "W", "i", " "][i % 4])).count();
        assert!((1..=6).contains(&laid_out), "{paper:?}: {laid_out} layouts for 120 letters, one for each new line");
    }
}
