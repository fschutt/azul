//! The "/" commands of the phone's search line.
//!
//! A line of the search field that starts with "/" names a command instead of searching the folder
//! (`/reply`, `/archive`). No azul types here.
//!
//! This is the extension point. A command is one row of [`COMMANDS`]. A row has a name (what follows
//! the "/"), a usage line and an [`Outcome`], what the window does for it. The line, the completion
//! and the tests read the table only. A new command (`/move <folder>`, `/label <name>`) is one more
//! row, and one more [`Outcome`] when the ribbon has no such command. The shape follows AzDrive's
//! micro-actions (`azul-drive/src/micro_actions.rs`), so the two registries can become one.

use crate::ui_main::Action;

/// What a line of the search field is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Line<'a> {
    /// Nothing typed.
    Empty,
    /// A search of the folder: the text as typed.
    Search(&'a str),
    /// A command: its name (without the "/") and the rest of the line, trimmed.
    Command { name: &'a str, args: &'a str },
}

/// What a command asks the window to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Run this command of the ribbon on the open message.
    Do(Action),
}

/// One "/" command.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Command {
    /// What follows the "/": lower-case letters and dashes.
    pub name: &'static str,
    /// What the command takes, as a help line shows it (`<folder>`); empty without.
    #[allow(dead_code)] // read by the help line that comes with the spec of the "/" commands; the table is the one place that names it
    pub usage: &'static str,
    /// What the command does with its arguments.
    pub outcome: Outcome,
}

/// The commands the line knows, one row each; the names are all different (a test holds it).
pub(crate) static COMMANDS: [Command; 10] = [
    Command { name: "reply", usage: "", outcome: Outcome::Do(Action::Reply) },
    Command { name: "reply-all", usage: "", outcome: Outcome::Do(Action::ReplyAll) },
    Command { name: "forward", usage: "", outcome: Outcome::Do(Action::Forward) },
    Command { name: "archive", usage: "", outcome: Outcome::Do(Action::Archive) },
    Command { name: "junk", usage: "", outcome: Outcome::Do(Action::Junk) },
    Command { name: "delete", usage: "", outcome: Outcome::Do(Action::Delete) },
    Command { name: "new", usage: "", outcome: Outcome::Do(Action::NewMail) },
    Command { name: "flag", usage: "", outcome: Outcome::Do(Action::ToggleFlag) },
    Command { name: "read", usage: "", outcome: Outcome::Do(Action::ToggleRead) },
    Command { name: "sync", usage: "", outcome: Outcome::Do(Action::SendReceive) },
];

/// What `text` is: a command when it starts with "/" and a name, a search otherwise.
#[must_use]
pub(crate) fn classify(text: &str) -> Line<'_> {
    if text.trim().is_empty() {
        return Line::Empty;
    }
    let Some(rest) = text.trim_start().strip_prefix('/') else {
        return Line::Search(text);
    };
    let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    Line::Command {
        name,
        args: args.trim(),
    }
}

/// The command of `name` (any case).
#[must_use]
pub(crate) fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name.eq_ignore_ascii_case(name))
}

/// The names that begin with `prefix` (any case), in the table's order: what Tab completes.
#[allow(dead_code)] // Tab completion reads it once the spec of the "/" commands says where the line completes
#[must_use]
pub(crate) fn complete(prefix: &str) -> Vec<&'static str> {
    let prefix = prefix.to_ascii_lowercase();
    COMMANDS.iter().map(|c| c.name).filter(|n| n.starts_with(&prefix)).collect()
}

#[cfg(test)]
#[path = "mail_commands_test.rs"]
mod mail_commands_test;
