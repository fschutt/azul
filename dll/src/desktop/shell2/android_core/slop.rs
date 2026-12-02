//! Touch slop classification (tap vs. pan) in logical pixels (= Android dp).
//!
//! Touch contacts start as tap candidates and transition to a pan only once displacement exceeds
//! [`TOUCH_SLOP_DP`] (8 dp, matching Android `ViewConfiguration`), keeping jittery taps anchored at
//! the landing point while leaving mouse, stylus, and eraser input unbuffered.

/// The distance a finger may wander before it is a pan, in dp (= the engine's logical pixels).
pub const TOUCH_SLOP_DP: f32 = 8.0;

/// The slop in physical pixels at a density scale (`density / 160`, `metrics::frame_factor`): 22 at 2.75.
#[must_use]
pub fn slop_px(scale: f32) -> f32 {
    TOUCH_SLOP_DP * scale
}

/// What a move of the contact is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Move {
    /// Still inside the slop: no pan, and the pointer stays where the contact landed.
    Hold,
    /// The move that crossed the slop: the pan starts, with this first delta (the displacement beyond the slop).
    Start {
        /// The first pan delta, logical pixels.
        delta: (f32, f32),
    },
    /// A pan under way, or a contact the slop does not apply to: the move is the pointer's and the pan's as it always was.
    Follow,
}

/// Result of lifting a contact.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lift {
    /// Tap (or non-slop pointer) triggering a click at `at` (`Some(landing_pos)` for touch,
    /// `None` for non-slop pointers).
    Click {
        /// The landing position of a tap candidate.
        at: Option<(f32, f32)>,
    },
    /// Pan gesture; release ends scrolling without triggering a click.
    Pan,
}

impl Lift {
    /// Whether this is a FINGER's tap: a contact the slop applies to, lifted inside it. A finger leaves nothing under
    /// it once it is gone (touch has no hover), so the control it tapped is not hovered any more; a mouse or a
    /// stylus still points where it is.
    #[must_use]
    pub const fn is_a_finger_tap(self) -> bool {
        matches!(self, Self::Click { at: Some(_) })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Contact {
    /// No contact, or one the slop does not apply to.
    #[default]
    Free,
    /// Down and not yet past the slop.
    Candidate {
        down: (f32, f32),
        slop: f32,
    },
    /// Past the slop, for good.
    Pan,
}

/// The slop state of the primary contact.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TapSlop {
    contact: Contact,
}

impl TapSlop {
    /// Starts tracking a contact at `pos` (`applies == false` for mouse, stylus, or eraser;
    /// non-positive or `NaN` `slop` falls back to [`TOUCH_SLOP_DP`]).
    pub fn down(&mut self, applies: bool, pos: (f32, f32), slop: f32) {
        self.contact = if applies {
            Contact::Candidate {
                down: pos,
                slop: if slop > 0.0 { slop } else { TOUCH_SLOP_DP },
            }
        } else {
            Contact::Free
        };
    }

    /// The contact moved to `pos`.
    pub fn moved(&mut self, pos: (f32, f32)) -> Move {
        let Contact::Candidate { down, slop } = self.contact else {
            return Move::Follow;
        };
        let (dx, dy) = (pos.0 - down.0, pos.1 - down.1);
        let distance = (dx * dx + dy * dy).sqrt();
        // `>`, as Android's `Math.abs(delta) > mTouchSlop`: exactly the slop is still a tap
        if distance.is_nan() || distance <= slop {
            return Move::Hold;
        }
        self.contact = Contact::Pan;
        let beyond = (distance - slop) / distance;
        Move::Start {
            delta: (dx * beyond, dy * beyond),
        }
    }

    /// The contact lifted: what its release is. The state is reset.
    pub fn up(&mut self) -> Lift {
        match core::mem::take(&mut self.contact) {
            Contact::Candidate { down, .. } => Lift::Click { at: Some(down) },
            Contact::Free => Lift::Click { at: None },
            Contact::Pan => Lift::Pan,
        }
    }

    /// Cancels the active gesture and resets contact state.
    pub fn cancel(&mut self) {
        self.contact = Contact::Free;
    }
}

#[cfg(test)]
#[path = "slop_test.rs"]
mod tests;
