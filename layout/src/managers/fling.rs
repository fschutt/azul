//! A list goes on rolling after a flick of the finger.
//!
//! Three pieces, all in logical pixels and seconds, with no clock and no window of their own:
//!
//! - [`FingerSpeed`] measures how fast a finger was when it lifted, from its last samples.
//! - [`FlingCurve`] is how the system the app runs on lets a list roll out: Android's `OverScroller` or
//!   `UIScrollView`. A list of ours beside one of the system's comes to rest at the same time and place.
//! - [`Fling`] is one roll in flight, which the scroll physics timer (`scroll_timer`) advances once a frame.

use azul_core::geom::LogicalPosition;

/// Samples older than this at the lift say nothing about its speed, ms (Android's `VelocityTracker`: `HORIZON`).
const HORIZON_MS: f64 = 100.0;

/// A finger that sent no sample for this long has stopped, ms (`VelocityTracker`: `ASSUME_POINTER_STOPPED_TIME`).
const STOPPED_MS: f64 = 40.0;

/// How many samples are kept (`VelocityTracker`: `HISTORY_SIZE`): 100 ms of a digitizer with 200 samples a second.
const MAX_SAMPLES: usize = 20;

/// A finger that moves more than twice as fast along one axis rolls along that axis only: nobody flicks a list
/// exactly upright, and the page behind it must not drift sideways.
const MAIN_AXIS_RATIO: f32 = 2.0;

/// One place of the finger.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    at_ms: f64,
    x: f32,
    y: f32,
}

/// The last samples of ONE finger, and the speed they add up to.
///
/// The times are the system's own times of the events (`MotionEvent.getEventTime`, `UITouch.timestamp`), never the
/// time the app came to read them: an app that is busy for a frame reads several samples at once.
#[derive(Debug, Clone, Default)]
pub struct FingerSpeed {
    samples: Vec<Sample>,
}

impl FingerSpeed {
    /// Forgets the finger: a new gesture, or another finger takes over.
    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// The finger was at `position` at `at_ms`.
    pub fn add(&mut self, at_ms: f64, position: LogicalPosition) {
        if !at_ms.is_finite() || !position.x.is_finite() || !position.y.is_finite() {
            return;
        }
        let sample = Sample {
            at_ms,
            x: position.x,
            y: position.y,
        };
        if let Some(last) = self.samples.last_mut() {
            let gap = at_ms - last.at_ms;
            if gap > STOPPED_MS || gap < 0.0 {
                // It rested, or the clock is another one: what came before is another movement.
                self.samples.clear();
            } else if gap == 0.0 {
                *last = sample;
                return;
            }
        }
        if self.samples.len() == MAX_SAMPLES {
            self.samples.remove(0);
        }
        self.samples.push(sample);
    }

    /// How fast the finger was when it lifted at `lift_ms`, px per second and axis. Zero when it had stopped.
    #[must_use]
    pub fn at_lift(&self, lift_ms: f64) -> LogicalPosition {
        let Some(last) = self.samples.last() else {
            return LogicalPosition::zero();
        };
        let rested = lift_ms - last.at_ms;
        if rested.is_nan() || rested > STOPPED_MS {
            return LogicalPosition::zero();
        }
        let recent: Vec<Sample> = self
            .samples
            .iter()
            .filter(|s| last.at_ms - s.at_ms <= HORIZON_MS)
            .copied()
            .collect();
        LogicalPosition {
            x: speed_at_the_end(&recent, |s| s.x),
            y: speed_at_the_end(&recent, |s| s.y),
        }
    }
}

/// The slope, at the newest sample, of the parabola (of the line, for two samples) that fits `samples` best: what
/// Android's `VelocityTracker` answers with its default strategy, least squares of the second degree.
#[allow(clippy::cast_possible_truncation)] // a speed of the screen's size per second is far inside f32
fn speed_at_the_end(samples: &[Sample], place: impl Fn(&Sample) -> f32) -> f32 {
    let Some(newest) = samples.last() else {
        return 0.0;
    };
    let (mut st, mut stt, mut sttt, mut stttt) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let (mut sp, mut stp, mut sttp) = (0.0_f64, 0.0_f64, 0.0_f64);
    let mut n = 0.0_f64;
    for s in samples {
        // Seconds before the newest sample, and px from it: small numbers, so the sums stay exact enough.
        let t = (s.at_ms - newest.at_ms) / 1000.0;
        let p = f64::from(place(s)) - f64::from(place(newest));
        let tt = t * t;
        n += 1.0;
        st += t;
        stt += tt;
        sttt += tt * t;
        stttt += tt * tt;
        sp += p;
        stp += t * p;
        sttp += tt * p;
    }
    let var_t = stt - st * st / n;
    let cov_tp = stp - st * sp / n;
    let cov_ttt = sttt - st * stt / n;
    let cov_ttp = sttp - stt * sp / n;
    let var_tt = stttt - stt * stt / n;
    let parabola = var_t * var_tt - cov_ttt * cov_ttt;
    let slope = if samples.len() > 2 && parabola > f64::EPSILON * var_t * var_tt {
        (cov_tp * var_tt - cov_ttp * cov_ttt) / parabola
    } else if var_t > 0.0 {
        cov_tp / var_t
    } else {
        0.0
    };
    if slope.is_finite() {
        slope as f32
    } else {
        0.0
    }
}

/// What a finger that lifted at `speed` starts: `speed` with the axis it did not mean taken away, held between the
/// system's slowest and fastest fling (`GestureConfig::min_fling_velocity`, `max_fling_velocity`). `None`: it just
/// stops.
#[must_use]
pub fn fling_speed(speed: LogicalPosition, slowest: f32, fastest: f32) -> Option<LogicalPosition> {
    let (x, y) = (speed.x.abs(), speed.y.abs());
    let one = |along: f32, own: f32, other: f32| {
        if own * MAIN_AXIS_RATIO < other || own < slowest || !along.is_finite() {
            0.0
        } else {
            along.clamp(-fastest.max(0.0), fastest.max(0.0))
        }
    };
    let kept = LogicalPosition {
        x: one(speed.x, x, y),
        y: one(speed.y, y, x),
    };
    (kept.x != 0.0 || kept.y != 0.0).then_some(kept)
}

/// How a list rolls out after the finger has left it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlingCurve {
    /// `android.widget.OverScroller`, what `ScrollView` and `RecyclerView` roll with.
    Android,
    /// `UIScrollView` with `DecelerationRate.normal`.
    Ios,
}

/// `ViewConfiguration.getScrollFriction()` (0.015) times `OverScroller`'s physical coefficient at 160 dpi:
/// 9.80665 m/s², 39.37 inches in a metre, 160 px in an inch, and 0.84 "look and feel tuning". In dp, so the density
/// of the screen drops out.
const ANDROID_FRICTION: f32 = 0.015 * 9.80665 * 39.37 * 160.0 * 0.84;

/// `OverScroller`'s `DECELERATION_RATE`: ln 0.78 / ln 0.9.
const ANDROID_DECELERATION: f32 = 2.358_201_8;

/// `OverScroller`'s `INFLEXION`: where its spline changes from tension to release.
const ANDROID_INFLEXION: f32 = 0.35;

/// `DecelerationRate.normal` is 0.998 in each millisecond: -1000 · ln 0.998, for one second.
const IOS_DECAY: f32 = 2.002_002_7;

/// The roll of an iPhone's list ends when less than this is left of the way, px. UIKit does not say where its own ends;
/// at 5 px/s nobody sees it move any more, and a finger that taps a row then means the row, not the list.
const IOS_REST_PX: f32 = 2.5;

impl FlingCurve {
    /// How long a roll that starts at `speed` (px/s) lasts, seconds.
    #[must_use]
    pub fn duration(self, speed: f32) -> f32 {
        let speed = speed.abs();
        if !speed.is_finite() || speed <= 0.0 {
            return 0.0;
        }
        match self {
            Self::Android => (ANDROID_INFLEXION * speed / ANDROID_FRICTION)
                .powf(1.0 / (ANDROID_DECELERATION - 1.0)),
            Self::Ios => (speed / (IOS_DECAY * IOS_REST_PX)).ln().max(0.0) / IOS_DECAY,
        }
    }

    /// How far it has come `after` seconds, px, and how fast it is then, px/s; both with the sign of `speed`.
    #[must_use]
    pub fn at(self, speed: f32, after: f32) -> (f32, f32) {
        let duration = self.duration(speed);
        if duration <= 0.0 {
            return (0.0, 0.0);
        }
        let after = after.clamp(0.0, duration);
        match self {
            Self::Android => {
                let distance = ANDROID_INFLEXION * speed * duration;
                let (done, slope) = android_spline(after / duration);
                (distance * done, distance * slope / duration)
            }
            Self::Ios => {
                let left = (-IOS_DECAY * after).exp();
                (speed / IOS_DECAY * (1.0 - left), speed * left)
            }
        }
    }
}

/// `OverScroller`'s spline: the part of the way done at the part `time` (0 to 1) of the duration, and its slope.
///
/// It is the cubic Bézier curve through (0, 0) and (1, 1) whose handles are (0.175, 0.5) and (0.35, 1)
/// (`START_TENSION · INFLEXION`, `1 - END_TENSION · (1 - INFLEXION)`). Android reads it from a table of 100 steps
/// made in the same way; here it is solved where it is asked for.
fn android_spline(time: f32) -> (f32, f32) {
    const X1: f32 = 0.175;
    const X2: f32 = 0.35;
    const Y1: f32 = 0.5;
    const Y2: f32 = 1.0;
    let curve = |s: f32, a: f32, b: f32| {
        let r = 1.0 - s;
        3.0 * s * r * (r * a + s * b) + s * s * s
    };
    let slope = |s: f32, a: f32, b: f32| {
        let r = 1.0 - s;
        3.0 * r * r * a + 6.0 * s * r * (b - a) + 3.0 * s * s * (1.0 - b)
    };
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    // 24 halvings: as exact as an f32 between 0 and 1 is.
    for _ in 0..24 {
        let middle = 0.5 * (low + high);
        if curve(middle, X1, X2) < time {
            low = middle;
        } else {
            high = middle;
        }
    }
    let s = 0.5 * (low + high);
    (curve(s, Y1, Y2), slope(s, Y1, Y2) / slope(s, X1, X2))
}

/// One axis of a roll.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct FlingAxis {
    /// The speed it started with, px/s; 0 when nothing rolls on this axis.
    speed: f32,
    /// How long it has rolled, seconds.
    elapsed: f32,
}

/// Which axis of a [`Fling`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlingAxisName {
    /// Sideways.
    X,
    /// Up and down.
    Y,
}

/// A box that rolls on by itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fling {
    curve: FlingCurve,
    x: FlingAxis,
    y: FlingAxis,
}

impl Fling {
    /// A roll that starts at `speed`, px/s. `None` when it is no speed at all.
    #[must_use]
    pub fn new(curve: FlingCurve, speed: LogicalPosition) -> Option<Self> {
        let axis = |speed: f32| FlingAxis {
            speed: if speed.is_finite() { speed } else { 0.0 },
            elapsed: 0.0,
        };
        let fling = Self {
            curve,
            x: axis(speed.x),
            y: axis(speed.y),
        };
        fling.is_rolling().then_some(fling)
    }

    /// Something still moves.
    #[must_use]
    pub fn is_rolling(&self) -> bool {
        self.x.speed != 0.0 || self.y.speed != 0.0
    }

    /// The next `dt` seconds of one axis: how far it moves, px, and how fast it is afterwards, px/s. `None` when
    /// nothing rolls there (any more).
    pub fn step(&mut self, name: FlingAxisName, dt: f32) -> Option<(f32, f32)> {
        let curve = self.curve;
        let axis = self.axis_mut(name);
        if axis.speed == 0.0 {
            return None;
        }
        let (before, _) = curve.at(axis.speed, axis.elapsed);
        axis.elapsed += dt.max(0.0);
        let (after, speed) = curve.at(axis.speed, axis.elapsed);
        if axis.elapsed < curve.duration(axis.speed) {
            Some((after - before, speed))
        } else {
            *axis = FlingAxis::default();
            Some((after - before, 0.0))
        }
    }

    /// The roll on one axis is over: an edge, or a box around this one goes on with it.
    pub fn stop(&mut self, name: FlingAxisName) {
        *self.axis_mut(name) = FlingAxis::default();
    }

    /// The same roll, on one axis only.
    #[must_use]
    pub fn only(mut self, name: FlingAxisName) -> Self {
        self.stop(match name {
            FlingAxisName::X => FlingAxisName::Y,
            FlingAxisName::Y => FlingAxisName::X,
        });
        self
    }

    /// This box takes over what `other` still has, axis by axis: the rest of a flick that a box inside it could not use.
    pub fn take_over(&mut self, other: Self) {
        for name in [FlingAxisName::X, FlingAxisName::Y] {
            let theirs = match name {
                FlingAxisName::X => other.x,
                FlingAxisName::Y => other.y,
            };
            if theirs.speed != 0.0 {
                *self.axis_mut(name) = theirs;
            }
        }
    }

    const fn axis_mut(&mut self, name: FlingAxisName) -> &mut FlingAxis {
        match name {
            FlingAxisName::X => &mut self.x,
            FlingAxisName::Y => &mut self.y,
        }
    }
}

#[cfg(test)]
#[path = "fling_test.rs"]
mod tests;
