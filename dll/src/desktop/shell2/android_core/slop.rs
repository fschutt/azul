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

    /// The contact stopped a list that was rolling: it is no tap any more, and it pans from its first move, without a
    /// slop, as the system's own lists do. Answers whether it is a finger; a mouse or a stylus still clicks.
    pub fn caught_a_roll(&mut self) -> bool {
        let finger = !matches!(self.contact, Contact::Free);
        if finger {
            self.contact = Contact::Pan;
        }
        finger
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

    /// Does the lift of the contact at `lift` still owe the pan a move?
    ///
    /// `ACTION_UP` is a sample of its own: Android documents its coordinates as "the final release location as
    /// well as any intermediate points since the last down or move event". A finger that rests when it lifts
    /// reports the place of its last move, but a swipe that is injected (`adb shell input swipe`, an accessibility
    /// gesture) sends the moves its loop had time for and then the lift at the END of the path: on a phone whose app
    /// takes a second a frame that is one move, or none, and the rest of the path is in the lift only.
    ///
    /// `last` is where the pan was fed to (`None`: no pan tracks this finger). The answer is `true` when the lift
    /// is more than [`LIFT_EPSILON_DP`] away from there and is not a tap: a contact that never left the slop
    /// stays a tap, a lift beyond the slop is itself the move that starts the pan.
    #[must_use]
    pub fn lift_owes_a_move(&self, lift: (f32, f32), last: Option<(f32, f32)>) -> bool {
        let Some(last) = last else {
            return false;
        };
        let (dx, dy) = (lift.0 - last.0, lift.1 - last.1);
        let away = (dx * dx + dy * dy).sqrt();
        // not `away <= EPSILON`: a NaN position is no move
        if away.is_nan() || away <= LIFT_EPSILON_DP {
            return false;
        }
        match self.contact {
            Contact::Candidate { down, slop } => {
                let (ex, ey) = (lift.0 - down.0, lift.1 - down.1);
                (ex * ex + ey * ey).sqrt() > slop
            }
            Contact::Pan | Contact::Free => true,
        }
    }
}

/// A lift that far from where the pan was last fed (dp) is a sample the pan has not seen.
pub const LIFT_EPSILON_DP: f32 = 0.5;

#[cfg(test)]
#[path = "slop_test.rs"]
mod tests;

#[cfg(test)]
#[path = "slop_lift_test.rs"]
mod lift_tests;
