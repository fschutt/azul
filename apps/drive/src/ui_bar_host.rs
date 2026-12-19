//! What the kit's bar asks of AzDrive's window (`azul_appkit::command_bar::BarHost`): the search of the folder, the next and the previous
//! result, the commands and why one cannot run now.
//!
//! The text of the bar is the search the folder view shows. It searches the open folder and everything below it as it is typed (the
//! scope chips and the Search tab say where). The search view takes the folder's place: Escape in the bar empties it, Escape in the
//! window closes the view. Enter and the two buttons beside the bar move the selection through the results.

use azul::prelude::*;
use azul_appkit::{
    command_bar::{BarHost, BarState, Command, Reply, ResultRow, Results, SearchStatus},
    l10n::Text,
};

use crate::{
    actions::{self, Action},
    bar_commands::{self, looks_like_path, BarAction, Outcome},
    find::SearchScope,
    keys::{Command as KeyCommand, Step},
    ui_command_bar, ui_git,
    ui_ribbon::RibbonTabKind,
    DriveState,
};

impl BarHost for DriveState {
    fn bar(&self) -> &BarState {
        &self.command_bar.bar
    }

    fn bar_mut(&mut self) -> &mut BarState {
        &mut self.command_bar.bar
    }

    fn commands(&self) -> &'static [Command] {
        &bar_commands::COMMANDS
    }

    fn scope(&self) -> &'static str {
        // while the File pages are shown the line searches them: their names and the names of the settings
        if self.backstage_shown().is_some() {
            return azul_appkit::pages_view::SEARCH_SCOPE;
        }
        match self.settings.search_scope {
            SearchScope::Folder => "azdrive-bar-scope-folder",
            SearchScope::Drive => "azdrive-bar-scope-drive",
            SearchScope::AllDrives => "azdrive-bar-scope-all",
        }
    }

    fn phone(&self) -> bool {
        self.phone
    }

    fn search(&mut self, info: &mut CallbackInfo, app: &RefAny, needle: &str) -> SearchStatus {
        ui_command_bar::open(info, app, self);
        // while the File pages are shown the line narrows their list, which reads the bar's text itself: no folder is searched
        if self.backstage_shown().is_some() {
            return SearchStatus::default();
        }
        if needle.trim().is_empty() {
            end_search(info, app, self);
        } else {
            apply_search(info, app, self, needle.to_string());
        }
        self.live_status().unwrap_or_default()
    }

    fn step(&mut self, info: &mut CallbackInfo, app: &RefAny, forward: bool) -> SearchStatus {
        // the rows of the folder are not in view beside the File pages: there is no result to step to
        if self.backstage_shown().is_some() {
            return SearchStatus::default();
        }
        let step = if forward { Step::Next } else { Step::Prev };
        actions::run_command(info, app, self, KeyCommand::Move { step, extend: false, keep: false });
        self.live_status().unwrap_or_default()
    }

    fn run(&mut self, info: &mut CallbackInfo, app: &RefAny, command: &Command, args: &str) -> Reply {
        let Some(action) = bar_commands::action_of(command.action) else {
            return Reply::Done;
        };
        println!("AZDRIVE_CLI_COMMAND {}", command.name);
        match bar_commands::outcome(action, args) {
            Outcome::Do(action) => actions::run_action(info, app, self, action),
            Outcome::Run(line) => ui_command_bar::run_line(info, app, self, &line),
            Outcome::OpenSwitcher(filter) => ui_git::open_switcher(info, app, self, filter),
            Outcome::ClearOutput => ui_command_bar::clear_output(self),
            Outcome::OpenTerminal => actions::run_action(info, app, self, Action::OpenTerminal { azterm: false }),
            Outcome::Go(path) => ui_command_bar::go_command(info, app, self, &path),
            Outcome::Shell(line) => ui_command_bar::shell_command(info, app, self, &line),
        }
        Reply::Done
    }

    fn reveal(&mut self, info: &mut CallbackInfo, app: &RefAny) -> bool {
        // the history of the lines run is read the first time the bar takes the keyboard
        ui_command_bar::open(info, app, self);
        // the bar stands in the band of the File tab: that tab comes forward
        let changed = self.ribbon_tab != RibbonTabKind::File;
        self.ribbon_tab = RibbonTabKind::File;
        changed
    }

    fn has_shortcuts(&self) -> bool {
        true
    }

    fn show_shortcuts(&mut self, info: &mut CallbackInfo, app: &RefAny) -> bool {
        actions::run_action(info, app, self, Action::Shortcuts);
        true
    }

    fn unavailable(&self, command: &Command) -> Option<String> {
        match bar_commands::action_of(command.action)? {
            BarAction::Do(action) => actions::why_not(self, action),
            BarAction::Deploy => actions::why_not(self, &Action::Deploy(String::new())),
            BarAction::Status | BarAction::Log | BarAction::Git | BarAction::Shell => self.shell_reason(),
            BarAction::Go | BarAction::Switch | BarAction::Clear | BarAction::Terminal | BarAction::SearchAll => None,
        }
    }

    fn live_status(&self) -> Option<SearchStatus> {
        self.find.as_ref()?;
        if self.search_popover {
            // the rows in view are the folder's: the popover counts the results
            return None;
        }
        let keys = self.visible_keys();
        let current = self
            .selection
            .single()
            .and_then(|key| keys.iter().position(|k| k == key))
            .map_or(0, |at| at + 1);
        Some(SearchStatus { total: keys.len(), current })
    }

    fn unknown_hint(&self, typed: &str) -> Option<String> {
        looks_like_path(typed).then(|| String::from("azdrive-bar-path-hint"))
    }

    fn results(&self, limit: usize) -> Option<Results> {
        if !self.search_popover {
            return None;
        }
        let find = self.find.as_ref();
        let rows: Vec<ResultRow> = find
            .map(|find| {
                find.shown()
                    .into_iter()
                    .take(limit)
                    .map(|entry| ResultRow {
                        icon: crate::ui_view::icon_for(entry).to_string(),
                        name: entry.name.clone(),
                        detail: result_folder(&entry.key),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Results {
            rows,
            total: find.map_or(0, |find| find.rows.len()),
            searching: find.is_none_or(|find| find.end.is_none()),
        })
    }

    fn open_result(&mut self, info: &mut CallbackInfo, app: &RefAny, row: usize) {
        actions::open_result(info, app, self, row);
    }

    fn show_all(&mut self, _info: &mut CallbackInfo, _app: &RefAny) {
        actions::show_all_results(self);
    }
}

/// Where a result is, as the popover says it: its folder, or `/` at the root of its drive.
fn result_folder(key: &str) -> String {
    let item = match crate::find::split_pc_key(key) {
        Some((_, rest)) => rest,
        None => key,
    };
    let folder = crate::fileops::parent_of(item.trim_end_matches('/'));
    let folder = folder.trim_matches('/');
    if folder.is_empty() {
        String::from("/")
    } else {
        folder.to_string()
    }
}

impl DriveState {
    /// Why a command that runs a program cannot run now: a program runs already, or the open folder is not on this computer.
    fn shell_reason(&self) -> Option<String> {
        if self.command_bar.running() {
            return Some(azul_appkit::l10n::t_text(&Text::key("azdrive-cli-busy")));
        }
        if ui_git::local_folder(self).is_none() {
            return Some(azul_appkit::l10n::t_text(&ui_command_bar::why_not(self)));
        }
        None
    }
}

/// The text of the bar is a search: the folder and everything below it are searched (the one search running stops); the search view
/// takes the folder's place until the text is empty.
fn apply_search(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, query: String) {
    println!("AZDRIVE_CLI_SEARCH {query}");
    // A word typed in the bar shows its results as a popover under the bar and the folder stays in the leaf. A search view that is open
    // already (the Search tab, a recent search, "Show all") keeps the results in the leaf while the word is refined.
    if !s.search_in_leaf() {
        s.search_popover = true;
    }
    s.search = query;
    // The bar stands in the File tab's band: the Search tab must not come forward while a word is typed, or the field would leave the page.
    let tab = s.ribbon_tab;
    crate::start_find(info, app, s);
    s.ribbon_tab = tab;
    let keys = s.visible_keys();
    let order: Vec<&str> = keys.iter().map(String::as_str).collect();
    s.selection.retain(&order);
    // Other rows are in view now: their sizes, counts and thumbnails.
    actions::request_view_work(info, app, s);
}

/// The bar holds no search any more (its text is empty or a command): the search ends and the folder's own rows show again.
fn end_search(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if s.search_open || s.find.is_some() || !s.search.is_empty() {
        actions::close_search(info, app, s);
        let keys = s.visible_keys();
        let order: Vec<&str> = keys.iter().map(String::as_str).collect();
        s.selection.retain(&order);
        actions::request_view_work(info, app, s);
    }
}

/// The lines of the history file of the old bar read as the new bar's lines. A line of the old bar was a shell line, a `/` action, a `:`
/// command or a `?` search: a shell line becomes `/sh <line>`, a `:` command a `/` command, a `/` action stays and a search is dropped
/// (the recent searches keep them).
#[must_use]
pub(crate) fn migrate_history(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with('?') {
            continue;
        }
        let migrated = if line == "/" {
            String::from("/help")
        } else if let Some(name) = line.strip_prefix(':') {
            format!("/{}", name.trim())
        } else if is_action_line(line) {
            line.to_string()
        } else {
            format!("/sh {line}")
        };
        out.push_str(&migrated);
        out.push('\n');
    }
    out
}

/// Whether a line that starts with a slash is an action of the old bar (`/status`, `/git log`) and not a path to a program
/// (`/usr/bin/env`): its first word is a lower-case letter, then letters, digits and dashes.
fn is_action_line(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('/') else {
        return false;
    };
    let name = rest.split_whitespace().next().unwrap_or("");
    name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
#[path = "ui_bar_host_test.rs"]
mod ui_bar_host_test;
