//! The location block of the ribbon's File tab (azul's `LocationBar`): the crumb "Tasks" (and the group of
//! the shown list) over the name of what the main view shows, big and bold - Today, Upcoming, a list, a
//! tag, a search. There is no pen (a list is renamed in its settings), and `...` holds File's old items
//! (`ui_more.rs`: a menu on a desktop, the quick-action sheet on a phone). On a phone, where the To-Do
//! bar has no room beside the list, a (?) after the name holds it - the month and the day's tasks -
//! as one small popover.

use azul::{
    callbacks::LocationOnEventCallbackType,
    prelude::*,
    widgets::{LocationBar, LocationCrumb, LocationEvent, LocationEventKind, PreviewDetail},
};
use azul_appkit::l10n::{label, t, t_args, Arg};
use chrono::NaiveDateTime;

use crate::{
    chrome,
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

/// The location block of the File tab.
pub fn location(s: &Tasks, app: &RefAny, now: NaiveDateTime) -> Dom {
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
    bar.dom()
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
