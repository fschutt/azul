//! The fold of the window's tab content at a compact height, as a table of windows: a phone held sideways starts folded, one held
//! upright and a desktop window do not, and what the app started with or a person chose holds for the session. No window: the rule
//! is a function of the height, of whether the window is a touch window, and of who decided the flag last.
//!
//! (The windows of a touch platform are every window of it; these tests run on a host, where only a window that simulates a phone
//! is one: `display_preset`.)

#![cfg(not(any(target_os = "android", target_os = "ios")))]

use azul_core::{display_features::DisplayPreset, window::WindowFlags};

use super::*;

/// A window that simulates a Pixel 8, folded or not as it was made.
fn phone(hidden: bool) -> WindowFlags {
    WindowFlags {
        display_preset: DisplayPreset::Pixel8,
        tab_content_hidden: hidden,
        ..WindowFlags::default()
    }
}

/// A desktop window (no preset), folded or not as it was made.
fn desktop(hidden: bool) -> WindowFlags {
    WindowFlags {
        tab_content_hidden: hidden,
        ..WindowFlags::default()
    }
}

/// The heights of the windows of the table: a phone held sideways (the two sizes QA's audit had), held upright, a tablet's.
const SIDEWAYS: f32 = 411.0;
const SIDEWAYS_IPHONE: f32 = 393.0;
const UPRIGHT: f32 = 914.0;
const DESK: f32 = 800.0;

#[test]
fn compact_height_is_a_touch_window_under_480_dp() {
    assert!(is_compact_height(SIDEWAYS, true));
    assert!(is_compact_height(SIDEWAYS_IPHONE, true));
    assert!(is_compact_height(479.5, true));
    assert!(!is_compact_height(480.0, true), "480 dp is not under 480 dp");
    assert!(!is_compact_height(UPRIGHT, true));
    assert!(!is_compact_height(DESK, true));
    // A desktop window of any height is the desktop's: whoever made it short chose its chrome.
    assert!(!is_compact_height(SIDEWAYS, false));
    assert!(!is_compact_height(100.0, false));
    // What makes a window a touch window on a host: a preset that simulates a phone.
    assert!(is_touch_window(DisplayPreset::Pixel8));
    assert!(!is_touch_window(DisplayPreset::Off));
}

#[test]
fn a_phone_held_sideways_starts_folded() {
    for height in [SIDEWAYS, SIDEWAYS_IPHONE, 360.0] {
        let mut fold = TabFold::new();
        let mut flags = phone(false);
        assert!(fold.settle(&mut flags, height), "the first look at {height} folds it");
        assert!(flags.tab_content_hidden, "{height}: folded");
        assert!(!fold.settle(&mut flags, height), "{height}: nothing more to do at the second look");
        assert!(flags.tab_content_hidden);
    }
}

#[test]
fn a_phone_held_upright_and_a_desktop_window_start_as_they_were_made() {
    for (flags, height, what) in [
        (phone(false), UPRIGHT, "a phone held upright"),
        (phone(false), DESK, "a window of a preset that is tall"),
        (phone(false), 480.0, "a window exactly 480 dp high"),
        (desktop(false), DESK, "a desktop window"),
        (desktop(false), SIDEWAYS, "a desktop window made short"),
        (desktop(false), 450.0, "a desktop window of 800 x 450"),
    ] {
        let mut fold = TabFold::new();
        let mut flags = flags;
        let before = flags;
        assert!(!fold.settle(&mut flags, height), "{what}: nothing changes");
        assert_eq!(flags, before, "{what}: the flags are as they were");
    }
}

#[test]
fn only_the_fold_is_ever_written() {
    let mut fold = TabFold::new();
    let mut flags = phone(false);
    let before = flags;
    assert!(fold.settle(&mut flags, SIDEWAYS));
    assert_eq!(
        WindowFlags { tab_content_hidden: false, ..flags },
        before,
        "every other flag is the app's"
    );
}

#[test]
fn what_the_engine_folded_it_unfolds_when_the_phone_is_upright_again() {
    let mut fold = TabFold::new();
    let mut flags = phone(false);
    assert!(fold.settle(&mut flags, SIDEWAYS), "sideways: folded");
    assert!(flags.tab_content_hidden);
    assert!(fold.settle(&mut flags, UPRIGHT), "upright: the band as it was");
    assert!(!flags.tab_content_hidden);
    assert!(fold.settle(&mut flags, SIDEWAYS_IPHONE), "sideways again: folded again");
    assert!(flags.tab_content_hidden);
    assert!(!fold.settle(&mut flags, SIDEWAYS_IPHONE));
}

#[test]
fn a_person_who_unfolds_the_band_holds_it_for_the_session() {
    let mut fold = TabFold::new();
    let mut flags = phone(false);
    assert!(fold.settle(&mut flags, SIDEWAYS));
    // The chevron: the person unfolds it.
    flags.tab_content_hidden = false;
    for height in [SIDEWAYS, UPRIGHT, SIDEWAYS, SIDEWAYS_IPHONE, UPRIGHT, SIDEWAYS] {
        assert!(!fold.settle(&mut flags, height), "{height}: the engine leaves it");
        assert!(!flags.tab_content_hidden, "{height}: unfolded for the session");
    }
}

#[test]
fn a_person_who_folds_the_band_upright_holds_it_for_the_session() {
    let mut fold = TabFold::new();
    let mut flags = phone(false);
    assert!(!fold.settle(&mut flags, UPRIGHT));
    // The chevron: the person folds it.
    flags.tab_content_hidden = true;
    for height in [UPRIGHT, SIDEWAYS, UPRIGHT, DESK] {
        assert!(!fold.settle(&mut flags, height), "{height}: the engine leaves it");
        assert!(flags.tab_content_hidden, "{height}: folded for the session");
    }
}

#[test]
fn a_person_who_unfolds_and_folds_again_still_decides() {
    let mut fold = TabFold::new();
    let mut flags = phone(false);
    assert!(fold.settle(&mut flags, SIDEWAYS));
    flags.tab_content_hidden = false;
    assert!(!fold.settle(&mut flags, SIDEWAYS));
    flags.tab_content_hidden = true;
    assert!(!fold.settle(&mut flags, SIDEWAYS));
    // Upright: the person's fold stays, as the engine never wrote the value now there.
    assert!(!fold.settle(&mut flags, UPRIGHT));
    assert!(flags.tab_content_hidden);
}

#[test]
fn an_app_that_starts_folded_keeps_its_value_whatever_the_window_does() {
    // A writing app on a phone: `shell::start_folded` set the flag in the window's options.
    for flags in [phone(true), desktop(true)] {
        let mut fold = TabFold::new();
        let mut flags = flags;
        for height in [UPRIGHT, SIDEWAYS, UPRIGHT, SIDEWAYS_IPHONE, DESK] {
            assert!(!fold.settle(&mut flags, height), "{height}: the engine does not touch what the app started with");
            assert!(flags.tab_content_hidden, "{height}: still folded");
        }
    }
}

#[test]
fn a_change_between_two_looks_is_somebodys_whatever_it_was() {
    // The app's own callback (`modify_window_state`) folds the band on a desktop window, then the window is a phone held sideways.
    let mut fold = TabFold::new();
    let mut flags = phone(false);
    assert!(!fold.settle(&mut flags, UPRIGHT));
    flags.tab_content_hidden = true;
    assert!(!fold.settle(&mut flags, SIDEWAYS));
    flags.tab_content_hidden = false;
    assert!(!fold.settle(&mut flags, SIDEWAYS), "unfolded by somebody on a short window: theirs");
    assert!(!flags.tab_content_hidden);
}

#[test]
fn a_look_in_the_same_pass_as_the_change_is_the_persons() {
    // The person unfolds in the pass in which the window also turns upright: theirs, not the engine's to take back.
    let mut fold = TabFold::new();
    let mut flags = phone(false);
    assert!(fold.settle(&mut flags, SIDEWAYS));
    flags.tab_content_hidden = false;
    assert!(!fold.settle(&mut flags, UPRIGHT));
    assert!(!fold.settle(&mut flags, SIDEWAYS));
    assert!(!flags.tab_content_hidden);
}
