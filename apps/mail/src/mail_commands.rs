//! The "/" commands of the search bar.
//!
//! The bar is the kit's (`azul_appkit::command_bar`): a line that starts with "/" names a command
//! instead of searching the folder (`/reply`, `/reply all`, `/archive`). This file is the table.
//!
//! A command is one row of [`COMMANDS`]. Its action number is the place of its [`Action`] in
//! [`ACTIONS`], so the ribbon button and the command run the same code. A new command is one row
//! in each table. No azul types here.

use azul_appkit::command_bar_rules::Command;

use crate::ui_main::Action;

/// What the commands run, by the action number of their row.
pub(crate) static ACTIONS: [Action; 10] = [
    Action::Reply,
    Action::ReplyAll,
    Action::Forward,
    Action::Archive,
    Action::Junk,
    Action::Delete,
    Action::NewMail,
    Action::ToggleFlag,
    Action::ToggleRead,
    Action::SendReceive,
];

/// The commands of the bar, one row each; the names are all different (a test holds it).
pub(crate) static COMMANDS: [Command; 10] = [
    Command::new("reply", 0).icon("reply").title("azmail-cmd-reply").keys("Mod+R"),
    Command::new("reply all", 1).icon("reply_all").title("azmail-cmd-reply-all").keys("Mod+Shift+R"),
    Command::new("forward", 2).icon("forward").title("azmail-cmd-forward").keys("Mod+Shift+F"),
    Command::new("archive", 3).icon("archive").title("azmail-cmd-archive"),
    Command::new("junk", 4).icon("report").title("azmail-cmd-junk").keywords(&["spam"]),
    Command::new("delete", 5).icon("delete").title("azmail-cmd-delete").keywords(&["trash"]),
    Command::new("new", 6).icon("edit").title("azmail-cmd-new-mail").keys("Mod+N").keywords(&["write", "compose"]),
    Command::new("flag", 7).icon("flag").title("azmail-cmd-follow-up").keywords(&["star"]),
    Command::new("read", 8).icon("mark_email_read").title("azmail-cmd-unread-read").keywords(&["unread"]),
    Command::new("sync", 9).icon("sync").title("azmail-cmd-send-receive-all").keywords(&["fetch", "receive", "send"]),
];

/// What the command with this action number runs.
#[must_use]
pub(crate) fn action_of(number: usize) -> Option<Action> {
    ACTIONS.get(number).copied()
}

#[cfg(test)]
#[path = "mail_commands_test.rs"]
mod mail_commands_test;
