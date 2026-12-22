//! What File held before the location took its place: New list, Import, Export, the settings, the
//! keyboard shortcuts, About and Close. They are behind the more button (`more_horiz`) beside the name
//! in the location - the widget's `LocationBar::with_more`, which reports `MoreClicked` - as a menu under
//! the button on a desktop and as the quick-action sheet on a phone (`ui_sheet.rs`). The rows are data
//! (`nav::MORE`), so both are made of one list; a row that cannot run now is greyed ([`why_not`]).

use azul::{
    menu::{Menu, MenuItem, MenuItemState, MenuPopupPosition, StringMenuItem},
    prelude::*,
};
use azul_appkit::ribbon::RibbonCommand;

use crate::{
    chrome::{on_command, Command},
    nav::{self, MoreAction, MoreRow},
    state::Tasks,
    views::View,
};

/// The command a row of the menu runs.
#[must_use]
pub fn command_of(action: MoreAction) -> Command {
    match action {
        MoreAction::NewList => Command::NewList,
        MoreAction::Import => Command::Import,
        MoreAction::ImportOther => Command::ImportOther,
        MoreAction::Export => Command::Export,
        MoreAction::Settings => Command::Settings,
        MoreAction::Shortcuts => Command::Shortcuts,
        MoreAction::About => Command::About,
        MoreAction::Close => Command::Close,
    }
}

/// Why `action` cannot run now (a key of the resources), or `None` where it can: the export needs
/// tasks in the shown list.
#[must_use]
pub fn why_not(s: &Tasks, action: MoreAction) -> Option<&'static str> {
    // the export is the shown list's tasks, outside a list every task
    let nothing = match &s.view {
        View::List(id) => !s.tasks.iter().any(|t| t.list == *id),
        _ => s.tasks.is_empty(),
    };
    (nav::needs_tasks(action) && nothing).then_some("aztasks-nothing-to-export")
}

/// A menu entry running `command`; `disabled` greys it.
#[must_use]
pub fn menu_item(app: &RefAny, command: Command, disabled: bool) -> MenuItem {
    let mut item = StringMenuItem::create(command.label()).with_callback(command.click_data(app), on_command);
    if disabled {
        item.menu_item_state = MenuItemState::Greyed;
    }
    MenuItem::String(item)
}

/// The menu under the more button of a desktop's location.
#[must_use]
pub fn menu_items(s: &Tasks, app: &RefAny) -> Vec<MenuItem> {
    nav::MORE
        .iter()
        .map(|row| match row {
            MoreRow::Item { action, .. } => menu_item(app, command_of(*action), why_not(s, *action).is_some()),
            MoreRow::Separator => MenuItem::Separator,
        })
        .collect()
}

/// Opens `items` as a drop-down under the button that asked for it; where the pointer is when there
/// is no button.
pub fn open_menu_below(info: &mut CallbackInfo, items: Vec<MenuItem>) {
    let menu = Menu::create(items).with_popup_position(MenuPopupPosition::BottomOfHitRect);
    if !info.open_menu_for_hit_node(menu.clone()) {
        info.open_menu(menu);
    }
}

/// The more button was clicked on a desktop: the menu opens under it.
pub fn open_menu(info: &mut CallbackInfo, app: &RefAny, s: &Tasks) {
    open_menu_below(info, menu_items(s, app));
}

#[cfg(test)]
#[path = "ui_more_test.rs"]
mod ui_more_test;
