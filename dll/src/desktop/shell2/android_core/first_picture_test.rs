//! The first picture against the window's insets (ledger WPS-3). No device.

use super::*;
use crate::desktop::shell2::android_core::display::VERSION;

/// The features array of a phone with no cutout: the status bar shown or hidden, the navigation bar shown.
fn features(status_visible: bool) -> Vec<i32> {
    let mut a = vec![VERSION, 0];
    a.extend([0, 0, 0, 0]); // the corners
    a.extend([1, 0, 0, 1080, 128, i32::from(status_visible)]); // the status bar
    a.extend([1, 0, 2316, 1080, 2400, 1]); // the navigation bar
    a.push(0);
    a
}

const TOP_BAR: [i32; 5] = [128, 126, 0, 0, 0];

/// An app that hides nothing: its first dispatch was applied before the first layout, which was made with it.
#[test]
fn a_layout_made_with_the_first_dispatch_is_final_for_an_app_that_hides_nothing() {
    let mut p = FirstPicture::default();
    assert!(!p.picture_is_final(false, false, false), "no dispatch and no layout yet");
    p.insets_arrived(TOP_BAR);
    p.features_arrived(&features(true));
    assert!(!p.picture_is_final(false, false, false), "the dispatch is here, no layout was made with it");
    p.layout_made();
    assert!(p.picture_is_final(false, false, false));
    assert_eq!(p.first_posted(true), Tell::Nothing, "the starting window goes as it always did");
}

/// The first layout came before the first dispatch: its picture is not final, the dispatch alone does not make it so, and the layout
/// that has it does.
#[test]
fn a_layout_made_before_the_dispatch_is_not_final_until_a_layout_has_it() {
    let mut p = FirstPicture::default();
    p.layout_made();
    assert!(!p.picture_is_final(false, false, false), "a layout with no dispatch known");
    assert_eq!(p.first_posted(false), Tell::InsetsMissing);
    p.insets_arrived(TOP_BAR);
    p.features_arrived(&features(true));
    assert!(!p.picture_is_final(false, false, false), "the dispatch came, the picture on the screen is the one without it");
    assert_eq!(p.later(false), Tell::Nothing);
    p.layout_made();
    assert!(p.picture_is_final(false, false, false));
    assert_eq!(p.later(true), Tell::InsetsFinal);
    assert_eq!(p.later(true), Tell::Nothing, "once");
}

/// A dispatch that equals what the layout was made with asks for no new layout (`apply_insets` returns early): the picture is final.
#[test]
fn a_dispatch_that_equals_what_the_layout_has_makes_the_picture_final_at_once() {
    let mut p = FirstPicture::default();
    p.layout_made(); // zero insets, no features
    assert_eq!(p.first_posted(p.picture_is_final(false, false, false)), Tell::InsetsMissing);
    p.insets_arrived([0; 5]);
    assert!(p.picture_is_final(false, false, false), "the same insets, no features to differ: the picture is right as it is");
    assert_eq!(p.later(p.picture_is_final(false, false, false)), Tell::InsetsFinal);
}

/// The request of an app that hides the status bar is not in the first dispatch (it shows the bar): not final until a dispatch shows
/// the bar hidden, and a layout was made with that one.
#[test]
fn an_app_that_hides_the_status_bar_waits_for_the_dispatch_that_shows_it_hidden() {
    let mut p = FirstPicture::default();
    p.insets_arrived(TOP_BAR);
    p.features_arrived(&features(true));
    p.layout_made();
    assert!(!p.picture_is_final(true, false, false), "dispatch 1: the bar the app hides is still shown");
    p.features_arrived(&features(false));
    assert!(!p.picture_is_final(true, false, false), "dispatch 2 shows it hidden, with the SAME insets, but the layout was made with the features of dispatch 1");
    p.layout_made();
    assert!(p.picture_is_final(true, false, false));
}

/// Features that could not be read are no answer to a request: it stays open (the activity's bounded wait ends it), and the
/// cutout area asked for without features is the same.
#[test]
fn a_request_without_features_is_not_final() {
    let mut p = FirstPicture::default();
    p.insets_arrived(TOP_BAR);
    p.layout_made();
    assert!(!p.picture_is_final(true, false, false));
    assert!(!p.picture_is_final(false, false, true));
    p.features_arrived(&[7, 7]);
    p.layout_made();
    assert!(!p.picture_is_final(true, false, false), "an array of another version says nothing");
    assert!(p.picture_is_final(false, false, false), "and an app that asks nothing does not need it");
}

/// A first picture that is final tells the activity nothing, now or later.
#[test]
fn a_first_picture_that_is_final_tells_nothing() {
    let mut p = FirstPicture::default();
    assert_eq!(p.first_posted(true), Tell::Nothing);
    assert_eq!(p.later(true), Tell::Nothing, "nothing was told missing, nothing is told final");
}

/// A first picture that is not final tells the activity once, and the picture that is final lets it go once.
#[test]
fn a_first_picture_that_is_not_final_is_told_missing_and_then_final_once() {
    let mut p = FirstPicture::default();
    assert_eq!(p.first_posted(false), Tell::InsetsMissing);
    assert!(p.is_waiting());
    assert_eq!(p.later(false), Tell::Nothing, "the next picture is not final either");
    assert!(p.is_waiting());
    assert_eq!(p.later(true), Tell::InsetsFinal);
    assert!(!p.is_waiting());
    assert_eq!(p.later(true), Tell::Nothing, "once");
}

/// A first layout that fails tells the activity once that no picture comes of it, and never after a picture was posted.
#[test]
fn a_failed_first_layout_is_told_once_and_only_before_the_first_picture() {
    let mut p = FirstPicture::default();
    assert!(p.failed(false), "no picture yet: the window must not wait for one");
    assert!(!p.failed(false), "once");
    let mut q = FirstPicture::default();
    assert!(!q.failed(true), "a picture is on the screen already");
}
