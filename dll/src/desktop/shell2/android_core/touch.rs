//! Maps Android touch gesture phases to mouse events mirrored into the layout engine.
//!
//! Most `MotionEvent` phases map 1:1; `ACTION_CANCEL` (gesture aborted by system shade, back
//! navigation, or focus loss) must release the button outside any hit target so it does not trigger
//! a click on the node under the finger.

/// A phase of a `MotionEvent`, as the shell reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The first finger landed (`ACTION_DOWN`).
    Down,
    /// A further finger landed (`ACTION_POINTER_DOWN`).
    PointerDown,
    /// A finger moved (`ACTION_MOVE`).
    Move,
    /// A mouse or a stylus hovers (`ACTION_HOVER_MOVE`).
    HoverMove,
    /// A finger other than the last lifted (`ACTION_POINTER_UP`).
    PointerUp,
    /// The last finger lifted (`ACTION_UP`).
    Up,
    /// The system aborted the gesture (`ACTION_CANCEL`).
    Cancel,
    /// Anything else (scroll, button press, ...).
    Other,
}

/// Where the engine's hit test is taken for the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTest {
    /// At the mouse: the node under the finger gets the event.
    AtCursor,
    /// Nowhere: the pointer left, no node is under it and the hover chain is cleared (what a mouse
    /// leaving the window does on every desktop shell).
    Nowhere,
}

/// What a phase does to the mirrored mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseEffect {
    /// The left button: `Some(down)` to set it, `None` to leave it.
    pub left_down: Option<bool>,
    /// The pointer leaves the window (the cursor is out of the window at its last position).
    pub pointer_leaves: bool,
    /// Where the hit test is taken.
    pub hit_test: HitTest,
    /// The event may start or continue a scroll (a pan).
    pub may_scroll: bool,
}

/// The effect of `phase`. `primary_lifting` is true when the finger that lifts is the primary one (the
/// one the mouse mirrors): the primary lifting while others stay down is a mouse release.
#[must_use]
pub const fn mouse_effect(phase: Phase, primary_lifting: bool) -> MouseEffect {
    match phase {
        Phase::Down => MouseEffect {
            left_down: Some(true),
            pointer_leaves: false,
            hit_test: HitTest::AtCursor,
            may_scroll: true,
        },
        Phase::Up => MouseEffect {
            left_down: Some(false),
            pointer_leaves: false,
            hit_test: HitTest::AtCursor,
            may_scroll: true,
        },
        // Gesture aborted: release button off-target (`HitTest::Nowhere`) to suppress clicks and
        // clear hover while letting scroll physics finish the pan.
        Phase::Cancel => MouseEffect {
            left_down: Some(false),
            pointer_leaves: true,
            hit_test: HitTest::Nowhere,
            may_scroll: true,
        },
        Phase::PointerUp => MouseEffect {
            left_down: if primary_lifting { Some(false) } else { None },
            pointer_leaves: false,
            hit_test: HitTest::AtCursor,
            may_scroll: true,
        },
        Phase::PointerDown | Phase::Move | Phase::HoverMove | Phase::Other => MouseEffect {
            left_down: None,
            pointer_leaves: false,
            hit_test: HitTest::AtCursor,
            may_scroll: true,
        },
    }
}

/// `InputDevice.SOURCE_CLASS_JOYSTICK`: the class bit of `SOURCE_JOYSTICK` (0x01000010), the source of a pad's
/// sticks, triggers and hat.
pub const SOURCE_CLASS_JOYSTICK: u32 = 0x0000_0010;

/// Returns whether `source` (`AInputEvent_getSource`) is a gamepad axis source, excluded from
/// touch pointer handling (handled separately by `AzulGamepad.onMotion`).
#[must_use]
pub const fn is_a_pad_stick(source: u32) -> bool {
    source & SOURCE_CLASS_JOYSTICK != 0
}

#[cfg(test)]
#[path = "touch_test.rs"]
mod tests;
