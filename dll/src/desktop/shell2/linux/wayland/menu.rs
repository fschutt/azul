//! Wayland menu helpers backing `xdg_popup` windows.
//!
//! Uses the same window-drawn menu model (`desktop::menu::show_menu` and `MenuWindowData`) as
//! other backends without global screen coordinates, relying on the Wayland positioner and
//! providing matching popup size rounding and initial size estimates.

use azul_core::{
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    menu::Menu,
};
use azul_css::system::SystemStyle;
use azul_layout::window_state::WindowCreateOptions;

/// Rounds logical menu dimensions up to integer pixels so the `xdg_positioner`, SHM buffer, and
/// `wp_viewport` destination agree on the exact same size (minimum 1x1).
#[must_use]
pub fn popup_size_px(size: LogicalSize) -> LogicalSize {
    LogicalSize::new(size.width.max(1.0).ceil(), size.height.max(1.0).ceil())
}

/// The create options of a menu opened at `position` for `anchor` (both in the
/// logical px of the surface it opens on), whose items run in the window with
/// the `picks` mailbox.
#[must_use]
pub fn menu_options(
    picks: crate::desktop::menu::MenuPicks,
    menu: &Menu,
    system_style: &alloc::sync::Arc<SystemStyle>,
    position: LogicalPosition,
    anchor: Option<LogicalRect>,
) -> WindowCreateOptions {
    // Share the common window-drawn menu model; `open_menu_popup` positions from its placement rule.
    crate::desktop::menu::show_menu(
        menu.clone(),
        system_style.clone(),
        None,
        anchor,
        Some(position),
        None,
        picks,
    )
}

/// Estimates initial popup surface dimensions from `system_style` using `menu_renderer::MenuMetrics`
/// so the surface matches the menu stylesheet.
#[must_use]
pub fn calculate_menu_size(menu: &Menu, system_style: &SystemStyle) -> LogicalSize {
    crate::desktop::menu_renderer::MenuMetrics::from_system_style(system_style)
        .estimate_menu_size(menu)
}

#[cfg(test)]
mod tests {
    use azul_core::menu::{MenuItem, StringMenuItem};
    use azul_css::system::defaults;

    use super::*;

    enum Entry {
        Item,
        Separator,
    }

    /// The rule a Wayland menu opened at `position` for `anchor` is placed by.
    fn placement(
        menu: &Menu,
        position: LogicalPosition,
        anchor: Option<LogicalRect>,
    ) -> azul_layout::placement::FloatingPlacement {
        let opts = menu_options(
            crate::desktop::menu::MenuPicks::default(),
            menu,
            &alloc::sync::Arc::new(defaults::kde_breeze_light()),
            position,
            anchor,
        );
        crate::desktop::menu::menu_placement_of(&opts).expect("a menu window")
    }

    fn menu_of(entries: &[Entry]) -> Menu {
        Menu {
            items: entries
                .iter()
                .map(|e| match e {
                    Entry::Item => {
                        MenuItem::String(StringMenuItem::create("Item".to_string().into()))
                    }
                    Entry::Separator => MenuItem::Separator,
                })
                .collect::<Vec<_>>()
                .into(),
            position: azul_core::menu::MenuPopupPosition::AutoCursor,
            context_mouse_btn: azul_core::window::ContextMenuMouseButton::Left,
        }
    }

    /// A real trigger rect (a menu bar item, a dropdown's control) opens the
    /// menu below it with the left edges lined up; the zero-sized cursor point
    /// of a context menu opens it at the pointer.
    #[test]
    fn a_trigger_rect_opens_below_and_a_cursor_point_opens_at_the_pointer() {
        use azul_layout::placement::AxisEnd;

        let menu = menu_of(&[Entry::Item]);
        let swatch = LogicalRect::new(LogicalPosition::new(50.0, 396.0), LogicalSize::new(14.0, 14.0));
        let below = placement(&menu, swatch.origin, Some(swatch));
        assert_eq!(below.anchor, swatch);
        assert_eq!((below.x.anchor, below.x.grow), (AxisEnd::Start, AxisEnd::End));
        assert_eq!((below.y.anchor, below.y.grow), (AxisEnd::End, AxisEnd::End));

        let cursor = LogicalRect::new(LogicalPosition::new(50.0, 396.0), LogicalSize::zero());
        for anchor in [Some(cursor), None] {
            let at = placement(&menu, cursor.origin, anchor);
            assert_eq!(at.anchor, cursor, "at the pointer");
            assert_eq!((at.x.anchor, at.x.grow), (AxisEnd::End, AxisEnd::End));
            assert_eq!((at.y.anchor, at.y.grow), (AxisEnd::End, AxisEnd::End));
            assert!(at.x.flip && at.y.flip, "a context menu flips at the screen edge");
        }
    }

    /// A menu that asks to open beside its item - a submenu - does on Wayland
    /// too. Placed by "a rect means below it", every Wayland submenu opened
    /// under its item, covering the items after it.
    #[test]
    fn a_submenu_opens_beside_its_item() {
        use azul_layout::placement::AxisEnd;

        let mut submenu = menu_of(&[Entry::Item]);
        submenu.position = azul_core::menu::MenuPopupPosition::RightOfHitRect;
        let item = LogicalRect::new(LogicalPosition::new(0.0, 94.0), LogicalSize::new(160.0, 22.0));
        let beside = placement(&submenu, item.origin, Some(item));
        assert_eq!(
            (beside.x.anchor, beside.x.grow),
            (AxisEnd::End, AxisEnd::End),
            "right of its item"
        );
        assert_eq!(
            (beside.y.anchor, beside.y.grow),
            (AxisEnd::Start, AxisEnd::End),
            "its top on the item's top"
        );
    }

    /// Menus opened inside a popup (`opens_on_its_opener`) anchor in that popup's local coordinates.
    #[test]
    fn a_menu_opened_in_a_popup_is_anchored_at_its_item_on_that_popup() {
        let item = LogicalRect::new(LogicalPosition::new(0.0, 40.0), LogicalSize::new(160.0, 22.0));
        let menu = menu_of(&[Entry::Item]);
        assert_eq!(placement(&menu, item.origin, Some(item)).anchor, item);
    }

    /// Wayland menus carry the shared `MenuWindowData` model so submenu lookup and anchoring work identically.
    #[test]
    fn a_wayland_menu_carries_the_menu_model_its_submenus_open_from() {
        let item = LogicalRect::new(LogicalPosition::new(0.0, 94.0), LogicalSize::new(160.0, 22.0));
        let opts = menu_options(
            crate::desktop::menu::MenuPicks::default(),
            &menu_of(&[Entry::Item]),
            &alloc::sync::Arc::new(defaults::kde_breeze_light()),
            item.origin,
            Some(item),
        );
        let placement = crate::desktop::menu::menu_placement_of(&opts)
            .expect("the menu window carries the one menu model");
        assert_eq!(placement.anchor, item, "anchored at the item it was opened for");
    }

    /// The size the positioner is told and the buffer that is attached must
    /// agree: 258.4 logical is 259 for both, never 258 for one and 259 for
    /// the other.
    #[test]
    fn the_positioner_and_the_buffer_round_the_popup_size_the_same_way() {
        let px = popup_size_px(LogicalSize::new(258.4, 288.0));
        assert_eq!((px.width as i32, px.height as i32), (259, 288));
        assert_eq!(px.width, px.width.ceil(), "already integral");
        let tiny = popup_size_px(LogicalSize::new(0.0, 0.2));
        assert_eq!((tiny.width, tiny.height), (1.0, 1.0), "never a zero-sized popup");
    }

    #[test]
    fn test_calculate_menu_size() {
        let menu = Menu {
            items: vec![
                MenuItem::String(StringMenuItem::create("Item 1".to_string().into())),
                MenuItem::String(StringMenuItem::create("Item 2".to_string().into())),
                MenuItem::String(StringMenuItem::create("Item 3".to_string().into())),
            ]
            .into(),
            position: azul_core::menu::MenuPopupPosition::AutoCursor,
            context_mouse_btn: azul_core::window::ContextMenuMouseButton::Left,
        };

        // KDE Breeze: menuFont "Noto Sans,10" (10 pt -> 13.33px), control padding 4px (menus use
        // half), border 1px: item height = max(1.2em, 1.4em)=19 + 4 = 23px; frame = 2 + 4 = 6px.
        let size = calculate_menu_size(&menu, &defaults::kde_breeze_light());

        assert_eq!(
            size.height,
            3.0 * 23.0 + 6.0,
            "three items in the desktop's own menu font and padding"
        );
    }

    /// Menu height follows `SystemStyle` font, padding, and border metrics, and excludes separators
    /// from item count.
    #[test]
    fn a_menu_is_as_tall_as_the_desktop_says() {
        let menu = menu_of(&[Entry::Item, Entry::Item, Entry::Separator, Entry::Item]);
        let size = calculate_menu_size(&menu, &defaults::kde_breeze_light());

        // 3 items * 23 + separator (1px rule + 2*2 margin = 5) + 6 frame.
        assert_eq!(size.height, 80.0, "3 items + 1 separator at Breeze's 10pt");
        // Estimate sets the stylesheet minimum width (12em at 13.33px); layout determines final width.
        assert_eq!(size.width, 160.0, "the menu's declared minimum width");
    }

    /// The same menu on a desktop with a bigger menu font is a bigger menu.
    /// A size that ignores `system_style` cannot be.
    #[test]
    fn the_menu_estimate_follows_the_desktops_font() {
        let menu = menu_of(&[Entry::Item, Entry::Item, Entry::Separator, Entry::Item]);
        let mut big = defaults::kde_breeze_light();
        big.fonts.menu_font_size = azul_css::corety::OptionF32::Some(12.0);
        let size = calculate_menu_size(&menu, &big);

        // 12pt -> 16px: line box 19, gutter 22, item 26. 3*26 + 5 + 6.
        assert_eq!(size.height, 89.0);
        assert_eq!(size.width, 192.0, "12em at 16px");
        assert_ne!(
            size,
            calculate_menu_size(&menu, &defaults::kde_breeze_light()),
            "the desktop's font size must reach the menu's size"
        );
    }
}
