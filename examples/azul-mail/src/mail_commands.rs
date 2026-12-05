//! The "/" commands of the search line.
//!
//! A line of the search field that starts with "/" names a command instead of searching the folder
//! (`/reply`, `/reply all`, `/archive`). No azul types here.
//!
//! This is the extension point. A command is one row of [`COMMANDS`]: a name (what follows the "/",
//! it may hold spaces), a hint for its argument and an [`Outcome`], what the window does for it.
//! The line, the completion and the tests read the table only.
//!
//! The shape is the one of the kit's `command_line_rules` (`Line`, `parse`, `complete`, `resolve`).
//! When the kit's module is on master, the rows become its `CommandSpec`s with the `Outcome` as the
//! tag, and this file goes.

use crate::ui_main::Action;

/// What a line of the search field is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Line<'a> {
    /// Nothing is typed.
    Empty,
    /// Text to search the folder for.
    Search(&'a str),
    /// A command: what follows the "/" as typed, and its arguments once [`resolve`] has found the
    /// name (here always empty).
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
    /// What follows the "/": lower-case words, a space between them.
    pub name: &'static str,
    /// What the command takes, as a help line shows it (`<folder>`); empty without.
    #[allow(dead_code)] // read by the popup of the shared command bar; the table is the one place that names it
    pub arg: &'static str,
    /// What the command does.
    pub outcome: Outcome,
}

/// The commands the line knows, one row each; the names are all different (a test holds it).
pub(crate) static COMMANDS: [Command; 10] = [
    Command { name: "reply", arg: "", outcome: Outcome::Do(Action::Reply) },
    Command { name: "reply all", arg: "", outcome: Outcome::Do(Action::ReplyAll) },
    Command { name: "forward", arg: "", outcome: Outcome::Do(Action::Forward) },
    Command { name: "archive", arg: "", outcome: Outcome::Do(Action::Archive) },
    Command { name: "junk", arg: "", outcome: Outcome::Do(Action::Junk) },
    Command { name: "delete", arg: "", outcome: Outcome::Do(Action::Delete) },
    Command { name: "new", arg: "", outcome: Outcome::Do(Action::NewMail) },
    Command { name: "flag", arg: "", outcome: Outcome::Do(Action::ToggleFlag) },
    Command { name: "read", arg: "", outcome: Outcome::Do(Action::ToggleRead) },
    Command { name: "sync", arg: "", outcome: Outcome::Do(Action::SendReceive) },
];

/// What `text` is: a command when it starts with "/", a search otherwise.
#[must_use]
pub(crate) fn parse(text: &str) -> Line<'_> {
    let text = text.trim();
    if text.is_empty() {
        return Line::Empty;
    }
    match text.strip_prefix('/') {
        None => Line::Search(text),
        Some(rest) => Line::Command {
            name: rest.trim_start(),
            args: "",
        },
    }
}

/// What follows `name` in `typed`, when `typed` starts with it (any case) and ends there or goes on
/// after a space.
fn after_name<'a>(typed: &'a str, name: &str) -> Option<&'a str> {
    let head = typed.get(..name.len())?;
    let rest = typed.get(name.len()..)?;
    (head.eq_ignore_ascii_case(name) && rest.chars().next().is_none_or(char::is_whitespace)).then_some(rest)
}

/// The commands whose name starts with `typed` (any case), in the table's order: what Tab
/// completes. Nothing typed offers them all.
#[must_use]
pub(crate) fn complete(typed: &str) -> Vec<&'static Command> {
    let typed = typed.trim().to_ascii_lowercase();
    COMMANDS.iter().filter(|c| c.name.starts_with(typed.as_str())).collect()
}

/// The command `typed` stands for, with the arguments left over. The longest name the text starts
/// with wins (`reply all` over `reply`). Failing that, the only command whose name starts with what
/// is typed.
#[must_use]
pub(crate) fn resolve(typed: &str) -> Option<(&'static Command, &str)> {
    let typed = typed.trim();
    let exact = COMMANDS
        .iter()
        .filter_map(|c| after_name(typed, c.name).map(|rest| (c, rest)))
        .max_by_key(|(c, _)| c.name.len());
    if let Some((command, rest)) = exact {
        return Some((command, rest.trim()));
    }
    match complete(typed).as_slice() {
        [only] if !typed.is_empty() => Some((only, "")),
        _ => None,
    }
}

#[cfg(test)]
#[path = "mail_commands_test.rs"]
mod mail_commands_test;
