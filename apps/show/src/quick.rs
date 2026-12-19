//! The tools of the sidebar, as plain Rust (no azul types, tested without a window): the view switch, the notes pane toggle, the zoom
//! (out, to the window, in) and the next theme colour. The groups of the Insert tab are not here: they are the Insert tab of a desktop
//! and the "+" of the Home band's quadrant on a phone. `ui_sidebar` builds the widgets from this and runs what a tap on one of them asks
//! for.
//!
//! The rail shows the view switch and the notes toggle; the expanded sidebar and the phone's drawer show all of them in their tools
//! zone, in the order of [`SHOW_QUICK`]. Their tags are below [`TAG_LIMIT`], the range azlin-appkit leaves to the quick buttons of an app.

/// The tags of the quick buttons are below this (azlin-appkit's `flow_rules::TAG_LIMIT`: a tag of a
/// formatting button of the writing apps is below it too).
pub const TAG_LIMIT: usize = 1000;

use crate::app::View;

/// A tool of the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quick {
    /// One button that goes round the views of the deck: Normal, Slide Sorter, Notes Page.
    ViewSwitch,
    /// The notes pane beside the slide, shown or not.
    Notes,
    /// The zoom steps down.
    ZoomOut,
    /// The slide fits the room it has again.
    ZoomFit,
    /// The zoom steps up.
    ZoomIn,
    /// The deck takes the next theme (the next accent colour).
    ThemeColour,
}

/// How many tools the sidebar has.
pub const TOOLS: usize = 6;

/// The tools in the order the sidebar draws them.
pub static SHOW_QUICK: [Quick; TOOLS] =
    [Quick::ViewSwitch, Quick::Notes, Quick::ZoomOut, Quick::ZoomFit, Quick::ZoomIn, Quick::ThemeColour];

/// The view the view switch goes to from `view`: Normal, then the slide sorter, then the notes page, then Normal again. The outline,
/// which only the ribbon opens, goes back to Normal.
#[must_use]
pub const fn next_view(view: View) -> View {
    match view {
        View::Normal => View::Sorter,
        View::Sorter => View::NotesPage,
        View::NotesPage | View::Outline => View::Normal,
    }
}

/// The key of the name of `view` in the resources of the app.
#[must_use]
pub const fn view_key(view: View) -> &'static str {
    match view {
        View::Normal => "azshow-view-normal",
        View::Sorter => "azshow-view-slide-sorter",
        View::Outline => "azshow-view-outline-view",
        View::NotesPage => "azshow-view-notes-page",
    }
}

impl Quick {
    /// The tag the sidebar reports for this button (below [`TAG_LIMIT`]).
    #[must_use]
    pub const fn tag(self) -> usize {
        match self {
            Self::ViewSwitch => 0,
            Self::Notes => 1,
            Self::ZoomOut => 2,
            Self::ZoomFit => 3,
            Self::ZoomIn => 4,
            Self::ThemeColour => 5,
        }
    }

    /// The button a reported tag names; `None` for any other tag.
    #[must_use]
    pub fn of_tag(tag: usize) -> Option<Self> {
        SHOW_QUICK.iter().copied().find(|quick| quick.tag() == tag)
    }

    /// The Material icon of the button while `view` is shown: the view switch draws the view the next tap goes to.
    #[must_use]
    pub const fn icon(self, view: View) -> &'static str {
        match self {
            Self::ViewSwitch => next_view(view).icon(),
            Self::Notes => "notes",
            Self::ZoomOut => "zoom_out",
            Self::ZoomFit => "fit_screen",
            Self::ZoomIn => "zoom_in",
            Self::ThemeColour => "palette",
        }
    }

    /// The key of the button's name (its tooltip and its screen reader's name) while `view` is shown: the view switch is named for the
    /// view the next tap goes to.
    #[must_use]
    pub const fn key(self, view: View) -> &'static str {
        match self {
            Self::ViewSwitch => view_key(next_view(view)),
            Self::Notes => "azshow-notes",
            Self::ZoomOut => "azshow-zoom-out",
            Self::ZoomFit => "azshow-fit-window",
            Self::ZoomIn => "azshow-zoom-in",
            Self::ThemeColour => "azshow-quick-next-theme",
        }
    }
}

/// The index after `current` in a list of `count` entries, going round: what "the next layout" and
/// "the next theme" pick. A list of nothing stays at 0; an index past the end starts again at 0.
#[must_use]
pub const fn next_index(current: usize, count: usize) -> usize {
    if count == 0 || current.saturating_add(1) >= count {
        0
    } else {
        current + 1
    }
}

#[cfg(test)]
#[path = "quick_test.rs"]
mod quick_test;
