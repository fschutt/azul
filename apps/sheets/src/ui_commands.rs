//! The commands of the band's bar: a line that starts with `/` runs one of these instead of searching. The kit's `command_bar` is the field
//! and the popup; this file is what AzSheets registers and what each one runs.

use azul::callbacks::{CallbackInfo, RefAny};
use azul_appkit::command_bar::{BarHost, BarState, Command as BarCommand, Reply, SearchStatus};

use crate::{ops, page_layout::ViewMode, send, Action, AppState, Command, Pending, Post, START_TAB};

/// The registered commands, in the order a prefix offers them. A command's action is its position in [`ACTIONS`].
pub(crate) static COMMANDS: [BarCommand; 35] = [
    BarCommand::new("bold", 0),
    BarCommand::new("italic", 1),
    BarCommand::new("underline", 2),
    BarCommand::new("strike", 3),
    BarCommand::new("bigger", 4),
    BarCommand::new("smaller", 5),
    BarCommand::new("fill", 6),
    BarCommand::new("fill green", 7),
    BarCommand::new("no fill", 8),
    BarCommand::new("red", 9),
    BarCommand::new("left", 10),
    BarCommand::new("center", 11),
    BarCommand::new("right", 12),
    BarCommand::new("percent", 13),
    BarCommand::new("currency", 14),
    BarCommand::new("sum", 15),
    BarCommand::new("undo", 16),
    BarCommand::new("redo", 17),
    BarCommand::new("function", 18),
    BarCommand::new("chart", 19),
    BarCommand::new("find", 20),
    BarCommand::new("insert row", 21),
    BarCommand::new("insert column", 22),
    BarCommand::new("new sheet", 23),
    BarCommand::new("collaboration", 24).aliases(&["share"]).keywords(&["together"]),
    BarCommand::new("conditional formatting", 25).aliases(&["rules"]).keywords(&["highlight"]),
    BarCommand::new("flow", 26).aliases(&["grid"]),
    BarCommand::new("page layout", 27).aliases(&["pages"]).keywords(&["print", "report"]),
    // what the buttons of the Font, Alignment and Number groups did that the styles and Format Cells do not say at once
    BarCommand::new("merge", 28).aliases(&["merge and center"]),
    BarCommand::new("wrap", 29).aliases(&["wrap text"]),
    BarCommand::new("borders", 30).aliases(&["all borders"]),
    BarCommand::new("outline", 31).aliases(&["outside borders"]),
    BarCommand::new("no borders", 32),
    BarCommand::new("more decimals", 33),
    BarCommand::new("fewer decimals", 34),
];

/// What each command runs, by tag.
pub(crate) static ACTIONS: [Action; 35] = [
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
    Action::ToggleCollab,
    Action::Conditional,
    Action::SetViewMode(ViewMode::Flow),
    Action::SetViewMode(ViewMode::Pages),
    Action::MergeCenter,
    Action::Wrap,
    Action::BordersAll,
    Action::BordersOutline,
    Action::BordersNone,
    Action::DecimalMore,
    Action::DecimalLess,
];

/// The action a command's tag runs.
#[must_use]
pub(crate) fn action_of(tag: usize) -> Option<Action> {
    ACTIONS.get(tag).copied()
}

impl BarHost for AppState {
    fn bar(&self) -> &BarState {
        &self.bar
    }

    fn bar_mut(&mut self) -> &mut BarState {
        &mut self.bar
    }

    fn commands(&self) -> &'static [BarCommand] {
        &COMMANDS
    }

    fn scope(&self) -> &'static str {
        if crate::backstage_shown(self) {
            azul_appkit::pages_view::SEARCH_SCOPE
        } else {
            "azsheets-search-name"
        }
    }

    fn phone(&self) -> bool {
        self.phone
    }

    /// The worker finds the next match from the active cell. Its answer sets the count of the bar.
    fn search(&mut self, info: &mut CallbackInfo, app: &RefAny, needle: &str) -> SearchStatus {
        // while the File pages are shown the line narrows their list, which reads the bar's text itself
        if crate::backstage_shown(self) {
            return SearchStatus::default();
        }
        self.find = needle.to_string();
        if needle.trim().is_empty() {
            return SearchStatus::default();
        }
        self.find_next(info, app);
        self.bar.search_status()
    }

    fn step(&mut self, info: &mut CallbackInfo, app: &RefAny, _forward: bool) -> SearchStatus {
        self.find_next(info, app);
        self.bar.search_status()
    }

    fn run(&mut self, info: &mut CallbackInfo, app: &RefAny, command: &BarCommand, _args: &str) -> Reply {
        match action_of(command.action) {
            Some(action) => {
                crate::act(info, app, self, action);
                Reply::Done
            }
            None => Reply::BadArgument(command.name.to_string()),
        }
    }

    fn reveal(&mut self, _info: &mut CallbackInfo, _app: &RefAny) -> bool {
        let changed = self.ribbon_tab != START_TAB;
        self.ribbon_tab = START_TAB;
        changed
    }
}

impl AppState {
    /// Asks the worker for the next cell that holds the text of the bar.
    fn find_next(&mut self, info: &mut CallbackInfo, app: &RefAny) {
        let from = self.active();
        let needle = self.find.clone();
        let opts: ops::FindOptions = self.find_opts;
        send(info, app, self, Command::Find { from, needle, opts }, Pending::Find, Post::None);
    }
}

#[cfg(test)]
#[path = "ui_commands_test.rs"]
mod ui_commands_test;
