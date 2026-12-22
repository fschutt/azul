//! Android event loop frame-work state machine.
//!
//! `android-activity` emits one event per `poll_events` call (`Start`, `Resume`,
//! then `InitWindow` with the surface). This module gates layout and rendering until
//! a surface exists so initial frames use the real surface size and DPI.

/// What an iteration of the loop does for the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameWork {
    /// Idle: no surface or no pending frame work.
    Nothing,
    /// Run the app's layout callback and the solve, and paint.
    Regenerate,
    /// Paint the layout that exists (a scroll offset, a hover restyle): no app callback, no solve.
    Repaint,
}

/// Determines frame work for a loop iteration.
///
/// Defers queued work while no surface exists; a pending regeneration takes precedence over a repaint.
#[must_use]
pub const fn frame_work(has_surface: bool, regeneration_pending: bool, needs_rerender: bool) -> FrameWork {
    if !has_surface {
        FrameWork::Nothing
    } else if regeneration_pending {
        FrameWork::Regenerate
    } else if needs_rerender {
        FrameWork::Repaint
    } else {
        FrameWork::Nothing
    }
}

/// `ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW`: the app is in the foreground and the system runs low.
pub const TRIM_MEMORY_RUNNING_LOW: i32 = 10;
/// `ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN`: the app's UI is no longer visible.
pub const TRIM_MEMORY_UI_HIDDEN: i32 = 20;

/// Memory cleanup actions for `onTrimMemory(level)` (forwarded via `AzulActivity.onTrimMemory`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrimPlan {
    /// What the CPU backend keeps only to make frames cheaper (kept group surfaces, halos, the layered
    /// compositor) and the glyph cache's idle entries.
    pub release_caches: bool,
    /// The allocator's free arenas go back to the system.
    pub purge_allocator: bool,
}

/// Maps `ComponentCallbacks2::TRIM_MEMORY_*` levels (5..=80) to cleanup actions:
/// below `RUNNING_LOW` (10) is a no-op; `>= 10` clears caches; `>= UI_HIDDEN` (20) also purges the allocator.
#[must_use]
pub const fn trim_plan(level: i32) -> TrimPlan {
    TrimPlan {
        release_caches: level >= TRIM_MEMORY_RUNNING_LOW,
        purge_allocator: level >= TRIM_MEMORY_UI_HIDDEN,
    }
}

/// What the app is told of its coming and going (the app's lifecycle handler, `LifecycleEvent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tell {
    /// The app left the screen: save what is not saved (the process may be killed from here on, without another word).
    Paused,
    /// The app is back on the screen after a pause.
    Resumed,
    /// The system wants memory back (`onLowMemory`, a trim from `TRIM_MEMORY_RUNNING_LOW` on).
    LowMemory,
    /// The activity is destroyed: the last word.
    WillTerminate,
}

/// Tracks activity pause/resume/terminate transitions so lifecycle events fire in valid pairs
/// (`Paused` once on pause or surface loss, `Resumed` only after `Paused`, `WillTerminate` once).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AppPhase {
    paused: bool,
    terminating: bool,
}

impl AppPhase {
    /// `onPause` reached the loop (`MainEvent::Pause`).
    pub fn on_pause(&mut self) -> Option<Tell> {
        if self.paused || self.terminating {
            return None;
        }
        self.paused = true;
        Some(Tell::Paused)
    }

    /// The surface went (`MainEvent::TerminateWindow`): the app is off the screen even if `Pause` did not come first.
    pub fn on_surface_lost(&mut self) -> Option<Tell> {
        self.on_pause()
    }

    /// `onResume` reached the loop (`MainEvent::Resume`).
    pub fn on_resume(&mut self) -> Option<Tell> {
        if !self.paused || self.terminating {
            return None;
        }
        self.paused = false;
        Some(Tell::Resumed)
    }

    /// `onLowMemory` (`MainEvent::LowMemory`).
    #[must_use]
    pub const fn on_low_memory(&self) -> Option<Tell> {
        if self.terminating {
            None
        } else {
            Some(Tell::LowMemory)
        }
    }

    /// `onTrimMemory(level)`: told from the running-low level on (the plan's `release_caches`).
    #[must_use]
    pub const fn on_trim(&self, level: i32) -> Option<Tell> {
        if self.terminating || level < TRIM_MEMORY_RUNNING_LOW {
            None
        } else {
            Some(Tell::LowMemory)
        }
    }

    /// `onDestroy` (`MainEvent::Destroy`): the app that never heard `Paused` hears it first, then the last word.
    pub fn on_destroy(&mut self) -> [Option<Tell>; 2] {
        if self.terminating {
            return [None, None];
        }
        let paused = self.on_pause();
        self.terminating = true;
        [paused, Some(Tell::WillTerminate)]
    }
}

/// Is the person at this app? Its activity is resumed AND its window has the input focus: over the notification shade, a
/// dialog of the system or beside the other app of a split screen it is resumed, and not used.
///
/// Android tells the two apart and in no fixed order (`onPause`, then the focus goes, or the other way round), so each is
/// kept by itself. An activity that starts has both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InFront {
    paused: bool,
    unfocused: bool,
}

impl InFront {
    /// `onPause` (`true`) or `onResume`. Answers whether the person is at the app now.
    pub fn paused(&mut self, paused: bool) -> bool {
        self.paused = paused;
        self.is()
    }

    /// `onWindowFocusChanged`. Answers whether the person is at the app now.
    pub fn focused(&mut self, focused: bool) -> bool {
        self.unfocused = !focused;
        self.is()
    }

    const fn is(self) -> bool {
        !self.paused && !self.unfocused
    }
}

#[cfg(test)]
#[path = "lifecycle_test.rs"]
mod tests;
