//! The band's search and command bar: a line of text searches the document, a line that starts with `/` runs a command (`/bold`,
//! `/heading 2`). The kit's `command_bar` is the field and the popup. This file is what AzWriter registers, what each command runs and
//! how a search walks the blocks.

use azul::callbacks::{CallbackInfo, RefAny};
use azul_appkit::{
    command_bar::{BarHost, BarState, Command as BarCommand, Reply, SearchStatus},
    flow::Quick,
};

use crate::{
    app::{AppState, Command, View, START_TAB},
    commands, place,
};

/// The registered commands, in the order a prefix offers them: the kit's tools of a text, then AzWriter's own, whose action is their
/// position in [`command_of`].
pub(crate) static COMMANDS: [BarCommand; 28] = [
    Quick::Bold.command(),
    Quick::Italic.command(),
    Quick::Underline.command(),
    Quick::Strike.command(),
    Quick::Code.command(),
    Quick::Heading1.command(),
    Quick::Heading2.command(),
    Quick::Heading3.command(),
    Quick::Bullets.command(),
    Quick::Numbers.command(),
    Quick::Checklist.command(),
    Quick::Quote.command(),
    Quick::CodeBlock.command(),
    Quick::Indent.command(),
    Quick::Outdent.command(),
    Quick::SizeUp.command(),
    Quick::SizeDown.command(),
    Quick::Highlight.command(),
    Quick::FontColor.command(),
    Quick::Rule.command(),
    Quick::Undo.command(),
    Quick::Redo.command(),
    BarCommand::new("pages", 0),
    BarCommand::new("reflow", 1),
    BarCommand::new("save", 2).keys("Mod+S"),
    BarCommand::new("export pdf", 3).keys("Mod+P"),
    BarCommand::new("word count", 4),
    BarCommand::new("collaboration", 5).aliases(&["share"]).keywords(&["together"]),
];

/// What the command with this action runs.
#[must_use]
pub(crate) fn command_of(action: usize) -> Option<Command> {
    if let Some(tool) = Quick::of_command(action) {
        return Some(Command::Quick(tool));
    }
    Some(match action {
        0 => Command::View(View::Pages),
        1 => Command::View(View::Flow),
        2 => Command::Save,
        3 => Command::ExportPdf,
        4 => Command::WordCount,
        5 => Command::ToggleCollab,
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
