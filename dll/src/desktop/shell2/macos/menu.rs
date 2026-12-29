//! macOS menu integration for shell2
//!
//! Provides NSMenu creation and updates with hash-based diff to avoid
//! unnecessary menu recreation.

use std::{cell::RefCell, collections::HashMap, sync::Mutex};

use azul_core::menu::{Menu, MenuItem, MenuItemIcon, StringMenuItem};
use objc2::{define_class, msg_send_id, rc::Retained, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSControlStateValue, NSControlStateValueOff, NSControlStateValueOn, NSMenu, NSMenuItem};
use objc2_foundation::{NSObject, NSString};

use super::super::common::debug_server::LogCategory;
use crate::{log_debug, log_error, log_info, log_trace, log_warn};

/// Global queue for pending menu actions
/// When a menu item is clicked, its tag is pushed here and can be retrieved by the event loop
static PENDING_MENU_ACTIONS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// Process-global menu tag allocator so distinct windows never assign duplicate tags into the
/// shared `PENDING_MENU_ACTIONS` queue (paired with per-window selective draining).
static NEXT_MENU_TAG: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(1);

/// Allocate `count` globally-unique consecutive tags, returning the first.
/// Also used by the tray for its status item button (`tray/macos.rs`).
pub(crate) fn alloc_menu_tags(count: isize) -> isize {
    NEXT_MENU_TAG.fetch_add(count.max(1), std::sync::atomic::Ordering::Relaxed)
}

/// Empty ivars type required by `define_class!` for `AzulMenuTarget`.
///
/// Kept `pub` because `define_class!` names it in the generated class signature (avoiding E0446).
#[allow(unreachable_pub)]
pub struct AzulMenuTargetIvars {
    _private: u8,
}

/// Objective-C class that receives menu item clicks
///
/// This class acts as the target for all NSMenuItem actions. When a menu item
/// is clicked, the menuItemAction: method is invoked, which adds the tag to
/// a global queue that the MacOSWindow event loop polls.
define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AzulMenuTarget"]
    #[ivars = AzulMenuTargetIvars]
    pub struct AzulMenuTarget;

    impl AzulMenuTarget {
        /// Menu item action handler
        ///
        /// This method is called when any menu item with this object as its target
        /// is clicked. It extracts the tag from the sender and adds it to the
        /// global pending actions queue.
        #[unsafe(method(menuItemAction:))]
        fn menu_item_action(&self, sender: Option<&NSMenuItem>) {
            if let Some(menu_item) = sender {
                let tag = menu_item.tag();

                log_debug!(LogCategory::Input, "[AzulMenuTarget] Menu item clicked with tag: {}", tag);

                // Push tag to global queue
                match PENDING_MENU_ACTIONS.lock() {
                    Ok(mut queue) => queue.push(tag),
                    Err(e) => log_warn!(LogCategory::Input, "[AzulMenuTarget] Menu action mutex poisoned: {}", e),
                }

                // Post an app-defined NSEvent to wake the event loop: `menuItemAction:` runs
                // as the menu tracking loop unwinds after consuming the click, so without a
                // wake manual event loops wait until the next unrelated event to drain the tag.
                // Safe under `NSApplication.run()` too (unknown event types are discarded).
                if let Some(mtm) = MainThreadMarker::new() {
                    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
                    use objc2_foundation::NSPoint;
                    let wake = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
                        NSEventType::ApplicationDefined,
                        NSPoint::new(0.0, 0.0),
                        NSEventModifierFlags::empty(),
                        0.0,
                        0,
                        None,
                        0,
                        0,
                        0,
                    );
                    if let Some(wake) = wake {
                        NSApplication::sharedApplication(mtm).postEvent_atStart(&wake, false);
                    }
                }
            }
        }
    }
);

impl AzulMenuTarget {
    /// Create a new AzulMenuTarget instance
    pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>();
        let this = this.set_ivars(AzulMenuTargetIvars { _private: 0 });
        unsafe { msg_send_id![super(this), init] }
    }

    /// Get the shared singleton instance
    ///
    /// All menu items use the same target instance to reduce memory overhead
    /// and simplify the notification dispatch system.
    pub(crate) fn shared_instance(mtm: MainThreadMarker) -> Retained<Self> {
        thread_local! {
            static SHARED: RefCell<Option<Retained<AzulMenuTarget>>> = const { RefCell::new(None) };
        }

        SHARED.with(|shared| {
            let mut shared = shared.borrow_mut();
            if shared.is_none() {
                *shared = Some(Self::new(mtm));
            }
            shared.as_ref().unwrap().clone()
        })
    }
}

/// Get all pending menu actions and clear the queue
///
/// This should be called from the event loop to process menu callbacks
pub(crate) fn take_pending_menu_actions() -> Vec<isize> {
    PENDING_MENU_ACTIONS
        .lock()
        .map(|mut queue| std::mem::take(&mut *queue))
        .unwrap_or_default()
}

/// Drains pending actions whose tags match `owns`, leaving other windows' tags queued.
/// Queue is capped so closed windows cannot leak tags indefinitely.
pub(crate) fn take_pending_menu_actions_matching(owns: impl Fn(isize) -> bool) -> Vec<isize> {
    PENDING_MENU_ACTIONS
        .lock()
        .map(|mut queue| {
            let mut mine = Vec::new();
            queue.retain(|t| {
                if owns(*t) {
                    mine.push(*t);
                    false
                } else {
                    true
                }
            });
            if queue.len() > 256 {
                queue.clear(); // orphaned tags (owner window closed)
            }
            mine
        })
        .unwrap_or_default()
}

/// Menu state tracking for diff-based updates
pub(crate) struct MenuState {
    /// Current menu hash
    current_hash: u64,
    /// The NSMenu instance
    ns_menu: Option<Retained<NSMenu>>,
    /// Command ID to callback mapping (tag -> CoreMenuCallback)
    command_map: HashMap<isize, azul_core::menu::CoreMenuCallback>,
    /// Monotonically increasing tag counter to avoid collisions
    next_tag: isize,
    /// The tag of the menu bar's first leaf item: its leaves are numbered
    /// from here, depth first, so a rebuilt menu with the same structure
    /// hands its new callbacks to the same tags (`update_menubar_if_changed`).
    first_tag: isize,
}

impl MenuState {
    pub(crate) fn new() -> Self {
        Self {
            current_hash: 0,
            ns_menu: None,
            command_map: HashMap::new(),
            next_tag: 1,
            first_tag: 1,
        }
    }

    /// Update menu if hash changed, returns true if menu was recreated
    pub(crate) fn update_if_changed(&mut self, menu: &Menu, mtm: MainThreadMarker) -> bool {
        let new_hash = menu.get_hash();

        if new_hash != self.current_hash {
            // Rebuild menu with a fresh block of globally unique tags (4096 per window).
            self.next_tag = alloc_menu_tags(4096);
            let (ns_menu, command_map) = create_nsmenu(menu, &mut self.next_tag, mtm);
            self.ns_menu = Some(ns_menu);
            self.command_map = command_map;
            self.current_hash = new_hash;
            true
        } else {
            false
        }
    }

    /// Updates the application menu bar if its visible structure (`Menu::get_structure_hash`)
    /// changed, prepending the macOS app submenu. When structure matches across layout passes,
    /// refreshes callbacks in place under existing tags so the `NSMenu` does not flicker.
    pub(crate) fn update_menubar_if_changed(&mut self, menu: &Menu, mtm: MainThreadMarker) -> bool {
        let new_hash = menu.get_structure_hash();

        if new_hash != self.current_hash || self.ns_menu.is_none() {
            self.next_tag = alloc_menu_tags(4096);
            self.first_tag = self.next_tag;
            let (ns_menu, command_map) = create_menubar_nsmenu(menu, &mut self.next_tag, mtm);
            self.ns_menu = Some(ns_menu);
            self.command_map = command_map;
            self.current_hash = new_hash;
            true
        } else {
            // `build_menu_items` gave every leaf a tag, in this same order.
            // Only the bar's own tags are replaced: a context menu registers
            // its callbacks in this map too.
            let leaves = menu.leaf_callbacks();
            let bar_end = self
                .first_tag
                .saturating_add(isize::try_from(leaves.len()).unwrap_or(isize::MAX));
            let bar = self.first_tag..bar_end;
            self.command_map.retain(|tag, _| !bar.contains(tag));
            self.command_map.extend(
                (self.first_tag..)
                    .zip(leaves)
                    .filter_map(|(tag, callback)| Some((tag, callback?.clone()))),
            );
            false
        }
    }

    /// Get the current NSMenu (if any)
    pub(crate) fn get_nsmenu(&self) -> Option<&Retained<NSMenu>> {
        self.ns_menu.as_ref()
    }

    /// Look up callback for a command tag
    pub(crate) fn get_callback_for_tag(&self, tag: isize) -> Option<&azul_core::menu::CoreMenuCallback> {
        self.command_map.get(&tag)
    }

    /// All tags owned by this menu, used to route clicks out of the shared queue (including
    /// separators and callback-less items that `get_callback_for_tag` would miss).
    pub(crate) fn known_tags(&self) -> impl Iterator<Item = isize> + '_ {
        self.command_map.keys().copied()
    }

    /// Register a callback and return a unique tag for it
    /// Used by context menus to register callbacks dynamically
    pub(crate) fn register_callback(&mut self, callback: azul_core::menu::CoreMenuCallback) -> isize {
        let tag = alloc_menu_tags(1);
        self.command_map.insert(tag, callback);
        tag
    }

    /// Get the current next_tag value (for external callers that build menus)
    pub(crate) fn next_tag(&self) -> isize {
        self.next_tag
    }

    /// Merge externally-built callbacks into this state and advance the tag counter
    pub(crate) fn merge_callbacks(
        &mut self,
        callbacks: HashMap<isize, azul_core::menu::CoreMenuCallback>,
        new_next_tag: isize,
    ) {
        self.command_map.extend(callbacks);
        self.next_tag = new_next_tag;
    }
}

/// Create an NSMenu from Azul Menu structure
fn create_nsmenu(
    menu: &Menu,
    next_tag: &mut isize,
    mtm: MainThreadMarker,
) -> (
    Retained<NSMenu>,
    HashMap<isize, azul_core::menu::CoreMenuCallback>,
) {
    let ns_menu = NSMenu::new(mtm);
    // Disable AppKit auto-enabling so explicit `Disabled`/`Greyed` states are honored.
    ns_menu.setAutoenablesItems(false);
    let mut command_map = HashMap::new();

    // Build menu items recursively
    build_menu_items(
        menu.items.as_slice(),
        &ns_menu,
        &mut command_map,
        next_tag,
        mtm,
    );

    (ns_menu, command_map)
}

/// Prepends the required macOS application submenu (app name + Cmd+Q `terminate:`) to `menubar`.
pub(crate) fn build_app_submenu(menubar: &NSMenu, mtm: MainThreadMarker) {
    let app_item = NSMenuItem::new(mtm);
    let app_menu = NSMenu::new(mtm);

    let quit_title = NSString::from_str("Quit");
    let quit_key = NSString::from_str("q");
    let quit_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &quit_title,
            Some(objc2::sel!(terminate:)),
            &quit_key,
        )
    };
    app_menu.addItem(&quit_item);

    app_item.setSubmenu(Some(&app_menu));
    menubar.addItem(&app_item);
}

/// Adds the standard Edit menu using nil-targeted responder-chain selectors (`cut:`, `copy:`,
/// `paste:`, `selectAll:`, `undo:`, `redo:`) so Cmd shortcuts, Services, and dictation work.
pub(crate) fn build_edit_submenu(menubar: &NSMenu, mtm: MainThreadMarker) {
    let edit_item = NSMenuItem::new(mtm);
    let edit_menu = NSMenu::new(mtm);
    edit_menu.setTitle(&NSString::from_str("Edit"));

    let add = |title: &str, sel: objc2::runtime::Sel, key: &str| {
        let t = NSString::from_str(title);
        let k = NSString::from_str(key);
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &t,
                Some(sel),
                &k,
            )
        };
        edit_menu.addItem(&item);
    };

    add("Undo", objc2::sel!(undo:), "z");
    // Uppercase key equivalent = Shift+Cmd+Z per AppKit convention.
    add("Redo", objc2::sel!(redo:), "Z");
    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add("Cut", objc2::sel!(cut:), "x");
    add("Copy", objc2::sel!(copy:), "c");
    add("Paste", objc2::sel!(paste:), "v");
    edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
    add("Select All", objc2::sel!(selectAll:), "a");

    edit_item.setSubmenu(Some(&edit_menu));
    menubar.addItem(&edit_item);
}

/// Create a top-level menu bar NSMenu from an Azul Menu, with the standard
/// application submenu prepended.
fn create_menubar_nsmenu(
    menu: &Menu,
    next_tag: &mut isize,
    mtm: MainThreadMarker,
) -> (
    Retained<NSMenu>,
    HashMap<isize, azul_core::menu::CoreMenuCallback>,
) {
    let menubar = NSMenu::new(mtm);
    let mut command_map = HashMap::new();

    // First item MUST be the application menu on macOS.
    build_app_submenu(&menubar, mtm);
    // Standard Edit menu always precedes user menus.
    build_edit_submenu(&menubar, mtm);

    // Then the user's menu_bar items become the remaining top-level menus.
    build_menu_items(
        menu.items.as_slice(),
        &menubar,
        &mut command_map,
        next_tag,
        mtm,
    );

    (menubar, command_map)
}

/// Whether AppKit draws a check mark before an item.
fn check_mark(item: &StringMenuItem) -> NSControlStateValue {
    match item.icon.as_option() {
        Some(MenuItemIcon::Checkbox(true)) => NSControlStateValueOn,
        Some(MenuItemIcon::Checkbox(false) | MenuItemIcon::Image(_)) | None => NSControlStateValueOff,
    }
}

/// Recursively build NSMenu items from Azul MenuItem array
///
/// Used by both menu bar construction and context menu construction.
pub(crate) fn build_menu_items(
    items: &[MenuItem],
    parent_menu: &NSMenu,
    command_map: &mut HashMap<isize, azul_core::menu::CoreMenuCallback>,
    next_tag: &mut isize,
    mtm: MainThreadMarker,
) {
    for item in items.iter() {
        match item {
            MenuItem::String(string_item) => {
                let menu_item = NSMenuItem::new(mtm);
                let title = NSString::from_str(&string_item.label);
                menu_item.setTitle(&title);

                // Set enabled/disabled state
                let enabled = match string_item.menu_item_state {
                    azul_core::menu::MenuItemState::Normal => true,
                    azul_core::menu::MenuItemState::Disabled => false,
                    azul_core::menu::MenuItemState::Greyed => false,
                };
                menu_item.setEnabled(enabled);
                menu_item.setState(check_mark(string_item));

                if !string_item.children.is_empty() {
                    // Submenu
                    let submenu = NSMenu::new(mtm);
                    // Same reason as the root menu: without this, an explicitly
                    // disabled item inside a submenu re-enables itself on open.
                    submenu.setAutoenablesItems(false);
                    submenu.setTitle(&title);
                    build_menu_items(
                        string_item.children.as_slice(),
                        &submenu,
                        command_map,
                        next_tag,
                        mtm,
                    );
                    menu_item.setSubmenu(Some(&submenu));
                } else {
                    // Assign every leaf a tag, target, and action even without a Rust callback:
                    // AppKit disables items without target/action, and tray menus identify items
                    // solely by tag via `TrayEvent::menu_item(tag)`.
                    let tag = *next_tag;
                    *next_tag += 1;
                    menu_item.setTag(tag);

                    if let Some(callback) = string_item.callback.as_option() {
                        command_map.insert(tag, callback.clone());
                    }

                    let target = AzulMenuTarget::shared_instance(mtm);
                    unsafe {
                        menu_item.setTarget(Some(&target));
                        menu_item.setAction(Some(objc2::sel!(menuItemAction:)));
                    }

                    // Set keyboard accelerator if present
                    if let Some(accelerator) = string_item.accelerator.as_option() {
                        set_menu_item_accelerator(&menu_item, accelerator);
                    }
                }

                parent_menu.addItem(&menu_item);
            }
            MenuItem::Separator => {
                let separator = unsafe { NSMenuItem::separatorItem(mtm) };
                parent_menu.addItem(&separator);
            }
            MenuItem::BreakLine => {
                let separator = unsafe { NSMenuItem::separatorItem(mtm) };
                parent_menu.addItem(&separator);
            }
        }
    }
}

/// Set keyboard accelerator on NSMenuItem
///
/// Converts Azul VirtualKeyCodeCombo to macOS key equivalent and modifier mask.
/// macOS uses single character key equivalents (e.g., "x" for Cmd+X).
pub(crate) fn set_menu_item_accelerator(
    menu_item: &NSMenuItem,
    accelerator: &azul_core::window::VirtualKeyCodeCombo,
) {
    use azul_core::window::VirtualKeyCode;
    use objc2_app_kit::NSEventModifierFlags;

    if accelerator.keys.as_slice().is_empty() {
        return;
    }

    let keys = accelerator.keys.as_slice();
    let mut modifier_flags = NSEventModifierFlags::empty();
    let mut key_equivalent: Option<char> = None;

    // Parse modifier keys and find the main key
    for key in keys {
        match key {
            VirtualKeyCode::LControl | VirtualKeyCode::RControl => {
                modifier_flags.insert(NSEventModifierFlags::Control);
            }
            VirtualKeyCode::LShift | VirtualKeyCode::RShift => {
                modifier_flags.insert(NSEventModifierFlags::Shift);
            }
            VirtualKeyCode::LAlt | VirtualKeyCode::RAlt => {
                modifier_flags.insert(NSEventModifierFlags::Option);
            }
            VirtualKeyCode::LWin | VirtualKeyCode::RWin => {
                // On macOS, Windows key = Command key
                modifier_flags.insert(NSEventModifierFlags::Command);
            }
            // Map letter keys
            VirtualKeyCode::A => key_equivalent = Some('a'),
            VirtualKeyCode::B => key_equivalent = Some('b'),
            VirtualKeyCode::C => key_equivalent = Some('c'),
            VirtualKeyCode::D => key_equivalent = Some('d'),
            VirtualKeyCode::E => key_equivalent = Some('e'),
            VirtualKeyCode::F => key_equivalent = Some('f'),
            VirtualKeyCode::G => key_equivalent = Some('g'),
            VirtualKeyCode::H => key_equivalent = Some('h'),
            VirtualKeyCode::I => key_equivalent = Some('i'),
            VirtualKeyCode::J => key_equivalent = Some('j'),
            VirtualKeyCode::K => key_equivalent = Some('k'),
            VirtualKeyCode::L => key_equivalent = Some('l'),
            VirtualKeyCode::M => key_equivalent = Some('m'),
            VirtualKeyCode::N => key_equivalent = Some('n'),
            VirtualKeyCode::O => key_equivalent = Some('o'),
            VirtualKeyCode::P => key_equivalent = Some('p'),
            VirtualKeyCode::Q => key_equivalent = Some('q'),
            VirtualKeyCode::R => key_equivalent = Some('r'),
            VirtualKeyCode::S => key_equivalent = Some('s'),
            VirtualKeyCode::T => key_equivalent = Some('t'),
            VirtualKeyCode::U => key_equivalent = Some('u'),
            VirtualKeyCode::V => key_equivalent = Some('v'),
            VirtualKeyCode::W => key_equivalent = Some('w'),
            VirtualKeyCode::X => key_equivalent = Some('x'),
            VirtualKeyCode::Y => key_equivalent = Some('y'),
            VirtualKeyCode::Z => key_equivalent = Some('z'),
            // Map number keys
            VirtualKeyCode::Key0 => key_equivalent = Some('0'),
            VirtualKeyCode::Key1 => key_equivalent = Some('1'),
            VirtualKeyCode::Key2 => key_equivalent = Some('2'),
            VirtualKeyCode::Key3 => key_equivalent = Some('3'),
            VirtualKeyCode::Key4 => key_equivalent = Some('4'),
            VirtualKeyCode::Key5 => key_equivalent = Some('5'),
            VirtualKeyCode::Key6 => key_equivalent = Some('6'),
            VirtualKeyCode::Key7 => key_equivalent = Some('7'),
            VirtualKeyCode::Key8 => key_equivalent = Some('8'),
            VirtualKeyCode::Key9 => key_equivalent = Some('9'),

            // Special keys - use Unicode characters
            VirtualKeyCode::Return => key_equivalent = Some('\r'),
            VirtualKeyCode::Tab => key_equivalent = Some('\t'),
            VirtualKeyCode::Back => key_equivalent = Some('\u{0008}'), // Backspace
            VirtualKeyCode::Escape => key_equivalent = Some('\u{001B}'),
            VirtualKeyCode::Delete => key_equivalent = Some('\u{007F}'),

            // Function keys - use special NSF... constants (not directly char mappable)
            // For now, skip function keys as they require special handling
            _ => {}
        }
    }

    // Set key equivalent and modifier mask
    if let Some(ch) = key_equivalent {
        let key_str = NSString::from_str(&ch.to_string());
        unsafe {
            menu_item.setKeyEquivalent(&key_str);
            menu_item.setKeyEquivalentModifierMask(modifier_flags);
        }
    }
}

#[cfg(test)]
#[path = "menu_test.rs"]
mod menu_test;
