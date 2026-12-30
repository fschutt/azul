//! A finger that moves scrolls what is under it, and a fast one lets it roll on. This is the pan of the systems that tell one
//! finger at a time (`first_finger::contact`: Wayland, X11, the headless window). Android and iOS hear of all fingers at once
//! and keep a pan of their own with the same rules:
//!
//! - One finger pans, the one that landed first. A second one neither restarts nor steals it.
//! - It goes on with another finger that is still down when its own lifts, from where that one is, so nothing jumps.
//! - A finger scrolls once it has moved further than a tap may (`Move::Start`), by what it moved beyond that.
//! - The gesture is over when the last finger is gone. Only then does a stretched list go back to its end.

use azul_core::{geom::LogicalPosition, task::Instant};
use azul_layout::managers::{
    fling::{FingerSpeed, FlingCurve},
    hover::InputPointId,
    scroll_state::{ScrollInputDevice, ScrollInputSource},
};

use super::{event::PlatformWindow, first_finger::TouchPhase};
use crate::desktop::shell2::android_core::slop::Move;

/// When a finger did something. The speed of a finger is taken from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EventTime {
    /// The system's own time of the event, in milliseconds. An app that is busy reads several events at once, so the time at
    /// which it reads them says nothing about the finger.
    System(f64),
    /// The system tells none (a window without a screen), or the event says nothing about the place of the finger: now, on
    /// the clock of the engine.
    Now,
}

/// A finger that is down: its name (`azul_core::window::touch_point_key`) and its place.
pub type Down = (u64, LogicalPosition);

/// What a pan does to the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PanStep {
    /// Nothing scrolls.
    Stays,
    /// The box under `finger` moves with it.
    Moves {
        /// The finger that pans.
        finger: u64,
        /// By how much, in logical pixels.
        by: (f32, f32),
    },
    /// The last finger is gone, and the box rolls on when it was fast.
    Lifts {
        /// The finger that lifted.
        finger: u64,
        /// Its speed in pixels per second.
        speed: LogicalPosition,
    },
}

/// The pan of a window.
#[derive(Debug, Clone, Default)]
pub struct FingerPan {
    /// The finger that pans, and where it was last.
    finger: Option<Down>,
    speed: FingerSpeed,
    /// The page has heard of this gesture and has to hear of its end: it scrolled, or the finger stopped a list that rolled.
    owes_an_end: bool,
    /// When the finger landed, for [`EventTime::Now`].
    landed: Option<Instant>,
}

impl FingerPan {
    /// The finger that pans and where the pan was fed to.
    #[must_use]
    pub const fn finger(&self) -> Option<Down> {
        self.finger
    }

    fn milliseconds(&self, at: EventTime) -> f64 {
        match (at, &self.landed) {
            (EventTime::System(ms), _) => ms,
            (EventTime::Now, Some(landed)) => {
                Instant::now().duration_since(landed).as_millis_u64() as f64
            }
            (EventTime::Now, None) => 0.0,
        }
    }

    /// `finger` landed beside the `others`. `stopped_a_roll`: it stopped a list that still rolled.
    pub fn lands(&mut self, finger: Down, others: &[Down], stopped_a_roll: bool, at: EventTime) {
        self.speed.clear();
        let goes_on = self
            .finger
            .is_some_and(|(pans, _)| others.iter().any(|(other, _)| *other == pans));
        if goes_on {
            return;
        }
        self.landed = Some(Instant::now());
        self.finger = Some(finger);
        self.owes_an_end = stopped_a_roll;
        let ms = self.milliseconds(at);
        self.speed.add(ms, finger.1);
    }

    /// `finger` moved. `is` says whether that is still a tap; `None` for one that is not the first.
    pub fn moves(&mut self, finger: Down, is: Option<Move>, at: EventTime) -> PanStep {
        let (key, place) = finger;
        let Some((_, last)) = self.finger.filter(|(pans, _)| *pans == key) else {
            return PanStep::Stays;
        };
        if place == last {
            // It told something else of itself (its shape). That is no sample of its speed.
            return PanStep::Stays;
        }
        let ms = self.milliseconds(at);
        self.speed.add(ms, place);
        let by = match is {
            // The pan begins where the finger landed.
            Some(Move::Hold) => return PanStep::Stays,
            Some(Move::Start { delta }) => delta,
            Some(Move::Follow) | None => (place.x - last.x, place.y - last.y),
        };
        self.finger = Some(finger);
        self.owes_an_end = true;
        PanStep::Moves { finger: key, by }
    }

    /// `finger` is gone (`phase`: lifted or taken away), the `others` are still down.
    pub fn lifts(
        &mut self,
        finger: u64,
        phase: TouchPhase,
        others: &[Down],
        at: EventTime,
    ) -> PanStep {
        let Some((pans, _)) = self.finger else {
            return PanStep::Stays;
        };
        let speed = if phase == TouchPhase::Ended && pans == finger && others.is_empty() {
            self.speed.at_lift(self.milliseconds(at))
        } else {
            LogicalPosition::zero()
        };
        // Two fingers pinched. What the last one does from here on is a movement of its own.
        self.speed.clear();
        if pans == finger || others.is_empty() {
            self.finger = others.first().copied();
        }
        if !others.is_empty() || !std::mem::take(&mut self.owes_an_end) {
            return PanStep::Stays;
        }
        PanStep::Lifts { finger, speed }
    }
}

/// Scrolls the page as `step` says. To be called after the hit tests of the fingers were taken and before the page is told: a
/// `Scroll` callback can take the step back. The event pass starts the timer that moves the box.
pub fn scroll<W: PlatformWindow>(window: &mut W, step: PanStep) {
    let Some(lw) = window.get_layout_window_mut() else {
        return;
    };
    let now = Instant::now();
    // drop: the box that takes it, which no one here asks for
    let _ = match step {
        PanStep::Stays => None,
        // The finger holds a card or a row and carries it away.
        PanStep::Moves { .. } if lw.gesture_drag_manager.is_node_drag_active() => None,
        PanStep::Moves { finger, by: (x, y) } => lw.scroll_manager.record_scroll_from_hit_test(
            x,
            y,
            ScrollInputSource::TrackpadContinuous,
            ScrollInputDevice::Touchscreen,
            &lw.hover_manager,
            &InputPointId::Touch(finger),
            now,
        ),
        PanStep::Lifts { finger, speed } => lw.scroll_manager.record_touch_lift(
            speed,
            FlingCurve::Android,
            &lw.gesture_drag_manager.config,
            &lw.hover_manager,
            &InputPointId::Touch(finger),
            now,
        ),
    };
}

#[cfg(test)]
#[path = "finger_pan_test.rs"]
mod tests;
