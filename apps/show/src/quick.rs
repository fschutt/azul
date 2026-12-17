//! The quick access of the sidebar: the next theme colour and the groups of the Insert tab (Tables, Images, Illustrations, Text, Media),
//! as plain Rust (no azul types, tested without a window). A group with one action runs it at once, Illustrations opens its list
//! (`insert`). A new slide, the shapes, the text and the "+" of the groups are the four buttons of the Home band's quadrant, so the
//! rail offers the groups as the other way to the same actions. `ui_sidebar` builds the widgets from this and runs what a tap on one of
//! them asks for.
//!
//! The rail anchors the buttons at the bottom, in the order of [`SHOW_QUICK`]: the LAST is the nearest to the thumb of a right-handed
//! hand holding the phone upright. Their tags are below [`TAG_LIMIT`], the range azlin-appkit leaves to the quick buttons of an app.

/// The tags of the quick buttons are below this (azlin-appkit's `flow_rules::TAG_LIMIT`: a tag of a
/// formatting button of the writing apps is below it too).
pub const TAG_LIMIT: usize = 1000;

use crate::insert::Group;

/// A button of the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quick {
    /// The deck takes the next theme (the next accent colour).
    ThemeColour,
    /// A group of the Insert tab: its action, or the list of its actions.
    Insert(Group),
}

/// The buttons in the order the rail draws them, top to bottom: the last is the nearest to the
/// thumb.
pub static SHOW_QUICK: [Quick; 6] = [
    Quick::ThemeColour,
    Quick::Insert(Group::Tables),
    Quick::Insert(Group::Images),
    Quick::Insert(Group::Illustrations),
    Quick::Insert(Group::Text),
    Quick::Insert(Group::Media),
];

impl Quick {
    /// The tag the sidebar reports for this button (below [`TAG_LIMIT`]).
    #[must_use]
    pub const fn tag(self) -> usize {
        match self {
            Self::ThemeColour => 0,
            Self::Insert(group) => 1 + group.index(),
        }
    }

    /// The button a reported tag names; `None` for any other tag.
    #[must_use]
    pub fn of_tag(tag: usize) -> Option<Self> {
        SHOW_QUICK.iter().copied().find(|quick| quick.tag() == tag)
    }

    /// The Material icon of the button.
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::ThemeColour => "palette",
            Self::Insert(group) => group.icon(),
        }
    }

    /// The key of the button's name (its tooltip and its screen reader's name).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::ThemeColour => "azshow-quick-next-theme",
            Self::Insert(group) => group.button_key(),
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
