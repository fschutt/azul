//! The location block of the ribbon's File tab (azul's `LocationBar`): the crumb "Tasks" (and the group of
//! the shown list) over the name of what the main view shows, big and bold - Today, Upcoming, a list, a
//! tag, a search. There is no pen (a list is renamed in its settings), and `...` holds File's old items
//! (`ui_more.rs`: a menu on a desktop, the quick-action sheet on a phone). On a phone, where the To-Do
//! bar has no room beside the list, a (?) after the name holds it - the month and the day's tasks -
//! as one small popover.
//!
//! The Home tab shows the band (azlin-appkit's `HomeBand`), the same rows as in the other apps:
//!
//! - the title of the selected task, or the name of the shown list, big (two lines on a phone, the second ending in an ellipsis);
//! - the bar, which searches the tasks and takes `/commands` (`ui_bar.rs`).
//!
//! There is no small line over the title: the list's own heading says which list and how many tasks it holds.
//!
//! At the side of the rows stand four buttons of one size in a grid of two by two: new task, complete, flag and delete. On a
//! desktop the groups of the Home tab follow the band. On a phone the band is the whole tab.

use azul::{
    callbacks::LocationOnEventCallbackType,
    prelude::*,
    widgets::{LocationBar, LocationCrumb, LocationEvent, LocationEventKind, PreviewDetail},
};
use azul_appkit::{
    command_bar::command_bar,
    edit_line::band_button,
    home_band::{HomeBand, Row, LEAD_PX},
    l10n::{label, t, t_args, Arg},
    pages_view,
    ribbon::RibbonCommand,
};
use chrono::NaiveDateTime;

use crate::{
    chrome::{self, Command},
    ids,
    nav::{self, NavTarget},
    state::{Sheet, Tasks},
    ui_more, with_tasks,
    views::{Smart, View},
};

/// The place of the window: what the crumbs and the big name say.
#[must_use]
pub fn place(s: &Tasks) -> nav::Place {
    let root = t("aztasks-tasks");
    let (group, name) = match &s.view {
        View::Smart(smart) => (String::new(), smart.label()),
        View::List(id) => (
            s.list_index(id).map(|i| s.lists[i].group.clone()).unwrap_or_default(),
            s.list_name(id),
        ),
        View::Tag(tag) => (String::new(), format!("#{tag}")),
        View::Search(query) => (String::new(), t_args("aztasks-search-title", &[("query", Arg::from(query.as_str()))])),
    };
    nav::place_of(&root, &group, &name)
}

/// The location block of the File tab; while File's pages are the body of the window (`window_width` wide) the bar's line stands under
/// it and searches them.
pub fn location(s: &Tasks, app: &RefAny, now: NaiveDateTime, window_width: f32) -> Dom {
    let place = place(s);
    let mut bar = LocationBar::create(place.name.as_str())
        .with_editable(false)
        .with_more(true)
        .with_form(s.form)
        .with_on_event(app.clone(), on_location as LocationOnEventCallbackType);
    for (name, tag) in &place.trail {
        bar = bar.with_parent(LocationCrumb::create(name.as_str(), *tag));
    }
    if s.phone {
        bar = bar.with_detail(
            PreviewDetail::create(label("aztasks-cmd-todo-bar"), chrome::todo_bar(s, app, now)).with_icon("event"),
        );
    }
    let block = bar.dom();
    if !crate::backstage::shown(s) {
        return block;
    }
    // while File's pages are the body, the band's line searches the names of the pages and of their settings
    pages_view::location_with_search(block, command_bar::<Tasks>(app, s, window_width))
}

/// The title of the band, the one big line: the selected task's title, else the name of the place (a list, Today, a search).
#[must_use]
pub fn title_of(place: &nav::Place, selected: Option<&str>) -> String {
    selected.map_or_else(|| place.name.clone(), str::to_string)
}

/// One button of the band: it runs `command`. A `reason` makes it idle and says why. `name` is the key of the command's words.
fn band_command(app: &RefAny, icon: &str, name: &str, command: Command, toggled: Option<bool>, reason: Option<&str>, phone: bool) -> Dom {
    band_button(icon, name, command.click_data(app), Command::on_click(), toggled, reason, phone)
}

/// The band of the Home tab. On a phone it is the whole tab, on a desktop the groups follow it.
#[must_use]
pub fn band(s: &Tasks, app: &RefAny, phone: bool, window_width: f32) -> Dom {
    let place = place(s);
    let title = s.selected_task().map(|task| task.title.as_str());
    let title = title_of(&place, title);
    let picked = s.selected();
    let has_task = !picked.is_empty();
    let all_done = has_task && picked.iter().all(|&i| s.tasks[i].is_done());
    let all_flagged = has_task && picked.iter().all(|&i| s.tasks[i].flagged);
    let idle = (!has_task).then_some("aztasks-select-first");
    let band = HomeBand::create(ids::BAND.as_str(), Row::Hidden, Row::Text(title), command_bar::<Tasks>(app, s, window_width))
        .with_buttons(vec![
            band_command(app, Command::NewTask.icon(), "aztasks-cmd-new-task", Command::NewTask, None, None, phone),
            band_command(app, Command::Complete.icon(), "aztasks-cmd-complete", Command::Complete, Some(all_done), idle, phone),
            band_command(app, Command::Flag.icon(), "aztasks-cmd-flag", Command::Flag, Some(all_flagged), idle, phone),
            band_command(app, Command::Delete.icon(), "aztasks-cmd-delete", Command::Delete, None, idle, phone),
        ])
        .with_phone(phone);
    if phone {
        band.dom()
    } else {
        band.with_width(LEAD_PX).dom()
    }
}

/// The block's reports: a crumb shows the smart list it names, `...` opens File's old items.
extern "C" fn on_location(mut data: RefAny, mut info: CallbackInfo, event: LocationEvent) -> Update {
    match event.kind {
        LocationEventKind::CrumbClicked => with_tasks(&mut data, &mut info, |_info, _app, s| {
            if let Some(NavTarget::Smart(i)) = nav::target_of(event.tag) {
                if let Some(&smart) = Smart::ALL.get(i) {
                    s.show(View::Smart(smart));
                }
            }
        }),
        // File's old items, as the File tab opened them
        LocationEventKind::MoreClicked => with_tasks(&mut data, &mut info, |info, app, s| {
            if s.phone {
                s.sheet = Some(Sheet::File);
            } else {
                ui_more::open_menu(info, app, s);
            }
        }),
        // no pen: nothing is edited here
        _ => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ui_location_test.rs"]
mod ui_location_test;
