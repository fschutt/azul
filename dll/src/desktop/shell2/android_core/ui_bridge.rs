//! Lock-free/mutex-backed bridge between the Android UI thread and the `android_main` event loop.
//!
//! Java callbacks (`InputConnection`, insets, gestures, accessibility) run on the UI thread while
//! `android_main` owns the `AndroidWindow`. A leaked [`UiQueues`] instance queues UI events and
//! exposes an [`ImeMirror`] snapshot published each frame, with bounded waits on IME reads to
//! avoid deadlocks when the loop is busy or backgrounded.

use std::{
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering},
        Condvar, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

use super::ime::ImeMirror;

/// Gesture recognized by Android detectors, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RawGesture {
    /// `GestureDetector.onDoubleTap`.
    DoubleTap,
    /// `GestureDetector.onLongPress` at a point.
    LongPress { x: f32, y: f32, duration_ms: i64 },
    /// `GestureDetector.onFling`: 0 up, 1 down, 2 left, 3 right (`GestureDirection`).
    Swipe { direction: i32 },
    /// `ScaleGestureDetector`: cumulative scale factor since pinch start.
    Pinch {
        scale: f32,
        center_x: f32,
        center_y: f32,
        initial_distance: f32,
        current_distance: f32,
        duration_ms: i64,
        began: bool,
        ended: bool,
    },
    /// The two-finger rotation: the turn since the last update, radians, clockwise positive.
    Rotation { angle: f32, center_x: f32, center_y: f32, duration_ms: i64 },
}

/// What the UI thread tells the loop, in the order it happened.
#[derive(Debug, Clone, PartialEq)]
pub enum UiEvent {
    /// `InputConnection.commitText`.
    Commit(String),
    /// `InputConnection.setComposingText`: Android's own cursor convention (`> 0` counts from the end
    /// of the composing text, `<= 0` from its start).
    SetComposing { text: String, cursor: i32 },
    /// `InputConnection.finishComposingText`.
    FinishComposing,
    /// `InputConnection.deleteSurroundingText`, in UTF-16 units.
    DeleteSurrounding { before: i32, after: i32 },
    /// The floating toolbar: 0 cut, 1 copy, 2 paste, 3 select all.
    SelectionAction(i32),
    /// `View.onPointerCaptureChange`.
    PointerCapture(bool),
    /// `View.onCapturedPointerEvent`: a delta of a captured mouse or touchpad.
    RawMotion { dx: f32, dy: f32, device: i32 },
    /// `View.onApplyWindowInsets` in physical pixels (separating IME from system bars).
    Insets { top: i32, bottom: i32, left: i32, right: i32, ime: i32 },
    /// Display features (cutouts, rounded corners, system bars, fingerprint sensor) from `NativeTextBridge.featuresArray` in physical pixels.
    DisplayFeatures(Vec<i32>),
    /// A recognized gesture.
    Gesture(RawGesture),
    /// `Activity.onTrimMemory(level)` (the `TRIM_MEMORY_*` of `ComponentCallbacks2`).
    TrimMemory(i32),
    /// The system's Back key or gesture (`Activity.onBackPressed`, the API 33+ `OnBackInvokedCallback`): the app
    /// is asked first, then a popup or a pushed view, and only then does the activity leave
    /// ([`PlatformWindow::press_back`](crate::desktop::shell2::common::event::PlatformWindow::press_back)).
    Back,
    /// The alarm of the app's background service rang (`AzulBackground`): look for news.
    CheckNow,
}

/// The inbox and the mirror. Everything is behind a lock or an atomic.
pub struct UiQueues {
    /// Set when `android_main` exits; entry points then return defaults and drop incoming events.
    closed: AtomicBool,
    /// The device's night mode as the activity last reported it: 0 none pending, 1 light, 2 dark.
    theme: AtomicI32,
    /// Pending soft-keyboard request since last drain (-1 = none, 0 = hide, 1 = show).
    keyboard: AtomicI32,
    /// Events pushed by the UI thread, oldest first.
    events: Mutex<Vec<UiEvent>>,
    /// The number of events ever pushed.
    pushed: AtomicU64,
    /// The mirror the loop published and the number of pushed events it had applied by then.
    mirror: Mutex<Published>,
    /// Signaled when a new mirror snapshot is published.
    published: Condvar,
}

/// What the loop last published for the IME.
struct Published {
    /// Events pushed before this mirror was made had been applied.
    applied: u64,
    mirror: ImeMirror,
}

impl Default for UiQueues {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for UiQueues {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("UiQueues")
            .field("closed", &self.is_closed())
            .field("pushed", &self.pushed())
            .field("published_through", &self.published_through())
            .finish_non_exhaustive()
    }
}

/// Locks a `Mutex`, recovering from poison because internal operations do not panic while holding it.
fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl UiQueues {
    /// How long a read of the mirror waits for the loop to have seen an event that was pushed before
    /// it. An IME asks within microseconds of a commit; the loop's tick is 16 ms.
    pub const READ_WAIT: Duration = Duration::from_millis(40);

    /// Empty queues, open.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            closed: AtomicBool::new(false),
            theme: AtomicI32::new(0),
            keyboard: AtomicI32::new(-1),
            events: Mutex::new(Vec::new()),
            pushed: AtomicU64::new(0),
            mirror: Mutex::new(Published {
                applied: 0,
                mirror: ImeMirror {
                    active: false,
                    text: String::new(),
                    caret: 0,
                    selected: None,
                    selection_rect: None,
                    hints: 0,
                    composing: false,
                },
            }),
            published: Condvar::new(),
        }
    }

    /// Marks the bridge closed after `android_main` exits, clearing queued events and waking waiting readers.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        locked(&self.events).clear();
        self.published.notify_all();
    }

    /// Whether `android_main` has ended.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    // UI thread -> loop

    /// Queue an event for the loop. Dropped when the loop has ended.
    pub fn push(&self, event: UiEvent) {
        if self.is_closed() {
            return;
        }
        let mut events = locked(&self.events);
        events.push(event);
        self.pushed.fetch_add(1, Ordering::AcqRel);
    }

    /// Records pending device night mode (`1` = light, `2` = dark; other values ignored).
    pub fn set_theme(&self, night_mode: i32) {
        if !self.is_closed() && matches!(night_mode, 1 | 2) {
            self.theme.store(night_mode, Ordering::Release);
        }
    }

    // Loop side

    /// Drains queued events in FIFO order along with the monotonic `pushed` count to pass to [`Self::publish`].
    pub fn drain(&self) -> (Vec<UiEvent>, u64) {
        let mut events = locked(&self.events);
        let pushed = self.pushed.load(Ordering::Acquire);
        (core::mem::take(&mut *events), pushed)
    }

    /// Returns `true` if queued UI events are awaiting drain.
    #[must_use]
    pub fn has_events(&self) -> bool {
        !locked(&self.events).is_empty()
    }

    /// Take the pending night mode: `0` when none, else `1` light or `2` dark.
    pub fn take_theme(&self) -> i32 {
        self.theme.swap(0, Ordering::AcqRel)
    }

    /// Queues a soft-keyboard visibility request; applied after the next mirror publish (last call wins).
    pub fn request_keyboard(&self, visible: bool) {
        self.keyboard.store(i32::from(visible), Ordering::Release);
    }

    /// Consumes the pending keyboard request; called after publishing [`ImeMirror`] so `onCreateInputConnection`
    /// sees the current field.
    pub fn take_keyboard_request(&self) -> Option<bool> {
        match self.keyboard.swap(-1, Ordering::AcqRel) {
            -1 => None,
            wanted => Some(wanted != 0),
        }
    }

    /// The number of events pushed so far.
    #[must_use]
    pub fn pushed(&self) -> u64 {
        self.pushed.load(Ordering::Acquire)
    }

    /// The `applied` number of the mirror last published (what [`Self::drain`] returned for it).
    #[must_use]
    pub fn published_through(&self) -> u64 {
        locked(&self.mirror).applied
    }

    /// Publish the mirror the IME reads. `applied` is the count [`Self::drain`] returned for the events
    /// the mirror reflects.
    pub fn publish(&self, applied: u64, mirror: ImeMirror) {
        let mut published = locked(&self.mirror);
        published.applied = applied;
        published.mirror = mirror;
        drop(published);
        self.published.notify_all();
    }

    // UI thread reads

    /// Returns the latest [`ImeMirror`], waiting up to [`Self::READ_WAIT`] for events pushed prior to this call to be applied.
    #[must_use]
    pub fn read_mirror(&self) -> ImeMirror {
        self.read_mirror_within(Self::READ_WAIT)
    }

    /// [`Self::read_mirror`] with an explicit bound.
    #[must_use]
    pub fn read_mirror_within(&self, wait: Duration) -> ImeMirror {
        if self.is_closed() {
            return ImeMirror::default();
        }
        let need = self.pushed();
        let deadline = Instant::now() + wait;
        let mut published = locked(&self.mirror);
        while published.applied < need && !self.is_closed() {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            published = self
                .published
                .wait_timeout(published, deadline - now)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        if self.is_closed() {
            return ImeMirror::default();
        }
        published.mirror.clone()
    }
}

#[cfg(test)]
#[path = "ui_bridge_test.rs"]
mod tests;
