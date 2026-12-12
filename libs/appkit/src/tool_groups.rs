//! The folded groups of a sidebar's tools zone, kept by the app.
//!
//! The sidebar owns no state. A group of tools folds when its title is pressed, the sidebar reports it
//! (`SidebarEventKind::ToolGroupToggled`), and the app keeps which groups are folded and hands them back.
//! This is that bit of state. An app needs three lines:
//!
//! ```ignore
//! state.tool_groups = ToolGroups::default();                                  // the field: every group starts open
//! SidebarEventKind::ToolGroupToggled => state.tool_groups.set_open(event.index, event.expand),   // the handler
//! sidebar.with_closed_groups(state.tool_groups.bits())                        // the build
//! ```
//!
//! A group is named by its place among the groups of the zone, counted from 0, as the sidebar counts them. The state
//! holds 64 groups. A group past the 64th never folds.

/// Which groups of the tools zone are folded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ToolGroups {
    closed: u64,
}

impl ToolGroups {
    /// The state saved as `bits` (what [`Self::bits`] gave).
    #[must_use]
    pub const fn from_bits(bits: u64) -> Self {
        Self { closed: bits }
    }

    /// The state as the sidebar takes it (`Sidebar::with_closed_groups`) and as an app saves it: bit n is the n-th group.
    #[must_use]
    pub const fn bits(self) -> u64 {
        self.closed
    }

    /// Whether the group `ordinal` is folded.
    #[must_use]
    pub const fn is_closed(self, ordinal: usize) -> bool {
        ordinal < 64 && (self.closed >> ordinal) & 1 == 1
    }

    /// The group `ordinal` is open (`open`) or folded now: what the event's `index` and `expand` ask.
    pub const fn set_open(&mut self, ordinal: usize, open: bool) {
        if ordinal >= 64 {
            return;
        }
        let bit = 1_u64 << ordinal;
        if open {
            self.closed &= !bit;
        } else {
            self.closed |= bit;
        }
    }
}

#[cfg(test)]
#[path = "tool_groups_test.rs"]
mod tool_groups_test;
