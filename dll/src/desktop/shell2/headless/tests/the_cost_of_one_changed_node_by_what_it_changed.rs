//! What a rebuild that changed ONE node costs, by what it changed (E78, 2026-11-28): the table.
//!
//! The phone's emulator spent 0.3 to 0.9 s on the rebuild that follows a one-node change of a page of 2,700 nodes, and the
//! diff-first design (`audit/diff-first.md`) estimates 1 to 5 ms for it. This test applies each kind of change to the page of
//! the diff-first tests (rows of three nodes) and prints, for each, the exit the pass took, the phases it spent its time in
//! (`layout_phases`, as the timeline prints them) and the spans that took the most (`Probe`, what `AZ_PROFILE=cpu` prints).
//!
//! The always-run test pins the EXIT of each kind of change on a small page (a change that takes a slower exit than the
//! design says is a failure of its own); the ignored one measures at the size of AzWidgets (about 2,700 nodes) and is run in a
//! release build with `--include-ignored --nocapture`: its output is the table the ledger holds.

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
    /// The `layout_phases` line of the pass.
    phases: String,
    /// Its total, in ms (`layout_phases`: what `regenerate_layout` spent).
    total_ms: f64,
    /// The whole call of the rebuild, in ms: the pass, what the window does around it (the hit tester, the callbacks it
    /// queued) and the lifecycle passes it loops over.
    wall_ms: f64,
    /// The spans that took the longest, `name x count = ms`, by total time (nested spans count in their parents too).
    spans: Vec<String>,
    /// The spans that took the longest of their OWN time (what is left of a span when its children are taken off).
    own: Vec<String>,
    /// What the layout cache says the pass did: boxes reused and built fresh, intrinsic sizes recomputed, whether the list was
    /// patched, how many full lists were built.
    counters: String,
    /// How many passes the rebuild made (one is the design).
    passes: usize,
}

/// The ms after `total ` in a `layout_phases` line.
fn total_of(phases: &str) -> f64 {
    phases
        .split("total ")
        .nth(1)
        .and_then(|rest| rest.split("ms").next())
        .and_then(|ms| ms.trim().parse().ok())
        .unwrap_or(f64::NAN)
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

/// `(wall ms, spans by total time, spans by own time)` of `work`, as `AZ_PROFILE=cpu` records them.
///
/// A span is emitted when it closes, carrying the depth it opened at: a span's own time is its duration less the durations of
/// the spans that closed since it opened one level below.
fn profiled(work: impl FnOnce()) -> (f64, Vec<String>, Vec<String>) {
    use azul_layout::probe::{EventKind, Probe};
    use std::collections::BTreeMap;

    let _recording = Probe::record_on_this_thread(true);
    let _ = Probe::drain();
    let started = std::time::Instant::now();
    work();
    let wall_ms = started.elapsed().as_secs_f64() * 1000.0;
    let events = Probe::drain();

    let mut total: BTreeMap<&'static str, (u64, u64)> = BTreeMap::new();
    let mut own: BTreeMap<&'static str, (u64, u64)> = BTreeMap::new();
    // Closed spans whose parent has not closed yet: (depth, duration).
    let mut open_below: Vec<(u16, u64)> = Vec::new();
    for event in &events {
        let EventKind::Span { dur_ns } = event.kind else {
            continue;
        };
        let mut children = 0_u64;
        while let Some(&(depth, dur)) = open_below.last() {
            if depth <= event.depth {
                break;
            }
            if depth == event.depth + 1 {
                children += dur;
            }
            open_below.pop();
        }
        open_below.push((event.depth, dur_ns));
        let entry = total.entry(event.name).or_default();
        entry.0 += 1;
        entry.1 += dur_ns;
        let entry = own.entry(event.name).or_default();
        entry.0 += 1;
        entry.1 += dur_ns.saturating_sub(children);
    }
    let top = |spans: BTreeMap<&'static str, (u64, u64)>, take: usize| -> Vec<String> {
        let mut by_time: Vec<_> = spans.into_iter().collect();
        by_time.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
        by_time
            .into_iter()
            .take(take)
            .map(|(name, (count, ns))| format!("{name} x{count} = {:.1}ms", ns as f64 / 1.0e6))
            .collect()
    };
    (wall_ms, top(total, 12), top(own, 16))
}

/// What the window's layout cache says its last pass did.
fn counters_of(window: &HeadlessWindow) -> String {
    window
        .common
        .layout_window
        .as_ref()
        .map_or_else(String::new, |lw| {
            format!(
                "boxes reused {} fresh {}, intrinsic recomputed {}, list patched {}, full lists {}, layout passes {}",
                lw.layout_cache.last_reconcile_reused,
                lw.layout_cache.last_reconcile_fresh,
                lw.layout_cache.last_intrinsic_dirty,
                lw.frame_report.last_dl_build_patched,
                lw.frame_report.dl_rebuilds,
                lw.frame_report.layout_passes,
            )
        })
}

/// How many times the window built the display list of its page WHOLESALE so far (`regenerate_display_list_for_dom`: 4 us a node).
fn lists_built(window: &HeadlessWindow) -> u32 {
    window
        .common
        .layout_window
        .as_ref()
        .map_or(0, |lw| lw.frame_report.dl_rebuilds)
}

/// One rebuild of a page of `rows` rows after `change`, with `steps` of the diff-first pipeline on.
fn measure(rows: usize, change: Change, steps: &[DiffFirstStep]) -> Pass {
    let (mut window, timeline, state) = rows_window(rows);
    change.apply(&mut window, &state);
    let before = timeline.marks().len();

    let (wall_ms, spans, own) = profiled(|| df_rebuild(&mut window, steps));

    let phases = details(&timeline, "layout_phases", before);
    Pass {
        exit: details(&timeline, "layout_exit", before)
            .pop()
            .unwrap_or_else(|| "no exit named".to_string()),
        total_ms: phases.iter().map(|line| total_of(line)).sum(),
        wall_ms,
        passes: phases.len(),
        phases: phases.last().cloned().unwrap_or_default(),
        spans,
        own,
        counters: counters_of(&window),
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

/// One character typed into the editor of [`typing_window`] (`CreateTextInput`: the one text pipeline), followed at the weight the
/// pass classified it: `(ms it took, what the pass classified)`.
fn typed_character(window: &mut HeadlessWindow, text: &str) -> (f64, azul_core::events::ProcessEventResult) {
    use crate::desktop::shell2::common::event::{IncrementalRelayout, PlatformWindow};

    let started = std::time::Instant::now();
    window.snapshot_window_state_baseline("test.typed_character");
    let result = window.apply_text_input_event(text);
    if matches!(result, azul_core::events::ProcessEventResult::ShouldIncrementalRelayout) {
        let mut debug_messages = None;
        window
            .incremental_relayout_dispatching(IncrementalRelayout::Restyle, &mut debug_messages)
            .expect("the incremental relayout");
    }
    (started.elapsed().as_secs_f64() * 1000.0, result)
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

/// The table, at the size of AzWidgets: a page of 900 rows (2,702 nodes). Release build, `--include-ignored --nocapture`.
#[test]
#[ignore = "measures, prints the table of E78; run in a release build with --include-ignored --nocapture"]
fn the_table_of_what_one_changed_node_costs() {
    const ROWS: usize = 900;
    const REPEAT: usize = 5;

    println!(
        "[E78 table] page of {ROWS} rows ({} nodes); each line is the median of {REPEAT} rebuilds, every step of the diff-first pipeline on unless the line says off",
        2 + 3 * ROWS
    );
    let all: &[DiffFirstStep] = &DiffFirstStep::ALL;
    let off: &[DiffFirstStep] = &[];
    let mut cases: Vec<(Change, &[DiffFirstStep], &str)> =
        Change::ALL.iter().map(|change| (*change, all, "")).collect();
    for change in [Change::Text, Change::Class, Change::RowCame] {
        cases.push((change, off, " (every step off)"));
    }
    let mut lines = Vec::new();
    for (change, steps, label) in cases {
        let mut runs: Vec<Pass> = (0..REPEAT).map(|_| measure(ROWS, change, steps)).collect();
        runs.sort_by(|a, b| a.total_ms.total_cmp(&b.total_ms));
        let median = &runs[REPEAT / 2];
        lines.push(format!(
            "[E78 table] {:<30} | layout {:>8.1} ms | call {:>8.1} ms | passes {} | {}",
            format!("{}{label}", change.name()),
            median.total_ms,
            median.wall_ms,
            median.passes,
            median.exit
        ));
        lines.push(format!("[E78 table]   phases: {}", median.phases));
        lines.push(format!("[E78 table]   counters: {}", median.counters));
        lines.push(format!("[E78 table]   spans (total): {}", median.spans.join(" | ")));
        lines.push(format!("[E78 table]   spans (own time): {}", median.own.join(" | ")));
    }
    for how in [Follows::ARebuildOfTheDom, Follows::TheLadder] {
        let mut runs: Vec<(f64, azul_core::events::ProcessEventResult, u32, Vec<String>, String)> = (0..REPEAT)
            .map(|_| {
                let mut window = typing_window(ROWS);
                // A composition is a run of steps; the third is the one measured, the first two warm what a start leaves cold.
                let _ = composing_step(&mut window, "k", how);
                let _ = composing_step(&mut window, "ka", how);
                let lists_before = lists_built(&window);
                let mut step = None;
                let (_, _, own) = profiled(|| step = Some(composing_step(&mut window, "kai", how)));
                let (ms, result, built) = step.expect("the step ran");
                let counters = format!("{}, lists built by the step {}", counters_of(&window), lists_built(&window) - lists_before);
                (ms, result, built, own, counters)
            })
            .collect();
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (ms, result, built, own, counters) = &runs[REPEAT / 2];
        let name = match how {
            Follows::ARebuildOfTheDom => "one composing step, Android shell of today",
            Follows::TheLadder => "one composing step, followed at its weight",
        };
        lines.push(format!(
            "[E78 table] {name:<44} | call {ms:>8.1} ms | the app's DOM built {built} times | the pass classified: {result:?}"
        ));
        lines.push(format!("[E78 table]   counters: {counters}"));
        lines.push(format!("[E78 table]   spans (own time): {}", own.join(" | ")));
    }
    // A typed character (a commit: what every shell does for a key of a hardware keyboard and for the soft keyboard's
    // commit), followed at the weight the pass classified.
    let mut runs: Vec<(f64, azul_core::events::ProcessEventResult, Vec<String>, String)> = (0..REPEAT)
        .map(|_| {
            let mut window = typing_window(ROWS);
            let _ = typed_character(&mut window, "k");
            let lists_before = lists_built(&window);
            let mut step = None;
            let (_, _, own) = profiled(|| step = Some(typed_character(&mut window, "a")));
            let (ms, result) = step.expect("the step ran");
            let counters = format!("{}, lists built by the step {}", counters_of(&window), lists_built(&window) - lists_before);
            (ms, result, own, counters)
        })
        .collect();
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (ms, result, own, counters) = &runs[REPEAT / 2];
    lines.push(format!(
        "[E78 table] {:<44} | call {ms:>8.1} ms | the pass classified: {result:?}",
        "one typed character, followed at its weight"
    ));
    lines.push(format!("[E78 table]   counters: {counters}"));
    lines.push(format!("[E78 table]   spans (own time): {}", own.join(" | ")));
    for line in &lines {
        println!("{line}");
    }
    // Something was measured: every line names a pass.
    assert!(lines.iter().all(|line| !line.contains("no exit named")), "every rebuild names its exit");
}

/// One change of a page of 2,702 nodes, alone, for a profiler (`scripts/ci/one_node_callgrind.sh`): the page is built and settled,
/// the change is made, and ONE rebuild runs. Which change is `AZ_E78_CHANGE` (`text`, `class`, `row`, `bars`; default `text`).
#[test]
#[ignore = "for a profiler: scripts/ci/one_node_callgrind.sh"]
fn one_changed_node_of_a_page_of_2702_nodes_for_a_profiler() {
    let change = match std::env::var("AZ_E78_CHANGE").as_deref() {
        Ok("class") => Change::Class,
        Ok("row") => Change::RowCame,
        Ok("bars") => Change::BarsAndText,
        _ => Change::Text,
    };
    let (mut window, _timeline, state) = rows_window(900);
    change.apply(&mut window, &state);
    df_rebuild(&mut window, &DiffFirstStep::ALL);
}
