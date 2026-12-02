//! Cross-platform model for context menus, dropdown menus, and application menus.
//!
//! Uses `usize` placeholders in [`CoreMenuCallback`] to avoid circular crate dependencies;
//! `azul-layout` converts them to concrete function pointers with matching layout.

extern crate alloc;

use alloc::vec::Vec;
use core::hash::Hash;

use azul_css::AzString;

use crate::{
    callbacks::{CoreCallback, CoreCallbackType},
    refany::{RefAny, RefAnyHolder},
    resources::ImageRef,
    window::{
        ContextMenuMouseButton, KeyboardState, OptionVirtualKeyCodeCombo, VirtualKeyCode,
        VirtualKeyCodeCombo,
    },
};

/// Returns `true` if `combo` matches `keyboard`'s held modifiers and `pressed` key.
///
/// Used by platforms that dispatch menu accelerators directly (Windows, X11, Wayland,
/// headless, and macOS context menus; the macOS menu bar uses `AppKit` key equivalents).
///
/// - `combo` must contain modifier keys (`LControl`, `LShift`, `LAlt`, `LWin` or right-hand
///   equivalents) and one non-modifier key matching `pressed`.
/// - `LWin` / `RWin` represent the platform primary shortcut modifier (Cmd on macOS, Ctrl
///   elsewhere, via `KeyboardState::primary_down`); `LControl` always means Control.
/// - Matches are exact: extra held modifiers prevent a match.
#[must_use]
pub fn accelerator_matches(
    combo: &VirtualKeyCodeCombo,
    keyboard: &KeyboardState,
    pressed: VirtualKeyCode,
) -> bool {
    let mut want_ctrl = false;
    let mut want_shift = false;
    let mut want_alt = false;
    let mut want_primary = false;
    let mut main_key: Option<VirtualKeyCode> = None;
    for key in combo.keys.as_ref() {
        match key {
            VirtualKeyCode::LControl | VirtualKeyCode::RControl => want_ctrl = true,
            VirtualKeyCode::LShift | VirtualKeyCode::RShift => want_shift = true,
            VirtualKeyCode::LAlt | VirtualKeyCode::RAlt => want_alt = true,
            VirtualKeyCode::LWin | VirtualKeyCode::RWin => want_primary = true,
            other => {
                if main_key.is_some() {
                    // Two non-modifier keys: not a chord this rule can match.
                    return false;
                }
                main_key = Some(*other);
            }
        }
    }
    if main_key != Some(pressed) {
        return false;
    }
    if want_shift != keyboard.shift_down() || want_alt != keyboard.alt_down() {
        return false;
    }
    // The Mac rule where the Mac's keys arrive; an X11 window on a Mac gets
    // the Linux one (see `window::mac_shortcut_conventions`).
    if crate::window::mac_shortcut_conventions() {
        want_ctrl == keyboard.ctrl_down() && want_primary == keyboard.super_down()
    } else {
        // Ctrl is the primary modifier here; the Super/Windows key never
        // takes part in an application chord.
        (want_ctrl || want_primary) == keyboard.ctrl_down() && !keyboard.super_down()
    }
}

/// Depth-first search of `items` for the first enabled entry whose
/// accelerator matches the chord (see [`accelerator_matches`]).
fn find_accelerated_in<'a>(
    items: &'a [MenuItem],
    keyboard: &KeyboardState,
    pressed: VirtualKeyCode,
) -> Option<&'a StringMenuItem> {
    for item in items {
        let MenuItem::String(s) = item else {
            continue;
        };
        if s.menu_item_state == MenuItemState::Normal {
            if let OptionVirtualKeyCodeCombo::Some(combo) = &s.accelerator {
                if accelerator_matches(combo, keyboard, pressed) {
                    return Some(s);
                }
            }
        }
        if let Some(found) = find_accelerated_in(s.children.as_ref(), keyboard, pressed) {
            return Some(found);
        }
    }
    None
}

/// Menu definition containing items, popup positioning, and trigger mouse button for context menus, dropdowns, or window menu bars.
#[derive(Debug, Default, Clone, PartialEq, PartialOrd, Hash, Eq, Ord)]
#[repr(C)]
pub struct Menu {
    /// Ordered top-level items displayed in this menu.
    pub items: MenuItemVec,
    /// Popup positioning rule relative to the triggering cursor or node.
    pub position: MenuPopupPosition,
    /// Mouse button configured to trigger this menu when attached as a context menu.
    pub context_mouse_btn: ContextMenuMouseButton,
}

impl_option!(
    Menu,
    OptionMenu,
    copy = false,
    [Debug, Clone, PartialEq, PartialOrd, Hash, Eq, Ord]
);

impl Menu {
    /// Returns the first enabled item in this menu whose accelerator matches `keyboard` and
    /// `pressed` (excluding grayed and disabled items).
    #[must_use]
    pub fn find_accelerated_item<'a>(
        &'a self,
        keyboard: &KeyboardState,
        pressed: VirtualKeyCode,
    ) -> Option<&'a StringMenuItem> {
        find_accelerated_in(self.items.as_ref(), keyboard, pressed)
    }

    /// Creates a new menu with the given items.
    ///
    /// Uses default position (`AutoCursor`) and right mouse button for context menus.
    ///
    /// # Arguments
    ///
    /// * `items` - Items parameter (`MenuItemVec`, passed as `MenuItemVec`).
    ///
    /// # Returns
    ///
    /// A newly constructed `Menu` instance ready for configuration or use.
    #[must_use]
    pub const fn create(items: MenuItemVec) -> Self {
        Self {
            items,
            position: MenuPopupPosition::AutoCursor,
            context_mouse_btn: ContextMenuMouseButton::Right,
        }
    }

    /// Builder method to set the popup position.
    #[must_use]
    pub const fn with_position(mut self, position: MenuPopupPosition) -> Self {
        self.position = position;
        self
    }

    /// Computes a 64-bit `HighwayHash` of the full menu, including callback data.
    #[must_use]
    pub fn get_hash(&self) -> u64 {
        use core::hash::Hasher;
        let mut hasher = crate::hash::DefaultHasher::new();
        self.hash(&mut hasher);
        hasher.finish()
    }

    /// Computes a 64-bit hash of the visible menu structure (labels, shortcuts, states, icons,
    /// and tree shape), excluding callback `RefAny` data.
    ///
    /// Shells compare this hash across DOM rebuilds to rebind [`Self::leaf_callbacks`] in place
    /// instead of rebuilding native menus when only callback data changed.
    #[must_use]
    pub fn get_structure_hash(&self) -> u64 {
        use core::hash::Hasher;
        let mut hasher = crate::hash::DefaultHasher::new();
        self.position.hash(&mut hasher);
        self.context_mouse_btn.hash(&mut hasher);
        hash_menu_structure(self.items.as_ref(), &mut hasher);
        hasher.finish()
    }

    /// The callback of every leaf item (an item without children), depth
    /// first: the order the native menus number their items in. `None` for
    /// a leaf without a callback; separators are not leaves.
    #[must_use]
    pub fn leaf_callbacks(&self) -> Vec<Option<&CoreMenuCallback>> {
        let mut leaves = Vec::new();
        collect_leaf_callbacks(self.items.as_ref(), &mut leaves);
        leaves
    }

    /// Binds this menu's leaf callbacks to existing native menu command IDs.
    ///
    /// `ids` must match [`Self::leaf_callbacks`] order, with `None` for leaves that have no
    /// native command ID. Returns `None` if the leaf count differs or a leaf with a callback
    /// lacks a command ID; callers must check [`Self::get_structure_hash`] first.
    #[must_use]
    pub fn rebind_leaf_callbacks<K: Copy>(
        &self,
        ids: &[Option<K>],
    ) -> Option<Vec<(K, CoreMenuCallback)>> {
        let leaves = self.leaf_callbacks();
        if leaves.len() != ids.len() {
            return None;
        }
        let mut bound = Vec::with_capacity(leaves.len());
        for (id, callback) in ids.iter().zip(leaves) {
            match (id, callback) {
                (Some(id), Some(cb)) => bound.push((*id, cb.clone())),
                (None, Some(_)) => return None,
                (_, None) => {}
            }
        }
        Some(bound)
    }
}

/// [`Menu::get_structure_hash`] over `items` and their children.
fn hash_menu_structure<H: core::hash::Hasher>(items: &[MenuItem], state: &mut H) {
    items.len().hash(state);
    for item in items {
        match item {
            MenuItem::String(s) => {
                0_u8.hash(state);
                s.label.hash(state);
                s.accelerator.hash(state);
                s.menu_item_state.hash(state);
                s.icon.hash(state);
                hash_menu_structure(s.children.as_ref(), state);
            }
            MenuItem::Separator => 1_u8.hash(state),
            MenuItem::BreakLine => 2_u8.hash(state),
        }
    }
}

/// [`Menu::leaf_callbacks`] over `items` and their children.
fn collect_leaf_callbacks<'a>(items: &'a [MenuItem], out: &mut Vec<Option<&'a CoreMenuCallback>>) {
    for item in items {
        if let MenuItem::String(s) = item {
            if s.children.as_ref().is_empty() {
                out.push(s.callback.as_option());
            } else {
                collect_leaf_callbacks(s.children.as_ref(), out);
            }
        }
    }
}

/// Placement for popup context menus and dropdowns relative to the cursor or anchor element (ignored for window menu bars).
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Hash, Eq, Ord, Default)]
#[repr(C)]
pub enum MenuPopupPosition {
    /// Position menu below and to the left of the cursor
    BottomLeftOfCursor,
    /// Position menu below and to the right of the cursor
    BottomRightOfCursor,
    /// Position menu above and to the left of the cursor
    TopLeftOfCursor,
    /// Position menu above and to the right of the cursor
    TopRightOfCursor,
    /// Position menu below the rectangle that was clicked
    BottomOfHitRect,
    /// Position menu to the left of the rectangle that was clicked
    LeftOfHitRect,
    /// Position menu above the rectangle that was clicked
    TopOfHitRect,
    /// Position menu to the right of the rectangle that was clicked
    RightOfHitRect,
    /// Automatically calculate position based on available screen space near cursor
    #[default]
    AutoCursor,
    /// Automatically calculate position based on available screen space near clicked rect
    AutoHitRect,
}

/// Interactive state of a menu item: clickable (`Normal`), disabled and greyed out (`Greyed`), or disabled with normal appearance (`Disabled`).
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Hash, Eq, Ord)]
#[repr(C)]
pub enum MenuItemState {
    /// Normal menu item (default)
    Normal,
    /// Menu item is disabled (greyed out) and ignores clicks.
    Greyed,
    /// Menu item is non-clickable while keeping its normal appearance.
    Disabled,
}
#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
/// Represents a single item in a menu. Menu items can be regular text items with labels and callbacks, visual separators, or line breaks for horizontal menu layouts.
#[derive(Debug, Clone, PartialEq, PartialOrd, Hash, Eq, Ord)]
#[repr(C, u8)]
#[allow(clippy::large_enum_variant)] // #[repr(C,u8)] FFI enum: boxing a variant changes the C
                                     // ABI/api.json
pub enum MenuItem {
    /// A regular menu item with a label, optional icon, callback, and sub-items
    String(StringMenuItem),
    /// A visual separator line (only rendered in vertical layouts)
    Separator,
    /// Forces a line break when the menu is laid out horizontally
    BreakLine,
}

impl_option!(
    MenuItem,
    OptionMenuItem,
    copy = false,
    [Debug, Clone, PartialEq, PartialOrd, Hash, Eq, Ord]
);

impl_vec!(
    MenuItem,
    MenuItemVec,
    MenuItemVecDestructor,
    MenuItemVecDestructorType,
    MenuItemVecSlice,
    OptionMenuItem
);
impl_vec_clone!(MenuItem, MenuItemVec, MenuItemVecDestructor);
impl_vec_debug!(MenuItem, MenuItemVec);
impl_vec_partialeq!(MenuItem, MenuItemVec);
impl_vec_partialord!(MenuItem, MenuItemVec);
impl_vec_hash!(MenuItem, MenuItemVec);
impl_vec_eq!(MenuItem, MenuItemVec);
impl_vec_ord!(MenuItem, MenuItemVec);

/// Clickable menu item with a label and optional keyboard accelerator, callback, icon, state, and submenu children.
#[derive(Debug, Clone, PartialEq, PartialOrd, Hash, Eq, Ord)]
#[repr(C)]
pub struct StringMenuItem {
    /// Label of the menu
    /// (ex. "File", "Edit", "View")
    pub label: AzString,
    /// Optional keyboard shortcut accelerator (for example, "Ctrl + X" as `[VirtualKeyCode::Ctrl, VirtualKeyCode::X]`).
    pub accelerator: OptionVirtualKeyCodeCombo,
    /// Optional callback to call
    pub callback: OptionCoreMenuCallback,
    /// State (normal, greyed, disabled)
    pub menu_item_state: MenuItemState,
    /// Optional icon for the menu entry
    pub icon: OptionMenuItemIcon,
    /// Sub-menus of this item (separators and line-breaks can't have sub-menus)
    pub children: MenuItemVec,
}

impl StringMenuItem {
    /// Creates a new menu item with the given label.
    /// All optional fields default to `None` / `Normal`.
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `StringMenuItem` instance ready for configuration or use.
    #[must_use]
    pub const fn create(label: AzString) -> Self {
        Self {
            label,
            accelerator: OptionVirtualKeyCodeCombo::None,
            callback: OptionCoreMenuCallback::None,
            menu_item_state: MenuItemState::Normal,
            icon: OptionMenuItemIcon::None,
            children: MenuItemVec::from_const_slice(&[]),
        }
    }

    /// Sets the child menu items for this item, creating a sub-menu.
    ///
    /// # Arguments
    ///
    /// * `children` - Children parameter (`MenuItemVec`, passed as `MenuItemVec`).
    ///
    /// # Returns
    ///
    /// Updated `StringMenuItem` with `children` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_children(mut self, children: MenuItemVec) -> Self {
        self.children = children;
        self
    }

    /// Add a single sub-menu item (builder).
    ///
    /// # Arguments
    ///
    /// * `child` - Child parameter (`MenuItem`, passed as `MenuItem`).
    ///
    /// # Returns
    ///
    /// Updated `StringMenuItem` with `child` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_child(mut self, child: MenuItem) -> Self {
        let mut children = self.children.into_library_owned_vec();
        children.push(child);
        self.children = children.into();
        self
    }

    /// Attaches a callback function to this menu item.
    ///
    /// # Parameters
    ///
    /// * `data` - User data passed to the callback
    /// * `callback` - Function pointer (as usize) to invoke when item is clicked
    ///
    /// # Note
    ///
    /// This uses `CoreCallbackType` (usize) instead of a real function pointer
    /// to avoid circular dependencies. The conversion happens in azul-layout.
    ///
    /// # Returns
    ///
    /// Updated `StringMenuItem` with `callback` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_callback<I: Into<CoreCallback>>(mut self, data: RefAny, callback: I) -> Self {
        self.callback = Some(CoreMenuCallback {
            refany: data,
            callback: callback.into(),
        })
        .into();
        self
    }
}

/// Optional icon shown next to a menu item, either a checkbox state or a custom image (typically 16x16 px).
#[derive(Debug, Clone, PartialEq, PartialOrd, Hash, Eq, Ord)]
#[repr(C, u8)]
pub enum MenuItemIcon {
    /// Displays a checkbox, with `true` = checked, `false` = unchecked
    Checkbox(bool),
    /// Displays a custom image (typically 16x16 format)
    Image(ImageRef),
}

impl_option!(
    MenuItemIcon,
    OptionMenuItemIcon,
    copy = false,
    [Debug, Clone, PartialEq, PartialOrd, Hash, Eq, Ord]
);

// `CoreMenuCallback` stores `usize` placeholders for callback function pointers to avoid
// circular dependencies; memory layout must match the real callback types in `azul-layout`.

/// Menu callback storing a function pointer as a `usize` placeholder.
///
/// Used in `azul-core` to avoid circular dependencies with `azul-layout`, where the stored address is converted back to the concrete callback function pointer.
#[derive(Debug, Clone, PartialEq, PartialOrd, Hash, Eq, Ord)]
#[repr(C)]
pub struct CoreMenuCallback {
    /// User data passed to the callback when the menu item is clicked
    pub refany: RefAny,
    /// Callback function pointer stored as usize (converted to real fn pointer in azul-layout)
    pub callback: CoreCallback,
}

impl_option!(
    CoreMenuCallback,
    OptionCoreMenuCallback,
    copy = false,
    [Debug, Clone, PartialEq, PartialOrd, Hash, Eq, Ord]
);

impl RefAnyHolder for CoreMenuCallback {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        visit(&mut self.refany);
    }
}

impl RefAnyHolder for StringMenuItem {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        if let OptionCoreMenuCallback::Some(callback) = &mut self.callback {
            callback.for_each_refany(visit);
        }
        for_each_item_refany(&mut self.children, visit);
    }
}

impl RefAnyHolder for MenuItem {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        match self {
            Self::String(item) => item.for_each_refany(visit),
            Self::Separator | Self::BreakLine => {}
        }
    }
}

impl RefAnyHolder for Menu {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        for_each_item_refany(&mut self.items, visit);
    }
}

/// Visits every `RefAny` in `items` via a temporary owned vector so static slices are not
/// mutated in place.
fn for_each_item_refany(items: &mut MenuItemVec, visit: &mut dyn FnMut(&mut RefAny)) {
    if items.as_ref().is_empty() {
        return;
    }
    let mut owned = core::mem::replace(items, MenuItemVec::from_const_slice(&[]))
        .into_library_owned_vec();
    for item in &mut owned {
        item.for_each_refany(visit);
    }
    *items = owned.into();
}

#[cfg(test)]
#[path = "menu_test.rs"]
mod menu_test;
