//! The first finger on a touch screen is the mouse of its window: it presses where it lands and releases where it lifts, so a
//! tap on a button is a click. Every platform goes through here, so that a tap means the same on each of them:
//!
//! - Wayland, X11 and the headless window hear of ONE finger at a time and call [`contact`], which also scrolls (`finger_pan`);
//! - Android and iOS hear of all fingers at once and keep their own list of them; they call [`tell_the_mouse`], do what is
//!   theirs in between (the pan that scrolls), and call [`deliver`].
//!
//! Three rules hold everywhere:
//!
//! - The click goes to the node under the FINGER (and to the surface it touches, a menu as well as a window), at the place
//!   where it landed: a finger trembles, and a move of a few pixels is still a tap (`android_core::slop`).
//! - A finger that has moved further than that scrolls or drags. Its lift releases the button over nothing, so it clicks nothing.
//! - Touch has no hover. When the finger is gone the pointer leaves too, or the tapped button would keep its hover colours.
//!
//! Windows is the one system that is not here: it makes the mouse events for the first finger itself, and tells the lift of the
//! finger first and the release of the button after it. Only when that release does not come it asks for [`the_button_is_lost`],
//! and for a finger whose lift does not come, for [`the_finger_is_lost`].

use std::collections::{BTreeMap, BTreeSet};

use azul_core::{
    events::{MouseButton, MouseButtonState, PointerSource, ProcessEventResult},
    geom::LogicalPosition,
    task::Instant,
    window::{
        touch_point_key, CursorPosition, TouchPoint, TouchPointVec, TouchToolType,
        PRIMARY_POINTER_SEAT,
    },
};
use azul_layout::managers::hover::InputPointId;

use super::{
    event::{CommonWindowState, PlatformWindow},
    finger_pan::{self, Down, EventTime, PanStep},
};
use crate::desktop::shell2::android_core::slop::{Lift, Move, TapSlop, TOUCH_SLOP_DP};

/// What happens to a finger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPhase {
    /// It landed.
    Began,
    /// It moved.
    Moved,
    /// It lifted.
    Ended,
    /// The system took it away (the notification shade, an incoming call, a gesture of the compositor). It is no tap.
    Cancelled,
}

/// Where the mouse goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CursorPlan {
    /// To the first finger.
    Follow,
    /// Where it is: another finger moved, or the first one still only trembles.
    Stay,
    /// To where the tap landed, whatever the finger did since.
    At((f32, f32)),
    /// Out of the window: the gesture ended without a click.
    Leave,
}

/// Where the hit test of the mouse is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitPlan {
    /// Where the plan puts the mouse.
    AtCursor,
    /// Nowhere: no node is under the mouse, so a release clicks none.
    Nowhere,
    /// The hit test before this one stands (the mouse did not move).
    Keep,
}

/// What a finger does to the mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MousePlan {
    /// The left button: `Some(down)` to set it, `None` to leave it.
    pub left_down: Option<bool>,
    /// The cursor.
    pub cursor: CursorPlan,
    /// The hit test.
    pub hit: HitPlan,
    /// The mouse leaves once the click has been told: a finger that tapped is gone and leaves nothing under it. A pass of its
    /// own follows the click, for the leave and its restyle.
    pub leaves_after: bool,
}

/// What `phase` does to the mouse. Only the first finger moves it (`first_in_set`); `slop_move` and `lift` say whether that
/// finger is still a tap.
#[must_use]
pub fn mouse_plan(
    phase: TouchPhase,
    first_in_set: bool,
    slop_move: Option<Move>,
    lift: Option<Lift>,
) -> MousePlan {
    const NOTHING: MousePlan = MousePlan {
        left_down: None,
        cursor: CursorPlan::Stay,
        hit: HitPlan::Keep,
        leaves_after: false,
    };
    const RELEASED_OVER_NOTHING: MousePlan = MousePlan {
        left_down: Some(false),
        cursor: CursorPlan::Leave,
        hit: HitPlan::Nowhere,
        leaves_after: false,
    };
    if !first_in_set {
        return NOTHING;
    }
    match phase {
        TouchPhase::Began => MousePlan {
            left_down: Some(true),
            cursor: CursorPlan::Follow,
            hit: HitPlan::AtCursor,
            leaves_after: false,
        },
        TouchPhase::Moved => match slop_move {
            Some(Move::Hold) => NOTHING,
            Some(Move::Start { .. } | Move::Follow) | None => MousePlan {
                left_down: None,
                cursor: CursorPlan::Follow,
                hit: HitPlan::AtCursor,
                leaves_after: false,
            },
        },
        TouchPhase::Ended => match lift {
            Some(Lift::Pan) => RELEASED_OVER_NOTHING,
            Some(lift @ Lift::Click { at: Some(landed) }) => MousePlan {
                left_down: Some(false),
                cursor: CursorPlan::At(landed),
                hit: HitPlan::AtCursor,
                leaves_after: lift.is_a_finger_tap(),
            },
            Some(Lift::Click { at: None }) | None => MousePlan {
                left_down: Some(false),
                cursor: CursorPlan::Follow,
                hit: HitPlan::AtCursor,
                leaves_after: false,
            },
        },
        TouchPhase::Cancelled => RELEASED_OVER_NOTHING,
    }
}

/// What touches the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toucher {
    /// A finger. A few pixels of trembling are still a tap, and it leaves no hover behind.
    Finger,
    /// The tip of a pen, or a mouse that the system reports as a touch: it points exactly, and it stays where it points.
    Pointer,
    /// It presses no button: the palm of a hand, or a finger on a touchpad (the system moves the mouse for that one itself).
    PressesNothing,
}

impl From<TouchToolType> for Toucher {
    fn from(tool: TouchToolType) -> Self {
        match tool {
            TouchToolType::Finger | TouchToolType::Unknown => Self::Finger,
            TouchToolType::Stylus | TouchToolType::Eraser | TouchToolType::Mouse => Self::Pointer,
            TouchToolType::Palm => Self::PressesNothing,
        }
    }
}

/// One finger of an event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FingerAt {
    /// Its name (`azul_core::window::touch_point_key`).
    pub key: u64,
    /// Where it is in the window.
    pub at: LogicalPosition,
    /// What it is. Read when it lands.
    pub is: Toucher,
}

/// What becomes of the mouse when the finger is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAfter {
    /// Nothing points into the window any more: a phone has no mouse, and on X11 the server moves the one mouse there is to
    /// the finger.
    IsGone,
    /// The machine has a mouse of its own, which stayed where it was while the finger was down (Wayland): the wheel and the
    /// buttons go on working there without a move first.
    GoesBack,
}

/// What the system tells of the fingers of one seat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FingerEvent<'a> {
    /// The seat whose touch screen it is.
    pub seat_id: u64,
    /// What happened.
    pub phase: TouchPhase,
    /// The fingers it happened to.
    pub fingers: &'a [FingerAt],
    /// How many fingers of this seat were down before it.
    pub down_before: usize,
    /// How many are down after it.
    pub down_after: usize,
    /// How far a finger may move and still be a tap, in logical pixels.
    pub slop: f32,
    /// What becomes of the mouse when the finger is gone.
    pub mouse_after: MouseAfter,
}

/// The first finger of one seat's touch screen. The one that lands while no other is down is the first; one that lands later
/// never takes over, also not when the first has lifted (or the mouse would jump from one hand to the other).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FirstFinger {
    key: Option<u64>,
    tap: TapSlop,
    /// The touches that are down and press nothing: a finger that lands beside a resting palm is still the first.
    idle: BTreeSet<u64>,
    /// Where the mouse was when the finger landed ([`MouseAfter::GoesBack`]).
    mouse_was_at: Option<LogicalPosition>,
}

/// What [`tell_the_mouse`] did, for the shell's own pan and for [`deliver`].
#[must_use = "`deliver` tells the page what the finger did"]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Told {
    /// What the mouse did.
    pub mouse: MousePlan,
    /// The first finger moved: whether that is a pan. `None`: another finger moved, or none did.
    pub slop_move: Option<Move>,
    /// Where the first finger is, when the event is about it.
    pub first_at: Option<LogicalPosition>,
}

impl FirstFinger {
    /// Whether the first finger is down.
    #[must_use]
    pub const fn is_down(&self) -> bool {
        self.key.is_some()
    }

    /// Whether the touch `key` is down and presses nothing (a palm).
    #[must_use]
    pub fn is_idle(&self, key: u64) -> bool {
        self.idle.contains(&key)
    }

    /// Whether the lift at `lift` still owes the pan a move, see [`TapSlop::lift_owes_a_move`].
    #[must_use]
    pub fn lift_owes_a_move(&self, lift: (f32, f32), last: Option<(f32, f32)>) -> bool {
        self.tap.lift_owes_a_move(lift, last)
    }

    /// What `event` does to the mouse. `stop_the_list` is asked when the first finger lands: it stops a list that still rolls
    /// and says whether there was one. That finger presses nothing, because what is under it was flying past.
    pub fn step(&mut self, event: &FingerEvent<'_>, stop_the_list: impl FnOnce() -> bool) -> Told {
        let others = event.down_before.saturating_sub(self.idle.len());
        let lands_first = event.phase == TouchPhase::Began && others == 0;
        let mut phase = event.phase;
        if event.phase == TouchPhase::Began {
            if lands_first {
                // Whoever was the first before is gone, also when nobody told its lift.
                self.key = None;
                self.tap.cancel();
                if event.down_before == 0 {
                    self.idle.clear();
                }
            }
            for finger in event.fingers {
                if finger.is == Toucher::PressesNothing {
                    self.idle.insert(finger.key);
                } else if lands_first && self.key.is_none() {
                    self.key = Some(finger.key);
                    self.tap.down(
                        finger.is == Toucher::Finger,
                        (finger.at.x, finger.at.y),
                        event.slop,
                    );
                }
            }
            if lands_first && self.key.is_some() && stop_the_list() && self.tap.caught_a_roll() {
                phase = TouchPhase::Cancelled;
            }
        }

        let first_at = match event.phase {
            // A finger that lands later is nothing to the mouse.
            TouchPhase::Began if !lands_first => None,
            TouchPhase::Began | TouchPhase::Moved | TouchPhase::Ended | TouchPhase::Cancelled => {
                self.key
                    .and_then(|key| event.fingers.iter().find(|finger| finger.key == key))
                    .map(|finger| finger.at)
            }
        };
        let mut slop_move = None;
        let mut lift = None;
        // The last finger is gone and nobody told the lift of the first: the button must not stay down.
        let lost = match event.phase {
            TouchPhase::Ended | TouchPhase::Cancelled => {
                first_at.is_none() && self.key.is_some() && event.down_after == 0
            }
            TouchPhase::Began | TouchPhase::Moved => false,
        };
        if lost {
            phase = TouchPhase::Cancelled;
            self.tap.cancel();
        } else if let Some(at) = first_at {
            match event.phase {
                TouchPhase::Began => {}
                TouchPhase::Moved => slop_move = Some(self.tap.moved((at.x, at.y))),
                TouchPhase::Ended => lift = Some(self.tap.up()),
                TouchPhase::Cancelled => self.tap.cancel(),
            }
        }
        let mouse = mouse_plan(phase, first_at.is_some() || lost, slop_move, lift);

        match event.phase {
            TouchPhase::Ended | TouchPhase::Cancelled => {
                for finger in event.fingers {
                    self.idle.remove(&finger.key);
                }
                if first_at.is_some() || event.down_after == 0 {
                    self.key = None;
                }
                if event.down_after == 0 {
                    self.idle.clear();
                }
            }
            TouchPhase::Began | TouchPhase::Moved => {}
        }
        Told {
            mouse,
            slop_move,
            first_at,
        }
    }
}

/// The mouse of the seat left the window, maybe while a finger is down: there is no place to go back to
/// ([`MouseAfter::GoesBack`]).
pub fn the_mouse_left(common: &mut CommonWindowState, seat_id: u64) {
    if let Some(finger) = common.first_fingers.get_mut(&seat_id) {
        finger.mouse_was_at = None;
    }
}

/// The first finger of every seat (`CommonWindowState::first_fingers`).
pub type FirstFingers = BTreeMap<u64, FirstFinger>;

/// Moves and presses the mouse of the window as the first finger does, and takes the hit tests: the one of the mouse, and one
/// under every finger that landed or moved (for its touch events).
///
/// To be called after `snapshot_window_state_baseline` and after `touch_state` was changed. Then the shell may scroll; then
/// [`deliver`] tells the page.
pub fn tell_the_mouse<W: PlatformWindow>(window: &mut W, event: &FingerEvent<'_>) -> Told {
    let told = {
        let CommonWindowState {
            first_fingers,
            layout_window,
            ..
        } = window.get_common_mut();
        first_fingers
            .entry(event.seat_id)
            .or_default()
            .step(event, || {
                layout_window
                    .as_mut()
                    .is_some_and(|lw| lw.scroll_manager.catch_fling(Instant::now()))
            })
    };
    let the_fingers_are_gone = told.first_at.is_some() || event.down_after == 0;
    if event.phase == TouchPhase::Cancelled {
        if let Some(lw) = window.get_layout_window_mut() {
            if event.seat_id == PRIMARY_POINTER_SEAT && the_fingers_are_gone {
                lw.cancel_touch_gestures();
            } else {
                for finger in event.fingers {
                    lw.gesture_drag_manager.touch_cancel(finger.key);
                }
            }
        }
    }

    if event.phase == TouchPhase::Began
        && told.first_at.is_some()
        && event.mouse_after == MouseAfter::GoesBack
    {
        let common = window.get_common_mut();
        let mouse_is_at = common
            .pointer_seat_mut(event.seat_id)
            .cursor_position
            .get_position();
        if let Some(finger) = common.first_fingers.get_mut(&event.seat_id) {
            finger.mouse_was_at = mouse_is_at;
        }
    }
    let goes_to = match told.mouse.cursor {
        CursorPlan::Follow => told.first_at,
        CursorPlan::At((x, y)) => Some(LogicalPosition::new(x, y)),
        CursorPlan::Stay => None,
        CursorPlan::Leave => {
            leave(window, event.seat_id);
            None
        }
    };
    if let Some(at) = goes_to {
        window
            .get_common_mut()
            .pointer_seat_mut(event.seat_id)
            .cursor_position = CursorPosition::InWindow(at);
    }
    if let Some(down) = told.mouse.left_down {
        window
            .get_common_mut()
            .pointer_seat_mut(event.seat_id)
            .left_down = down;
    }
    match (told.mouse.hit, goes_to) {
        (HitPlan::AtCursor, Some(at)) => window.update_seat_hit_test_at(event.seat_id, at),
        (HitPlan::Nowhere, _) => over_nothing(window, event.seat_id),
        (HitPlan::AtCursor, None) | (HitPlan::Keep, _) => {}
    }
    match event.phase {
        TouchPhase::Began | TouchPhase::Moved => {
            for finger in event.fingers {
                window.update_touch_hit_test_at(finger.key, finger.at);
            }
        }
        // Where a finger was last is where its end is told.
        TouchPhase::Ended | TouchPhase::Cancelled => {}
    }
    told
}

/// Tells the page what the fingers did. `settle` takes the result of every pass (what has to be laid out or drawn).
pub fn deliver<W: PlatformWindow>(
    window: &mut W,
    event: &FingerEvent<'_>,
    told: &Told,
    settle: &mut dyn FnMut(&mut W, ProcessEventResult),
) {
    let result = window.process_window_events(0);
    settle(window, result);

    let lifted = match event.phase {
        TouchPhase::Ended | TouchPhase::Cancelled => told.mouse.left_down == Some(false),
        TouchPhase::Began | TouchPhase::Moved => false,
    };
    let goes_back_to = if lifted {
        window
            .get_common_mut()
            .first_fingers
            .get_mut(&event.seat_id)
            .and_then(|finger| finger.mouse_was_at.take())
    } else {
        None
    };
    // A pass of its own, after the release: over the place of the mouse the release of a pan could be a click.
    if let Some(at) = goes_back_to {
        window
            .get_common_mut()
            .pointer_seat_mut(event.seat_id)
            .cursor_position = CursorPosition::InWindow(at);
        window.update_seat_hit_test_at(event.seat_id, at);
    } else if told.mouse.leaves_after {
        leave(window, event.seat_id);
        over_nothing(window, event.seat_id);
    }
    if goes_back_to.is_some() || told.mouse.leaves_after {
        let result = window.process_window_events(0);
        settle(window, result);
    }

    match event.phase {
        TouchPhase::Ended | TouchPhase::Cancelled => {
            let gone: Vec<u64> = event.fingers.iter().map(|finger| finger.key).collect();
            window.forget_touch_hit_tests(&gone);
        }
        TouchPhase::Began | TouchPhase::Moved => {}
    }
}

/// The mouse of the seat leaves the window at its last place.
fn leave<W: PlatformWindow>(window: &mut W, seat_id: u64) {
    let mouse = window.get_common_mut().pointer_seat_mut(seat_id);
    if let CursorPosition::InWindow(at) = mouse.cursor_position {
        mouse.cursor_position = CursorPosition::OutOfWindow(at);
    }
}

/// No node is under the mouse of the seat.
fn over_nothing<W: PlatformWindow>(window: &mut W, seat_id: u64) {
    if let Some(lw) = window.get_layout_window_mut() {
        lw.hover_manager.push_hit_test(
            InputPointId::for_seat(seat_id),
            azul_core::hit_test::FullHitTest::empty(None),
        );
    }
}

/// Whether the gestures have a mouse message already: the system made it of a finger (`source`), and told the finger as well
/// (`tells_fingers`: Windows does, except for Windows 7, which has no `WM_POINTER`). Recorded once more as a mouse, one tap would
/// be two presses at one place, and that is a double click.
#[must_use]
pub const fn is_recorded_as_a_finger(source: PointerSource, tells_fingers: bool) -> bool {
    tells_fingers && matches!(source, PointerSource::Touchscreen)
}

/// A button is held, and its release will not come here: a dialog came up, another window took the mouse, the system called the
/// touch off that it had made a mouse of. What was pressed hears the release now and over nothing, so it is no click. A drag ends
/// and drops nothing, a held scrollbar lets go.
///
/// Without a held button it does nothing. So a second word for the same loss, or the release after all, ends no second time.
pub fn the_button_is_lost<W: PlatformWindow>(window: &mut W, site: &str) -> ProcessEventResult {
    let mouse = &window.get_current_window_state().mouse_state;
    if !mouse.mouse_down() {
        return ProcessEventResult::DoNothing;
    }
    let at = match mouse.cursor_position {
        CursorPosition::InWindow(at) | CursorPosition::OutOfWindow(at) => at,
        CursorPosition::Uninitialized => LogicalPosition::zero(),
    };
    let scrollbar = window
        .end_scrollbar_drag(at, MouseButton::Left, site)
        .unwrap_or(ProcessEventResult::DoNothing);

    // The state before it, which the events are the difference to. Not `snapshot_window_state_baseline`: the system may say this
    // in the middle of a pass (a callback that opens a dialog).
    let before = window.get_current_window_state().clone();
    if let Some(lw) = window.get_layout_window_mut() {
        lw.cancel_touch_gestures();
    }
    leave(window, PRIMARY_POINTER_SEAT);
    over_nothing(window, PRIMARY_POINTER_SEAT);
    let mouse = window.get_common_mut().mouse_state_mut();
    mouse.left_down = false;
    mouse.right_down = false;
    mouse.middle_down = false;
    window.set_previous_window_state(before);
    scrollbar.max(window.process_window_events(0))
}

/// The mouse moves, and the system says which buttons are held (`told`). Whether one that the window has as held is not among
/// them: its release went to somebody else. A window that never has the keyboard focus hears of such a loss in no other way.
#[must_use]
pub const fn a_button_was_lost(known: MouseButtonState, told: MouseButtonState) -> bool {
    (known.left_down && !told.left_down)
        || (known.right_down && !told.right_down)
        || (known.middle_down && !told.middle_down)
}

/// The window loses the keyboard focus. The release of a held button goes to the window that has it now, so the button is up
/// from here on, and what the pointer did until now was no gesture. Left open, the next finger would make a pair with it and
/// zoom.
///
/// The caller tells the page (it changes more with the focus than the buttons).
pub fn buttons_go_with_the_focus(common: &mut CommonWindowState) {
    let mouse = common.mouse_state_mut();
    let held = mouse.mouse_down();
    mouse.left_down = false;
    mouse.right_down = false;
    mouse.middle_down = false;
    if !held {
        return;
    }
    if let Some(lw) = common.layout_window.as_mut() {
        lw.gesture_drag_manager.cancel_current_session();
    }
}

/// The finger `id` is gone and the system tells no lift: it gave the finger to something else (a pan of its own). The page
/// hears that it ended, and it was no gesture. The button stays as it is, that is [`the_button_is_lost`].
///
/// Does nothing for a finger that is not down in this window.
pub fn the_finger_is_lost<W: PlatformWindow>(window: &mut W, id: u64) -> ProcessEventResult {
    let Some(lost) = contact_of(window.get_common_mut(), PRIMARY_POINTER_SEAT, id) else {
        return ProcessEventResult::DoNothing;
    };
    // As in `the_button_is_lost`: this can come in the middle of a pass.
    let before = window.get_current_window_state().clone();
    let touch_state = window.get_common_mut().touch_state_mut();
    let mut left: Vec<TouchPoint> = touch_state.touch_points.as_ref().to_vec();
    left.retain(|point| point.seat_id != lost.seat_id || point.id != lost.id);
    touch_state.num_touches = left.len();
    touch_state.touch_points = TouchPointVec::from_vec(left);
    if let Some(lw) = window.get_layout_window_mut() {
        lw.gesture_drag_manager.touch_cancel(id);
    }
    window.set_previous_window_state(before);
    let result = window.process_window_events(0);
    window.forget_touch_hit_tests(&[touch_point_key(lost.seat_id, lost.id)]);
    result
}

/// What a finger that lands is among the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landing {
    /// The system says that no other finger is down.
    First,
    /// Others are down.
    Another,
}

/// The finger `id` lands: takes away the fingers that cannot be down any more. That is each one for the first finger, and one
/// with the same number for every other. Nobody told their end. To be called before the new finger is written down, so that the
/// page hears an end and then a beginning.
pub fn lost_fingers_end<W: PlatformWindow>(
    window: &mut W,
    id: u64,
    landing: Landing,
) -> ProcessEventResult {
    let lost: Vec<u64> = contacts_of_seat(window.get_common_mut(), PRIMARY_POINTER_SEAT)
        .into_iter()
        .map(|point| point.id)
        .filter(|down| match landing {
            Landing::First => true,
            Landing::Another => *down == id,
        })
        .collect();
    lost.into_iter()
        .map(|down| the_finger_is_lost(window, down))
        .fold(ProcessEventResult::DoNothing, Ord::max)
}

/// One finger of a system that tells them one at a time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    /// What happened to it.
    pub phase: TouchPhase,
    /// The finger, where it is now. For a system that tells no place with the lift: [`contact_of`], where it was last.
    pub point: TouchPoint,
    /// Where it is on the screen, for a drag that leaves the window.
    pub on_screen: LogicalPosition,
    /// What it is.
    pub is: Toucher,
    /// What becomes of the mouse when it is gone.
    pub mouse_after: MouseAfter,
    /// When it did that.
    pub time: EventTime,
}

/// The finger `id` of `seat_id`, as the window knows it. `None`: it is not down in this window.
#[must_use]
pub fn contact_of(common: &CommonWindowState, seat_id: u64, id: u64) -> Option<TouchPoint> {
    contacts_of_seat(common, seat_id)
        .into_iter()
        .find(|point| point.id == id)
}

/// Every finger of `seat_id` that is down in the window, for a system that takes all of them away at once.
#[must_use]
pub fn contacts_of_seat(common: &CommonWindowState, seat_id: u64) -> Vec<TouchPoint> {
    common
        .current_window_state()
        .touch_state
        .touch_points
        .as_ref()
        .iter()
        .filter(|point| point.seat_id == seat_id)
        .copied()
        .collect()
}

/// The finger that is the mouse of `seat_id`, if it is down in this window.
#[must_use]
pub fn first_contact(common: &CommonWindowState, seat_id: u64) -> Option<TouchPoint> {
    let first = common.first_fingers.get(&seat_id)?.key?;
    contacts_of_seat(common, seat_id)
        .into_iter()
        .find(|point| touch_point_key(seat_id, point.id) == first)
}

/// One finger landed, moved, lifted or was taken away: the list of the fingers, the gestures (a swipe, a pinch, a drag, a double
/// tap), the mouse, the box that scrolls, and the page. The whole way of a finger, for a system that tells one at a time.
///
/// `site` names the caller for the check of the window state's baseline.
pub fn contact<W: PlatformWindow>(
    window: &mut W,
    of: &Contact,
    site: &str,
    settle: &mut dyn FnMut(&mut W, ProcessEventResult),
) {
    let (seat_id, id) = (of.point.seat_id, of.point.id);
    let known = contact_of(window.get_common_mut(), seat_id, id);
    match (of.phase, known) {
        // Two fingers with one name: nobody told the lift of the one that is down.
        (TouchPhase::Began, Some(stale)) => contact(
            window,
            &Contact {
                phase: TouchPhase::Cancelled,
                point: stale,
                on_screen: stale.position,
                ..*of
            },
            site,
            settle,
        ),
        (TouchPhase::Began, None) => {}
        (TouchPhase::Ended, Some(_)) if the_lift_is_a_move_too(window.get_common_mut(), of) => {
            contact(
                window,
                &Contact {
                    phase: TouchPhase::Moved,
                    ..*of
                },
                site,
                settle,
            );
        }
        (TouchPhase::Moved | TouchPhase::Ended | TouchPhase::Cancelled, Some(_)) => {}
        // It landed in another window, or its end has been told.
        (TouchPhase::Moved | TouchPhase::Ended | TouchPhase::Cancelled, None) => return,
    }

    // The state before the finger, which the events are the difference to.
    window.snapshot_window_state_baseline(site);

    let (down_before, down_after) = {
        let touch_state = window.get_common_mut().touch_state_mut();
        let mut points: Vec<TouchPoint> = touch_state.touch_points.as_ref().to_vec();
        let of_the_seat =
            |points: &[TouchPoint]| points.iter().filter(|p| p.seat_id == seat_id).count();
        let before = of_the_seat(&points);
        let place = points
            .iter()
            .position(|p| p.seat_id == seat_id && p.id == id);
        match (of.phase, place) {
            (TouchPhase::Began | TouchPhase::Moved, Some(i)) => points[i] = of.point,
            (TouchPhase::Began | TouchPhase::Moved, None) => points.push(of.point),
            (TouchPhase::Ended | TouchPhase::Cancelled, Some(i)) => {
                points.remove(i);
            }
            (TouchPhase::Ended | TouchPhase::Cancelled, None) => {}
        }
        let after = of_the_seat(&points);
        touch_state.num_touches = points.len();
        touch_state.touch_points = TouchPointVec::from_vec(points);
        (before, after)
    };

    let key = touch_point_key(seat_id, id);
    let at = of.point.position;
    let window_position = window.get_current_window_state().position;
    if let Some(lw) = window.get_layout_window_mut() {
        let gestures = &mut lw.gesture_drag_manager;
        match of.phase {
            TouchPhase::Began => {
                gestures.touch_down(key, at, Instant::now(), window_position, of.on_screen)
            }
            TouchPhase::Moved => {
                gestures.touch_move(key, at, Instant::now(), of.on_screen);
            }
            TouchPhase::Ended => gestures.touch_up(key, at, Instant::now(), of.on_screen),
            // `tell_the_mouse` takes its gestures away.
            TouchPhase::Cancelled => {}
        }
    }

    let fingers = [FingerAt { key, at, is: of.is }];
    let event = FingerEvent {
        seat_id,
        phase: of.phase,
        fingers: &fingers,
        down_before,
        down_after,
        slop: TOUCH_SLOP_DP,
        mouse_after: of.mouse_after,
    };
    let told = tell_the_mouse(window, &event);
    let step = pan(window.get_common_mut(), of, &told);
    finger_pan::scroll(window, step);
    deliver(window, &event, &told, settle);
}

/// The finger lifts further on than its last move was. That way scrolls too.
fn the_lift_is_a_move_too(common: &CommonWindowState, of: &Contact) -> bool {
    let key = touch_point_key(of.point.seat_id, of.point.id);
    let fed_to = common
        .finger_pan
        .finger()
        .filter(|(pans, _)| *pans == key)
        .map(|(_, at)| (at.x, at.y));
    let lift = of.point.position;
    common
        .first_fingers
        .get(&of.point.seat_id)
        .is_some_and(|first| first.lift_owes_a_move((lift.x, lift.y), fed_to))
}

/// What the finger does to the pan of the window. A pen and a palm scroll nothing.
fn pan(common: &mut CommonWindowState, of: &Contact, told: &Told) -> PanStep {
    if of.is != Toucher::Finger {
        return PanStep::Stays;
    }
    let key = touch_point_key(of.point.seat_id, of.point.id);
    let others: Vec<Down> = common
        .current_window_state()
        .touch_state
        .touch_points
        .as_ref()
        .iter()
        .map(|point| {
            (
                point.seat_id,
                touch_point_key(point.seat_id, point.id),
                point.position,
            )
        })
        .filter(|(seat, other, _)| {
            let is_idle = common
                .first_fingers
                .get(seat)
                .is_some_and(|first| first.is_idle(*other));
            *other != key && !is_idle
        })
        .map(|(_, other, at)| (other, at))
        .collect();
    let finger = (key, of.point.position);
    match of.phase {
        TouchPhase::Began => {
            // It landed and pressed nothing: it stopped a list (`FirstFinger::step`).
            let stopped_a_roll = told.first_at.is_some() && told.mouse.left_down == Some(false);
            common
                .finger_pan
                .lands(finger, &others, stopped_a_roll, of.time);
            PanStep::Stays
        }
        TouchPhase::Moved => common.finger_pan.moves(finger, told.slop_move, of.time),
        TouchPhase::Ended | TouchPhase::Cancelled => {
            common.finger_pan.lifts(key, of.phase, &others, of.time)
        }
    }
}

#[cfg(test)]
#[path = "first_finger_test.rs"]
mod tests;
