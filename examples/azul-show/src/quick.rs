//! The quick access of the collapsed rail: the five buttons AzShow keeps within a thumb's reach
//! (a new slide, the next layout, the next theme colour, the show, undo), as plain Rust (no azul
//! types, tested without a window). `ui_sidebar` builds the widgets from this and runs what a
//! tap on one of them asks for.
//!
//! The rail anchors them at the bottom, in the order of [`SHOW_QUICK`]: the LAST is the nearest
//! to the thumb of a right-handed hand holding the phone upright, so undo (the one used most
//! while working with it) is last. Their tags are below [`TAG_LIMIT`], the range azul-appkit
//! leaves to the quick buttons of an app.

/// The tags of the quick buttons are below this (azul-appkit's `flow_rules::TAG_LIMIT`: a tag of a
/// formatting button of the writing apps is below it too).
pub const TAG_LIMIT: usize = 1000;

/// A button of the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quick {
    /// A new slide after the shown one (the ribbon's New Slide).
    NewSlide,
    /// The shown slide takes the next layout.
    Layout,
    /// The deck takes the next theme (the next accent colour).
    ThemeColour,
    /// Starts the show from the first slide.
    Play,
    /// Undoes the last edit.
    Undo,
}

/// The buttons in the order the rail draws them, top to bottom: the last is the nearest to the
/// thumb.
pub static SHOW_QUICK: [Quick; 5] = [
    Quick::NewSlide,
    Quick::Layout,
    Quick::ThemeColour,
    Quick::Play,
    Quick::Undo,
];

impl Quick {
    /// The tag the sidebar reports for this button (below [`TAG_LIMIT`]).
    #[must_use]
    pub const fn tag(self) -> usize {
        match self {
            Self::NewSlide => 0,
            Self::Layout => 1,
            Self::ThemeColour => 2,
            Self::Play => 3,
            Self::Undo => 4,
        }
    }

    /// The button a reported tag names; `None` for any other tag.
    #[must_use]
    pub const fn of_tag(tag: usize) -> Option<Self> {
        match tag {
            0 => Some(Self::NewSlide),
            1 => Some(Self::Layout),
            2 => Some(Self::ThemeColour),
            3 => Some(Self::Play),
            4 => Some(Self::Undo),
            _ => None,
        }
    }

    /// The Material icon of the button.
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::NewSlide => "add_box",
            Self::Layout => "view_quilt",
            Self::ThemeColour => "palette",
            Self::Play => "play_arrow",
            Self::Undo => "undo",
        }
    }

    /// The key of the button's name (its tooltip and its screen reader's name).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::NewSlide => "azshow-new-slide",
            Self::Layout => "azshow-quick-next-layout",
            Self::ThemeColour => "azshow-quick-next-theme",
            Self::Play => "azshow-quick-play",
            Self::Undo => "azshow-undo",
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
