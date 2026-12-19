//! The band's search and command bar: a line of text searches the document, a line that starts with `/` runs a command (`/bold`,
//! `/heading 2`). The kit's `command_bar` is the field and the popup. This file is what AzWriter registers, what each command runs and
//! how a search walks the blocks.

use azul::{
    callbacks::{CallbackInfo, RefAny},
    widgets::RichBlockKind,
};
use azul_appkit::{
    command_bar::{BarHost, BarState, Command as BarCommand, Reply, SearchStatus},
    flow::Quick,
};

use crate::{
    app::{AppState, Command, View, START_TAB},
    commands, place,
};

/// The registered commands, in the order a prefix offers them. A command's action is its position in [`command_of`].
pub(crate) static COMMANDS: [BarCommand; 26] = [
    BarCommand::new("bold", 0).keys("Mod+B"),
    BarCommand::new("italic", 1).keys("Mod+I"),
    BarCommand::new("underline", 2).keys("Mod+U"),
    BarCommand::new("strike", 3).keys("Mod+Shift+X"),
    BarCommand::new("code", 4).keys("Mod+E"),
    BarCommand::new("heading 1", 5).keys("Mod+1"),
    BarCommand::new("heading 2", 6).keys("Mod+2"),
    BarCommand::new("heading 3", 7).keys("Mod+3"),
    BarCommand::new("bullets", 8).keys("Mod+Shift+8"),
    BarCommand::new("numbers", 9).keys("Mod+Shift+7"),
    BarCommand::new("checklist", 10).keys("Mod+Shift+9"),
    BarCommand::new("quote", 11),
    BarCommand::new("indent", 12).keys("Tab"),
    BarCommand::new("outdent", 13).keys("Shift+Tab"),
    BarCommand::new("bigger", 14),
    BarCommand::new("smaller", 15),
    BarCommand::new("highlight", 16),
    BarCommand::new("color", 17),
    BarCommand::new("undo", 18).keys("Mod+Z"),
    BarCommand::new("redo", 19).keys("Mod+Shift+Z"),
    BarCommand::new("pages", 20),
    BarCommand::new("reflow", 21),
    BarCommand::new("save", 22).keys("Mod+S"),
    BarCommand::new("export pdf", 23).keys("Mod+P"),
    BarCommand::new("word count", 24),
    BarCommand::new("collaboration", 25).aliases(&["share"]).keywords(&["together"]),
];

/// What the command with this tag runs.
#[must_use]
pub(crate) fn command_of(tag: usize) -> Option<Command> {
    Some(match tag {
        0 => Command::Quick(Quick::Bold),
        1 => Command::Quick(Quick::Italic),
        2 => Command::Quick(Quick::Underline),
        3 => Command::Quick(Quick::Strike),
        4 => Command::Quick(Quick::Code),
        5 => Command::kind(RichBlockKind::Heading(1)),
        6 => Command::kind(RichBlockKind::Heading(2)),
        7 => Command::kind(RichBlockKind::Heading(3)),
        8 => Command::Quick(Quick::Bullets),
        9 => Command::Quick(Quick::Numbers),
        10 => Command::Quick(Quick::Checklist),
        11 => Command::Quick(Quick::Quote),
        12 => Command::Quick(Quick::Indent),
        13 => Command::Quick(Quick::Outdent),
        14 => Command::Quick(Quick::SizeUp),
        15 => Command::Quick(Quick::SizeDown),
        16 => Command::Quick(Quick::Highlight),
        17 => Command::Quick(Quick::FontColor),
        18 => Command::Quick(Quick::Undo),
        19 => Command::Quick(Quick::Redo),
        20 => Command::View(View::Pages),
        21 => Command::View(View::Flow),
        22 => Command::Save,
        23 => Command::ExportPdf,
        24 => Command::WordCount,
        25 => Command::ToggleCollab,
        _ => return None,
    })
}

/// The blocks whose text holds `needle`, case aside, in the order of the document. Nothing when the needle is empty.
#[must_use]
pub(crate) fn matching_blocks(blocks: &[String], needle: &str) -> Vec<usize> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    (0..blocks.len()).filter(|&block| blocks[block].to_lowercase().contains(needle.as_str())).collect()
}

/// The text of every block of the shown document.
fn block_texts(st: &AppState) -> Vec<String> {
    st.doc()
        .map(|doc| doc.doc().blocks.as_slice().iter().map(|b| b.get_text().as_str().to_string()).collect())
        .unwrap_or_default()
}

/// Shows match `at` of `hits`: the text scrolls to its block. What the bar says is the number of matches and the one shown.
fn show_match(st: &mut AppState, info: &mut CallbackInfo, hits: &[usize], at: usize) -> SearchStatus {
    st.find_at = at;
    if let Some(&block) = hits.get(at) {
        place::scroll_to_block(info, block);
    }
    SearchStatus { total: hits.len(), current: usize::from(!hits.is_empty()) * (at + 1) }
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
            "azwriter-search-name"
        }
    }

    fn phone(&self) -> bool {
        self.phone
    }

    fn search(&mut self, info: &mut CallbackInfo, _app: &RefAny, needle: &str) -> SearchStatus {
        // while the File and settings pages are shown the line narrows their list, which reads the bar's text itself
        if crate::backstage::shown(self) {
            return SearchStatus::default();
        }
        self.find = needle.to_string();
        let hits = matching_blocks(&block_texts(self), needle);
        show_match(self, info, &hits, 0)
    }

    fn step(&mut self, info: &mut CallbackInfo, _app: &RefAny, forward: bool) -> SearchStatus {
        let hits = matching_blocks(&block_texts(self), &self.find);
        if hits.is_empty() {
            return SearchStatus::default();
        }
        let count = hits.len();
        let at = if forward { (self.find_at + 1) % count } else { (self.find_at + count - 1) % count };
        show_match(self, info, &hits, at)
    }

    fn run(&mut self, info: &mut CallbackInfo, app: &RefAny, command: &BarCommand, _args: &str) -> Reply {
        match command_of(command.action) {
            Some(cmd) => {
                let _ = commands::run_on(self, app, cmd, info);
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
