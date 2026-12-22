//! The bar: the one search and command line of every app (azlin-appkit's `command_bar`). What the app gives
//! it is here: its commands (`commands.rs`), the search over the pages, and what a command runs.
//!
//! A text typed in the bar searches the pages: the pages section of the sidebar lists the pages that hold
//! the words, whatever the notebook, and the bar counts them (`3 / 12`); Enter opens the next one. A `/`
//! switches to the commands: each one runs the [`Action`] the ribbon's button and the phone's sheet run.
//! Ctrl or Cmd with F is the only shortcut: it brings the Home tab forward, opens a folded band and puts the keyboard in the bar.

use azul::{
    callbacks::{CallbackInfo, RefAny, TimerCallbackInfo, TimerCallbackReturn},
    prelude::*,
    time::{Duration, SystemTimeDiff},
    widgets::SidebarState,
};
use azul_appkit::{
    command_bar::{put_text, BarHost, BarState, Command, Reply, ResultRow, Results, SearchStatus},
    ui as kit,
};

use crate::{
    actions::{self, Action},
    commands, jobs,
    ui::pages_shown,
    ui_ribbon::HOME_TAB,
    ui_sidebar, AppState,
};

/// What the bar says of the search: how many pages hold the words and which of them is open.
fn status_of(s: &AppState) -> SearchStatus {
    let listed = ui_sidebar::pages_listed(s);
    let current = listed
        .iter()
        .position(|&i| s.open.as_deref() == Some(s.library.notes[i].id.as_str()))
        .map_or(0, |at| at + 1);
    SearchStatus {
        total: listed.len(),
        current,
    }
}

/// Whether the action is an export: it renders with the state let go, so the bar runs it once the bar's own
/// call is over (`on_deferred`).
fn is_export(action: &Action) -> bool {
    matches!(action, Action::ExportPdf | Action::ExportMarkdown | Action::ExportText)
}

/// The one-shot timer that runs the action the bar left in `AppState::deferred`.
extern "C" fn on_deferred(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let action = data.downcast_mut::<AppState>().and_then(|mut s| s.deferred.take());
    if let Some(action) = action {
        let _ = actions::run(&mut data, &mut info.callback_info, action);
    }
    TimerCallbackReturn::terminate_and_refresh_dom()
}

impl BarHost for AppState {
    fn bar(&self) -> &BarState {
        &self.bar
    }

    fn bar_mut(&mut self) -> &mut BarState {
        &mut self.bar
    }

    fn commands(&self) -> &'static [Command] {
        &commands::COMMANDS
    }

    fn scope(&self) -> &'static str {
        // while File's page is the body the line searches it: its name and the names of its settings
        if pages_shown(self) {
            azul_appkit::pages_view::SEARCH_SCOPE
        } else {
            "aznotes-search"
        }
    }

    fn phone(&self) -> bool {
        self.phone
    }

    fn search(&mut self, _info: &mut CallbackInfo, _app: &RefAny, needle: &str) -> SearchStatus {
        // while File's page is the body the line narrows its list, which reads the bar's text itself: no page is searched
        if pages_shown(self) {
            return SearchStatus::default();
        }
        self.query.search = needle.to_string();
        status_of(self)
    }

    // A desktop lists the pages found in the sidebar beside the text. A phone's sidebar is shut: the pages found stand
    // under the bar.
    fn results(&self, limit: usize) -> Option<Results> {
        if !self.phone || pages_shown(self) || self.query.search.trim().is_empty() || self.sidebar == SidebarState::Expanded {
            return None;
        }
        let listed = ui_sidebar::pages_listed(self);
        let rows = listed
            .iter()
            .take(limit)
            .map(|&i| {
                let note = &self.library.notes[i];
                ResultRow {
                    icon: "description".to_string(),
                    name: note.shown_title(),
                    detail: crate::model::place_label(note.home_notebook()),
                }
            })
            .collect();
        Some(Results { rows, total: listed.len(), searching: false })
    }

    fn open_result(&mut self, info: &mut CallbackInfo, app: &RefAny, row: usize) {
        if let Some(&i) = ui_sidebar::pages_listed(self).get(row) {
            let id = self.library.notes[i].id.clone();
            jobs::open_note(info, app, self, &id);
            // the search is over: the page has the window
            self.query.search.clear();
            put_text(info, self, "");
        }
    }

    // all of them: the drawer, whose pages section holds the pages found
    fn show_all(&mut self, _info: &mut CallbackInfo, _app: &RefAny) {
        self.sidebar = SidebarState::Expanded;
    }

    fn step(&mut self, info: &mut CallbackInfo, app: &RefAny, forward: bool) -> SearchStatus {
        // the pages found are not in view beside File's page: there is no result to step to
        if pages_shown(self) {
            return SearchStatus::default();
        }
        let listed = ui_sidebar::pages_listed(self);
        if !listed.is_empty() {
            let here = listed
                .iter()
                .position(|&i| self.open.as_deref() == Some(self.library.notes[i].id.as_str()));
            let to = match (here, forward) {
                (Some(at), true) => (at + 1) % listed.len(),
                (Some(at), false) => (at + listed.len() - 1) % listed.len(),
                (None, true) => 0,
                (None, false) => listed.len() - 1,
            };
            let id = self.library.notes[listed[to]].id.clone();
            jobs::open_note(info, app, self, &id);
        }
        status_of(self)
    }

    fn run(&mut self, info: &mut CallbackInfo, app: &RefAny, command: &Command, args: &str) -> Reply {
        match commands::action_of(command.action, args, &self.library, &self.query.scope) {
            Ok(action) if is_export(&action) => {
                self.deferred = Some(action);
                let timer = Timer::create(app.clone(), on_deferred, info.get_system_time_fn())
                    .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
                info.add_timer(TimerId::unique(), timer);
                Reply::Done
            }
            Ok(action) => {
                let _ = actions::run_on(self, info, app, action);
                println!("AZNOTES_COMMAND {}", command.name);
                Reply::Done
            }
            Err(key) => Reply::BadArgument(key.to_string()),
        }
    }

    // The bar is the third row of the Home band: the Home tab comes forward and a folded band opens.
    fn reveal(&mut self, info: &mut CallbackInfo, _app: &RefAny) -> bool {
        let mut window = info.get_current_window_state().clone();
        let folded = window.flags.tab_content_hidden;
        if folded {
            window.flags.tab_content_hidden = false;
            info.modify_window_state(window);
        }
        let on_home = self.ribbon_tab == HOME_TAB;
        self.ribbon_tab = HOME_TAB;
        folded || !on_home
    }

    fn has_shortcuts(&self) -> bool {
        true
    }

    fn show_shortcuts(&mut self, _info: &mut CallbackInfo, _app: &RefAny) -> bool {
        kit::open_settings(&self.kit, Some("Shortcuts"));
        println!("AZNOTES_SCREEN settings");
        true
    }

    fn unavailable(&self, command: &Command) -> Option<String> {
        let open = self.open_note();
        if commands::needs_page(command.action) && open.is_none() {
            return Some("aznotes-no-note-open".to_string());
        }
        if commands::needs_trashed_page(command.action) && !open.is_some_and(crate::model::Note::is_trashed) {
            return Some("aznotes-cmd-needs-trashed".to_string());
        }
        if commands::needs_notebook(command.action) && !matches!(self.query.scope, crate::model::Scope::Notebook(_)) {
            return Some("aznotes-cmd-needs-notebook".to_string());
        }
        None
    }
}
