//! The lists of `insert` as widgets: a desktop opens a menu at the button that was pressed, a phone opens an action sheet over the frame
//! (azul's `ActionSheet`, closed by a tap beside it or Escape). A row of either runs its command through the app like a ribbon button.
//!
//! ```text
//! desktop (a menu at the "+")      phone (the action sheet)
//! +---------------+                +--------------------------+
//! | Table         |                | Insert                   |
//! | Pictures      |                | [#] Table                |
//! | Illustrations >  Rectangle ... | [o] Pictures             |
//! | Text Box      |                | [ ] Rectangle ...        |
//! | Video         |                | ... Text Box, Video      |
//! +---------------+                +--------------------------+
//! ```

use azul::{
    callbacks::{ActionSheetOnEventCallbackType, CallbackInfo, RefAny, Update},
    dom::Dom,
    menu::{Menu, MenuItem, StringMenuItem},
    str::String as AzString,
    widgets::{ActionSheet, ActionSheetEvent, ActionSheetEventKind, ActionSheetItem},
};
use azul_appkit::l10n::{label, t};

use crate::{
    app::{command, AppState},
    commands::{self, on_command},
    insert::{Entry, Label, Node, Overflow},
    l10n::word,
};

/// The words of an entry.
#[must_use]
pub(crate) fn text_of(entry: &Entry) -> String {
    match entry.label {
        Label::Key(key) => t(key),
        Label::Shape(kind) => word("shape", kind.label()),
    }
}

/// A row of a menu that runs the entry's command.
fn run_item(app: &RefAny, entry: Entry) -> MenuItem {
    let text = text_of(&entry);
    MenuItem::String(StringMenuItem::create(AzString::from(text)).with_callback(command(app, entry.command), on_command))
}

/// The menu of a list on a desktop: a group that opens its own list is a submenu.
fn menu(app: &RefAny, list: Overflow) -> Menu {
    Menu::create(
        list.nodes()
            .into_iter()
            .map(|node| match node {
                Node::Run(entry) => run_item(app, entry),
                Node::Sub(group) => MenuItem::String(
                    StringMenuItem::create(label(group.key()))
                        .with_children(group.entries().into_iter().map(|entry| run_item(app, entry)).collect::<Vec<MenuItem>>()),
                ),
            })
            .collect::<Vec<MenuItem>>(),
    )
}

/// Opens `list`: the action sheet on a phone, the menu at the button (or where the pointer is) on a desktop.
pub(crate) fn open(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, list: Overflow) -> Update {
    if s.phone {
        s.insert_sheet = Some(list);
        return Update::RefreshDom;
    }
    let menu = menu(app, list);
    if !info.open_menu_for_hit_node(menu.clone()) {
        info.open_menu(menu);
    }
    Update::DoNothing
}

/// The action sheet over the frame, while a phone has a list open.
#[must_use]
pub(crate) fn sheet(st: &AppState, app: &RefAny, phone: bool) -> Option<Dom> {
    let list = st.insert_sheet.filter(|_| phone)?;
    let mut actions = ActionSheet::create()
        .with_title(t(list.key()), String::new())
        .with_open(true)
        .with_on_event(app.clone(), on_sheet as ActionSheetOnEventCallbackType);
    for (i, entry) in list.entries().into_iter().enumerate() {
        actions = actions.with_item(ActionSheetItem::create(AzString::from(text_of(&entry)), entry.icon, i + 1));
    }
    Some(actions.dom())
}

/// A row chosen runs its command; a tap beside the sheet closes it.
extern "C" fn on_sheet(mut data: RefAny, mut info: CallbackInfo, event: ActionSheetEvent) -> Update {
    let chosen = match data.downcast_mut::<AppState>() {
        Some(mut st) => {
            let list = st.insert_sheet.take();
            match (event.kind, list) {
                (ActionSheetEventKind::ItemChosen, Some(list)) => list.entry_of_tag(event.tag),
                _ => None,
            }
        }
        None => return Update::DoNothing,
    };
    match chosen {
        Some(entry) => commands::run(&mut data, entry.command, &mut info),
        None => Update::RefreshDom,
    }
}

#[cfg(test)]
#[path = "ui_insert_test.rs"]
mod ui_insert_test;
