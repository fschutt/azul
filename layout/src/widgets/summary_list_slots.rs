//! The slots of a virtualised [`SummaryList`](super::SummaryList) whose rows have FIXED heights:
//! where every row of the WHOLE list stands, so that a scroll offset names the row at the top
//! edge exactly and the spacers of any window add up to the height of the whole list (the list
//! does not jump when the window slides).
//!
//! A list is `total` slots, top to bottom. A slot is a message row (`row_height` tall) or a group
//! strip (`group_height` tall); the strips stand at the slots the app names. Every length here is
//! NOMINAL px: the px at text scale 1.0. The widget draws rows, strips and spacers in `rem`, so
//! they grow with the system's text size, and a scroll offset arrives in real px: it is divided
//! by the scale the rows really have (measured from a rendered row) before it is looked up.
//!
//! Pure: no DOM, no callbacks, nothing global.

use alloc::vec::Vec;

/// The px of one `rem` at text scale 1.0 (the engine's default root font size): what a nominal
/// length is divided by to be drawn in `rem`.
pub(crate) const ROOT_PX: f64 = 16.0;

/// The most group strips one list takes; the strips past it are dropped (a list has a handful of
/// date groups, not tens of thousands) and the widget says so once.
pub(crate) const MAX_GROUP_SLOTS: usize = 65_536;

/// Where every slot of a list stands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SlotMap {
    /// A message row's height, nominal px.
    row_height: f64,
    /// A group strip's height, nominal px.
    group_height: f64,
    /// The slots of the group strips, ascending, each below `total`.
    groups: Vec<usize>,
    /// The number of slots in the whole list (strips and rows).
    total: usize,
    /// How many of the strips the app named were dropped (past [`MAX_GROUP_SLOTS`]).
    dropped: usize,
}

impl SlotMap {
    /// The map of a list of `total` slots whose rows are `row_height` tall and whose strips,
    /// `group_height` tall, stand at `slots`. A height of 0 is read as 1; a slot at or past
    /// `total` is no slot of the list, and a slot named twice is one strip.
    #[must_use]
    pub(crate) fn new(row_height: usize, group_height: usize, slots: &[u64], total: usize) -> Self {
        let mut groups: Vec<usize> = slots
            .iter()
            .filter_map(|slot| usize::try_from(*slot).ok())
            .filter(|slot| *slot < total)
            .collect();
        groups.sort_unstable();
        groups.dedup();
        let dropped = groups.len().saturating_sub(MAX_GROUP_SLOTS);
        groups.truncate(MAX_GROUP_SLOTS);
        Self {
            row_height: row_height.max(1) as f64,
            group_height: group_height.max(1) as f64,
            groups,
            total,
            dropped,
        }
    }

    /// How many strips the app named past [`MAX_GROUP_SLOTS`] (dropped).
    #[must_use]
    pub(crate) const fn dropped(&self) -> usize {
        self.dropped
    }

    /// The number of slots in the list.
    #[must_use]
    pub(crate) const fn total(&self) -> usize {
        self.total
    }

    /// Whether `slot` is a group strip.
    #[must_use]
    pub(crate) fn is_group(&self, slot: usize) -> bool {
        self.groups.binary_search(&slot).is_ok()
    }

    /// Where `slot` starts, from the top of the list, in nominal px; a slot past the end is the
    /// list's height.
    #[must_use]
    pub(crate) fn top_of(&self, slot: usize) -> f64 {
        let slot = slot.min(self.total);
        let strips = self.groups.partition_point(|group| *group < slot);
        (slot - strips) as f64 * self.row_height + strips as f64 * self.group_height
    }

    /// The height of `slot` itself, nominal px.
    #[must_use]
    pub(crate) fn height_of(&self, slot: usize) -> f64 {
        if self.is_group(slot) {
            self.group_height
        } else {
            self.row_height
        }
    }

    /// The height of the whole list, nominal px.
    #[must_use]
    pub(crate) fn total_height(&self) -> f64 {
        self.top_of(self.total)
    }

    /// The slot the point `y` (nominal px from the top of the list) lies in: the last slot that
    /// starts at or above `y`. Above the top, or no number: slot 0; at or below the bottom:
    /// `total`, the empty tail.
    #[must_use]
    pub(crate) fn index_at(&self, y: f64) -> usize {
        if self.total == 0 || y.is_nan() || y <= 0.0 {
            return 0;
        }
        if y >= self.total_height() {
            return self.total;
        }
        let (mut low, mut high) = (0_usize, self.total - 1);
        while low < high {
            let middle = low + (high - low).div_ceil(2);
            if self.top_of(middle) <= y {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        low
    }

    /// The slots in view, `[first, end)`, in a scroll box `viewport` px tall scrolled `offset` px
    /// past the top (both real px) whose rows are drawn `scale` times their nominal size. `end` is
    /// one past the slot the bottom edge falls in, so a row straddling the bottom edge is in. No
    /// slots, or numbers that are none: `(0, 0)`; scrolled past the end: `(total, total)`.
    #[must_use]
    pub(crate) fn visible_range(&self, offset: f64, viewport: f64, scale: f64) -> (usize, usize) {
        let usable = scale.is_finite()
            && scale > 0.0
            && viewport.is_finite()
            && viewport > 0.0
            && offset.is_finite();
        if self.total == 0 || !usable {
            return (0, 0);
        }
        let top = offset.max(0.0) / scale;
        let first = self.index_at(top);
        if first >= self.total {
            return (self.total, self.total);
        }
        let end = (self.index_at(top + viewport / scale) + 1).min(self.total);
        (first, end)
    }

    /// The height, nominal px, that stands in for the slots above a window that starts at `first`.
    #[must_use]
    pub(crate) fn above(&self, first: usize) -> f64 {
        self.top_of(first)
    }

    /// The height, nominal px, that stands in for the slots below a window that ends before `end`.
    #[must_use]
    pub(crate) fn below(&self, end: usize) -> f64 {
        (self.total_height() - self.top_of(end)).max(0.0)
    }

    /// How many message rows a box `viewport` px tall (real px) shows at once when its rows are
    /// drawn `scale` times their nominal size: what `PageUp` and `PageDown` move by; at least one.
    #[must_use]
    pub(crate) fn page(&self, viewport: f64, scale: f64) -> usize {
        let row = self.row_height * scale;
        if !(row.is_finite() && row > 0.0 && viewport.is_finite() && viewport > 0.0) {
            return 1;
        }
        ((viewport / row).floor() as usize).max(1)
    }
}

/// The scale a rendered row gives the nominal sizes: the row's real height over its nominal one.
/// 1 where nothing was measured or the measure is no sensible number (a zero-height row of a
/// box that is not laid out yet), and never outside 0.25 to 8 (the engine's text scales are 0.5
/// to 4).
#[must_use]
pub(crate) fn measured_scale(real: Option<f32>, nominal: usize) -> f64 {
    match real {
        Some(real) if real.is_finite() && real > 0.0 && nominal > 0 => {
            (f64::from(real) / nominal as f64).clamp(0.25, 8.0)
        }
        _ => 1.0,
    }
}

#[cfg(test)]
#[path = "summary_list_slots_test.rs"]
mod summary_list_slots_test;
