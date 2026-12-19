//! The figures of the login screen: one for every day of the year, each a picture the engine reads.

use super::*;

#[test]
fn every_month_has_a_figure_and_the_day_takes_turns() {
    for month in 1..=12 {
        assert!(CUTOUTS.iter().any(|cutout| cutout.month == month), "month {month}");
        for day in 1..=31 {
            assert_eq!(of(month, day).month, month, "{month}/{day}");
        }
    }
    // January has two figures: the first of the month and the second differ, the third is the first again
    assert_eq!(of(1, 1).name, "01-servant-blue");
    assert_eq!(of(1, 2).name, "01-boy-bending");
    assert_eq!(of(1, 3).name, "01-servant-blue");
    // November has the one cut by hand
    assert_eq!(of(11, 19).name, "11-swineherd");
}

#[test]
fn a_date_outside_the_calendar_is_january() {
    assert_eq!(of(0, 0).name, "01-servant-blue");
    assert_eq!(of(13, 40).month, 1);
    assert_eq!(month_key(0), "kit-month-january");
    assert_eq!(month_key(11), "kit-month-november");
    assert_eq!(month_key(99), "kit-month-january");
}

#[test]
fn the_local_date_is_a_day_of_the_calendar() {
    let (month, day) = today();
    assert!((1..=12).contains(&month) && (1..=31).contains(&day), "{month}/{day}");
}

#[test]
fn every_figure_decodes_and_is_listed_once() {
    for (index, cutout) in CUTOUTS.iter().enumerate() {
        assert!(decode(cutout).is_some(), "resources/login-art/{}.webp is a picture the engine reads", cutout.name);
        assert!(cutout.size.0 > 0.0 && cutout.size.1 > 0.0, "{}", cutout.name);
        assert_eq!(CUTOUTS.iter().position(|other| other.name == cutout.name), Some(index), "{}", cutout.name);
    }
}

#[test]
fn a_figure_fits_its_box_and_grows_only_so_far() {
    let lord = of(4, 1);
    let (width, height) = fit(lord, (360.0, 440.0), 1.5);
    assert!(width <= 360.0 && (height - 440.0).abs() < 1.0, "{width} x {height}");
    let boy = of(1, 2);
    assert_eq!(fit(boy, (360.0, 440.0), 1.5), ((147.0_f32 * 1.5).round(), (157.0_f32 * 1.5).round()));
}
