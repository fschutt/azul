//! The band's bar: a line of text finds the next slide (or note) that holds it, a line that starts with `/` runs a command
//! (`/new slide`, `/theme`). The kit's `command_bar` is the field and the popup; this file is what AzShow registers and what each command
//! runs.

use azul::callbacks::{CallbackInfo, RefAny};
use azul_appkit::command_bar::{BarHost, BarState, Command as BarCommand, Reply, SearchStatus};

use crate::{
    app::{AppState, Command, View, NEW_SLIDE_LAYOUT, START_TAB},
    find_ui,
};

/// The registered commands, in the order a prefix offers them. A command's action is its position in [`command_of`].
pub(crate) static COMMANDS: [BarCommand; 22] = [
    BarCommand::new("new slide", 0),
    BarCommand::new("layout", 1),
    BarCommand::new("theme", 2),
    BarCommand::new("present", 3),
    BarCommand::new("present here", 4),
    BarCommand::new("undo", 5),
    BarCommand::new("redo", 6),
    BarCommand::new("notes", 7),
    BarCommand::new("thumbnails", 8),
    BarCommand::new("slides", 9),
    BarCommand::new("sorter", 10),
    BarCommand::new("flow", 11),
    BarCommand::new("save", 12),
    BarCommand::new("bold", 13),
    BarCommand::new("italic", 14),
    BarCommand::new("underline", 15),
    BarCommand::new("bullets", 16),
    BarCommand::new("duplicate slide", 17),
    BarCommand::new("find", 18),
    BarCommand::new("export pdf", 19),
    BarCommand::new("slide count", 20),
    BarCommand::new("collaboration", 21).aliases(&["share"]).keywords(&["together"]),
];

/// What the command with this tag runs.
#[must_use]
pub(crate) fn command_of(tag: usize) -> Option<Command> {
    Some(match tag {
        0 => Command::NewSlide(NEW_SLIDE_LAYOUT),
        1 => Command::NextLayout,
        2 => Command::NextTheme,
        3 => Command::StartShow { from_current: false },
        4 => Command::StartShow { from_current: true },
        5 => Command::Undo,
        6 => Command::Redo,
        7 => Command::ToggleNotes,
        8 => Command::ToggleThumbs,
        9 => Command::View(View::Slides),
        10 => Command::View(View::Sorter),
        11 => Command::View(View::Flow),
        12 => Command::Save,
        13 => Command::Bold,
        14 => Command::Italic,
        15 => Command::Underline,
        16 => Command::Bullets,
        17 => Command::DuplicateSlides,
        18 => Command::Find(false),
        19 => Command::ExportPdf,
        20 => Command::SlideCount,
        21 => Command::ToggleCollab,
        _ => return None,
    })
}

/// Goes to the next (or the previous) slide that holds the text of the bar. Nothing found says why under the bar.
fn find(s: &mut AppState, backwards: bool) -> SearchStatus {
    match find_ui::go_from_line(s, backwards) {
        None => {
            let (total, current) = s
                .open
                .get(s.active)
                .map_or((1, 1), |d| crate::find::tally(&d.editor.deck, s.search.last, &s.search.text, s.search.how));
            SearchStatus { total, current }
        }
        Some(said) => {
            s.bar.say(said);
            SearchStatus::default()
        }
    }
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
        if crate::backstage::shown(self) {
            azul_appkit::pages_view::SEARCH_SCOPE
        } else {
            "azshow-search-name"
        }
    }

    fn phone(&self) -> bool {
        self.phone
    }

    fn search(&mut self, info: &mut CallbackInfo, app: &RefAny, needle: &str) -> SearchStatus {
        // while the File pages are shown the line narrows their list, which reads the bar's text itself
        if crate::backstage::shown(self) {
            return SearchStatus::default();
        }
        self.search.text = needle.to_string();
        self.search.last = None;
        if needle.trim().is_empty() {
            return SearchStatus::default();
        }
        let status = find(self, false);
        crate::flow_ui::show_found(self, info, app, needle);
        status
    }

    fn step(&mut self, info: &mut CallbackInfo, app: &RefAny, forward: bool) -> SearchStatus {
        if crate::backstage::shown(self) {
            return SearchStatus::default();
        }
        let status = find(self, !forward);
        let needle = self.search.text.clone();
        crate::flow_ui::show_found(self, info, app, &needle);
        status
    }

    fn run(&mut self, info: &mut CallbackInfo, app: &RefAny, command: &BarCommand, _args: &str) -> Reply {
        match command_of(command.action) {
            Some(cmd) => {
                let _ = crate::commands::apply(app, self, cmd, info);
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

#[cfg(test)]
#[path = "ui_search_test.rs"]
mod ui_search_test;
