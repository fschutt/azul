//! The speed of a finger at its lift, and how the systems' own lists roll out.

use azul_core::geom::LogicalPosition;

use super::{fling_speed, FingerSpeed, Fling, FlingAxisName, FlingCurve};

fn at(x: f32, y: f32) -> LogicalPosition {
    LogicalPosition { x, y }
}

/// A finger that sends a sample every `every` ms for `ms`, at the places `path` names; its speed at the last one.
fn moved(ms: u32, every: usize, path: impl Fn(f32) -> LogicalPosition) -> LogicalPosition {
    let mut finger = FingerSpeed::default();
    for t in (0..=ms).step_by(every) {
        finger.add(f64::from(t), path(f64::from(t) as f32));
    }
    finger.at_lift(f64::from(ms))
}

fn near(a: f32, b: f32, off: f32) -> bool {
    (a - b).abs() <= off
}

// ------------------------------------------------------------------ the finger

#[test]
fn a_steady_finger_has_the_speed_it_moved_with() {
    let speed = moved(80, 8, |t| at(300.0, 700.0 - t));
    assert!(
        near(speed.y, -1000.0, 0.5),
        "1 px each ms upwards: {speed:?}"
    );
    assert!(near(speed.x, 0.0, 0.01), "{speed:?}");
}

#[test]
fn the_speed_is_the_one_at_the_lift_not_the_mean_of_the_way() {
    // From rest with 20,000 px/s²: 1,200 px/s after 60 ms, 600 px/s on average.
    let speed = moved(60, 10, |t| {
        at(0.0, 0.5 * 20_000.0 * (t / 1000.0) * (t / 1000.0))
    });
    assert!(near(speed.y, 1200.0, 2.0), "{speed:?}");
}

#[test]
fn only_the_last_tenth_of_a_second_counts() {
    let speed = moved(300, 10, |t| {
        at(
            0.0,
            if t < 200.0 {
                0.1 * t
            } else {
                20.0 + 2.0 * (t - 200.0)
            },
        )
    });
    assert!(
        near(speed.y, 2000.0, 1.0),
        "slow for 200 ms, then 2 px each ms: {speed:?}"
    );
}

#[test]
fn a_finger_that_rested_before_it_lifted_flicks_nothing() {
    let mut finger = FingerSpeed::default();
    for t in 0..10 {
        finger.add(
            f64::from(t) * 8.0,
            at(0.0, f32::from(u8::try_from(t).expect("small")) * 16.0),
        );
    }
    assert!(
        finger.at_lift(72.0 + 40.0).y > 1000.0,
        "40 ms is the usual gap between two samples of a busy phone"
    );
    assert_eq!(finger.at_lift(72.0 + 41.0), at(0.0, 0.0));
}

#[test]
fn what_came_before_a_rest_is_another_movement() {
    let mut finger = FingerSpeed::default();
    for (t, y) in [
        (0.0, 0.0),
        (8.0, 100.0),
        (16.0, 200.0),
        (70.0, 200.0),
        (78.0, 201.0),
        (86.0, 202.0),
    ] {
        finger.add(t, at(0.0, y));
    }
    assert!(
        near(finger.at_lift(90.0).y, 125.0, 0.5),
        "1 px in 8 ms: {:?}",
        finger.at_lift(90.0)
    );
}

#[test]
fn one_sample_is_no_movement_and_two_are_a_line() {
    let mut finger = FingerSpeed::default();
    assert_eq!(finger.at_lift(0.0), at(0.0, 0.0));
    finger.add(10.0, at(5.0, 5.0));
    assert_eq!(finger.at_lift(11.0), at(0.0, 0.0));
    finger.add(20.0, at(5.0, 15.0));
    assert!(near(finger.at_lift(21.0).y, 1000.0, 0.5));
    finger.clear();
    assert_eq!(finger.at_lift(21.0), at(0.0, 0.0));
}

#[test]
fn times_and_places_that_are_no_numbers_do_not_count() {
    let mut finger = FingerSpeed::default();
    finger.add(f64::NAN, at(0.0, 0.0));
    finger.add(0.0, at(f32::NAN, 0.0));
    finger.add(0.0, at(0.0, f32::INFINITY));
    finger.add(0.0, at(0.0, 0.0));
    finger.add(10.0, at(0.0, 10.0));
    // Two samples of one moment: the later one is the place.
    finger.add(10.0, at(0.0, 20.0));
    assert!(near(finger.at_lift(12.0).y, 2000.0, 0.5));
    assert_eq!(finger.at_lift(f64::NAN), at(0.0, 0.0));
    // Another clock (a window that was away): a new movement.
    finger.add(3.0, at(0.0, 0.0));
    assert_eq!(finger.at_lift(4.0), at(0.0, 0.0));
}

#[test]
fn a_finger_that_moves_for_an_hour_keeps_a_handful_of_samples() {
    let mut finger = FingerSpeed::default();
    for t in 0..100_000_u32 {
        finger.add(f64::from(t), at(0.0, 0.0));
    }
    assert!(finger.samples.len() <= 20, "{}", finger.samples.len());
}

// ------------------------------------------------------------------ what a lift starts

#[test]
fn a_lift_rolls_between_the_systems_slowest_and_fastest_fling() {
    assert_eq!(fling_speed(at(0.0, 49.0), 50.0, 8000.0), None);
    assert_eq!(
        fling_speed(at(0.0, -50.0), 50.0, 8000.0),
        Some(at(0.0, -50.0))
    );
    assert_eq!(
        fling_speed(at(0.0, 90_000.0), 50.0, 8000.0),
        Some(at(0.0, 8000.0))
    );
    assert_eq!(fling_speed(at(f32::NAN, f32::NAN), 50.0, 8000.0), None);
    assert_eq!(fling_speed(at(0.0, 0.0), 0.0, 8000.0), None);
}

#[test]
fn a_flick_that_is_not_quite_upright_rolls_upright() {
    assert_eq!(
        fling_speed(at(400.0, -1000.0), 50.0, 8000.0),
        Some(at(0.0, -1000.0))
    );
    assert_eq!(
        fling_speed(at(1000.0, 400.0), 50.0, 8000.0),
        Some(at(1000.0, 0.0))
    );
    assert_eq!(
        fling_speed(at(900.0, 1000.0), 50.0, 8000.0),
        Some(at(900.0, 1000.0)),
        "a flick across a map"
    );
}

// ------------------------------------------------------------------ the curves

/// The reference: `OverScroller.SplineOverScroller` of the Android sources, run as it stands there (its table of 100
/// steps, its rounding to whole ms) at density 1. Computed, not read from a phone.
#[test]
fn a_list_rolls_like_androids_over_scroller() {
    for (speed, seconds, distance, after) in [
        (
            300.0,
            0.228,
            24.02,
            [12.77, 19.48, 23.87, 24.02, 24.02, 24.02],
        ),
        (
            1000.0,
            0.555,
            194.31,
            [48.32, 88.76, 142.54, 187.15, 194.31, 194.31],
        ),
        (
            3000.0,
            1.246,
            1308.92,
            [149.02, 291.97, 544.07, 898.44, 1224.73, 1308.92],
        ),
        (
            8000.0,
            2.566,
            7186.36,
            [399.46, 794.84, 1558.91, 2914.64, 4846.13, 6667.48],
        ),
    ] {
        let curve = FlingCurve::Android;
        assert!(
            near(curve.duration(speed), seconds, 0.002),
            "{speed}: {}",
            curve.duration(speed)
        );
        assert!(
            near(curve.at(speed, 60.0).0, distance, 1.0),
            "{speed}: {:?}",
            curve.at(speed, 60.0)
        );
        for (ms, px) in [0.05, 0.1, 0.2, 0.4, 0.8, 1.6].into_iter().zip(after) {
            assert!(
                near(curve.at(speed, ms).0, px, 1.0),
                "{speed} after {ms} s: {:?}, wanted {px}",
                curve.at(speed, ms)
            );
        }
    }
}

/// The reference: `UIScrollView.DecelerationRate.normal`, documented as 0.998: the speed that is left after each ms. The
/// whole way is that curve's without its last 2.5 px.
#[test]
fn a_list_rolls_like_ui_scroll_view() {
    for (speed, seconds, distance, after) in [
        (
            300.0,
            2.045,
            147.35,
            [14.27, 27.19, 49.44, 82.57, 119.64, 143.76],
        ),
        (
            1000.0,
            2.646,
            497.0,
            [47.58, 90.63, 164.81, 275.24, 398.81, 479.2],
        ),
        (
            8000.0,
            3.685,
            3993.5,
            [380.63, 725.01, 1318.47, 2201.92, 3190.51, 3833.63],
        ),
    ] {
        let curve = FlingCurve::Ios;
        assert!(
            near(curve.duration(speed), seconds, 0.002),
            "{speed}: {}",
            curve.duration(speed)
        );
        assert!(
            near(curve.at(speed, 60.0).0, distance, 1.0),
            "{speed}: {:?}",
            curve.at(speed, 60.0)
        );
        for (ms, px) in [0.05, 0.1, 0.2, 0.4, 0.8, 1.6].into_iter().zip(after) {
            assert!(
                near(curve.at(speed, ms).0, px, 0.5),
                "{speed} after {ms} s: {:?}, wanted {px}",
                curve.at(speed, ms)
            );
        }
    }
}

#[test]
fn the_roll_starts_with_the_speed_of_the_finger_and_only_gets_slower() {
    for curve in [FlingCurve::Android, FlingCurve::Ios] {
        for speed in [-6000.0_f32, -80.0, 80.0, 1000.0, 6000.0] {
            let first = curve.at(speed, 0.0).1;
            assert!(
                near(first, speed, speed.abs() * 0.01),
                "{curve:?}: the finger had {speed}, the list has {first}"
            );
            let mut before = speed.abs() * 1.01;
            let steps = 200_u8;
            for i in 0..=steps {
                let (way, now) = curve.at(
                    speed,
                    curve.duration(speed) * f32::from(i) / f32::from(steps),
                );
                assert!(
                    way * speed >= 0.0 && now * speed >= 0.0,
                    "{curve:?}: never backwards"
                );
                assert!(
                    now.abs() <= before,
                    "{curve:?}, {speed}: {now} after {before}"
                );
                before = now.abs();
            }
        }
    }
}

#[test]
fn it_comes_to_the_same_place_in_steps_of_any_length() {
    for curve in [FlingCurve::Android, FlingCurve::Ios] {
        let whole = curve.at(2000.0, 60.0).0;
        for dt in [0.004, 0.0083, 0.0167, 0.1, 0.25] {
            let mut fling = Fling::new(curve, at(0.0, 2000.0)).expect("it rolls");
            let (mut way, mut steps) = (0.0_f32, 0_u32);
            while let Some((step, _)) = fling.step(FlingAxisName::Y, dt) {
                way += step;
                steps += 1;
                assert!(steps < 5000, "{curve:?}: it never rests");
            }
            assert!(!fling.is_rolling());
            assert!(
                near(way, whole, 0.5),
                "{curve:?} in steps of {dt} s: {way}, wanted {whole}"
            );
        }
    }
}

#[test]
fn numbers_that_are_none_roll_nothing() {
    for curve in [FlingCurve::Android, FlingCurve::Ios] {
        for speed in [0.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(curve.at(speed, 0.1), (0.0, 0.0), "{curve:?} {speed}");
            assert!(Fling::new(curve, at(speed, speed)).is_none());
        }
        // Slower than the slowest roll of UIKit: over at once, not a negative time.
        assert!(curve.duration(0.01) >= 0.0);
    }
}

#[test]
fn each_axis_rolls_by_itself() {
    let mut fling = Fling::new(FlingCurve::Android, at(900.0, 1000.0)).expect("it rolls");
    let mut across = fling.only(FlingAxisName::X);
    assert!(across.step(FlingAxisName::Y, 0.016).is_none());
    assert!(across.step(FlingAxisName::X, 0.016).is_some());
    fling.stop(FlingAxisName::X);
    assert!(fling.step(FlingAxisName::X, 0.016).is_none());
    assert!(fling.step(FlingAxisName::Y, 0.016).is_some());
    fling.take_over(across);
    let on_x = fling.step(FlingAxisName::X, 0.016).expect("taken over").0;
    assert!(
        on_x > 0.0 && on_x < across.curve.at(900.0, 0.016).0,
        "it goes on, it does not start again: {on_x}"
    );
    fling.stop(FlingAxisName::X);
    fling.stop(FlingAxisName::Y);
    assert!(!fling.is_rolling());
}
