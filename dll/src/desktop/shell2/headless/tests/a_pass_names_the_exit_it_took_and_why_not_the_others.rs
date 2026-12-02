//! A layout pass names the exit it took, and why it did not take the cheaper ones (E78, 2026-11-28).
//!
//! A rebuild the app asked for after it changed one node cost 0.3 to 0.9 s on the phone's emulator, and the timeline said
//! how long each phase took and nothing of which of the engine's ways out the pass had taken, nor why the cheaper ones were
//! turned down. `regenerate_layout` now ends its `layout_phases` line with a `layout_exit` line: `exit texts (1 nodes) |
//! refused skip: 122 nodes, they differ in a window of 1 nodes at #25 (...)`. These tests pin its words for the ways out of
//! the pass, on the fixture of the diff-first tests (a page of rows of three nodes each).

use super::{a_layout_pass_names_who_asked_for_it::timed_window_with, *};
use crate::desktop::startup_timeline::StartupTimeline;
use azul_layout::window::DiffFirstStep;

/// The last `layout_exit` line of the timeline: the exit of the last pass and the exits it refused.
pub(super) fn last_exit(timeline: &StartupTimeline) -> String {
    timeline
        .marks()
        .into_iter()
        .filter(|mark| mark.name == "layout_exit")
        .last()
        .map(|mark| mark.detail)
        .expect("the pass said which exit it took")
}

/// A timed window of a page of `rows` rows (`2 + 3 * rows` nodes), laid out and settled, and the app's state.
pub(super) fn rows_window(rows: usize) -> (HeadlessWindow, Arc<StartupTimeline>, Arc<RefCell<RefAny>>) {
    let state = df_state_with(rows, false);
    let (mut window, timeline) = timed_window_with(df_layout, Arc::clone(&state));
    window.regenerate_layout().expect("the first layout");
    window.regenerate_layout().expect("settle");
    let _ = window.common.take_regeneration();
    (window, timeline, state)
}

/// An identical rebuild leaves by the kept layout and refuses nothing: no exit was tried before it.
///
/// Mutation: no `took` at the exit: the pass says nothing (`expect` fails), or the line names another exit.
#[test]
fn an_identical_rebuild_leaves_by_the_skip_and_refuses_nothing() {
    let (mut window, timeline, _state) = rows_window(40);

    df_rebuild(&mut window, &DiffFirstStep::ALL);

    let line = last_exit(&timeline);
    assert!(line.starts_with("exit skip (an identical build"), "{line}");
    assert!(!line.contains("refused"), "{line}");
}

/// One text of 122 nodes: the exit `texts`, one node, and the skip refused with the window the difference lies in.
#[test]
fn a_changed_text_leaves_by_the_texts_and_says_where_the_builds_differ() {
    let (mut window, timeline, state) = rows_window(40);
    // Row 7's text: body 0, list 1, then three nodes a row (div, span, text): 2 + 3 * 7 + 2.
    df_change(&state, |page| page.rows[7].text = "changed".to_string());

    df_rebuild(&mut window, &DiffFirstStep::ALL);

    let line = last_exit(&timeline);
    assert!(
        line.starts_with(
            "exit texts (1 nodes) | refused skip: 122 nodes, they differ in a window of 1 nodes at #25 "
        ),
        "{line}"
    );
    assert!(line.contains("the tree keeps its shape"), "{line}");
    assert!(!line.contains("refused texts"), "the exit that was taken is not refused: {line}");
}

/// A class of one row: the exit `nodes`, the skip and the texts refused, each for its reason.
#[test]
fn a_changed_class_leaves_by_the_nodes_and_refuses_the_two_cheaper_exits() {
    let (mut window, timeline, state) = rows_window(40);
    // Row 7 wears `df-k3`; the sheet has no sibling rule, so the rows after it are not reached.
    df_change(&state, |page| page.rows[7].kind = 0);

    df_rebuild(&mut window, &DiffFirstStep::ALL);

    let line = last_exit(&timeline);
    assert!(line.starts_with("exit nodes (1 nodes changed where they stand, "), "{line}");
    assert!(line.contains(" | refused skip: "), "{line}");
    assert!(line.contains(" | refused texts: more than texts changed"), "{line}");
    assert!(!line.contains("refused nodes"), "the exit that was taken is not refused: {line}");
}

/// A row that comes in the middle: the tree changed its shape, so the skip, the texts and the nodes are refused with the
/// counts of the two builds, and the pass is reconciled before it is styled (the exit `tree`).
#[test]
fn a_row_that_came_leaves_by_the_tree_and_the_three_cheaper_exits_say_why_not() {
    let (mut window, timeline, state) = rows_window(40);
    df_change(&state, |page| {
        page.rows.insert(
            10,
            DfRow {
                text: "came".to_string(),
                kind: 1,
                place: 0,
                id: 0,
                extra: 0,
            },
        );
    });

    df_rebuild(&mut window, &DiffFirstStep::ALL);

    let line = last_exit(&timeline);
    assert!(line.starts_with("exit tree (125 nodes in the build)"), "{line}");
    assert!(line.contains(" | refused skip: 122 nodes before, 125 now, "), "{line}");
    assert!(line.contains("the tree changed its shape"), "{line}");
    assert!(line.contains(" | refused texts: more than texts changed"), "{line}");
    assert!(
        line.contains(" | refused nodes: not a change of nodes where they stand"),
        "{line}"
    );
    assert!(!line.contains("refused tree"), "the exit that was taken is not refused: {line}");
}

/// The same row with the step `tree` off: the full path, and the line says the step was why the tree exit was not tried.
#[test]
fn with_the_tree_step_off_the_full_path_says_so() {
    let (mut window, timeline, state) = rows_window(40);
    df_change(&state, |page| {
        page.rows.remove(10);
    });

    df_rebuild(&mut window, &[DiffFirstStep::Text, DiffFirstStep::Nodes, DiffFirstStep::Style]);

    let line = last_exit(&timeline);
    assert!(line.starts_with("exit full (119 nodes in the build)"), "{line}");
    assert!(line.contains(" | refused tree: not tried: the step is off"), "{line}");
}

/// The page of the handler: a body of `rows` rows, the fifth of which hears when its content is updated and wears the
/// class the state holds.
struct UpdatingPage {
    class: &'static str,
    rows: usize,
}

/// The `Updated` handler of the page's fifth row: it answers nothing.
extern "C" fn hears_the_update(
    _data: RefAny,
    _info: azul_layout::callbacks::CallbackInfo,
) -> azul_core::callbacks::Update {
    azul_core::callbacks::Update::DoNothing
}

extern "C" fn updating_layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    use azul_core::{
        callbacks::{CoreCallback, CoreCallbackData},
        events::{ComponentEventFilter, EventFilter},
    };

    let (class, rows) = data
        .downcast_ref::<UpdatingPage>()
        .map(|page| (page.class, page.rows))
        .expect("app state");
    let mut body = Dom::create_body();
    for i in 0..rows {
        let mut row = Dom::create_div().with_class("row".into());
        if i == 4 {
            row = row.with_class(class.into()).with_callbacks(
                vec![CoreCallbackData {
                    event: EventFilter::Component(ComponentEventFilter::Updated),
                    callback: CoreCallback {
                        cb: hears_the_update as usize,
                        ctx: OptionRefAny::None,
                    },
                    refany: RefAny::new(()),
                }]
                .into(),
            );
        }
        body = body.with_child(row.with_child(
            Dom::create_text_do_not_use_without_block_level_wrapper(format!("row {i}")),
        ));
    }
    body
}

/// A class on a node that hears `Updated` is a changed node a full rebuild owes more than a restyle (the reconciliation
/// tells the handler that its content moved): the line names the node and the reason it cannot be written where it stands.
#[test]
fn a_changed_node_with_an_updated_handler_names_the_node_and_the_reason() {
    let state = Arc::new(RefCell::new(RefAny::new(UpdatingPage {
        class: "idle",
        rows: 20,
    })));
    let (mut window, timeline) = timed_window_with(updating_layout, Arc::clone(&state));
    window.regenerate_layout().expect("the first layout");
    window.regenerate_layout().expect("settle");
    let _ = window.common.take_regeneration();
    {
        let mut guard = state.borrow_mut();
        let any: &mut RefAny = &mut guard;
        any.downcast_mut::<UpdatingPage>().expect("app state").class = "busy";
    }

    df_rebuild(&mut window, &DiffFirstStep::ALL);

    let line = last_exit(&timeline);
    assert!(
        line.contains(" | refused nodes: 1 nodes changed where they stand, but node "),
        "{line}"
    );
    assert!(line.contains("cannot be written there: it has an Updated handler"), "{line}");
    assert!(line.starts_with("exit tree "), "the reconciliation serves the handler: {line}");
}

/// A window whose frame is drawn by the engine (decorations injected after the build) is refused every exit that keeps the
/// kept DOM, and the line says why: the kept DOM holds the titlebar's nodes the build does not.
#[test]
fn a_window_with_injected_decorations_says_the_kept_dom_holds_more_nodes_than_the_build() {
    let (mut window, timeline, _state) = rows_window(40);
    window.simulate_decoration_change(azul_core::window::WindowDecorations::None, true);
    window.regenerate_layout().expect("the pass that injects the decorations");
    let _ = window.common.take_regeneration();

    df_rebuild(&mut window, &DiffFirstStep::ALL);

    let line = last_exit(&timeline);
    assert!(line.starts_with("exit full ") || line.starts_with("exit tree "), "{line}");
    assert!(
        line.contains(" | refused skip: the builds read alike, but the kept DOM holds Some(")
            && line.contains(" nodes and the build 122 (a window frame the engine draws"),
        "{line}"
    );
    assert!(line.contains(" | refused tree: not tried: decorations are injected"), "{line}");
}

/// A rebuild that comes with a flip of the window's mode cannot keep the cascade of the tree before it, because that tree was
/// cascaded under another selector context (the palette and the mode are read by the cascade of every node), and the line says
/// which fields moved.
#[test]
fn a_rebuild_that_comes_with_another_mode_says_the_selector_context_moved() {
    let (mut window, timeline, state) = rows_window(40);
    // A row more: the tree changes its shape, so the exits that keep the kept DOM are not the question (a changed text alone
    // would leave by the exit `texts`, which lets the layout pass re-cascade for the new mode).
    df_change(&state, |page| {
        page.rows.insert(
            10,
            DfRow {
                text: "came".to_string(),
                kind: 1,
                place: 0,
                id: 0,
                extra: 0,
            },
        );
    });
    window.common.update_window_state(event::WindowStateSource::Os, |ws| {
        ws.mode = azul_css::system::DarkLightMode::Dark;
    });

    df_rebuild(&mut window, &DiffFirstStep::ALL);

    let line = last_exit(&timeline);
    assert!(line.starts_with("exit full "), "the cascade of the tree before cannot be kept: {line}");
    assert!(
        line.contains(
            " | refused tree: the reconciliation needs both cascades: the tree before was cascaded under another selector context (moved: mode"
        ),
        "{line}"
    );
}
