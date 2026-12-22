//! The band's bar: a line of text finds the next slide (or note) that holds it, a line that starts with `/` runs a command
//! (`/new slide`, `/theme`). The kit's `command_bar` is the field and the popup; this file is what AzShow registers and what each command
//! runs.

use azul::callbacks::{CallbackInfo, RefAny};
use azul_appkit::{
    command_bar::{BarHost, BarState, Command as BarCommand, Reply, SearchStatus},
    flow::Quick as TextTool,
};

use crate::{
    app::{AppState, Command, View, NEW_SLIDE_LAYOUT, START_TAB},
    find_ui,
};

/// The registered commands, in the order a prefix offers them: AzShow's own, whose action is their position in [`command_of`], then the
/// kit's tools of a text.
pub(crate) static COMMANDS: [BarCommand; 31] = [
    BarCommand::new("new slide", 0),
    BarCommand::new("layout", 1),
    BarCommand::new("theme", 2),
    BarCommand::new("present", 3),
    BarCommand::new("present here", 4),
    BarCommand::new("notes", 5),
    BarCommand::new("thumbnails", 6),
    BarCommand::new("slides", 7),
    BarCommand::new("sorter", 8),
    BarCommand::new("flow", 9),
    BarCommand::new("save", 10),
    BarCommand::new("duplicate slide", 11),
    BarCommand::new("find", 12),
    BarCommand::new("export pdf", 13),
    BarCommand::new("slide count", 14),
    BarCommand::new("collaboration", 15).aliases(&["share"]).keywords(&["together"]),
    TextTool::Undo.command(),
    TextTool::Redo.command(),
    TextTool::Bold.command(),
    TextTool::Italic.command(),
    TextTool::Underline.command(),
    TextTool::Strike.command(),
    TextTool::Bullets.command(),
    TextTool::Outdent.command(),
    TextTool::Indent.command(),
    TextTool::AlignLeft.command(),
    TextTool::AlignCenter.command(),
    TextTool::AlignRight.command(),
    TextTool::AlignJustify.command(),
    TextTool::SizeUp.command(),
    TextTool::SizeDown.command(),
];

/// What the command with this action runs.
#[must_use]
pub(crate) fn command_of(action: usize) -> Option<Command> {
    if let Some(tool) = TextTool::of_command(action) {
        return Some(Command::Text(tool));
    }
    Some(match action {
        0 => Command::NewSlide(NEW_SLIDE_LAYOUT),
        1 => Command::NextLayout,
        2 => Command::NextTheme,
        3 => Command::StartShow { from_current: false },
        4 => Command::StartShow { from_current: true },
        5 => Command::ToggleNotes,
        6 => Command::ToggleThumbs,
        7 => Command::View(View::Slides),
        8 => Command::View(View::Sorter),
        9 => Command::View(View::Flow),
        10 => Command::Save,
        11 => Command::DuplicateSlides,
        12 => Command::Find(false),
        13 => Command::ExportPdf,
        14 => Command::SlideCount,
        15 => Command::ToggleCollab,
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
