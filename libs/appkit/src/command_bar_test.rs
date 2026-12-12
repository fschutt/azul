//! The bar's window code: the keys it reads, the shortcut, and the DOM it builds for a host.

use azul::dom::{AccessibilityInfo, AccessibilityRole, NodeType, VirtualKeyCode};

use super::*;

static COMMANDS: [Command; 2] = [
    Command::new("bold", 0).title("Bold").icon("format_bold").keys("Mod+B"),
    Command::new("goto", 1).title("Go to a cell").args(Args::Required("<cell>")),
];

/// A host with two commands that remembers what ran.
#[derive(Default)]
struct Fake {
    bar: BarState,
    ran: Vec<(usize, String)>,
}

impl BarHost for Fake {
    fn bar(&self) -> &BarState {
        &self.bar
    }
    fn bar_mut(&mut self) -> &mut BarState {
        &mut self.bar
    }
    fn commands(&self) -> &'static [Command] {
        &COMMANDS
    }
    fn scope(&self) -> &'static str {
        "Search the sheet"
    }
    fn phone(&self) -> bool {
        false
    }
    fn search(&mut self, _info: &mut CallbackInfo, _app: &RefAny, _needle: &str) -> SearchStatus {
        SearchStatus::default()
    }
    fn step(&mut self, _info: &mut CallbackInfo, _app: &RefAny, _forward: bool) -> SearchStatus {
        SearchStatus::default()
    }
    fn run(&mut self, _info: &mut CallbackInfo, _app: &RefAny, command: &Command, args: &str) -> Reply {
        self.ran.push((command.action, args.to_string()));
        Reply::Done
    }
}

/// What the node declares to a screen reader.
fn role_of(dom: &Dom) -> Option<AccessibilityRole> {
    // SAFETY: the pointer is null or the node's live `Box<AccessibilityInfo>`, which lives as long as `dom`; the binding's
    // `AccessibilityInfo` is its `repr(C)` twin.
    unsafe { dom.root.accessibility.cast::<AccessibilityInfo>().as_ref() }.map(|info| info.role)
}

#[test]
fn only_the_primary_modifier_and_f_focus_the_bar() {
    assert!(is_focus_shortcut(VirtualKeyCode::F, true, false, false));
    assert!(!is_focus_shortcut(VirtualKeyCode::F, false, false, false), "F alone is a letter");
    assert!(!is_focus_shortcut(VirtualKeyCode::F, true, true, false));
    assert!(!is_focus_shortcut(VirtualKeyCode::F, true, false, true), "Shift and F is AzMail's Forward");
    assert!(!is_focus_shortcut(VirtualKeyCode::K, true, false, false), "there is no second shortcut");
    assert!(!is_focus_shortcut(VirtualKeyCode::Grave, true, false, false));
}

#[test]
fn the_bar_reads_the_arrows_enter_tab_and_escape() {
    assert_eq!(key_of(VirtualKeyCode::Up, false), Some(Key::Up));
    assert_eq!(key_of(VirtualKeyCode::Down, false), Some(Key::Down));
    assert_eq!(key_of(VirtualKeyCode::Home, false), Some(Key::Home));
    assert_eq!(key_of(VirtualKeyCode::End, false), Some(Key::End));
    assert_eq!(key_of(VirtualKeyCode::PageUp, false), Some(Key::PageUp));
    assert_eq!(key_of(VirtualKeyCode::PageDown, false), Some(Key::PageDown));
    assert_eq!(key_of(VirtualKeyCode::Escape, false), Some(Key::Escape));
    assert_eq!(key_of(VirtualKeyCode::Tab, false), Some(Key::Tab));
    assert_eq!(key_of(VirtualKeyCode::Tab, true), None, "Shift and Tab moves the focus back");
    assert_eq!(key_of(VirtualKeyCode::Return, false), Some(Key::Enter));
    assert_eq!(key_of(VirtualKeyCode::NumpadEnter, false), Some(Key::Enter));
    assert_eq!(key_of(VirtualKeyCode::Return, true), Some(Key::ShiftEnter));
    assert_eq!(key_of(VirtualKeyCode::A, false), None);
}

#[test]
fn a_bar_in_search_mode_is_a_combobox_with_no_popup() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let host = Fake::default();
    let dom = command_bar::<Fake>(&RefAny::new(Fake::default()), &host, 1280.0);
    assert_eq!(role_of(&dom), Some(AccessibilityRole::ComboBox));
    let children = dom.children.as_slice();
    assert_eq!(children.len(), 3, "the row, the live region and the popup");
    assert!(
        matches!(children[2].root.node_type, NodeType::TransientWindow(config) if !config.open),
        "the popup is closed in search mode"
    );
    assert!(children[2].children.as_slice().is_empty(), "a closed popup holds no rows");
}

#[test]
fn a_bar_in_command_mode_opens_the_popup_with_a_row_per_command() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let mut host = Fake::default();
    let ctx = Ctx::plain(Registry::new(&COMMANDS, false, 100));
    host.bar.set_text("/", &ctx);
    let dom = command_bar::<Fake>(&RefAny::new(Fake::default()), &host, 412.0);
    let popup = &dom.children.as_slice()[2];
    assert!(matches!(popup.root.node_type, NodeType::TransientWindow(config) if config.open));
    let list = &popup.children.as_slice()[0];
    assert_eq!(role_of(list), Some(AccessibilityRole::List));
    assert_eq!(list.children.as_slice().len(), 3, "bold, goto and the kit's /help");
}
