//! A rebuild that comes with a change of the window's environment leaves what the full path leaves (E78, 2026-12-02).
//!
//! The bars of a phone arrive after its first frame, the keyboard opens, the window grows by a few pixels: the selector context
//! of the window moves while the page's `layout()` has one node more or one text changed. A cascade in which no declaration
//! reads `env()` cannot tell the two contexts apart, and the rebuild is then served as any other (reconciled before it is
//! styled, the rows of the cascade kept); it took the full path for the unequal contexts, the whole CSS diff of every pair of
//! nodes with it (248 ms of the 570 of the Android emulator's pass, AzWidgets, 2,736 nodes).
//!
//! The walk is `df_walk`'s: random rebuilds of one page in two windows, one with every step of the diff-first pipeline on and one
//! down the full path, both in the same environment at every step, and after every rebuild both hold the same nodes, states,
//! resolved styles, boxes and display list.

use super::{
    a_pass_names_the_exit_it_took_and_why_not_the_others::last_exit,
    a_layout_pass_names_who_asked_for_it::timed_window_with, *,
};
use azul_layout::window::DiffFirstStep;

/// The environment both windows are put in at a step: the bars of a phone and the window's height.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Environment {
    top: f32,
    bottom: f32,
    height: f32,
}

static BARS_ABSENT: Environment = Environment { top: 0.0, bottom: 0.0, height: 600.0 };

/// Puts `window` in `environment`: the insets the shell reports and the size the window system reports (a state change the
/// way `simulate_resize` makes it, without the pass that call runs).
fn put(window: &mut HeadlessWindow, environment: Environment) {
    use crate::desktop::shell2::common::event::PlatformWindow;
    use azul_css::{
        props::basic::pixel::{OptionPixelValue, PixelValue},
        system::SafeAreaInsets,
    };

    let px = |value: f32| {
        if value > 0.0 {
            OptionPixelValue::Some(PixelValue::px(value))
        } else {
            OptionPixelValue::None
        }
    };
    window.snapshot_window_state_baseline("test.environment");
    window
        .common
        .layout_window
        .as_mut()
        .expect("a layout window")
        .safe_area_insets = SafeAreaInsets {
        top: px(environment.top),
        bottom: px(environment.bottom),
        ..SafeAreaInsets::default()
    };
    window
        .common
        .update_window_state(event::WindowStateSource::Os, |ws| {
            ws.size.dimensions = azul_core::geom::LogicalSize::new(400.0, environment.height);
        });
    // No event pass follows (the rebuilds after it are what is compared): the size is no unconsumed delta of the next
    // `snapshot_window_state_baseline`, which would fail the `AZ_VALIDATE` check of the second `put`.
    window.discard_input_delta("test.environment");
}

/// Random rebuilds of the page of the diff-first tests in two windows that are always in the same environment, the
/// environment changing at about every third step. Answers the number of rebuilds that came with a change of the environment
/// and were reconciled before they were styled, with the rows of the cascade kept.
fn walk(steps: &[DiffFirstStep]) -> usize {
    static TOPS: [f32; 4] = [0.0, 24.0, 48.0, 128.0];
    static BOTTOMS: [f32; 4] = [0.0, 21.0, 42.0, 126.0];
    static HEIGHTS: [f32; 4] = [600.0, 603.0, 560.0, 640.0];

    let mut moved_and_kept = 0;
    for seed in [1u64, 7, 20261121] {
        let state_first = df_state_with(12, false);
        let state_full = df_state_with(12, false);
        let mut first = df_window(&state_first);
        let mut full = df_window(&state_full);
        let mut environment = BARS_ABSENT;
        let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = |below: u64| {
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((random >> 33) % below) as usize
        };
        for step_index in 0..48 {
            let kind = next(14);
            let picks = [next(64), next(64), next(64), next(64), next(64), next(64)];
            df_change(&state_first, |page| df_mutate(page, kind, picks));
            df_change(&state_full, |page| df_mutate(page, kind, picks));
            let moved = next(3) == 0;
            if moved {
                let before = environment;
                environment = Environment {
                    top: TOPS[next(4)],
                    bottom: BOTTOMS[next(4)],
                    height: HEIGHTS[next(4)],
                };
                if environment == before {
                    environment.top = TOPS[(TOPS.iter().position(|t| *t == before.top).unwrap_or(0) + 1) % 4];
                }
                put(&mut first, environment);
                put(&mut full, environment);
            }
            let kept_before = work_of(&first).tree_rebuilds_that_kept_rows();
            df_rebuild(&mut first, steps);
            df_rebuild(&mut full, &[]);
            if moved && work_of(&first).tree_rebuilds_that_kept_rows() > kept_before {
                moved_and_kept += 1;
            }
            let (left, right) = (df_walk_dump(&first), df_walk_dump(&full));
            let differs = left
                .iter()
                .zip(right.iter())
                .position(|(a, b)| a != b)
                .or((left.len() != right.len()).then_some(left.len().min(right.len())));
            assert!(
                differs.is_none(),
                "seed {seed}, step {step_index} (kind {kind}, picks {picks:?}, environment {environment:?}, moved {moved}): line \
                 {differs:?} differs\n diff-first: {:?}\n full:       {:?}",
                differs.and_then(|line| left.get(line)),
                differs.and_then(|line| right.get(line)),
            );
        }
    }
    moved_and_kept
}

/// With every step on, a rebuild that comes with the bars or a taller window and keeps the rows of its cascade leaves what the
/// full path leaves: nodes, resolved styles, boxes and display list, under 144 random rebuilds in three seeds.
///
/// Mutation: the rows kept across a context that does move the cascade (an environment some node reads, or a mode flip): the
/// dumps differ at the first node whose padding reads the bars.
#[test]
fn a_rebuild_that_came_with_the_bars_leaves_what_the_full_path_leaves() {
    let kept = walk(&DiffFirstStep::ALL);
    assert!(
        kept >= 10,
        "premise: rebuilds that come with a change of the environment are reconciled before they are styled ({kept} were)"
    );
}

/// The reference of the walk: nothing is kept down the full path, whatever the environment does.
#[test]
fn the_full_path_keeps_no_rows_whatever_the_environment_does() {
    assert_eq!(walk(&[]), 0);
}

/// The page of the bars: the app's rows under a body whose padding reads the safe area.
extern "C" fn bars_layout(data: RefAny, info: LayoutCallbackInfo) -> Dom {
    df_layout(data, info).with_css("padding-top: env(safe-area-inset-top, 0px);")
}

/// A page whose own padding READS the bars is another case: the context's move is a move of the cascade, so no row of the cascade
/// stands, and the page leaves what the full path leaves - the padding follows the bars. (The rule that lets the rows stand where
/// nothing reads the bars must not let them stand here.)
///
/// Mutation: `reads_the_environment` answering `false` for a cascade with a reader: the diff-first window keeps its padding and
/// differs from the full path's by the 48 px of the bars.
#[test]
fn a_page_that_reads_the_bars_follows_them_through_a_rebuild() {
    let state_first = df_state_with(12, false);
    let state_full = df_state_with(12, false);
    let (mut first, timeline) = timed_window_with(bars_layout, std::sync::Arc::clone(&state_first));
    let (mut full, _) = timed_window_with(bars_layout, std::sync::Arc::clone(&state_full));
    for window in [&mut first, &mut full] {
        window.regenerate_layout().expect("the first layout");
        window.regenerate_layout().expect("settle");
        let _ = window.common.take_regeneration();
    }
    let top_of_first_row = |window: &HeadlessWindow| {
        rects_by_class(window, "df-row")
            .first()
            .map(|rect| rect.origin.y)
            .expect("the page has rows")
    };
    let at_rest = top_of_first_row(&first);

    for (window, state) in [(&mut first, &state_first), (&mut full, &state_full)] {
        df_change(state, |page| page.rows[3].text = "changed".to_string());
        put(window, Environment { top: 48.0, bottom: 42.0, height: 600.0 });
    }
    df_rebuild(&mut first, &DiffFirstStep::ALL);
    df_rebuild(&mut full, &[]);

    let line = last_exit(&timeline);
    assert!(
        !line.starts_with("exit tree"),
        "the context moved the cascade (a node reads the bars): the rows may not stand: {line}"
    );
    assert!(
        top_of_first_row(&first) > at_rest + 90.0,
        "the bars move the root by 48 px and the padding that reads them by 48 more: {at_rest} -> {}",
        top_of_first_row(&first)
    );
    assert_eq!(df_dump(&first), df_dump(&full), "what the diff-first window leaves is what the full path leaves");
}
