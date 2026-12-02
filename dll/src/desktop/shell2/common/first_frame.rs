//! First-frame initial layout gating.
//!
//! New windows start with one pending initial layout (`RegenerationState::pending_initial`) run by
//! the constructor or first loop turn. The first frame builds its display list from that layout
//! without triggering a redundant rebuild.

/// Returns `true` when the first frame must run layout because neither an initial layout nor a
/// display list exists yet. Subsequent frames only re-layout on explicit refresh or resize requests.
#[must_use]
pub const fn first_frame_owes_layout(display_list_initialized: bool, layout_exists: bool) -> bool {
    !display_list_initialized && !layout_exists
}

#[cfg(test)]
#[path = "first_frame_test.rs"]
mod first_frame_test;
