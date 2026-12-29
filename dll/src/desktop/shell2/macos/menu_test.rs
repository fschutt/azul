//! What AppKit is told of a menu item beside its title.

use super::*;

#[test]
fn an_item_has_the_check_mark_the_app_says() {
    let mark = |icon: Option<MenuItemIcon>| {
        let mut item = StringMenuItem::create("Wrap lines".into());
        item.icon = icon.into();
        check_mark(&item)
    };
    assert_eq!(mark(Some(MenuItemIcon::Checkbox(true))), NSControlStateValueOn);
    assert_eq!(mark(Some(MenuItemIcon::Checkbox(false))), NSControlStateValueOff);
    assert_eq!(mark(None), NSControlStateValueOff);
}
