//! Which finger scrolls, by how much, and with what speed it lets go.

use azul_core::geom::LogicalPosition;

use super::{EventTime, FingerPan, PanStep};
use crate::desktop::shell2::{android_core::slop::Move, common::first_finger::TouchPhase};

const A: u64 = 1;
const B: u64 = 2;

fn at(y: f32) -> LogicalPosition {
    LogicalPosition::new(50.0, y)
}

fn ms(ms: u32) -> EventTime {
    EventTime::System(f64::from(ms))
}

fn moved(finger: u64, y: f32) -> PanStep {
    PanStep::Moves {
        finger,
        by: (0.0, y),
    }
}

/// Mutation: the moves of a tap scroll; or the pan starts with the whole way, and the list jumps by the slop.
#[test]
fn a_finger_scrolls_by_what_it_moves_beyond_a_tap() {
    let mut pan = FingerPan::default();
    pan.lands((A, at(100.0)), &[], false, ms(0));
    assert_eq!(
        pan.moves((A, at(95.0)), Some(Move::Hold), ms(10)),
        PanStep::Stays
    );
    let start = Move::Start { delta: (0.0, -2.0) };
    assert_eq!(
        pan.moves((A, at(90.0)), Some(start), ms(20)),
        moved(A, -2.0)
    );
    assert_eq!(
        pan.moves((A, at(70.0)), Some(Move::Follow), ms(30)),
        moved(A, -20.0)
    );
    let PanStep::Lifts { finger, speed } = pan.lifts(A, TouchPhase::Ended, &[], ms(35)) else {
        panic!("the page hears of the end");
    };
    assert_eq!(finger, A);
    assert!(speed.y < -500.0, "it was fast: {speed:?}");
    assert_eq!(pan.finger(), None);
}

/// Mutation: the end told for every lift. The page would hear a scroll with each tap.
#[test]
fn a_tap_ends_no_scrolling_unless_it_stopped_a_list() {
    for stopped_a_roll in [false, true] {
        let mut pan = FingerPan::default();
        pan.lands((A, at(100.0)), &[], stopped_a_roll, ms(0));
        let rests = PanStep::Lifts {
            finger: A,
            speed: LogicalPosition::zero(),
        };
        let expected = if stopped_a_roll {
            rests
        } else {
            PanStep::Stays
        };
        assert_eq!(pan.lifts(A, TouchPhase::Ended, &[], ms(20)), expected);
    }
}

/// A finger that rested before it lifted, and one that the system took away, let nothing roll.
///
/// Mutation: the speed of the last movement whenever it was, or for every end.
#[test]
fn a_finger_that_rested_or_was_taken_away_has_no_speed() {
    for (phase, lift) in [(TouchPhase::Ended, 500), (TouchPhase::Cancelled, 35)] {
        let mut pan = FingerPan::default();
        pan.lands((A, at(100.0)), &[], false, ms(0));
        for step in 1..4_u8 {
            let y = 100.0 - 20.0 * f32::from(step);
            let step = pan.moves((A, at(y)), Some(Move::Follow), ms(10 * u32::from(step)));
            assert_eq!(step, moved(A, -20.0));
        }
        let rests = PanStep::Lifts {
            finger: A,
            speed: LogicalPosition::zero(),
        };
        assert_eq!(pan.lifts(A, phase, &[], ms(lift)), rests, "{phase:?}");
    }
}

/// Mutation: the second finger takes the pan over when it lands; or the list jumps to it when the first one lifts.
#[test]
fn a_second_finger_goes_on_from_where_it_is() {
    let mut pan = FingerPan::default();
    pan.lands((A, at(100.0)), &[], false, ms(0));
    assert_eq!(
        pan.moves((A, at(80.0)), Some(Move::Follow), ms(10)),
        moved(A, -20.0)
    );
    pan.lands((B, at(300.0)), &[(A, at(80.0))], false, ms(20));
    assert_eq!(pan.moves((B, at(310.0)), None, ms(30)), PanStep::Stays);
    assert_eq!(
        pan.moves((A, at(75.0)), Some(Move::Follow), ms(40)),
        moved(A, -5.0)
    );
    let left = pan.lifts(A, TouchPhase::Ended, &[(B, at(310.0))], ms(50));
    assert_eq!(left, PanStep::Stays, "a finger is still down");
    assert_eq!(pan.moves((B, at(305.0)), None, ms(60)), moved(B, -5.0));
    assert!(matches!(
        pan.lifts(B, TouchPhase::Ended, &[], ms(70)),
        PanStep::Lifts { finger: B, .. }
    ));
}

/// The lift of a finger got lost. The next one that lands is alone, and pans.
///
/// Mutation: the pan kept for a finger that is not among those that are down.
#[test]
fn a_finger_whose_lift_got_lost_keeps_no_other_from_scrolling() {
    let mut pan = FingerPan::default();
    pan.lands((A, at(100.0)), &[], false, ms(0));
    pan.lands((B, at(200.0)), &[], false, ms(1000));
    assert_eq!(
        pan.moves((B, at(180.0)), Some(Move::Follow), ms(1010)),
        moved(B, -20.0)
    );
}

/// Its shape changed and not its place: no step, and no sample that would make a fast finger a resting one.
///
/// Mutation: every event of the finger taken as a movement.
#[test]
fn a_finger_that_only_changes_its_shape_scrolls_nothing() {
    let mut pan = FingerPan::default();
    pan.lands((A, at(100.0)), &[], false, ms(0));
    assert_eq!(
        pan.moves((A, at(80.0)), Some(Move::Follow), ms(10)),
        moved(A, -20.0)
    );
    assert_eq!(
        pan.moves((A, at(80.0)), Some(Move::Follow), EventTime::Now),
        PanStep::Stays
    );
    let PanStep::Lifts { speed, .. } = pan.lifts(A, TouchPhase::Ended, &[], ms(15)) else {
        panic!("it scrolled");
    };
    assert!(speed.y < -500.0, "{speed:?}");
}
