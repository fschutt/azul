//! Row-band damage tracking for CPU frame presentation on `ANativeWindow`.
//!
//! `ANativeWindow_lock` preserves pixels outside `inOutDirtyBounds` across rotating
//! surface buffers when buffer size and format match, and expands `inOutDirtyBounds` to the
//! region the caller must redraw. This module merges all render damage since the last
//! present into one bounding row band (row-granular blit) and reports the lock/write plan.

/// Rows `top..bottom` of a frame, device pixels, `top < bottom`.
pub type Rows = (u32, u32);

/// What changed in the frame, in rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowDamage {
    /// No rows changed; the previous frame remains valid.
    #[default]
    Nothing,
    /// These rows, and no others.
    Rows {
        /// First changed row.
        top: u32,
        /// One past the last changed row.
        bottom: u32,
    },
    /// Everything, or not known: the first frame, a new size, a new surface.
    Full,
}

impl RowDamage {
    /// Bounding row band for physical device-pixel rects `(x, y, width, height)`,
    /// ignoring empty or zero-area rects.
    #[must_use]
    pub fn from_rects(rects: &[(u32, u32, u32, u32)]) -> Self {
        let mut damage = Self::Nothing;
        for &(_, y, width, height) in rects {
            if width == 0 || height == 0 {
                continue;
            }
            damage.merge(Self::Rows {
                top: y,
                bottom: y.saturating_add(height),
            });
        }
        damage
    }

    /// Add `other`: the union, as one band. `Full` absorbs everything.
    pub fn merge(&mut self, other: Self) {
        *self = match (*self, other) {
            (Self::Full, _) | (_, Self::Full) => Self::Full,
            (Self::Nothing, rows) | (rows, Self::Nothing) => rows,
            (
                Self::Rows { top, bottom },
                Self::Rows {
                    top: other_top,
                    bottom: other_bottom,
                },
            ) => Self::Rows {
                top: top.min(other_top),
                bottom: bottom.max(other_bottom),
            },
        };
    }
}

/// What to do for one present.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentPlan {
    /// The size of the frame in device pixels.
    pub frame_px: (u32, u32),
    /// The surface's buffers must be told this size (`ANativeWindow_setBuffersGeometry`) before the
    /// lock: it is not the one it holds.
    pub set_geometry: bool,
    /// The rows to hand to `ANativeWindow_lock` as the dirty region, or `None`: lock without one and
    /// write every row.
    pub dirty: Option<Rows>,
}

/// What the shell remembers between two presents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentState {
    /// Everything that changed since the last frame posted to this surface: the damage of every render
    /// in between (one regeneration may render several times), not only the last one.
    pending: RowDamage,
    /// The size of the last frame rendered.
    frame_px: Option<(u32, u32)>,
    /// Size of the last frame posted to the current surface, or `None` if unposted.
    posted_px: Option<(u32, u32)>,
    /// What `ANativeWindow_setBuffersGeometry` was last told for the current surface.
    geometry_px: Option<(u32, u32)>,
}

impl Default for PresentState {
    fn default() -> Self {
        Self::new()
    }
}

impl PresentState {
    /// Empty state before any frame is rendered or posted (first frame writes all rows).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            pending: RowDamage::Full,
            frame_px: None,
            posted_px: None,
            geometry_px: None,
        }
    }

    /// A frame of `frame_px` pixels was rendered, and `damage` of it changed since the render before.
    /// A frame of another size has no pixels in common with the one before: it is whole.
    pub fn note_render(&mut self, frame_px: (u32, u32), damage: RowDamage) {
        if self.frame_px != Some(frame_px) {
            self.pending = RowDamage::Full;
        } else {
            self.pending.merge(damage);
        }
        self.frame_px = Some(frame_px);
    }

    /// Resets surface state after creation, replacement, or rotation (`InitWindow`/`TerminateWindow`),
    /// forcing a full redraw and geometry reconfiguration.
    pub fn surface_changed(&mut self) {
        self.pending = RowDamage::Full;
        self.posted_px = None;
        self.geometry_px = None;
    }

    /// The system wants the window's content again (`RedrawNeeded`: a resume, a compositor that lost
    /// its state), whatever changed.
    pub fn redraw_needed(&mut self) {
        self.pending = RowDamage::Full;
        self.posted_px = None;
    }

    /// Whether a frame has been rendered at all.
    #[must_use]
    pub const fn has_frame(&self) -> bool {
        self.frame_px.is_some()
    }

    /// Computes the next [`PresentPlan`], or `None` when no frame exists or nothing changed.
    #[must_use]
    pub fn plan(&self) -> Option<PresentPlan> {
        let frame_px = self.frame_px?;
        let on_surface = self.posted_px == Some(frame_px);
        if on_surface && self.pending == RowDamage::Nothing {
            return None;
        }
        let dirty = match self.pending {
            // The surface carries the rest of the last frame over only when it has one of this size.
            RowDamage::Rows { top, bottom } if on_surface => Some((top, bottom.min(frame_px.1))),
            _ => None,
        };
        // Rows below the frame are no rows: a damage that lies outside it is no damage to carry.
        let dirty = dirty.filter(|&(top, bottom)| top < bottom);
        Some(PresentPlan {
            frame_px,
            set_geometry: self.geometry_px != Some(frame_px),
            dirty,
        })
    }

    /// The frame of `plan` was written and posted (`unlockAndPost` returned).
    pub fn posted(&mut self, plan: &PresentPlan) {
        self.posted_px = Some(plan.frame_px);
        self.geometry_px = Some(plan.frame_px);
        self.pending = RowDamage::Nothing;
    }

    /// Marks `ANativeWindow_setBuffersGeometry` as failed so geometry will be retried.
    pub fn geometry_failed(&mut self) {
        self.geometry_px = None;
    }
}

/// Returns whether an existing CPU frame matches `surface_px` exactly so it can be shown
/// immediately on resume (~130 ms faster than waiting for relayout), avoiding stretched output
/// after a rotation or size change.
#[must_use]
pub const fn retained_frame_fits(frame_px: Option<(u32, u32)>, surface_px: (u32, u32)) -> bool {
    match frame_px {
        Some((w, h)) => w == surface_px.0 && h == surface_px.1 && w > 0 && h > 0,
        None => false,
    }
}

/// The rows to write after the lock answered: the region it returned (it may be larger than the one
/// asked for, and is the whole buffer when it could not carry the last frame over), or every row when
/// none was asked for. Clamped to the buffer's `buffer_height` rows.
#[must_use]
pub fn rows_to_write(plan: &PresentPlan, returned: Option<Rows>, buffer_height: u32) -> Rows {
    let (top, bottom) = match (plan.dirty, returned) {
        (Some(_), Some(rows)) => rows,
        _ => (0, buffer_height),
    };
    (top.min(buffer_height), bottom.min(buffer_height))
}

#[cfg(test)]
#[path = "present_test.rs"]
mod tests;
