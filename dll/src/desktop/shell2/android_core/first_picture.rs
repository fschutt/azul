//! The window's first picture and the insets it was laid out with (ledger WPS-3). Host-testable: no activity, no device.
//!
//! The system's starting window stays until the engine says that its first picture is posted (`AzulActivity.firstFramePresented`). A
//! first picture that was laid out WITHOUT the window's final insets would be shown and then move when they arrive: the page jumps by
//! the height of the status bar, or the strip around the camera is drawn late. The picture of a layout is final when
//!
//! * a dispatch of the insets has reached the engine,
//! * the app's request of the system bars (a bar it hides) is in the features of that dispatch (`bars_request_moves_insets`), and
//! * the layout was made with the insets and the features the window has now (it is not a layout made before they came).
//!
//! When the first picture is not final, the activity is told so with it and keeps the starting window for a bounded time more
//! (`AzulActivity.INSETS_WAIT_MS`); the first picture that is final lets it go. A picture that is final from the start (the first
//! dispatch was kept by the early listener and applied before the first layout: every start of an app that hides no bar) tells the activity
//! nothing, and the starting window goes as it always did.

use super::display::{bars_request_moves_insets, decode};

/// What the activity is told about the insets of the first picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tell {
    /// Nothing (the picture is final, or the activity knows already).
    Nothing,
    /// With the first picture: it is not final, the starting window should stay a little longer.
    InsetsMissing,
    /// A later picture is final: the starting window may go.
    InsetsFinal,
}

/// The insets and the features a layout was made with.
type Laid = ([i32; 5], Vec<i32>);

/// What this window knows of its insets, what its latest layout was made with, and whether the activity was told that the first picture
/// was not final.
#[derive(Debug, Default)]
pub struct FirstPicture {
    /// A dispatch of the window's insets has reached the engine (the first one, early or pushed).
    known: bool,
    /// The insets of the latest dispatch, physical px: top, bottom, left, right, the keyboard.
    insets: [i32; 5],
    /// The latest display features array (`NativeTextBridge.featuresArray`) the window was given; empty before the first.
    features: Vec<i32>,
    /// What the latest layout was made with; `None` before the first layout.
    laid_out: Option<Laid>,
    /// The activity was told `Tell::InsetsMissing` and has not been told `Tell::InsetsFinal` since.
    told_missing: bool,
    /// The activity was told that the first picture will not come.
    told_failed: bool,
}

impl FirstPicture {
    /// A dispatch of the window's insets reached the engine.
    pub fn insets_arrived(&mut self, insets: [i32; 5]) {
        self.known = true;
        self.insets = insets;
    }

    /// The window was given its display features (the status and the navigation bar with whether they are shown).
    pub fn features_arrived(&mut self, flat: &[i32]) {
        self.features.clear();
        self.features.extend_from_slice(flat);
    }

    /// A layout was made, with the insets and the features the window has at this moment (one thread: nothing arrives in the middle of it).
    pub fn layout_made(&mut self) {
        self.laid_out = Some((self.insets, self.features.clone()));
    }

    /// Whether the picture of the latest layout is final (see the module's three conditions); `*_hidden` and `draw_into_cutout` are what
    /// the app asked of the system bars.
    #[must_use]
    pub fn picture_is_final(&self, status_hidden: bool, navigation_hidden: bool, draw_into_cutout: bool) -> bool {
        self.known
            && !bars_request_moves_insets(decode(&self.features).as_ref(), status_hidden, navigation_hidden, draw_into_cutout)
            && self.laid_out.as_ref().is_some_and(|(insets, features)| *insets == self.insets && *features == self.features)
    }

    /// The first picture was posted; `final_picture` is [`FirstPicture::picture_is_final`] at this moment.
    pub fn first_posted(&mut self, final_picture: bool) -> Tell {
        if final_picture {
            return Tell::Nothing;
        }
        self.told_missing = true;
        Tell::InsetsMissing
    }

    /// The first layout failed: whether the activity is to be told that no first picture comes of it (once, and only while no picture was
    /// posted: a layout that fails after the first picture changes nothing for the starting window).
    pub fn failed(&mut self, first_posted: bool) -> bool {
        if first_posted || self.told_failed {
            return false;
        }
        self.told_failed = true;
        true
    }

    /// Whether the activity was told that the first picture is not final and has not heard since that a picture is (the loop asks only then).
    #[must_use]
    pub const fn is_waiting(&self) -> bool {
        self.told_missing
    }

    /// A later check (a picture posted, a turn of the loop): the activity that was told the first picture was not final hears when a
    /// picture is.
    pub fn later(&mut self, final_picture: bool) -> Tell {
        if self.told_missing && final_picture {
            self.told_missing = false;
            return Tell::InsetsFinal;
        }
        Tell::Nothing
    }
}

#[cfg(test)]
#[path = "first_picture_test.rs"]
mod tests;
