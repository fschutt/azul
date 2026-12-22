//! What can lie over the window: a menu, the signs, the jump field, a question. One at a time; Escape, a click beside it, or its own
//! command closes it. What each looks like is `ui_over.rs`.

use azul_chat_core::people::Contact;

/// What a menu is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MenuOf {
    /// A message, by its id.
    Message(String),
    /// The team that is shown.
    Team,
    /// The plus of the rail.
    Add,
    /// A conversation of the column, by its id.
    Row(String),
    /// A voice channel of the team that is shown, by its room.
    Voice(String),
    /// The person of this device.
    Me,
    /// A person of the open conversation, by their device.
    Person(String),
}

/// Where a menu opens: beside the thing that was clicked, px in the window.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct At {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum Over {
    #[default]
    Nothing,
    Menu { of: MenuOf, at: At },
    /// The signs to put on a message.
    React { message: String, at: At },
    /// The signs to put in a text (`thread`: the thread's field).
    Signs { thread: bool, at: At },
    /// The jump field: what is typed, and the row that Enter opens.
    Jump { query: String, row: usize },
    /// Is the message deleted?
    Delete(String),
    /// Is the conversation (or the team whose home it is) left?
    Leave(String),
    /// Is the channel (its room) taken from the team that is shown?
    RemoveChannel(String),
}

impl Over {
    pub(crate) fn is_open(&self) -> bool {
        *self != Over::Nothing
    }
}

/// What stays free between a box and the window's edge, px.
pub(crate) const EDGE: f32 = 8.0;

/// The room a box `width` x `height` gets in a window: at `at`, moved so that all of it is seen.
#[must_use]
pub(crate) fn placed(at: At, width: f32, height: f32, window: (f32, f32)) -> (f32, f32) {
    let x = at.x.min(window.0 - width - EDGE).max(EDGE);
    let y = if at.y + height + EDGE > window.1 { (window.1 - height - EDGE).max(EDGE) } else { at.y.max(EDGE) };
    (x, y)
}

/// The people the picker of a new message shows for what is typed.
#[must_use]
pub(crate) fn pickable<'a>(contacts: &'a [Contact], query: &str) -> Vec<&'a Contact> {
    azul_chat_core::people::matching(contacts, query)
}

#[cfg(test)]
#[path = "over_test.rs"]
mod over_test;
