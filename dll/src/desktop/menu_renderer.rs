//! Renders `Menu` trees into styled DOM subtrees using `SystemStyle` metrics and colors
//! (items, separators, checkbox/image icons, shortcuts, hover states, submenus, and callbacks).

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole, AccessibilityState, AccessibilityStateVec},
    callbacks::{CoreCallback, CoreCallbackData, CoreCallbackDataVec, Update},
    dom::{Dom, DomVec, EventFilter, HoverEventFilter, IdOrClass, IdOrClassVec},
    menu::{Menu, MenuItem, MenuItemIcon, MenuItemState, OptionMenuItemIcon, StringMenuItem},
    refany::RefAny,
};
use azul_css::{css::Css, props::basic::pixel::DEFAULT_FONT_SIZE, system::SystemStyle, AzString};
use azul_layout::callbacks::CallbackInfo;

use crate::{
    desktop::{
        menu::{MenuPicks, MenuWindowData},
        shell2::common::debug_server::LogCategory,
    },
    log_debug,
};

/// Data structure for menu item click callbacks
#[derive(Debug, Clone)]
struct MenuItemCallbackData {
    menu_item: StringMenuItem,
    item_index: usize,
    /// The mailbox of the window that opened the menu: the item runs there.
    picks: MenuPicks,
}

/// Data structure for submenu hover callbacks
#[derive(Debug, Clone)]
struct SubmenuCallbackData {
    menu_item: StringMenuItem,
    menu_window_data: RefAny,
    item_index: usize,
}

/// Handles menu item clicks by forwarding the pick to the opener window's [`MenuPicks`]
/// (`PlatformWindow::run_menu_picks`) rather than executing in the transient menu window,
/// then closes the menu.
extern "C" fn menu_item_click_callback(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let callback_data = match data.downcast_ref::<MenuItemCallbackData>() {
        Some(d) => d,
        None => {
            log_debug!(
                LogCategory::General,
                "[menu_item_click_callback] Failed to downcast MenuItemCallbackData"
            );
            return Update::DoNothing;
        }
    };

    if let Some(menu_callback) = callback_data.menu_item.callback.as_option() {
        callback_data.picks.post(menu_callback.clone());
        log_debug!(
            LogCategory::General,
            "[menu_item_click_callback] Picked menu item '{}' (index {}): it runs in the window \
             that opened the menu",
            callback_data.menu_item.label.as_str(),
            callback_data.item_index
        );
    }

    // Close the menu window
    let mut state = info.get_current_window_state().clone();
    state.flags.close_requested = true;
    info.modify_window_state(state);

    Update::DoNothing
}

/// Callback invoked when hovering over a menu item with children
///
/// This spawns a submenu window positioned to the right of the menu item
extern "C" fn submenu_hover_callback(mut data: RefAny, mut info: CallbackInfo) -> Update {
    use alloc::sync::Arc;

    use azul_core::{geom::LogicalPosition, menu::MenuPopupPosition, window::WindowPosition};

    let submenu_data = match data.downcast_ref::<SubmenuCallbackData>() {
        Some(d) => d,
        None => {
            log_debug!(
                LogCategory::General,
                "[submenu_hover_callback] Failed to downcast SubmenuCallbackData"
            );
            return Update::DoNothing;
        }
    };

    // Get the menu item's rectangle (for positioning the submenu)
    let item_rect = match info.get_hit_node_rect() {
        Some(rect) => rect,
        None => {
            log_debug!(
                LogCategory::General,
                "[submenu_hover_callback] Could not get hit node rect"
            );
            return Update::DoNothing;
        }
    };

    // Clone menu_window_data before downcasting to avoid borrow conflicts
    let mut menu_window_data_clone = submenu_data.menu_window_data.clone();

    // Get parent menu window data
    let parent_menu_data = match menu_window_data_clone.downcast_ref::<MenuWindowData>() {
        Some(d) => d,
        None => {
            log_debug!(
                LogCategory::General,
                "[submenu_hover_callback] Failed to downcast parent MenuWindowData"
            );
            return Update::DoNothing;
        }
    };

    // Open each submenu once: `MouseOver` can re-fire on relayout or pointer-grab
    // re-entry, so guard against spawning duplicate submenu windows for the same item.
    // Shared per menu so hovering a different item still opens its submenu.
    {
        let Ok(mut open) = parent_menu_data.open_submenu.lock() else {
            return Update::DoNothing;
        };
        if !crate::desktop::menu::should_open_submenu(*open, submenu_data.item_index) {
            return Update::DoNothing;
        }
        *open = Some(submenu_data.item_index);
    }

    // Get system style from CallbackInfo (safe Arc clone)
    let system_style = info.get_system_style();

    // Map submenu position using the opener window's screen origin and DPI scale;
    // on Wayland (without global screen coordinates), the compositor places it relative to the surface.
    let opener = parent_menu_data.opener.map(|chain_opener| {
        let scale = chain_opener.scale;
        match info.get_current_window_state().position {
            WindowPosition::Initialized(pos) => azul_layout::placement::WindowToScreen::new(
                azul_layout::placement::ScreenPoint::of_window_position(pos),
                scale,
            ),
            #[allow(clippy::cast_precision_loss)] // screen units
            WindowPosition::RelativeToParentWindow(offset) => {
                let origin = chain_opener.content_origin;
                azul_layout::placement::WindowToScreen::new(
                    azul_layout::placement::ScreenPoint::new(
                        origin.x + offset.x as f32,
                        origin.y + offset.y as f32,
                    ),
                    scale,
                )
            }
            WindowPosition::Uninitialized => chain_opener,
        }
    });

    // Create submenu using the menu item's children
    let submenu = Menu {
        items: submenu_data.menu_item.children.clone(),
        position: MenuPopupPosition::RightOfHitRect, // Position to the right
        context_mouse_btn: parent_menu_data.menu.context_mouse_btn,
    };

    // Identify this menu window as the submenu's parent via its raw handle in the
    // window registry so X11 resolves offsets against the parent menu instead of the monitor.
    let parent_id = crate::desktop::menu::registry_window_id(&info.get_current_window_handle());
    let parent_id = (parent_id != 0).then_some(parent_id);
    let submenu_options = crate::desktop::menu::show_menu(
        submenu,
        system_style,
        opener,
        Some(item_rect),
        None, // No cursor position for submenu
        parent_id,
        // A pick in the submenu runs where this menu's picks run: in the window that
        // opened the chain.
        parent_menu_data.picks.clone(),
    );

    // Create the submenu window (TODO: track returned ID in parent_menu_data.child_menu_ids).
    info.create_window(submenu_options);

    log_debug!(
        LogCategory::General,
        "[submenu_hover_callback] Spawned submenu for item '{}' (index {})",
        submenu_data.menu_item.label.as_str(),
        submenu_data.item_index
    );

    Update::DoNothing
}

/// Creates a menu `Dom` with deferred component CSS (`.add_component_css()`) for
/// `LayoutCallbackType` callbacks, routing picked items to the opener's [`MenuPicks`].
pub fn create_menu_dom_with_css(
    menu: &Menu,
    system_style: &SystemStyle,
    menu_window_data: RefAny,
    picks: &MenuPicks,
) -> Dom {
    let mut dom = create_menu_dom(menu, &menu_window_data, picks);
    let css = system_style.create_menu_stylesheet();
    dom.add_component_css(css);
    dom
}

/// Builds the unstyled menu `Dom` tree with callbacks attached, forwarding picks to `picks`.
fn create_menu_dom(menu: &Menu, menu_window_data: &RefAny, picks: &MenuPicks) -> Dom {
    // Container for all menu items
    let mut container =
        Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(vec![IdOrClass::Class(
                "menu-container".into(),
            )]))
            .with_accessibility_info(AccessibilityInfo {
                role: AccessibilityRole::MenuPopup,
                ..Default::default()
            });

    // Anchored menus (e.g., dropdowns and menu bar items) get an inline `min-width` floor
    // clamped above the stylesheet minimum via `menu_anchor_min_width`, preventing narrow
    // menu bar triggers (~45px) from overriding the 160px menu stylesheet floor.
    let (anchor_width, style_min_width) = {
        let mut d = menu_window_data.clone();
        d.downcast_ref::<MenuWindowData>().map_or((None, None), |d| {
            (
                d.trigger_rect.map(|r| r.size.width).filter(|w| *w > 0.0),
                Some(MenuMetrics::from_system_style(&d.system_style).min_width),
            )
        })
    };
    if let Some(width) = anchor_width.map(|w| menu_anchor_min_width(Some(w), style_min_width.unwrap_or(w)))
    {
        use azul_css::{
            dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
            props::{
                basic::pixel::PixelValue,
                layout::LayoutMinWidth,
                property::{CssProperty, LayoutMinWidthValue},
            },
        };
        container = container.with_css_props(CssPropertyWithConditionsVec::from_vec(vec![
            CssPropertyWithConditions::simple(CssProperty::MinWidth(LayoutMinWidthValue::Exact(
                LayoutMinWidth {
                    inner: PixelValue::px(width),
                },
            ))),
        ]));
    }

    // One decision for the whole menu, so the labels line up (or the gutter
    // is gone) across every item of it - see `menu_reserves_icon_column`.
    let icon_column = menu_reserves_icon_column(menu);

    // Render each menu item with its index for identification
    for (idx, item) in menu.items.as_slice().iter().enumerate() {
        let item_dom = create_menu_item_dom(item, idx, menu_window_data, picks, icon_column);
        container = container.with_child(item_dom);
    }

    container
}

/// Creates a `Dom` node for a single `MenuItem`, attaching click/hover callbacks.
fn create_menu_item_dom(
    item: &MenuItem,
    idx: usize,
    menu_window_data: &RefAny,
    picks: &MenuPicks,
    icon_column: bool,
) -> Dom {
    match item {
        MenuItem::String(string_item) => {
            create_string_menu_item_dom(string_item, idx, menu_window_data, picks, icon_column)
        }
        MenuItem::Separator => create_separator_dom(),
        MenuItem::BreakLine => {
            // Break lines are only used in horizontal menus (menu bars)
            // For popup menus, we ignore them
            Dom::create_div().with_ids_and_classes(IdOrClassVec::from_vec(vec![IdOrClass::Class(
                "menu-breakline".into(),
            )]))
        }
    }
}

/// Creates DOM for a string menu item (label, optional icon, optional shortcut, optional submenu arrow).
///
/// Layout: `<div class="menu-item [menu-item-disabled|menu-item-greyed]" id="menu-item-{idx}">`
/// containing `.menu-item-icon`, `.menu-item-label`, `.menu-item-shortcut`, and `.menu-item-arrow`.
/// `MouseDown` enqueues the callback on the opener window; `MouseOver` opens submenus.
fn create_string_menu_item_dom(
    item: &StringMenuItem,
    idx: usize,
    menu_window_data: &RefAny,
    picks: &MenuPicks,
    icon_column: bool,
) -> Dom {
    let mut classes = vec![IdOrClass::Class("menu-item".into())];

    let is_disabled = item.menu_item_state == MenuItemState::Disabled
        || item.menu_item_state == MenuItemState::Greyed;
    let has_children = !item.children.as_slice().is_empty();

    // Add state classes
    match item.menu_item_state {
        MenuItemState::Normal => {}
        MenuItemState::Greyed => {
            classes.push(IdOrClass::Class("menu-item-greyed".into()));
        }
        MenuItemState::Disabled => {
            classes.push(IdOrClass::Class("menu-item-disabled".into()));
        }
    }

    // Add submenu class if has children
    if has_children {
        classes.push(IdOrClass::Class("menu-item-has-submenu".into()));
    }

    // The chosen item (a ticked checkbox: a drop-down's current choice)
    // carries it on the ROW, so a theme can wash the whole row, not only the
    // tick's gutter.
    if matches!(item.icon.as_option(), Some(MenuItemIcon::Checkbox(true))) {
        classes.push(IdOrClass::Class("menu-item-checked".into()));
    }

    // Add unique ID for this menu item
    classes.push(IdOrClass::Id(format!("menu-item-{}", idx).into()));

    // Create container with classes
    let mut item_dom = Dom::create_div().with_ids_and_classes(IdOrClassVec::from_vec(classes));

    // Reserve the icon column across all items only if at least one item in this menu has an icon.
    if icon_column {
        let icon_dom = create_icon_dom(&item.icon);
        item_dom = item_dom.with_child(icon_dom);
    }

    // Wrap label text in a div so it lays out as a flex item with a non-zero used_size.
    let label_dom = Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_vec(vec![IdOrClass::Class(
            "menu-item-label".into(),
        )]))
        .with_child(Dom::create_p_with_text(item.label.clone()));
    item_dom = item_dom.with_child(label_dom);

    // Keyboard shortcut (if present)
    if let Some(combo) = item.accelerator.as_option() {
        let shortcut_text = format_accelerator(combo);
        let shortcut_dom = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(vec![IdOrClass::Class(
                "menu-item-shortcut".into(),
            )]))
            .with_child(Dom::create_p_with_text(shortcut_text));
        item_dom = item_dom.with_child(shortcut_dom);
    }

    // Submenu indicator using an icon fallback chain (`system:arrow-right` then `chevron_right`)
    // so themed desktop arrows are preferred without leaving an empty div when absent.
    if has_children {
        // Fallback chain: desktop pack icon first, bundled Material glyph second.
        let indicator = Dom::create_icon("system:arrow-right,chevron_right")
            .with_ids_and_classes(IdOrClassVec::from_vec(vec![IdOrClass::Class(
                "menu-item-arrow-glyph".into(),
            )]));
        let arrow_dom = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(vec![IdOrClass::Class(
                "menu-item-arrow".into(),
            )]))
            .with_child(indicator);
        item_dom = item_dom.with_child(arrow_dom);
    }

    item_dom = item_dom.with_accessibility_info(menu_item_accessibility(
        item,
        is_disabled,
        has_children,
    ));

    // Attach callbacks if not disabled
    if !is_disabled {
        let mut callbacks = Vec::new();

        // Click callback: the item's action, for the window that opened the menu
        if item.callback.as_option().is_some() {
            let callback_data = MenuItemCallbackData {
                menu_item: item.clone(),
                item_index: idx,
                picks: picks.clone(),
            };

            callbacks.push(CoreCallbackData {
                event: EventFilter::Hover(HoverEventFilter::MouseDown),
                callback: CoreCallback {
                    cb: menu_item_click_callback as *const () as usize,
                    ctx: azul_core::refany::OptionRefAny::None,
                },
                refany: RefAny::new(callback_data),
            });
        }

        // Hover callback: Show submenu if has children
        if has_children {
            let submenu_data = SubmenuCallbackData {
                menu_item: item.clone(),
                menu_window_data: menu_window_data.clone(),
                item_index: idx,
            };

            callbacks.push(CoreCallbackData {
                event: EventFilter::Hover(HoverEventFilter::MouseOver),
                callback: CoreCallback {
                    cb: submenu_hover_callback as *const () as usize,
                    ctx: azul_core::refany::OptionRefAny::None,
                },
                refany: RefAny::new(submenu_data),
            });
        }

        if !callbacks.is_empty() {
            item_dom = item_dom.with_callbacks(CoreCallbackDataVec::from_vec(callbacks));
        }
    }

    item_dom
}

/// What a screen reader is told about a menu row: a menu item named by its label that is
/// unavailable when the app greyed or disabled it, checked or not when it carries a
/// checkbox, closed when it opens a submenu, and the shortcut that runs it.
fn menu_item_accessibility(
    item: &StringMenuItem,
    is_disabled: bool,
    has_children: bool,
) -> AccessibilityInfo {
    let mut states = Vec::new();
    if is_disabled {
        states.push(AccessibilityState::Unavailable);
    }
    match item.icon.as_option() {
        Some(MenuItemIcon::Checkbox(true)) => states.push(AccessibilityState::CheckedTrue),
        Some(MenuItemIcon::Checkbox(false)) => states.push(AccessibilityState::CheckedFalse),
        _ => {}
    }
    if has_children {
        states.push(AccessibilityState::Collapsed);
    }
    AccessibilityInfo {
        role: AccessibilityRole::MenuItem,
        accessibility_name: Some(item.label.clone()).into(),
        states: AccessibilityStateVec::from_vec(states),
        accelerator: item.accelerator.clone(),
        ..Default::default()
    }
}

/// Create icon DOM element
fn create_icon_dom(icon: &OptionMenuItemIcon) -> Dom {
    let mut icon_dom =
        Dom::create_div().with_ids_and_classes(IdOrClassVec::from_vec(vec![IdOrClass::Class(
            "menu-item-icon".into(),
        )]));

    if let Some(icon_value) = icon.as_option() {
        match icon_value {
            MenuItemIcon::Checkbox(checked) => {
                // Keep icon classes on the container div rather than the child glyph node.
                icon_dom = icon_dom.with_ids_and_classes(IdOrClassVec::from_vec(vec![
                    IdOrClass::Class("menu-item-icon".into()),
                    IdOrClass::Class("menu-item-checkbox".into()),
                    IdOrClass::Class(
                        if *checked {
                            "menu-item-checkbox-checked"
                        } else {
                            "menu-item-checkbox-unchecked"
                        }
                        .into(),
                    ),
                ]));
                // Add checkmark if checked
                if *checked {
                    // Prefer the desktop checkmark icon, falling back to the Material glyph.
                    icon_dom = icon_dom.with_child(
                        Dom::create_icon("system:checkmark,check").with_ids_and_classes(
                            IdOrClassVec::from_vec(vec![IdOrClass::Class(
                                "menu-item-checkbox-glyph".into(),
                            )]),
                        ),
                    );
                }
            }
            MenuItemIcon::Image(image_ref) => {
                // Render custom icon images directly via `Dom::create_image`.
                icon_dom = Dom::create_image(image_ref.clone()).with_ids_and_classes(
                    IdOrClassVec::from_vec(vec![
                        IdOrClass::Class("menu-item-icon".into()),
                        IdOrClass::Class("menu-item-image-icon".into()),
                    ]),
                );
            }
        }
    }

    icon_dom
}

/// Create separator DOM element
fn create_separator_dom() -> Dom {
    Dom::create_div().with_ids_and_classes(IdOrClassVec::from_vec(vec![IdOrClass::Class(
        "menu-separator".into(),
    )]))
}

/// Format keyboard accelerator for display
///
/// Converts VirtualKeyCodeCombo to human-readable string like "Ctrl+C"
fn format_accelerator(combo: &azul_core::window::VirtualKeyCodeCombo) -> AzString {
    combo.to_display_string()
}

/// Layout and styling metrics derived once from [`SystemStyle`] so popup sizing
/// and menu CSS remain consistent.
///
/// - `font_family` / `font_size_px`: from the platform menu font (converted from points).
/// - `border_width` / `corner_radius`: from `SystemMetrics` (using presets on KDE where
///   Breeze does not publish config keys).
/// - `pad_h` / `pad_v`: control padding with vertical padding halved for compact menu rows.
/// - `icon_size` / `min_width`: scaled from the menu font (`min_width` in ems).
/// - Drop shadows are omitted on client popups because Wayland/KWin clips content outside
///   the surface bounds without `xdg_surface_set_window_geometry`.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuMetrics {
    /// Desktop menu font size converted to CSS pixels (reported in points on Linux/Windows).
    pub font_size_px: f32,
    /// The desktop's menu font family.
    pub font_family: String,
    /// Padding left and right of an item's contents.
    pub pad_h: f32,
    /// Padding above and below an item's contents.
    pub pad_v: f32,
    /// Pre-layout estimate of an item's content box (max of nominal line box and icon gutter;
    /// `measure_popup_content` later supplies the actual shaped size).
    pub row_height: f32,
    /// One item's border box: `row_height` plus its vertical padding.
    pub item_height: f32,
    /// A separator's border box: the rule plus its margins.
    pub separator_height: f32,
    /// Padding the frame adds above the first and below the last item.
    pub frame_pad_v: f32,
    /// The frame's own line.
    pub border_width: f32,
    pub corner_radius: f32,
    /// The checkmark / icon gutter.
    pub icon_size: f32,
    /// Box size for the submenu `<icon>` element (replaced element, so it must be sized
    /// directly rather than relying on the wrapping div or natural icon-pack dimensions).
    pub arrow_size: f32,
    /// The width the stylesheet promises and the popup is measured at.
    pub min_width: f32,
}

impl MenuMetrics {
    /// A nominal line box, as a multiple of the font size. The real one comes
    /// from the shaped font; this only has to be close enough to create the
    /// popup surface with.
    const NOMINAL_LINE_HEIGHT: f32 = 1.2;
    /// Checkmark gutter scaled to the font size (avoids oversized boxes on small text or
    /// cramped ones on large text).
    const ICON_COLUMN_EMS: f32 = 1.4;
    /// The menu's minimum width, in ems of its own font.
    const MIN_WIDTH_EMS: f32 = 12.0;
    /// The submenu indicator, as a multiple of the font size: a chevron in
    /// running text is about one em tall, and that is what a submenu arrow
    /// reads as next to its label.
    const ARROW_EMS: f32 = 1.0;

    #[must_use]
    pub fn from_system_style(style: &SystemStyle) -> Self {
        // Convert typographic points (1/72 in) to CSS pixels (1/96 in, factor 4/3) on
        // Linux and Windows; Cocoa points on macOS already equal logical pixels.
        let px_per_pt = if matches!(style.platform, azul_css::system::Platform::MacOs) {
            1.0
        } else {
            azul_css::props::basic::pixel::PT_TO_PX
        };
        // Prefer the desktop's dedicated menu font (KDE/GNOME expose it separately),
        // falling back to the generic UI font when unset.
        let font_size_px = style
            .fonts
            .menu_font_size
            .as_option()
            .or(style.fonts.ui_font_size.as_option())
            .map(|pt| pt * px_per_pt)
            .unwrap_or(14.0);
        let font_family = style
            .fonts
            .menu_font
            .as_option()
            .or(style.fonts.ui_font.as_option())
            .map(|f| f.as_str().to_string())
            .unwrap_or_else(|| "sans-serif".to_string());

        // Derive padding from platform control metrics (halved vertically to match tighter menu rows).
        let pad_h = style
            .metrics
            .button_padding_horizontal
            .map(|p| p.to_pixels_internal(1.0, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE))
            .unwrap_or(8.0);
        let pad_v = style
            .metrics
            .button_padding_vertical
            .map(|p| p.to_pixels_internal(1.0, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE))
            .unwrap_or(8.0)
            * 0.5;
        let border_width = style
            .metrics
            .border_width
            .map(|p| p.to_pixels_internal(1.0, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE))
            .unwrap_or(1.0);
        let corner_radius = style
            .metrics
            .corner_radius
            .map(|p| p.to_pixels_internal(1.0, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE))
            .unwrap_or(4.0);

        let icon_size = (font_size_px * Self::ICON_COLUMN_EMS)
            .round()
            .clamp(14.0, 24.0);
        let line_box = (font_size_px * Self::NOMINAL_LINE_HEIGHT).round();
        // The icon div is always emitted, so it is a flex sibling of the label
        // and the row is as tall as the taller of the two.
        let row_height = line_box.max(icon_size);
        // Enforce touch targets on mobile (48 dp Android, 44 pt iOS) on item content boxes
        // while keeping separator and frame padding unchanged.
        let touch_item = match style.platform {
            azul_css::system::Platform::Android => 48.0,
            azul_css::system::Platform::Ios => 44.0,
            _ => 0.0,
        };
        let row_height = row_height.max(touch_item - 2.0 * pad_v);

        Self {
            font_size_px,
            font_family,
            pad_h,
            pad_v,
            row_height,
            item_height: row_height + 2.0 * pad_v,
            separator_height: border_width + 2.0 * pad_v,
            frame_pad_v: pad_v,
            border_width,
            corner_radius,
            icon_size,
            arrow_size: (font_size_px * Self::ARROW_EMS).round(),
            min_width: (font_size_px * Self::MIN_WIDTH_EMS).round(),
        }
    }

    /// Initial popup surface size before DOM measurement: sets width to the stylesheet
    /// minimum so `get_content_size` can expand (but never unnecessarily pad) to fit content.
    #[must_use]
    pub fn estimate_menu_size(&self, menu: &Menu) -> azul_core::geom::LogicalSize {
        let content: f32 = menu
            .items
            .as_slice()
            .iter()
            .map(|item| match item {
                MenuItem::Separator => self.separator_height,
                _ => self.item_height,
            })
            .sum();
        azul_core::geom::LogicalSize::new(
            self.min_width,
            2.0 * self.border_width + 2.0 * self.frame_pad_v + content,
        )
    }
}

/// Menu styling overrides for the `flora` theme (`flora.css` tokens inside `@theme(flora)`).
/// `@theme(flora)` rules outrank the base system rules and remain inactive in other themes,
/// recoloring dynamically with flora theme updates.
const FLORA_MENU_CSS: &str = "
@theme(flora) {
  .menu-container { background: #FBFAF6; border-color: #B4B1A9; border-radius: 3px; box-shadow: 0 5px 14px rgba(48, 45, 38, 0.17); }
  .menu-item { color: #262521; font-family: 'EB Garamond', Georgia, serif; font-size: 14px; }
  .menu-item:hover { background: #E0E4EE; color: #1E3260; }
  .menu-item-checked { background: #E0E4EE; color: #1E3260; font-weight: 600; }
  .menu-item-disabled, .menu-item-greyed { color: #A3A099; }
  .menu-item-disabled:hover, .menu-item-greyed:hover { background: transparent; color: #A3A099; }
  .menu-item-shortcut { color: #827F76; opacity: 1; font-size: 12.5px; }
  .menu-separator { background: #E0DDD7; }
  @media (prefers-color-scheme: dark) {
    .menu-container { background: #1D1D1D; border-color: #4A4A4A; box-shadow: 0 5px 14px rgba(0, 0, 0, 0.5); }
    .menu-item { color: #E7E7E7; }
    .menu-item:hover { background: #2F4A85; color: #F4F2EA; }
    .menu-item-checked { background: #2F4A85; color: #F4F2EA; }
    .menu-item-disabled, .menu-item-greyed { color: #666666; }
    .menu-item-disabled:hover, .menu-item-greyed:hover { background: transparent; color: #666666; }
    .menu-item-shortcut { color: #8C8C8C; }
    .menu-separator { background: #2E2E2E; }
  }
}
";

/// Extension trait to add menu stylesheet creation to SystemStyle
///
/// Generates a `Css` containing CSS classes for the menu system:
/// `.menu-container`, `.menu-item`, `.menu-item-icon`, `.menu-item-label`,
/// `.menu-item-shortcut`, `.menu-item-arrow`, `.menu-separator`,
/// `.menu-item-disabled`, `.menu-item-greyed`, and hover states.
pub trait SystemStyleMenuExt {
    /// Create a Css subtree for menu rendering based on system colors, fonts,
    /// and metrics. Rules carry `rule_priority::SYSTEM`.
    fn create_menu_stylesheet(&self) -> Css;
}

impl SystemStyleMenuExt for SystemStyle {
    fn create_menu_stylesheet(&self) -> Css {
        use azul_css::{parser2::new_from_str, props::basic::ColorU};

        let mut css = String::new();

        // Get colors from system style
        let bg_color = self
            .colors
            .window_background
            .as_option()
            .copied()
            .unwrap_or(ColorU::new_rgb(240, 240, 240));
        let text_color = self
            .colors
            .text
            .as_option()
            .copied()
            .unwrap_or(ColorU::new_rgb(0, 0, 0));
        let hover_color = self
            .colors
            .selection_background
            .as_option()
            .copied()
            .unwrap_or(ColorU::new_rgb(0, 120, 215));
        let hover_text_color = self
            .colors
            .selection_text
            .as_option()
            .copied()
            .unwrap_or(ColorU::new_rgb(255, 255, 255));
        let disabled_color = self
            .colors
            .disabled_text
            .as_option()
            .copied()
            .unwrap_or(ColorU::new_rgb(128, 128, 128)); // Fallback for disabled
        // Use the system line/separator color (`Colors:Window/BackgroundAlternate` on KDE)
        // rather than `colors.background` (content surface) so separators remain subtle rules.
        let separator_color = self
            .colors
            .separator
            .as_option()
            .copied()
            .unwrap_or(ColorU::new_rgb(200, 200, 200)); // Fallback for separator

        // One derivation of every menu number, shared with the size the
        // popup surface is created at (`MenuMetrics::estimate_menu_size`).
        let m = MenuMetrics::from_system_style(self);
        let font_size = m.font_size_px;
        let font_family = m.font_family.clone();
        let corner_radius = m.corner_radius;
        let pad_h = m.pad_h;
        let pad_v = m.pad_v;
        let icon_size = m.icon_size;

        // Menu container
        css.push_str(&format!(
            ".menu-container {{\nbackground: rgb({}, {}, {});\nborder: {}px solid rgb({}, {}, \
             {});\nborder-radius: {}px;\nbox-shadow: 0 2px 8px rgba(0, 0, 0, 0.15);\npadding: \
             {}px 0;\nmin-width: {}px;\n}}\n",
            bg_color.r,
            bg_color.g,
            bg_color.b,
            m.border_width,
            separator_color.r,
            separator_color.g,
            separator_color.b,
            corner_radius,
            m.frame_pad_v,
            m.min_width
        ));

        // Menu item
        css.push_str(&format!(
            ".menu-item {{\ndisplay: flex;\nflex-direction: row;\nalign-items: center;\npadding: \
             {}px {}px;\nmin-height: {}px;\ncolor: rgb({}, {}, {});\nfont-family: \
             {};\nfont-size: {}px;\ncursor: pointer;\nuser-select: none;\n}}\n",
            pad_v,
            pad_h,
            m.row_height,
            text_color.r,
            text_color.g,
            text_color.b,
            font_family,
            font_size
        ));

        // Menu item hover state
        css.push_str(&format!(
            ".menu-item:hover {{\nbackground: rgb({}, {}, {});\ncolor: rgb({}, {}, {});\n}}\n",
            hover_color.r,
            hover_color.g,
            hover_color.b,
            hover_text_color.r,
            hover_text_color.g,
            hover_text_color.b
        ));

        // Disabled menu item
        css.push_str(&format!(
            ".menu-item-disabled, .menu-item-greyed {{\ncolor: rgb({}, {}, {});\ncursor: \
             default;\n}}\n",
            disabled_color.r, disabled_color.g, disabled_color.b
        ));

        // No hover for disabled items
        css.push_str(
            ".menu-item-disabled:hover, .menu-item-greyed:hover {\nbackground: \
             transparent;\ncolor: inherit;\n}\n",
        );

        // Menu item icon
        css.push_str(&format!(
            ".menu-item-icon {{\nwidth: {}px;\nheight: {}px;\nmargin-right: {}px;\ntext-align: \
             center;\nflex-shrink: 0;\n}}\n",
            icon_size,
            icon_size,
            pad_h / 2.0
        ));

        // Reset `<p>` margins from the UA stylesheet (`core/src/ua_css.rs`, `margin: 1em 0`)
        // on P-wrapped menu labels so item rows do not double in height.
        // Negative control: removing this rule expands a 2-item menu by ~2em.
        css.push_str(
            ".menu-item p, .menu-item-label p, .menu-item-shortcut p, .menu-item-arrow p, \
             .menu-item-icon p {\nmargin-top: 0px;\nmargin-bottom: 0px;\n}\n",
        );

        // Checkbox styling
        css.push_str(".menu-item-checkbox-checked {\nfont-weight: bold;\n}\n");

        // Menu item label
        css.push_str(".menu-item-label {\nflex-grow: 1;\nwhite-space: nowrap;\n}\n");

        // Menu item shortcut
        css.push_str(&format!(
            ".menu-item-shortcut {{\nmargin-left: {}px;\nopacity: 0.6;\nfont-size: \
             {}px;\nwhite-space: nowrap;\n}}\n",
            pad_h * 2.0,
            font_size * 0.9
        ));

        // Size the `<icon>` glyph box directly (`<icon>` is a replaced element, so rules
        // on the wrapping div do not control its intrinsic dimensions).
        css.push_str(&format!(
            ".menu-item-arrow {{\nmargin-left: {}px;\nopacity: 0.6;\nflex-shrink:              0;\nwidth: {}px;\nheight: {}px;\n}}\n",
            pad_h / 2.0,
            m.arrow_size,
            m.arrow_size
        ));
        css.push_str(&format!(
            ".menu-item-arrow-glyph {{\nwidth: {}px;\nheight: {}px;\nfont-size: {}px;\n}}\n",
            m.arrow_size, m.arrow_size, m.arrow_size
        ));
        // Same for the checkmark: it is an `<icon>` inside the gutter box.
        css.push_str(&format!(
            ".menu-item-checkbox-glyph {{\nwidth: {}px;\nheight: {}px;\nfont-size: {}px;\n}}\n",
            icon_size, icon_size, icon_size
        ));

        // Separator
        css.push_str(&format!(
            ".menu-separator {{\nheight: {}px;\nbackground: rgb({}, {}, {});\nmargin: {}px \
             {}px;\n}}\n",
            m.border_width, separator_color.r, separator_color.g, separator_color.b, pad_v, pad_h
        ));

        css.push_str(FLORA_MENU_CSS);

        // Parse CSS and extract first stylesheet
        let (mut parsed_css, errors) = new_from_str(&css);
        if !errors.is_empty() {
            log_debug!(
                LogCategory::General,
                "[create_menu_stylesheet] CSS parse errors: {:?}",
                errors
            );
        }
        // Tag every rule as system-level so author CSS overrides win.
        for rule in parsed_css.rules.as_mut() {
            rule.priority = azul_css::css::rule_priority::SYSTEM;
        }
        parsed_css
    }
}

#[cfg(test)]
mod menu_icon_tests {
    use azul_core::{
        dom::NodeType,
        resources::{ImageRef, RawImageFormat},
    };

    use super::*;

    /// Verifies `MenuItemIcon::Image` renders as a real image node rather than an empty icon div.
    #[test]
    fn image_icon_renders_as_an_image_node() {
        let img = ImageRef::null_image(16, 16, RawImageFormat::BGRA8, Vec::new());
        let dom = create_icon_dom(&OptionMenuItemIcon::Some(MenuItemIcon::Image(img)));
        assert!(
            matches!(dom.root.node_type, NodeType::Image(_)),
            "Image icon must render as an Image node, got {:?}",
            dom.root.node_type
        );
    }

    /// Guards that checkbox icons do not emit image nodes.
    #[test]
    fn checkbox_icon_is_not_an_image_node() {
        let dom = create_icon_dom(&OptionMenuItemIcon::Some(MenuItemIcon::Checkbox(true)));
        assert!(!matches!(dom.root.node_type, NodeType::Image(_)));
    }
}

/// Tests that the menu stylesheet follows detected desktop metrics/colors and resets UA label margins.
#[cfg(test)]
mod menu_stylesheet_tests {
    use azul_css::{
        corety::{OptionF32, OptionString},
        props::basic::pixel::{OptionPixelValue, PixelValue},
        system::defaults,
    };

    use super::*;

    fn css_text(style: &SystemStyle) -> String {
        // The rules are parsed back out of the generated text, so assert on
        // the text: it is what `create_menu_stylesheet` actually emits.
        let mut out = String::new();
        for rule in style.create_menu_stylesheet().rules.as_ref() {
            out.push_str(&format!("{:?}", rule));
        }
        out
    }

    /// P-wrapped menu labels inherit `margin: 1em 0` from the UA stylesheet; verifies the
    /// `.menu-item p` reset prevents extra vertical spacing.
    /// Negative control: removing `.menu-item p` fails this test.
    #[test]
    fn the_menu_resets_the_ua_margins_on_its_label_wrappers() {
        let css = css_text(&defaults::kde_breeze_dark());
        assert!(
            css.contains("MarginTop") && css.contains("MarginBottom"),
            "the menu stylesheet must zero the <p> margins its labels inherit from the UA \
             stylesheet, or every item is ~2em too tall"
        );
    }

    /// Uses the desktop's dedicated menu font instead of the generic UI font when set.
    #[test]
    fn the_menu_font_wins_over_the_ui_font() {
        let mut style = defaults::kde_breeze_dark();
        style.fonts.ui_font = OptionString::Some("UiFace".into());
        style.fonts.ui_font_size = OptionF32::Some(11.0);
        style.fonts.menu_font = OptionString::Some("MenuFace".into());
        style.fonts.menu_font_size = OptionF32::Some(9.0);

        let css = css_text(&style);
        assert!(
            css.contains("MenuFace"),
            "the detected menu font must reach the menu stylesheet"
        );
        assert!(
            !css.contains("UiFace"),
            "the UI font must not override the menu font when both are set"
        );
    }

    /// The value of every font-size declaration in the menu stylesheet, as
    /// printed ("16px").
    fn font_sizes(css: &str) -> Vec<String> {
        const KEY: &str = "StyleFontSize { inner: ";
        css.match_indices(KEY)
            .filter_map(|(i, _)| {
                let rest = &css[i + KEY.len()..];
                rest.find(' ').map(|end| rest[..end].to_string())
            })
            .collect()
    }

    /// Converts point-based desktop menu font sizes to CSS pixels (4/3x on Linux/Windows,
    /// 1x for Cocoa points on macOS).
    #[test]
    fn the_menu_font_size_is_the_desktops_point_size_in_css_pixels() {
        let mut kde = defaults::kde_breeze_light();
        kde.fonts.menu_font_size = OptionF32::Some(12.0);
        let sizes = font_sizes(&css_text(&kde));
        assert!(
            sizes.iter().any(|s| s == "16px"),
            "12pt must be laid out at 16px on Linux, got {sizes:?}"
        );
        assert!(
            !sizes.iter().any(|s| s == "12px"),
            "the point size must not be used as a pixel size, got {sizes:?}"
        );

        let mut mac = defaults::macos_modern_light();
        mac.fonts.menu_font_size = OptionF32::Some(13.0);
        let sizes = font_sizes(&css_text(&mac));
        assert!(
            sizes.iter().any(|s| s == "13px"),
            "a macOS point is a logical pixel: 13pt stays 13px, got {sizes:?}"
        );
    }

    /// Falls back to the detected UI font (not `sans-serif`) when no dedicated menu font is set.
    #[test]
    fn an_undetected_menu_font_falls_back_to_the_ui_font() {
        let mut style = defaults::kde_breeze_dark();
        style.fonts.ui_font = OptionString::Some("UiFace".into());
        style.fonts.menu_font = OptionString::None;
        style.fonts.menu_font_size = OptionF32::None;

        let css = css_text(&style);
        assert!(
            css.contains("UiFace"),
            "an unset menu font must fall back to the UI font, not to sans-serif"
        );
    }

    /// Menu border uses the system separator/line color and width rather than a fixed light-gray border.
    #[test]
    fn the_menu_frame_is_the_systems_own_colour() {
        use azul_css::props::basic::{ColorU, OptionColorU};

        let mut style = defaults::kde_breeze_dark();
        style.colors.separator = OptionColorU::Some(ColorU::new_rgb(11, 22, 33));
        let css = css_text(&style);

        assert!(
            css.contains("r: 11, g: 22, b: 33"),
            "the detected separator colour must draw the menu's frame"
        );
        assert!(
            !css.contains("r: 180, g: 180, b: 180"),
            "the menu frame must not be a hardcoded grey"
        );
    }

    /// ...and at the desktop's own width.
    #[test]
    fn the_menu_frame_follows_the_detected_border_width() {
        let mut thin = defaults::kde_breeze_dark();
        thin.metrics.border_width = OptionPixelValue::Some(PixelValue::px(1.0));
        let mut thick = defaults::kde_breeze_dark();
        thick.metrics.border_width = OptionPixelValue::Some(PixelValue::px(3.0));

        assert_ne!(
            css_text(&thin),
            css_text(&thick),
            "the detected border width must reach the menu frame"
        );
    }

    /// Menu separators use the system separator color rather than the content background color.
    #[test]
    fn the_separator_is_the_systems_separator_colour_not_its_content_background() {
        use azul_css::props::basic::{ColorU, OptionColorU};

        let mut style = defaults::kde_breeze_dark();
        style.colors.background = OptionColorU::Some(ColorU::new_rgb(44, 55, 66));
        style.colors.separator = OptionColorU::Some(ColorU::new_rgb(11, 22, 33));
        let css = css_text(&style);

        assert!(
            !css.contains("r: 44, g: 55, b: 66"),
            "the separator must not be drawn in the content background"
        );
    }

    /// Item padding follows the platform's control padding, so a Breeze menu
    /// is as tight as Breeze. A hardcoded number cannot be both.
    #[test]
    fn item_padding_follows_the_detected_control_padding() {
        let mut tight = defaults::kde_breeze_dark();
        tight.metrics.button_padding_horizontal = OptionPixelValue::Some(PixelValue::px(4.0));
        let mut roomy = defaults::kde_breeze_dark();
        roomy.metrics.button_padding_horizontal = OptionPixelValue::Some(PixelValue::px(20.0));

        assert_ne!(
            css_text(&tight),
            css_text(&roomy),
            "the detected control padding must change the menu's padding"
        );
    }
}

/// Computes the inline minimum width for an anchored menu by taking `max` over the
/// anchor width and `stylesheet_min_width` so inline styles (`rule_priority::INLINE` 30
/// vs `SYSTEM` 10) widen narrow triggers (e.g., ~45px menu bar items) up to the 160px floor.
#[must_use]
pub fn menu_anchor_min_width(anchor_width: Option<f32>, stylesheet_min_width: f32) -> f32 {
    anchor_width.map_or(stylesheet_min_width, |w| w.max(stylesheet_min_width))
}

/// Returns `true` if any top-level item in `menu` has an icon or checkmark so all items
/// reserve the aligned gutter (menus without icons omit the gutter; submenus decide separately).
#[must_use]
pub fn menu_reserves_icon_column(menu: &Menu) -> bool {
    menu.items.as_slice().iter().any(|item| match item {
        MenuItem::String(s) => s.icon.as_option().is_some(),
        _ => false,
    })
}

/// Pure unit tests for menu item metrics: anchored minimum width, icon gutter,
/// and submenu indicator sizing.
#[cfg(test)]
mod menu_metrics_tests {
    use alloc::sync::Arc;

    use azul_core::{
        geom::{LogicalPosition, LogicalRect, LogicalSize},
        menu::{MenuItemVec, MenuPopupPosition},
        window::ContextMenuMouseButton,
    };
    use azul_css::system::defaults;

    use super::*;
    use crate::desktop::menu::MenuWindowData;

    fn menu_of(items: Vec<MenuItem>) -> Menu {
        Menu {
            items: MenuItemVec::from_vec(items),
            position: MenuPopupPosition::AutoCursor,
            context_mouse_btn: ContextMenuMouseButton::Right,
        }
    }

    fn plain(label: &str) -> MenuItem {
        MenuItem::String(StringMenuItem::create(label.to_string().into()))
    }

    fn with_checkbox(label: &str, checked: bool) -> MenuItem {
        let mut it = StringMenuItem::create(label.to_string().into());
        it.icon = Some(MenuItemIcon::Checkbox(checked)).into();
        MenuItem::String(it)
    }

    fn window_data() -> RefAny {
        RefAny::new(MenuWindowData {
            menu: menu_of(vec![]),
            system_style: Arc::new(defaults::kde_breeze_light()),
            opener: Some(azul_layout::placement::WindowToScreen::new(
                azul_layout::placement::ScreenPoint::new(0.0, 0.0),
                1.0,
            )),
            trigger_rect: None,
            cursor_position: None,
            parent_menu_id: None,
            menu_window_id: None,
            child_menu_ids: Arc::new(std::sync::Mutex::new(Vec::new())),
            open_submenu: Arc::new(std::sync::Mutex::new(None)),
            picks: MenuPicks::default(),
        })
    }

    fn css_text(style: &SystemStyle) -> String {
        let mut out = String::new();
        for rule in style.create_menu_stylesheet().rules.as_ref() {
            out.push_str(&format!("{:?}", rule));
        }
        out
    }

    /// Anchors widen a menu without narrowing it below the stylesheet floor (a ~45px
    /// menu bar item still opens at the 160px minimum).
    #[test]
    fn the_anchor_is_a_floor_on_top_of_the_stylesheets_floor_not_a_replacement() {
        assert_eq!(
            menu_anchor_min_width(Some(45.0), 160.0),
            160.0,
            "a 45px menu bar item must not shrink its dropdown below the menu's declared minimum"
        );
        assert_eq!(
            menu_anchor_min_width(Some(300.0), 160.0),
            300.0,
            "a wide control still widens its menu"
        );
        assert_eq!(
            menu_anchor_min_width(None, 160.0),
            160.0,
            "no anchor: the stylesheet's floor stands"
        );
    }

    /// A popup menu is a menu of menu items: each row is named by its label and says
    /// whether it is unavailable, checked, a submenu or has a shortcut.
    #[test]
    fn every_row_of_a_menu_tells_a_screen_reader_what_it_is() {
        use azul_core::window::{VirtualKeyCode, VirtualKeyCodeCombo, VirtualKeyCodeVec};

        let mut save = StringMenuItem::create("Save".to_string().into());
        save.accelerator = Some(VirtualKeyCodeCombo {
            keys: VirtualKeyCodeVec::from_vec(vec![VirtualKeyCode::LControl, VirtualKeyCode::S]),
        })
        .into();
        let mut greyed = StringMenuItem::create("Undo".to_string().into());
        greyed.menu_item_state = MenuItemState::Greyed;
        let mut more = StringMenuItem::create("More".to_string().into());
        more.children = MenuItemVec::from_vec(vec![plain("Inner")]);
        let dom = create_menu_dom(
            &menu_of(vec![
                MenuItem::String(save),
                MenuItem::String(greyed),
                with_checkbox("Bold", true),
                with_checkbox("Italic", false),
                MenuItem::String(more),
            ]),
            &window_data(),
            &MenuPicks::default(),
        );
        let root = dom.root.get_accessibility_info().expect("the menu is declared");
        assert_eq!(root.role, AccessibilityRole::MenuPopup);
        let rows: Vec<&AccessibilityInfo> = dom
            .children
            .as_ref()
            .iter()
            .map(|c| c.root.get_accessibility_info().expect("a row is declared"))
            .collect();
        for row in &rows {
            assert_eq!(row.role, AccessibilityRole::MenuItem);
        }
        let names: Vec<&str> = rows
            .iter()
            .map(|r| r.accessibility_name.as_ref().map_or("", |n| n.as_str()))
            .collect();
        assert_eq!(names, ["Save", "Undo", "Bold", "Italic", "More"]);
        assert_eq!(
            rows[0].accelerator.as_ref().map(|c| c.to_display_string().as_str().to_string()),
            Some("Ctrl+S".to_string())
        );
        assert_eq!(rows[1].states.as_ref(), &[AccessibilityState::Unavailable]);
        assert_eq!(rows[2].states.as_ref(), &[AccessibilityState::CheckedTrue]);
        assert_eq!(rows[3].states.as_ref(), &[AccessibilityState::CheckedFalse]);
        assert_eq!(rows[4].states.as_ref(), &[AccessibilityState::Collapsed]);
    }

    /// Omits the checkmark/icon gutter when no item in the menu has an icon, avoiding
    /// a dead left column (matches GTK and Qt).
    #[test]
    fn a_menu_with_no_icons_reserves_no_icon_column() {
        let dom = create_menu_dom(
            &menu_of(vec![plain("Cut"), plain("Copy")]),
            &window_data(),
            &MenuPicks::default(),
        );
        let item = &dom.children.as_ref()[0];
        assert_eq!(
            item.children.as_ref().len(),
            1,
            "a plain item in an icon-less menu is just its label; the empty icon box must not be \
             laid out"
        );
    }

    /// Gives every item in the menu the gutter when at least one item has an icon or checkmark
    /// so labels stay aligned.
    #[test]
    fn one_icon_in_a_menu_gives_every_item_in_it_the_gutter() {
        let dom = create_menu_dom(
            &menu_of(vec![with_checkbox("Bold", true), plain("Italic")]),
            &window_data(),
            &MenuPicks::default(),
        );
        for (idx, item) in dom.children.as_ref().iter().enumerate() {
            assert_eq!(
                item.children.as_ref().len(),
                2,
                "item {idx} must carry the icon box so the labels align"
            );
        }
    }

    /// Sizes the `<icon>` submenu indicator inside `.menu-item-arrow` from the menu font
    /// rather than letting icon-pack intrinsic dimensions override it.
    #[test]
    fn the_submenu_indicator_is_sized_from_the_menus_font() {
        let css = css_text(&defaults::kde_breeze_light());
        assert!(
            css.contains("menu-item-arrow-glyph"),
            "the indicator GLYPH needs a box of its own; a rule on the wrapping div does not \
             reach a replaced icon node"
        );

        let mut big = defaults::kde_breeze_light();
        big.fonts.menu_font_size = azul_css::corety::OptionF32::Some(24.0);
        assert_ne!(
            css_text(&big),
            css,
            "a bigger menu font makes a bigger indicator"
        );
    }
}
