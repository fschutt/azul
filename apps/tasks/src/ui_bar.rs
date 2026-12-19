//! The bar: the one search and command line of every app (azlin-appkit's `command_bar`). What the app gives
//! it is here: its commands (`bar_commands.rs`), the search over the tasks, and what a command runs.
//!
//! A text typed in the bar searches the tasks: the list shows the "Search" view of what the words match
//! (title, notes, tags, steps) while they are typed, and the bar counts the tasks (`3 / 12`); Enter selects
//! the next one. A `/` switches to the commands: each one runs the [`Command`] the ribbon's button, the
//! menu's row and the keys run. Ctrl or Cmd with F is the only shortcut: it brings the Home tab forward, opens a
//! folded band and puts the keyboard in the bar.

use azul::{
    callbacks::{CallbackInfo, RefAny},
    widgets::SidebarState,
};
use azul_appkit::{
    command_bar::{BarHost, BarState, Command as Row, Reply, SearchStatus},
    form::after_choice,
};

use crate::{
    bar_commands::{self, BAR},
    chrome,
    state::{self, Page, Tasks},
    ui_ribbon::HOME_TAB,
    views::{Smart, View},
};

/// What the bar says of the search: how many tasks the list shows and which of them is selected.
fn status_of(s: &Tasks) -> SearchStatus {
    let order = s.visible_order(state::now());
    let selected = s.selected();
    let current = order.iter().position(|i| selected.contains(i)).map_or(0, |at| at + 1);
    SearchStatus {
        total: order.len(),
        current,
    }
}

impl BarHost for Tasks {
    fn bar(&self) -> &BarState {
        &self.bar
    }

    fn bar_mut(&mut self) -> &mut BarState {
        &mut self.bar
    }

    fn commands(&self) -> &'static [Row] {
        &BAR
    }

    fn scope(&self) -> &'static str {
        // while File's pages are the body the line searches them: their names and the names of their settings
        if crate::backstage::shown(self) {
            azul_appkit::pages_view::SEARCH_SCOPE
        } else {
            "aztasks-search"
        }
    }

    fn phone(&self) -> bool {
        self.phone
    }

    fn search(&mut self, _info: &mut CallbackInfo, _app: &RefAny, needle: &str) -> SearchStatus {
        // while File's pages are the body the line narrows their list, which reads the bar's text itself: no view of the tasks is shown
        if crate::backstage::shown(self) {
            return SearchStatus::default();
        }
        let words = needle.trim();
        self.search = words.to_string();
        if words.is_empty() {
            // the search ends: the list the search replaced comes back
            if matches!(self.view, View::Search(_)) {
                self.show(View::Smart(Smart::All));
            }
            return SearchStatus::default();
        }
        if self.view != View::Search(words.to_string()) {
            self.show(View::Search(words.to_string()));
        }
        // a phone shows the list now: the drawer gives way to it
        self.sidebar = azul_appkit::form::after_choice(self.sidebar, self.phone);
        status_of(self)
    }

    fn step(&mut self, _info: &mut CallbackInfo, _app: &RefAny, forward: bool) -> SearchStatus {
        // the tasks are not in view beside File's pages: there is no result to step to
        if crate::backstage::shown(self) {
            return SearchStatus::default();
        }
        self.step_selection(forward, false);
        status_of(self)
    }

    fn run(&mut self, info: &mut CallbackInfo, app: &RefAny, command: &Row, args: &str) -> Reply {
        match bar_commands::command_of(command.action, args) {
            Ok(run) => {
                chrome::run(info, app, self, run);
                println!("AZTASKS_COMMAND {}", command.name);
                Reply::Done
            }
            Err(key) => Reply::BadArgument(key.to_string()),
        }
    }

    // The bar is the third row of the Home band: the Home tab comes forward and a folded band opens, and a phone's drawer closes. File's
    // pages stay where they are: the bar stands in the File tab's band beside them, and searches them.
    fn reveal(&mut self, info: &mut CallbackInfo, _app: &RefAny) -> bool {
        let drawer = self.sidebar == SidebarState::Expanded && self.phone;
        if drawer {
            self.sidebar = after_choice(self.sidebar, true);
        }
        let mut window = info.get_current_window_state().clone();
        let folded = window.flags.tab_content_hidden;
        if folded {
            window.flags.tab_content_hidden = false;
            info.modify_window_state(window);
        }
        let on_home = self.ribbon_tab == HOME_TAB;
        self.ribbon_tab = HOME_TAB;
        drawer || folded || !on_home
    }

    fn has_shortcuts(&self) -> bool {
        true
    }

    fn show_shortcuts(&mut self, _info: &mut CallbackInfo, _app: &RefAny) -> bool {
        self.page = Some(Page::Shortcuts);
        true
    }

    fn unavailable(&self, command: &Row) -> Option<String> {
        (bar_commands::needs_selection(command.action) && self.selected().is_empty()).then(|| "aztasks-bar-needs-task".to_string())
    }
}
