//! The lists the "+" of the Home band, the group icons of the sidebar and the other buttons of the band's quadrant open, as plain Rust (no
//! azul types, tested without a window). A list is a few actions the shared kit or AzShow has; `ui_insert` turns it into a menu (desktop)
//! or an action sheet (phone) and `commands` runs the command of the entry that is chosen.
//!
//! ```text
//! the groups of the INSERT tab              the lists
//! Tables        Table                       "+"      Table, Pictures, Illustrations > (shapes, charts), Text Box, Video
//! Images        Pictures                    shapes   the nine shapes
//! Illustrations the nine shapes + 3 charts  text     Bold, Italic, Underline, Strikethrough, Increase / Decrease font size, Bullets
//! Text          Text Box
//! Media         Video                       a group with one action runs it at once; Illustrations opens its list
//! ```
//!
//! The groups Links and Symbols of a presentation program have no action in AzShow or in the kit, so they are not listed.

use crate::{
    app::Command,
    model::{ChartKind, ShapeKind},
};

/// The words of an entry: a key of the resources, or the name of a shape (the shapes' words are `word("shape", ..)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
    Key(&'static str),
    Shape(ShapeKind),
}

/// One action of a list: its icon, its words and the command a choice runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub icon: &'static str,
    pub label: Label,
    pub command: Command,
}

impl Entry {
    fn key(icon: &'static str, key: &'static str, command: Command) -> Self {
        Self { icon, label: Label::Key(key), command }
    }

    fn shape(kind: ShapeKind) -> Self {
        Self { icon: kind.icon(), label: Label::Shape(kind), command: Command::Shape(kind) }
    }
}

/// A group of the Insert tab that has an action in AzShow, in the order of the tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Tables,
    Images,
    Illustrations,
    Text,
    Media,
}

/// The groups, in the order of the Insert tab.
pub static GROUPS: [Group; 5] = [Group::Tables, Group::Images, Group::Illustrations, Group::Text, Group::Media];

impl Group {
    /// The place of the group in [`GROUPS`].
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Tables => 0,
            Self::Images => 1,
            Self::Illustrations => 2,
            Self::Text => 3,
            Self::Media => 4,
        }
    }

    /// The icon of the group's button.
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Tables => "table_chart",
            Self::Images => "image",
            Self::Illustrations => "category",
            Self::Text => "text_fields",
            Self::Media => "movie",
        }
    }

    /// The key of the group's name (the ribbon's own).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Tables => "azshow-tables",
            Self::Images => "azshow-images",
            Self::Illustrations => "azshow-illustrations",
            Self::Text => "azshow-text",
            Self::Media => "azshow-media",
        }
    }

    /// The key of the words of the group's button: the name of its one action when it has one, else the group's.
    #[must_use]
    pub const fn button_key(self) -> &'static str {
        match self {
            Self::Tables => "azshow-table",
            Self::Images => "azshow-pictures",
            Self::Illustrations => "azshow-illustrations",
            Self::Text => "azshow-text-box",
            Self::Media => "azshow-video",
        }
    }

    /// The actions of the group, in the order the Insert tab has them.
    #[must_use]
    pub fn entries(self) -> Vec<Entry> {
        match self {
            Self::Tables => vec![Entry::key("table_chart", "azshow-table", Command::Table)],
            Self::Images => vec![Entry::key("image", "azshow-pictures", Command::Picture)],
            Self::Illustrations => ShapeKind::ALL
                .iter()
                .map(|kind| Entry::shape(*kind))
                .chain([
                    Entry::key("bar_chart", "azshow-bar", Command::Chart(ChartKind::Bar)),
                    Entry::key("show_chart", "azshow-line", Command::Chart(ChartKind::Line)),
                    Entry::key("pie_chart", "azshow-pie", Command::Chart(ChartKind::Pie)),
                ])
                .collect(),
            Self::Text => vec![Entry::key("text_fields", "azshow-text-box", Command::TextBox)],
            Self::Media => vec![Entry::key("movie", "azshow-video", Command::Video)],
        }
    }

    /// The command of the group's button: the action itself for a group with one, else the group's list.
    #[must_use]
    pub fn command(self) -> Command {
        let mut entries = self.entries();
        if entries.len() == 1 {
            entries.remove(0).command
        } else {
            Command::Overflow(Overflow::Group(self))
        }
    }
}

/// A list the buttons open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overflow {
    /// Every insert action of the groups (the "+" of the band).
    Insert,
    /// The actions of one group.
    Group(Group),
    /// The shapes (the shape button of the band).
    Shapes,
    /// What changes the selected text (the text button of the band).
    Text,
}

/// A row of a list: an action, or a group that opens its own list.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Run(Entry),
    Sub(Group),
}

impl Overflow {
    /// The key of the list's name (the title of a phone's action sheet).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Insert => "azshow-quick-insert",
            Self::Group(group) => group.key(),
            Self::Shapes => "azshow-shapes",
            Self::Text => "azshow-quick-text",
        }
    }

    /// The rows of the list as a desktop's menu shows them: a group with one action is that action, Illustrations is a list of its own.
    #[must_use]
    pub fn nodes(self) -> Vec<Node> {
        match self {
            Self::Insert => GROUPS
                .iter()
                .map(|group| {
                    let mut entries = group.entries();
                    if entries.len() == 1 {
                        Node::Run(entries.remove(0))
                    } else {
                        Node::Sub(*group)
                    }
                })
                .collect(),
            _ => self.entries().into_iter().map(Node::Run).collect(),
        }
    }

    /// Every action of the list in one line, in the order of [`Self::nodes`]: what a phone's action sheet shows.
    #[must_use]
    pub fn entries(self) -> Vec<Entry> {
        match self {
            Self::Insert => GROUPS.iter().flat_map(|group| group.entries()).collect(),
            Self::Group(group) => group.entries(),
            Self::Shapes => ShapeKind::ALL.iter().map(|kind| Entry::shape(*kind)).collect(),
            Self::Text => vec![
                Entry::key("format_bold", "azshow-bold", Command::Bold),
                Entry::key("format_italic", "azshow-italic", Command::Italic),
                Entry::key("format_underlined", "azshow-underline", Command::Underline),
                Entry::key("strikethrough_s", "azshow-strikethrough", Command::Strike),
                Entry::key("text_increase", "azshow-increase-font-size", Command::Grow(1)),
                Entry::key("text_decrease", "azshow-decrease-font-size", Command::Grow(-1)),
                Entry::key("format_list_bulleted", "azshow-bullets", Command::Bullets),
            ],
        }
    }

    /// The entry of the action-sheet row with this tag (the tag of row `i` is `i + 1`: it is never 0).
    #[must_use]
    pub fn entry_of_tag(self, tag: usize) -> Option<Entry> {
        self.entries().into_iter().nth(tag.checked_sub(1)?)
    }
}

#[cfg(test)]
#[path = "insert_test.rs"]
mod insert_test;
