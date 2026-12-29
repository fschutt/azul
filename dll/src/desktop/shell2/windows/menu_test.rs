//! What the system is told of a menu item beside its label.

use super::*;
use crate::desktop::shell2::windows::dlopen::constants::{MF_CHECKED, MF_DISABLED, MF_GRAYED};

#[test]
fn an_item_is_checked_and_greyed_as_the_app_says() {
    let flags = |state: MenuItemState, icon: Option<MenuItemIcon>| {
        let mut item = StringMenuItem::create("Wrap lines".into());
        item.menu_item_state = state;
        item.icon = icon.into();
        item_flags(&item)
    };
    assert_eq!(flags(MenuItemState::Normal, None), 0);
    assert_eq!(flags(MenuItemState::Normal, Some(MenuItemIcon::Checkbox(false))), 0);
    assert_eq!(flags(MenuItemState::Normal, Some(MenuItemIcon::Checkbox(true))), MF_CHECKED);
    assert_eq!(flags(MenuItemState::Greyed, Some(MenuItemIcon::Checkbox(true))), MF_GRAYED | MF_CHECKED);
    assert_eq!(flags(MenuItemState::Disabled, None), MF_DISABLED);
}
