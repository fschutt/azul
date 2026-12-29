//! Host-testable Android shell logic (pure `std`, no NDK or Android target required).
//!
//! Covers presentation state, `ANativeWindow_lock` planning, lifecycle state transitions,
//! density-to-pixel conversions, and Java UI-thread/loop-thread queues.

pub mod a11y_refresh;
#[cfg(feature = "a11y")]
pub mod a11y_wire;
pub mod bars;
pub mod clip_answer;
pub mod display;
pub mod first_picture;
pub mod ime;
pub mod ime_edit;
pub mod keys;
pub mod lifecycle;
pub mod metrics;
pub mod off_screen;
pub mod present;
pub mod slop;
pub mod touch;
pub mod ui_bridge;
