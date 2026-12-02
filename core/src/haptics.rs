//! Haptic feedback patterns, target devices, and request coalescing queue.
//!
//! Uses semantic intent patterns ([`HapticPattern`]) so each platform backend maps requests
//! to its native actuator vocabulary (macOS `NSHapticFeedbackPattern`, Android
//! `VibrationEffect`, iOS `UIFeedbackGenerator`) and degrades unsupported patterns via
//! [`HapticPattern::fallback`].

use alloc::vec::Vec;

/// Haptic feedback pattern specified by interaction intent rather than raw waveform; see the module docs for per-platform mappings.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum HapticPattern {
    // Selection
    /// A value moved to a new discrete step - a slider hitting a detent, a
    /// picker wheel advancing, a segmented control changing. The lightest
    /// thing in the vocabulary; safe to fire repeatedly during a drag.
    Selection,

    // Impacts, by weight
    /// A small, light collision - a lightweight object landing.
    ImpactLight,
    /// A moderate collision. The sensible default for "something happened".
    ImpactMedium,
    /// A large, heavy collision - a heavyweight object landing.
    ImpactHeavy,
    /// A dull, compliant thud - the impact of something soft. Distinguished
    /// from `ImpactLight` by texture, not strength.
    ImpactSoft,
    /// A crisp, hard tap - the impact of something inflexible. Distinguished
    /// from `ImpactHeavy` by texture, not strength.
    ImpactRigid,

    // Notifications
    /// A task completed successfully.
    Success,
    /// A task completed, but something needs attention.
    Warning,
    /// A task failed, or an action was rejected - an invalid drop target, a
    /// form that will not submit.
    Error,

    // Discrete UI events
    /// A key went down on an on-screen keyboard.
    KeyPress,
    /// A key came up on an on-screen keyboard.
    KeyRelease,
    /// Signals that a long press has crossed its activation threshold; trigger immediately at threshold crossing rather than on finger lift.
    LongPress,
    /// A secondary/context action was invoked - a right-click, a long-press
    /// menu opening.
    ContextClick,
    /// A text selection handle moved to a new character position.
    TextHandleMove,

    // Gesture boundaries
    /// A continuous gesture began and is now tracking.
    GestureStart,
    /// A continuous gesture ended.
    GestureEnd,

    // Chirps (amplitude/frequency sweeps)
    /// A quick upward sweep - something growing, expanding, being picked up.
    Rise,
    /// A quick downward sweep - something shrinking, collapsing, being
    /// dropped.
    Fall,
    /// A spinning, bidirectional flutter - momentum, a wheel being flicked.
    Spin,
}

impl HapticPattern {
    /// Returns the next-simplest fallback pattern when a backend cannot render this one.
    ///
    /// Chains terminate at `Selection` (which returns `None`), keeping degradation consistent
    /// across backends.
    #[must_use]
    // The arms are grouped by semantic family, each with the comment explaining
    // why that family degrades where it does. Several families legitimately land
    // on `Selection`; merging them into one or-pattern would delete the ladder.
    #[allow(clippy::match_same_arms)]
    pub const fn fallback(self) -> Option<Self> {
        use HapticPattern::{
            ContextClick, Error, Fall, GestureEnd, GestureStart, ImpactHeavy, ImpactLight,
            ImpactMedium, ImpactRigid, ImpactSoft, KeyPress, KeyRelease, LongPress, Rise,
            Selection, Spin, Success, TextHandleMove, Warning,
        };
        match self {
            // Terminus: selection tick is the base fallback.
            Selection => None,

            // Impacts collapse toward the middle weight, then to a tick.
            ImpactLight | ImpactSoft => Some(Selection),
            ImpactMedium => Some(ImpactLight),
            ImpactHeavy | ImpactRigid => Some(ImpactMedium),

            // Notifications degrade to an impact of matching weight: a
            // failure should still feel heavier than a success.
            Success => Some(ImpactLight),
            Warning => Some(ImpactMedium),
            Error => Some(ImpactHeavy),

            // Discrete UI events are all light taps underneath.
            KeyPress | KeyRelease | TextHandleMove => Some(Selection),
            LongPress | ContextClick => Some(ImpactMedium),

            // Gesture boundaries are the lightest possible marker.
            GestureStart | GestureEnd => Some(Selection),

            // Chirps have no simple equivalent; a medium impact at least
            // marks the moment.
            Rise | Fall => Some(ImpactLight),
            Spin => Some(ImpactMedium),
        }
    }

    /// Walks [`fallback`](Self::fallback) until `supported` accepts a pattern.
    ///
    /// Returns `None` if no pattern in the fallback chain is supported.
    #[must_use]
    pub fn resolve(self, supported: impl Fn(Self) -> bool) -> Option<Self> {
        let mut current = Some(self);
        while let Some(p) = current {
            if supported(p) {
                return Some(p);
            }
            current = p.fallback();
        }
        None
    }
}

/// Target device that should play a haptic pattern.
///
/// Uses `#[repr(C, u8)]` for an explicit FFI discriminant because `Gamepad` carries a payload.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
pub enum HapticTarget {
    /// Whatever the system considers the default - the trackpad on a laptop,
    /// the body of a phone.
    System,
    /// Targets a specific gamepad by its `GamepadId`, mapping light tap intents to short, low-amplitude motor rumble pulses.
    Gamepad(u32),
    /// The pen currently in proximity. Only Apple Pencil Pro and some Surface
    /// pens have an actuator; a request to any other pen is silently ignored.
    Pen,
}

/// Queued haptic playback request executed on the platform event loop, since callbacks run on the layout thread while OS actuator APIs require the main event loop.
#[derive(Debug, Copy, Clone, PartialEq)]
#[repr(C)]
pub struct HapticRequest {
    /// Tactile waveform pattern to trigger on the device.
    pub pattern: HapticPattern,
    /// Target actuator or controller surface that receives the haptic pulse.
    pub target: HapticTarget,
    /// Normalized haptic strength scale in `0.0..=1.0`, where `1.0` uses the platform default strength for the pattern.
    ///
    /// Supported natively by Android composition primitives, iOS `impactOccurred(intensity:)`, and gamepad rumble amplitude; ignored on macOS because `NSHapticFeedbackPattern` has no intensity parameter.
    pub intensity: f32,
    /// Requested effect duration in milliseconds, or `0` to use the pattern's default duration.
    ///
    /// Applies only to continuous actuators such as gamepad rumble motors; tap-style actuators ignore this value.
    pub duration_ms: u32,
}

impl HapticRequest {
    /// Creates a request at full strength (`1.0`) and natural duration (`0`).
    #[must_use]
    pub const fn new(pattern: HapticPattern, target: HapticTarget) -> Self {
        Self {
            pattern,
            target,
            intensity: 1.0,
            duration_ms: 0,
        }
    }

    /// Clamp the scale into the range every backend assumes.
    ///
    /// Callers compute intensity from things like drag velocity, so an
    /// out-of-range or NaN value is expected rather than exceptional; a NaN
    /// reaching Android's `addPrimitive` throws.
    #[must_use]
    pub const fn intensity_clamped(&self) -> f32 {
        if self.intensity.is_nan() {
            1.0
        } else {
            self.intensity.clamp(0.0, 1.0)
        }
    }

    /// Returns the duration in milliseconds for continuous rumble motors.
    ///
    /// Maps `duration_ms == 0` ("natural duration") to 150 ms, roughly the shortest
    /// perceptible pulse for an ERM motor (shared by gilrs and Android controller paths).
    #[must_use]
    pub const fn rumble_duration_ms(&self) -> u32 {
        rumble_duration_ms(self.duration_ms)
    }

    /// Selects between the low-frequency strong motor (`true`) and high-frequency weak motor (`false`).
    ///
    /// Patterns route to a single motor rather than mixing both to keep tactile feedback crisp.
    #[must_use]
    pub const fn wants_strong_motor(&self) -> bool {
        matches!(
            self.pattern,
            HapticPattern::ImpactHeavy
                | HapticPattern::ImpactMedium
                | HapticPattern::ImpactRigid
                | HapticPattern::Error
                | HapticPattern::Warning
                | HapticPattern::LongPress
        )
    }

    /// Converts clamped intensity to an 8-bit amplitude in `1..=255` for Android's
    /// `VibrationEffect.createOneShot` (which rejects `0` with `IllegalArgumentException`).
    ///
    /// Backends must check for zero intensity before calling.
    #[must_use]
    pub fn amplitude_u8(&self) -> u8 {
        let scaled = self.intensity_clamped() * 255.0;
        // `as` saturates, and the clamp above already bounds it to [0, 255];
        // the floor at 1 is the part that matters.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let byte = scaled as u8;
        byte.max(1)
    }
}

/// See [`HapticRequest::rumble_duration_ms`].
const DEFAULT_RUMBLE_MS: u32 = 150;

/// The free-function form of [`HapticRequest::rumble_duration_ms`], for a
/// backend that was handed the duration rather than the whole request.
#[must_use]
pub const fn rumble_duration_ms(duration_ms: u32) -> u32 {
    if duration_ms == 0 {
        DEFAULT_RUMBLE_MS
    } else {
        duration_ms
    }
}

/// Collects haptic requests for the platform backend to play.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HapticManager {
    pending: Vec<HapticRequest>,
}

impl HapticManager {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Queue a pattern at full strength.
    pub fn play(&mut self, pattern: HapticPattern, target: HapticTarget) {
        self.play_request(HapticRequest::new(pattern, target));
    }

    /// Queue a fully-specified request.
    pub fn play_request(&mut self, request: HapticRequest) {
        // Coalesced: a callback that fires per-frame during a drag would
        // otherwise queue a tick per frame and the device would buzz
        // continuously instead of ticking once.
        if self
            .pending
            .last()
            .is_some_and(|r| r.pattern == request.pattern && r.target == request.target)
        {
            return;
        }
        self.pending.push(request);
    }

    /// Drains the pending queue; called by the shell each pass.
    pub fn take_pending(&mut self) -> Vec<HapticRequest> {
        core::mem::take(&mut self.pending)
    }

    /// Returns whether any requests are queued so backends can skip acquiring native
    /// performers when the queue is empty.
    #[must_use]
    pub const fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rumble duration of `0` ("natural duration") must become a nonzero pulse for
    /// continuous motors, unlike tap actuators where the platform chooses the duration.
    #[test]
    fn a_natural_duration_becomes_a_real_pulse_for_a_motor() {
        let mut r = HapticRequest::new(HapticPattern::ImpactHeavy, HapticTarget::System);
        assert_eq!(r.duration_ms, 0, "the constructor still means `natural`");
        assert_eq!(r.rumble_duration_ms(), 150);

        r.duration_ms = 40;
        assert_eq!(r.rumble_duration_ms(), 40, "an explicit duration wins");
    }

    /// Motor selection depends on pattern rather than strength (heavy impact -> low-frequency,
    /// selection tick -> high-frequency).
    #[test]
    fn the_motor_split_follows_the_pattern() {
        for p in [
            HapticPattern::ImpactHeavy,
            HapticPattern::ImpactMedium,
            HapticPattern::ImpactRigid,
            HapticPattern::Error,
            HapticPattern::Warning,
            HapticPattern::LongPress,
        ] {
            assert!(
                HapticRequest::new(p, HapticTarget::System).wants_strong_motor(),
                "{p:?} must drive the strong motor"
            );
        }
        for p in [
            HapticPattern::Selection,
            HapticPattern::ImpactLight,
            HapticPattern::ImpactSoft,
            HapticPattern::Success,
            HapticPattern::KeyPress,
            HapticPattern::TextHandleMove,
        ] {
            assert!(
                !HapticRequest::new(p, HapticTarget::System).wants_strong_motor(),
                "{p:?} must drive the weak motor"
            );
        }
    }

    /// Android's `createOneShot` rejects amplitude `0`, so values floor at `1`.
    #[test]
    fn the_amplitude_never_reaches_the_value_android_rejects() {
        let mut r = HapticRequest::new(HapticPattern::ImpactHeavy, HapticTarget::System);

        r.intensity = 1.0;
        assert_eq!(r.amplitude_u8(), 255);
        r.intensity = 0.5;
        assert_eq!(r.amplitude_u8(), 127);

        for tiny in [0.0, 0.0001, -5.0, f32::NAN] {
            r.intensity = tiny;
            let a = r.amplitude_u8();
            assert!(
                a >= 1,
                "intensity {tiny} produced amplitude {a}, which Android rejects"
            );
        }
        // NaN is treated as "full" by `intensity_clamped`, not as zero.
        r.intensity = f32::NAN;
        assert_eq!(r.amplitude_u8(), 255);
    }

    /// Every fallback chain must terminate at `Selection` without cycles.
    #[test]
    fn every_fallback_chain_terminates_at_selection() {
        const ALL: &[HapticPattern] = &[
            HapticPattern::Selection,
            HapticPattern::ImpactLight,
            HapticPattern::ImpactMedium,
            HapticPattern::ImpactHeavy,
            HapticPattern::ImpactSoft,
            HapticPattern::ImpactRigid,
            HapticPattern::Success,
            HapticPattern::Warning,
            HapticPattern::Error,
            HapticPattern::KeyPress,
            HapticPattern::KeyRelease,
            HapticPattern::LongPress,
            HapticPattern::ContextClick,
            HapticPattern::TextHandleMove,
            HapticPattern::GestureStart,
            HapticPattern::GestureEnd,
            HapticPattern::Rise,
            HapticPattern::Fall,
            HapticPattern::Spin,
        ];

        for start in ALL {
            let mut seen = alloc::vec::Vec::new();
            let mut current = Some(*start);
            while let Some(p) = current {
                assert!(
                    !seen.contains(&p),
                    "fallback chain from {start:?} cycles at {p:?} (seen {seen:?})"
                );
                seen.push(p);
                assert!(
                    seen.len() <= ALL.len(),
                    "fallback chain from {start:?} is longer than the vocabulary"
                );
                current = p.fallback();
            }
            assert_eq!(
                seen.last(),
                Some(&HapticPattern::Selection),
                "chain from {start:?} ended at {:?}, not Selection — a backend that only supports \
                 Selection would drop it",
                seen.last()
            );
        }
    }

    /// The point of the chain: a backend supporting only the one universal
    /// pattern still renders every request in the vocabulary.
    #[test]
    fn a_selection_only_backend_resolves_everything() {
        for p in [
            HapticPattern::Spin,
            HapticPattern::Error,
            HapticPattern::ImpactHeavy,
            HapticPattern::TextHandleMove,
        ] {
            assert_eq!(
                p.resolve(|c| c == HapticPattern::Selection),
                Some(HapticPattern::Selection),
                "{p:?} did not degrade to Selection"
            );
        }
    }

    /// A backend that supports the pattern natively must NOT degrade it.
    #[test]
    fn resolve_prefers_the_exact_pattern() {
        assert_eq!(
            HapticPattern::Spin.resolve(|_| true),
            Some(HapticPattern::Spin)
        );
    }

    /// A backend with no actuator at all gets `None` rather than looping.
    #[test]
    fn resolve_gives_up_when_nothing_is_supported() {
        assert_eq!(HapticPattern::Spin.resolve(|_| false), None);
    }

    /// Adjacent identical requests coalesce so per-frame drag callbacks tick once.
    #[test]
    fn adjacent_identical_requests_coalesce() {
        let mut m = HapticManager::new();
        for _ in 0..60 {
            m.play(HapticPattern::Selection, HapticTarget::System);
        }
        assert_eq!(m.take_pending().len(), 1);
    }

    /// A different pattern in between breaks coalescing (adjacent-only dedup, not a set).
    #[test]
    fn a_different_pattern_breaks_the_coalescing_run() {
        let mut m = HapticManager::new();
        m.play(HapticPattern::Selection, HapticTarget::System);
        m.play(HapticPattern::Error, HapticTarget::System);
        m.play(HapticPattern::Selection, HapticTarget::System);
        assert_eq!(m.take_pending().len(), 3);
    }

    /// The same pattern on two different devices is two different requests.
    #[test]
    fn the_target_is_part_of_the_coalescing_key() {
        let mut m = HapticManager::new();
        m.play(HapticPattern::Selection, HapticTarget::System);
        m.play(HapticPattern::Selection, HapticTarget::Gamepad(0));
        assert_eq!(m.take_pending().len(), 2);
    }

    /// A NaN intensity reaching Android's `addPrimitive` throws, and callers
    /// derive intensity from velocities that can divide by zero.
    #[test]
    fn intensity_is_clamped_and_nan_becomes_full_strength() {
        let mk = |i: f32| HapticRequest {
            intensity: i,
            ..HapticRequest::new(HapticPattern::Selection, HapticTarget::System)
        };
        assert_eq!(mk(f32::NAN).intensity_clamped(), 1.0);
        assert_eq!(mk(-3.0).intensity_clamped(), 0.0);
        assert_eq!(mk(9.0).intensity_clamped(), 1.0);
        assert_eq!(mk(0.25).intensity_clamped(), 0.25);
    }

    /// Draining must empty the queue so the last entry does not keep coalescing later requests.
    #[test]
    fn take_pending_empties_the_queue() {
        let mut m = HapticManager::new();
        m.play(HapticPattern::Error, HapticTarget::System);
        assert!(m.has_pending());
        assert_eq!(m.take_pending().len(), 1);
        assert!(!m.has_pending());
        assert!(m.take_pending().is_empty());
    }
}
