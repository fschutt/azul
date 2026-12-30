//! The squares of a new computer take turns, and each one is as large as a camera needs it.

use std::collections::BTreeSet;

use azcloud_kit::devices::{Joining, Shown};

use super::*;
use crate::camera::For;

fn shown() -> Shown {
    Joining::begin().and_then(|joining| joining.shown()).expect("a new computer")
}

#[test]
fn every_square_has_its_turn() {
    let of = shown().code.lines().count();
    let begin = 1_798_600_000_123;
    let round: Vec<usize> = (0..of as u64).map(|turn| stands_there(of, begin + turn * EACH_MS)).collect();
    assert_eq!(round.iter().collect::<BTreeSet<_>>().len(), of, "{round:?}");
    let start = begin / EACH_MS * EACH_MS;
    assert_eq!(stands_there(of, start), stands_there(of, start + EACH_MS - 1), "it stands still for its whole turn");
    assert_eq!(stands_there(0, begin), 0);
}

/// The dialog is 440 px wide, and a small phone 360 px with 16 px on each side.
#[test]
fn a_square_fits_into_the_page() {
    for line in shown().code.lines() {
        let points = QrCode::encode(line.as_bytes()).expect("the line fits into a square").size() + 2 * QUIET;
        assert!(points * POINT_PX <= 440, "{points} points");
        assert!(points * POINT_PX_PHONE <= 328, "{points} points");
    }
}

#[test]
fn the_squares_rest_while_somebody_writes_and_end_with_the_page() {
    let joining = |line: &str| Then::Joining { shown: shown(), line: line.to_string() };
    let mut on = Lens::default();
    on.turn(For::Line);
    assert_eq!(Turns::of(&joining(""), &Lens::Off), Turns::GoOn);
    assert_eq!(Turns::of(&joining(""), &Lens::Refused), Turns::GoOn);
    assert_eq!(Turns::of(&joining("azlin://"), &Lens::Off), Turns::Rest);
    assert_eq!(Turns::of(&joining(""), &on), Turns::End);
    assert_eq!(Turns::of(&Then::Ask, &Lens::Off), Turns::End);
}
