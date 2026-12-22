//! Host-side unit tests for Android lifecycle state transitions and memory-trim handling.

use super::*;

/// Defers layout until `InitWindow` provides a surface and valid dimensions.
#[test]
fn nothing_is_laid_out_before_the_surface_exists() {
    assert_eq!(frame_work(false, true, false), FrameWork::Nothing);
    assert_eq!(frame_work(false, true, true), FrameWork::Nothing);
}

/// With the surface the queued request is run, in the order that wastes least.
#[test]
fn a_queued_regeneration_runs_once_the_surface_exists_and_wins_over_a_repaint() {
    assert_eq!(frame_work(true, true, false), FrameWork::Regenerate);
    assert_eq!(frame_work(true, true, true), FrameWork::Regenerate);
    assert_eq!(frame_work(true, false, true), FrameWork::Repaint);
    assert_eq!(frame_work(true, false, false), FrameWork::Nothing);
}

/// Defers repaint requests while backgrounded without a window surface.
#[test]
fn a_repaint_waits_in_the_background() {
    assert_eq!(frame_work(false, false, true), FrameWork::Nothing);
}

/// Releases caches starting at `RUNNING_LOW` (10/15) and also purges the allocator at `UI_HIDDEN` (20+).
#[test]
fn trim_memory_levels_release_by_how_bad_it_is() {
    assert_eq!(trim_plan(5), TrimPlan { release_caches: false, purge_allocator: false });
    assert_eq!(trim_plan(10), TrimPlan { release_caches: true, purge_allocator: false });
    assert_eq!(trim_plan(15), TrimPlan { release_caches: true, purge_allocator: false });
    for level in [20, 40, 60, 80] {
        assert_eq!(trim_plan(level), TrimPlan { release_caches: true, purge_allocator: true }, "level {level}");
    }
    assert_eq!(trim_plan(0), TrimPlan { release_caches: false, purge_allocator: false });
    assert_eq!(trim_plan(-1), TrimPlan { release_caches: false, purge_allocator: false });
}

/// Emits `Paused` at most once across `Pause`/`TerminateWindow` and emits `Resumed` only after a pause.
#[test]
fn the_app_hears_paused_once_and_resumed_only_after_a_pause() {
    let mut phase = AppPhase::default();
    assert_eq!(phase.on_resume(), None, "the launch's Resume is no return");
    assert_eq!(phase.on_pause(), Some(Tell::Paused));
    assert_eq!(phase.on_pause(), None, "a second Pause says nothing new");
    assert_eq!(phase.on_surface_lost(), None, "and neither does the surface going after it");
    assert_eq!(phase.on_resume(), Some(Tell::Resumed));
    assert_eq!(phase.on_resume(), None);
    // the surface can go first (the loop has seen TerminateWindow before Pause)
    assert_eq!(phase.on_surface_lost(), Some(Tell::Paused));
    assert_eq!(phase.on_pause(), None);
}

/// Emits `LowMemory` from `RUNNING_LOW` onward and ensures `WillTerminate` emits once (after `Paused`).
#[test]
fn memory_and_the_last_word() {
    let mut phase = AppPhase::default();
    assert_eq!(phase.on_trim(5), None, "RUNNING_MODERATE: the system only notes it");
    assert_eq!(phase.on_trim(TRIM_MEMORY_RUNNING_LOW), Some(Tell::LowMemory));
    assert_eq!(phase.on_trim(TRIM_MEMORY_UI_HIDDEN), Some(Tell::LowMemory));
    assert_eq!(phase.on_low_memory(), Some(Tell::LowMemory));
    assert_eq!(phase.on_destroy(), [Some(Tell::Paused), Some(Tell::WillTerminate)]);
    assert_eq!(phase.on_destroy(), [None, None], "once");
    assert_eq!(phase.on_low_memory(), None, "nothing after the last word");
    assert_eq!(phase.on_resume(), None);
    // a paused app hears only the last word at its end
    let mut phase = AppPhase::default();
    assert_eq!(phase.on_pause(), Some(Tell::Paused));
    assert_eq!(phase.on_destroy(), [None, Some(Tell::WillTerminate)]);
}


/// Home and back, in either order of Android's two callbacks.
#[test]
fn an_app_is_in_front_only_while_it_is_resumed_and_has_the_focus() {
    let mut app = InFront::default();
    assert!(app.paused(false), "the launch's Resume");
    assert!(app.focused(true));
    assert!(!app.paused(true), "home");
    assert!(!app.focused(false));
    assert!(!app.paused(false), "back on the screen, the focus is still on its way");
    assert!(app.focused(true));
    assert!(!app.focused(false), "the other order");
    assert!(!app.paused(true));
    assert!(!app.focused(true));
    assert!(app.paused(false));
}

/// The notification shade, a dialog of the system, the other half of a split screen: no `onPause` comes.
#[test]
fn an_app_under_the_notification_shade_is_not_in_front() {
    let mut app = InFront::default();
    assert!(!app.focused(false));
    assert!(app.focused(true));
}
