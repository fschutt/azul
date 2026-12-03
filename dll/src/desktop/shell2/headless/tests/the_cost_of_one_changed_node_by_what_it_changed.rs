//! What a rebuild that changed ONE node costs, by what it changed (E78, 2026-11-28): the exit each change takes.
//!
//! The phone's emulator spent 0.3 to 0.9 s on the rebuild that follows a one-node change of a page of 2,700 nodes, and the
//! diff-first design (`audit/diff-first.md`) estimates 1 to 5 ms for it. These tests apply each kind of change to the page of
//! the diff-first tests (rows of three nodes) and pin the exit the pass took (a change that takes a slower exit than the
//! design says is a failure of its own) and what a composing step of the soft keyboard builds. The timings of that table
//! (the ledger holds the one measured at the size of AzWidgets, 2,700 nodes) are no test: `measure` returns the phases, the
//! counters and the spans of a pass for a tool to print.

use super::{a_pass_names_the_exit_it_took_and_why_not_the_others::rows_window, *};
use crate::desktop::startup_timeline::StartupTimeline;
use azul_layout::window::DiffFirstStep;

/// One kind of change, applied to the settled page.
#[derive(Clone, Copy)]
enum Change {
    /// The app asks for its DOM again and builds the same one.
    Nothing,
    /// The characters of one text.
    Text,
    /// The class of one row.
    Class,
    /// One row, with its two nodes, comes in the middle.
    RowCame,
    /// One row, with its two nodes, goes from the middle.
    RowWent,
    /// The bars of a phone arrive with the rebuild (the safe area moves) and one text changed.
    BarsAndText,
    /// The window is 3 px taller (a keyboard, a rotation animation's frame) and one class changed; no condition of the page
    /// names a height. (A changed text alone is no question: the exit `texts` lets the layout pass take the new size.)
    ResizedAndClass,
}

impl Change {
    const ALL: [Self; 7] = [
        Self::Nothing,
        Self::Text,
        Self::Class,
        Self::RowCame,
        Self::RowWent,
        Self::BarsAndText,
        Self::ResizedAndClass,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Nothing => "identical build",
            Self::Text => "one text",
            Self::Class => "one class",
            Self::RowCame => "one row came",
            Self::RowWent => "one row went",
            Self::BarsAndText => "bars + one text",
            Self::ResizedAndClass => "3 px taller + one class",
        }
    }

    /// The exit the diff-first design gives this change when every step is on. A window context that moved in a field
    /// no condition of the page reads (the safe area where no rule names `env()`, a height where no `@media` names one) is no
    /// reason to cascade the page again: the rebuild is reconciled before it is styled, as any other.
    fn designed_exit(self) -> &'static str {
        match self {
            Self::Nothing => "exit skip",
            Self::Text => "exit texts",
            Self::Class => "exit nodes",
            Self::RowCame | Self::RowWent | Self::BarsAndText | Self::ResizedAndClass => "exit tree",
        }
    }

    fn apply(self, window: &mut HeadlessWindow, state: &Arc<RefCell<RefAny>>) {
        use azul_css::{
            props::basic::pixel::{OptionPixelValue, PixelValue},
            system::SafeAreaInsets,
        };

        df_change(state, |page| {
            let middle = page.rows.len() / 2;
            match self {
                Self::Nothing => {}
                Self::Text | Self::BarsAndText => {
                    page.rows[middle].text = "changed".to_string();
                }
                Self::Class | Self::ResizedAndClass => {
                    page.rows[middle].kind = (page.rows[middle].kind + 1) % 4;
                }
                Self::RowCame => page.rows.insert(
                    middle,
                    DfRow {
                        text: "came".to_string(),
                        kind: 1,
                        place: 0,
                        id: 0,
                        extra: 0,
                    },
                ),
                Self::RowWent => {
                    let _ = page.rows.remove(middle);
                }
            }
        });
        if matches!(self, Self::ResizedAndClass) {
            window.simulate_resize(400.0, 303.0);
        }
        if matches!(self, Self::BarsAndText) {
            window
                .common
                .layout_window
                .as_mut()
                .expect("a layout window")
                .safe_area_insets = SafeAreaInsets {
                top: OptionPixelValue::Some(PixelValue::px(48.0)),
                bottom: OptionPixelValue::Some(PixelValue::px(42.0)),
                ..SafeAreaInsets::default()
            };
        }
    }
}

/// What one rebuild did.
struct Pass {
    /// The `layout_exit` line.
    exit: String,
    /// How many passes the rebuild made (one is the design).
    passes: usize,
}

/// The marks named `name` of `timeline` after the first `skip` marks, their details in order.
fn details(timeline: &StartupTimeline, name: &str, skip: usize) -> Vec<String> {
    timeline
        .marks()
        .into_iter()
        .skip(skip)
        .filter(|mark| mark.name == name)
        .map(|mark| mark.detail)
        .collect()
}

/// One rebuild of a page of `rows` rows after `change`, with `steps` of the diff-first pipeline on.
fn measure(rows: usize, change: Change, steps: &[DiffFirstStep]) -> Pass {
    let (mut window, timeline, state) = rows_window(rows);
    change.apply(&mut window, &state);
    let before = timeline.marks().len();

    df_rebuild(&mut window, steps);

    Pass {
        exit: details(&timeline, "layout_exit", before)
            .pop()
            .unwrap_or_else(|| "no exit named".to_string()),
        passes: details(&timeline, "layout_phases", before).len(),
    }
}

// -- E77: a step of the phone's soft keyboard --------------------------------------------------------------------------

/// The page of the diff-first tests with an editor after the rows: `body > list > rows..., editor > "hello"`.
extern "C" fn typing_layout(data: RefAny, info: LayoutCallbackInfo) -> Dom {
    df_layout(data, info).with_child(
        Dom::create_div()
            .with_contenteditable(true)
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("hello")),
    )
}

/// A settled window of [`typing_layout`] over `rows` rows whose editor holds the focus and a caret at its start.
fn typing_window(rows: usize) -> HeadlessWindow {
    use azul_core::{
        dom::{DomId, DomNodeId, NodeId},
        selection::{CursorAffinity, GraphemeClusterId, TextCursor},
        styled_dom::NodeHierarchyItemId,
    };

    let state = df_state_with(rows, false);
    let mut window = make_window_sized(&state, typing_layout, 400.0, 600.0);
    window.regenerate_layout().expect("the first layout");
    window.regenerate_layout().expect("settle");
    let _ = window.common.take_regeneration();
    // The editor stands after the list: the list's subtree is `1 + 3 * rows` nodes from index 1.
    let (dom, field) = (DomId { inner: 0 }, NodeId::new(3 * rows + 2));
    let lw = window.common.layout_window.as_mut().expect("a layout window");
    lw.focus_manager.set_focused_node(Some(DomNodeId {
        dom,
        node: NodeHierarchyItemId::from_crate_internal(Some(field)),
    }));
    assert!(
        lw.start_editing_at(
            TextCursor {
                cluster_id: GraphemeClusterId {
                    source_run: 0,
                    start_byte_in_run: 0,
                },
                affinity: CursorAffinity::Leading,
            },
            dom,
            field,
            0,
        ),
        "premise: a session opens in the editor"
    );
    window
}

/// How a shell follows a step of an input method's composition.
#[derive(Clone, Copy)]
enum Follows {
    /// What the Android shell did: the preedit is set and the app's whole `layout()` runs again.
    ARebuildOfTheDom,
    /// What every desktop shell and the iOS shell do: the composed glyphs are shaped into the editing node, the pass is
    /// classified and followed at the weight it has.
    TheLadder,
}

/// One step of a composition (`"ka"`, then `"kai"`): `(ms it took, what the pass classified, how many times the app's DOM was
/// built)`.
fn composing_step(
    window: &mut HeadlessWindow,
    text: &str,
    how: Follows,
) -> (f64, azul_core::events::ProcessEventResult, u32) {
    use crate::desktop::shell2::common::event::{IncrementalRelayout, PlatformWindow};

    let built = |window: &HeadlessWindow| {
        window
            .common
            .layout_window
            .as_ref()
            .map_or(0, |lw| lw.frame_report.dom_regenerations)
    };
    let before = built(window);
    let started = std::time::Instant::now();
    window.snapshot_window_state_baseline("test.ime_composing");
    let caret = i32::try_from(text.len()).unwrap_or(i32::MAX);
    let mut result = azul_core::events::ProcessEventResult::DoNothing;
    match how {
        Follows::ARebuildOfTheDom => {
            if let Some(lw) = window.common.layout_window.as_mut() {
                lw.text_edit_manager.set_preedit(text.to_string(), caret, caret);
            }
            window
                .common
                .request_regeneration(azul_core::callbacks::RelayoutReason::RefreshDom);
            window.regenerate_layout().expect("the rebuild");
            let _ = window.common.take_regeneration();
        }
        Follows::TheLadder => {
            if let Some(lw) = window.common.layout_window.as_mut() {
                lw.text_edit_manager.set_preedit(text.to_string(), caret, caret);
                if let Some((dom_id, node_id)) = lw
                    .text_edit_manager
                    .get_editing_dom_id()
                    .zip(lw.text_edit_manager.get_editing_node_id())
                {
                    lw.apply_preedit_to_text_cache(dom_id, node_id);
                }
            }
            result = window.process_window_events(0);
            if matches!(
                result,
                azul_core::events::ProcessEventResult::ShouldIncrementalRelayout
            ) {
                let mut debug_messages = None;
                window
                    .incremental_relayout_dispatching(IncrementalRelayout::Restyle, &mut debug_messages)
                    .expect("the incremental relayout");
            }
        }
    }
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    (ms, result, built(window).saturating_sub(before))
}

/// A step of a composition, followed at the weight the pass classified it, builds the app's DOM no time: the shell of today
/// builds it once per step. The step's pass is no DOM regeneration, and nothing is left pending.
///
/// Mutation: a composing step that asks the window for a new DOM (the Android shell's arm of today) builds it once.
#[test]
fn a_composing_step_followed_at_its_weight_builds_the_apps_dom_no_time() {
    let mut window = typing_window(40);
    let (_, _, built) = composing_step(&mut window, "ka", Follows::ARebuildOfTheDom);
    assert_eq!(built, 1, "premise: the step of today's Android arm builds the app's DOM once");

    let mut window = typing_window(40);
    let (_, result, built) = composing_step(&mut window, "ka", Follows::TheLadder);
    assert_eq!(built, 0, "a composing step builds no DOM (the pass classified it {result:?})");
    assert!(
        result < azul_core::events::ProcessEventResult::ShouldRegenerateDomCurrentWindow,
        "a composing step is no DOM regeneration: {result:?}"
    );
    assert!(!window.common.regeneration_pending(), "nothing is left pending");
}

/// Every kind of change takes the exit the design gives it, on a page of 40 rows.
///
/// Mutation: a gate of the exits that sends a change down a slower one (a node count that does not agree, a context that
/// is said to have moved when it has not) is the failure this test is for: the line names the exit it took.
#[test]
fn every_kind_of_change_takes_the_exit_the_design_gives_it() {
    for change in Change::ALL {
        let pass = measure(40, change, &DiffFirstStep::ALL);
        assert!(
            pass.exit.starts_with(change.designed_exit()),
            "{}: {} (designed: {})",
            change.name(),
            pass.exit,
            change.designed_exit()
        );
        assert_eq!(pass.passes, 1, "{}: one pass is the design: {}", change.name(), pass.exit);
    }
}
