//! The commands of the band's search line: a line that starts with `/` runs one of these instead of searching. The kit's
//! `command_line_rules` reads the line and finds the command; this file is what AzSheets registers and what each one runs.

use azul_appkit::command_line_rules::CommandSpec;

use crate::Action;

/// The registered commands, in the order a prefix offers them. A command's tag is its position in [`ACTIONS`].
pub(crate) static COMMANDS: [CommandSpec; 24] = [
    CommandSpec { name: "bold", tag: 0 },
    CommandSpec { name: "italic", tag: 1 },
    CommandSpec { name: "underline", tag: 2 },
    CommandSpec { name: "strike", tag: 3 },
    CommandSpec { name: "bigger", tag: 4 },
    CommandSpec { name: "smaller", tag: 5 },
    CommandSpec { name: "fill", tag: 6 },
    CommandSpec { name: "fill green", tag: 7 },
    CommandSpec { name: "no fill", tag: 8 },
    CommandSpec { name: "red", tag: 9 },
    CommandSpec { name: "left", tag: 10 },
    CommandSpec { name: "center", tag: 11 },
    CommandSpec { name: "right", tag: 12 },
    CommandSpec { name: "percent", tag: 13 },
    CommandSpec { name: "currency", tag: 14 },
    CommandSpec { name: "sum", tag: 15 },
    CommandSpec { name: "undo", tag: 16 },
    CommandSpec { name: "redo", tag: 17 },
    CommandSpec { name: "function", tag: 18 },
    CommandSpec { name: "chart", tag: 19 },
    CommandSpec { name: "find", tag: 20 },
    CommandSpec { name: "insert row", tag: 21 },
    CommandSpec { name: "insert column", tag: 22 },
    CommandSpec { name: "new sheet", tag: 23 },
];

/// What each command runs, by tag.
pub(crate) static ACTIONS: [Action; 24] = [
    Action::Bold,
    Action::Italic,
    Action::Underline,
    Action::Strike,
    Action::Grow,
    Action::Shrink,
    Action::FillYellow,
    Action::FillGreen,
    Action::FillNone,
    Action::InkRed,
    Action::AlignLeft,
    Action::AlignCenter,
    Action::AlignRight,
    Action::FormatPercent,
    Action::FormatCurrency,
    Action::AutoSum,
    Action::Undo,
    Action::Redo,
    Action::InsertFunction,
    Action::Chart,
    Action::Find,
    Action::InsertRow,
    Action::InsertColumn,
    Action::InsertSheet,
];

/// The action a command's tag runs.
#[must_use]
pub(crate) fn action_of(tag: usize) -> Option<Action> {
    ACTIONS.get(tag).copied()
}

#[cfg(test)]
#[path = "ui_commands_test.rs"]
mod ui_commands_test;
