//! The bar: the one search and command line of every app (azlin-appkit's `command_bar`). What the app gives
//! it is here: its commands (`commands.rs`), the search over the contacts, and what a command runs.
//!
//! A text typed in the bar searches the contacts: the list narrows to the ones the words match (name,
//! nickname, company, notes, emails, groups, phone digits) while they are typed, and the bar counts them
//! (`3 / 12`); Enter selects the next one. A `/` switches to the commands: each one runs the [`Action`]
//! the ribbon's button, the menu's row and the phone's sheet run. Ctrl or Cmd with F is the only shortcut: it brings the Home tab
//! forward, opens a folded band and puts the keyboard in the bar.

use azul::{
    callbacks::{CallbackInfo, RefAny, TimerCallbackInfo, TimerCallbackReturn},
    prelude::*,
    time::{Duration, SystemTimeDiff},
};
use azul_appkit::command_bar::{BarHost, BarState, Command as Row, Reply, SearchStatus};

use crate::{
    actions::{self, Action},
    commands::{self, BAR},
    nav,
    ui::{self, ContactsApp, Reading},
    ui_list,
};

/// The ribbon's Home tab, where the band holds the bar.
const HOME_TAB: usize = 1;

/// What the bar says of the search: how many contacts the list shows and which of them is selected.
fn status_of(s: &ContactsApp) -> SearchStatus {
    let view = s.view();
    let current = s.selected_index().and_then(|i| view.iter().position(|&v| v == i)).map_or(0, |at| at + 1);
    SearchStatus {
        total: view.len(),
        current,
    }
}

/// The one-shot timer that runs the action the bar left in `ContactsApp::deferred`: a PDF renders with the
/// state let go, so it cannot run inside the bar's own call.
extern "C" fn on_deferred(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let action = data.downcast_mut::<ContactsApp>().and_then(|mut s| s.deferred.take());
    if let Some(action) = action {
        let _ = actions::run(&mut data, &mut info.callback_info, action);
    }
    TimerCallbackReturn::terminate_and_refresh_dom()
}

impl BarHost for ContactsApp {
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
        "azcontacts-search"
    }

    fn phone(&self) -> bool {
        self.phone
    }

    fn search(&mut self, _info: &mut CallbackInfo, _app: &RefAny, needle: &str) -> SearchStatus {
        self.query = needle.trim().to_string();
        self.scroll.reset();
        let view = self.view();
        println!("AZCONTACTS_VIEW {}", view.len());
        if !self.selected_index().is_some_and(|i| view.contains(&i)) && matches!(self.reading, Reading::Card) {
            let first = view.first().map(|&i| self.book[i].uid.clone());
            self.select(first);
        }
        status_of(self)
    }

    fn step(&mut self, info: &mut CallbackInfo, _app: &RefAny, forward: bool) -> SearchStatus {
        if matches!(self.reading, Reading::Card) {
            let list = self.list();
            if let Some(next) = nav::step(&list.view, self.selected_index(), forward) {
                let uid = self.book[next].uid.clone();
                self.select(Some(uid.clone()));
                // the choice holds until the list is scrolled on; the row comes into view
                if let Some(row) = nav::row_of(&list.rows, next) {
                    self.scroll.chose(row);
                }
                ui_list::show_row(info, &uid);
            }
        }
        status_of(self)
    }

    fn run(&mut self, info: &mut CallbackInfo, app: &RefAny, command: &Row, args: &str) -> Reply {
        match commands::action_of(command.action, args) {
            Ok(action) if matches!(action, Action::PrintContact | Action::PrintList) => {
                self.deferred = Some(action);
                let timer = Timer::create(app.clone(), on_deferred, info.get_system_time_fn())
                    .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
                info.add_timer(TimerId::unique(), timer);
                Reply::Done
            }
            Ok(action) => {
                actions::run_on(self, info, app, action);
                println!("AZCONTACTS_COMMAND {}", command.name);
                Reply::Done
            }
            Err(key) => Reply::BadArgument(key.to_string()),
        }
    }

    // The bar is the third row of the Home band and searches the list: a form or a screen over the list gives way to it, as Escape
    // does. The Home tab comes forward and a folded band opens.
    fn reveal(&mut self, info: &mut CallbackInfo, _app: &RefAny) -> bool {
        let over_the_list = !matches!(self.reading, Reading::Card);
        let drawer = self.sidebar == azul::widgets::SidebarState::Expanded && self.phone;
        if drawer {
            self.close_drawer();
        }
        let left = over_the_list && ui::leave_reading(self);
        let mut window = info.get_current_window_state().clone();
        let folded = window.flags.tab_content_hidden;
        if folded {
            window.flags.tab_content_hidden = false;
            info.modify_window_state(window);
        }
        let on_home = self.ribbon_tab == HOME_TAB;
        self.ribbon_tab = HOME_TAB;
        left || drawer || folded || !on_home
    }

    fn has_shortcuts(&self) -> bool {
        true
    }

    fn show_shortcuts(&mut self, info: &mut CallbackInfo, app: &RefAny) -> bool {
        actions::run_on(self, info, app, Action::Shortcuts);
        true
    }

    fn unavailable(&self, command: &Row) -> Option<String> {
        (commands::needs_contact(command.action) && self.selected_index().is_none()).then(|| "azcontacts-bar-needs-contact".to_string())
    }
}
