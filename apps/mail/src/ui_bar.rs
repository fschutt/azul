//! What the shared search and command bar needs of AzMail (`azul_appkit::command_bar`).
//!
//! The bar is row 3 of the Home band. Text typed in it searches the folder live, and the list shows
//! the matches only. A line that starts with "/" is a command of [`mail_commands::COMMANDS`], and
//! runs through the same code as the ribbon's buttons ([`ui_main::run_action_in`]). Ctrl/Cmd+F
//! brings the bar forward: the Home tab, with its band unfolded. While File's pages are shown the
//! bar stands in the File tab's band and searches the names of the pages and of their settings.

use azul::{prelude::*, widgets::ListSelection};
use azul_appkit::command_bar::{BarHost, BarState, Command, Reply, SearchStatus};

use crate::{mail_commands, nav, ui_main, MailApp};

/// The ribbon's Home tab.
pub(crate) const HOME_TAB: usize = 1;

/// The placeholder's scope: "Search this folder", then the bar adds ", or type / for commands".
const SCOPE: &str = "azmail-bar-scope";

/// What the bar shows of a search: `total` matches, the one at `current` (from 1) shown. Nothing
/// is shown without a search or without a match.
#[must_use]
pub(crate) fn status_of(total: usize, searching: bool, current: usize) -> SearchStatus {
    if !searching || total == 0 {
        return SearchStatus::default();
    }
    SearchStatus {
        total,
        current: current.clamp(1, total),
    }
}

/// The match after or before `current` (from 1) of `total`, going round at the ends. 0 when there
/// is none.
#[must_use]
pub(crate) fn step_to(current: usize, total: usize, forward: bool) -> usize {
    match (total, forward) {
        (0, _) => 0,
        (_, true) if current >= total || current == 0 => 1,
        (_, true) => current + 1,
        (_, false) if current <= 1 => total,
        (_, false) => current - 1,
    }
}

impl BarHost for MailApp {
    fn bar(&self) -> &BarState {
        &self.bar
    }

    fn bar_mut(&mut self) -> &mut BarState {
        &mut self.bar
    }

    fn commands(&self) -> &'static [Command] {
        &mail_commands::COMMANDS
    }

    fn scope(&self) -> &'static str {
        if self.backstage.is_some() {
            azul_appkit::pages_view::SEARCH_SCOPE
        } else {
            SCOPE
        }
    }

    fn phone(&self) -> bool {
        self.phone
    }

    fn search(&mut self, _info: &mut CallbackInfo, _app: &RefAny, needle: &str) -> SearchStatus {
        // while File's pages are shown the line narrows their list, which reads the bar's text itself
        if self.backstage.is_some() {
            return SearchStatus::default();
        }
        if self.search != needle {
            self.search = needle.to_string();
            self.first_row = 0;
            self.selection = ListSelection::create();
            self.rebuild_view();
        }
        status_of(self.view.len(), !needle.is_empty(), 1)
    }

    fn step(&mut self, info: &mut CallbackInfo, app: &RefAny, forward: bool) -> SearchStatus {
        if self.backstage.is_some() {
            return SearchStatus::default();
        }
        let total = self.view.len();
        let searching = !self.search.is_empty();
        let current = step_to(self.bar.search_status().current, total, forward);
        if searching && current >= 1 {
            if let Some((row, uid)) = nav::nth_message(&self.rows, current - 1) {
                self.selection = ListSelection::create().apply(row as u64, false, false);
                ui_main::follow_top(self, info, app, uid);
            }
        }
        status_of(total, searching, current)
    }

    fn run(&mut self, info: &mut CallbackInfo, app: &RefAny, command: &Command, _args: &str) -> Reply {
        if let Some(action) = mail_commands::action_of(command.action) {
            let _ = ui_main::run_action_in(self, info, app.clone(), action);
        }
        Reply::Done
    }

    fn reveal(&mut self, info: &mut CallbackInfo, _app: &RefAny) -> bool {
        let mut changed = false;
        if self.ribbon_tab != HOME_TAB {
            self.ribbon_tab = HOME_TAB;
            changed = true;
        }
        let mut state = info.get_current_window_state();
        if state.flags.tab_content_hidden {
            state.flags.tab_content_hidden = false;
            info.modify_window_state(state);
            changed = true;
        }
        changed
    }

    fn unavailable(&self, command: &Command) -> Option<String> {
        let action = mail_commands::action_of(command.action)?;
        answer_blocked(self, action).map(String::from)
    }
}

/// Whether a command writes an answer to the open message.
#[must_use]
pub(crate) fn answers_a_message(action: ui_main::Action) -> bool {
    matches!(
        action,
        ui_main::Action::Reply | ui_main::Action::ReplyAll | ui_main::Action::Forward
    )
}

/// Whether a command does something with the selected or the open messages.
#[must_use]
pub(crate) fn acts_on_messages(action: ui_main::Action) -> bool {
    use ui_main::Action;
    answers_a_message(action)
        || matches!(
            action,
            Action::SendAgain
                | Action::Delete
                | Action::Archive
                | Action::Junk
                | Action::Move
                | Action::CopyMenu
                | Action::ShareMessage
                | Action::ToggleRead
                | Action::ToggleFlag
                | Action::CategorizeMenu
                | Action::SetCategory(_)
                | Action::ToggleConversation
        )
}

/// Why a command cannot run: it answers a message and none is open, or it acts on messages while the window shows `module`, which is not
/// the mail (a message stays open under the contacts, and nobody sees it there).
#[must_use]
pub(crate) fn blocked(module: usize, message_open: bool, action: ui_main::Action) -> Option<&'static str> {
    let not_open = answers_a_message(action) && !message_open;
    let elsewhere = module != 0 && acts_on_messages(action);
    (not_open || elsewhere).then_some("azmail-notice-select-first")
}

/// [`blocked`] for the window now.
#[must_use]
pub(crate) fn answer_blocked(s: &MailApp, action: ui_main::Action) -> Option<&'static str> {
    blocked(s.module, s.open.as_ref().is_some_and(|o| o.view.is_some()), action)
}

#[cfg(test)]
#[path = "ui_bar_test.rs"]
mod ui_bar_test;
