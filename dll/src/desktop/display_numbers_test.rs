//! Unit tests for assigning native display IDs to monitors.

use azul_core::{
    screencap::ScreenCaptureSource,
    window::{Monitor, MonitorId},
};

use super::{number_in_name, number_monitors, number_of_source, place_of_source, NO_NUMBER};

fn monitors(n: usize) -> Vec<Monitor> {
    (0..n).map(|i| Monitor { monitor_id: MonitorId { index: i, hash: i as u64 + 1 }, ..Monitor::default() }).collect()
}

/// The n-th number goes to the n-th monitor; the monitors keep everything else.
///
/// Mutation: the numbers in the wrong order; a monitor that loses its id.
#[test]
fn the_nth_number_goes_to_the_nth_monitor() {
    let numbered = number_monitors(monitors(3), &[69_733_382, 1_234, 99]);
    assert_eq!(numbered.iter().map(|m| m.native_id).collect::<Vec<_>>(), vec![69_733_382, 1_234, 99]);
    assert_eq!(numbered.iter().map(|m| m.monitor_id.index).collect::<Vec<_>>(), vec![0, 1, 2]);
}

/// Monitors without a matching system number keep 0; extra numbers beyond the monitor count are ignored.
///
/// Mutation: a missing number taken from another monitor.
#[test]
fn a_monitor_without_a_number_keeps_zero() {
    assert_eq!(number_monitors(monitors(2), &[]).iter().map(|m| m.native_id).collect::<Vec<_>>(), vec![0, 0]);
    assert_eq!(number_monitors(monitors(3), &[7]).iter().map(|m| m.native_id).collect::<Vec<_>>(), vec![7, 0, 0]);
    assert_eq!(number_monitors(monitors(1), &[7, 8, 9]).iter().map(|m| m.native_id).collect::<Vec<_>>(), vec![7]);
    assert!(number_monitors(Vec::new(), &[7]).is_empty());
}

/// A monitor made by hand has no number.
#[test]
fn a_monitor_starts_without_a_number() {
    assert_eq!(Monitor::default().native_id, 0);
}

/// Windows: two screens, the main one is the second in the list. Each way to name a screen leads to that screen or to none.
///
/// Mutation: the first screen for one that is not there; the first in the list taken for the main one.
#[test]
fn a_chosen_screen_is_that_screen_or_none() {
    let mut list = number_monitors(monitors(2), &[2, 1]);
    list[1].is_primary_monitor = true;
    assert_eq!(number_of_source(ScreenCaptureSource::PrimaryDisplay, &list), Some(1));
    assert_eq!(number_of_source(ScreenCaptureSource::DisplayId(0), &list), Some(1), "the number 0 is the main display");
    assert_eq!(number_of_source(ScreenCaptureSource::Display(0), &list), Some(2));
    assert_eq!(number_of_source(ScreenCaptureSource::Display(1), &list), Some(1));
    assert_eq!(number_of_source(ScreenCaptureSource::DisplayId(2), &list), Some(2));
    // a screen that was pulled out keeps its number, which no output has
    assert_eq!(number_of_source(ScreenCaptureSource::DisplayId(7), &list), Some(7));
    for gone in [ScreenCaptureSource::Display(2), ScreenCaptureSource::Display(u32::MAX), ScreenCaptureSource::Window(3)] {
        assert_eq!(number_of_source(gone, &list), None, "{gone:?}");
    }
    assert_eq!(number_of_source(ScreenCaptureSource::PrimaryDisplay, &monitors(2)), None, "nobody says which is the main one");
}

/// The screens that an app offers on Windows have different numbers, and one without a number never counts as the main one.
///
/// Mutation: 0 for a name without a number, which is the main display.
#[test]
fn a_windows_display_has_the_number_of_its_name() {
    assert_eq!(number_in_name(r"\\.\DISPLAY1"), Some(1));
    assert_eq!(number_in_name(r"\\.\DISPLAY12"), Some(12));
    for other in ["", "DISPLAY1", r"\\.\DISPLAY", r"\\.\DISPLAY0", r"\\.\DISPLAY1\Monitor0", "HDMI-1"] {
        assert_eq!(number_in_name(other), None, "{other}");
    }
    assert_ne!(NO_NUMBER, 0);
}

/// macOS: the main display is the second that the system lists. A display that was pulled out is refused, and not the first one shown.
///
/// Mutation: the first display for one that is not there; the last one for an index that is too high.
#[test]
fn a_mac_captures_the_chosen_display_or_none() {
    let numbers = [69_733_382, 1];
    let place = |source| place_of_source(source, Some(1), &numbers);
    assert_eq!(place(ScreenCaptureSource::PrimaryDisplay), Some(1));
    assert_eq!(place(ScreenCaptureSource::DisplayId(0)), Some(1), "the number 0 is the main display");
    assert_eq!(place(ScreenCaptureSource::DisplayId(69_733_382)), Some(0));
    assert_eq!(place(ScreenCaptureSource::Display(1)), Some(1));
    for gone in [ScreenCaptureSource::DisplayId(7), ScreenCaptureSource::DisplayId(NO_NUMBER), ScreenCaptureSource::Display(2), ScreenCaptureSource::Window(1)] {
        assert_eq!(place(gone), None, "{gone:?}");
    }
    assert_eq!(place_of_source(ScreenCaptureSource::PrimaryDisplay, None, &numbers), None, "two displays, and nobody says which is the main one");
    assert_eq!(place_of_source(ScreenCaptureSource::PrimaryDisplay, None, &[5]), Some(0), "the only display");
    assert_eq!(place_of_source(ScreenCaptureSource::PrimaryDisplay, Some(1), &[]), None);
}
