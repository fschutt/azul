//! AzMeet's keyboard: the table the settings list (azlin-appkit's `Shortcut`), the tooltips read and the window's key handler
//! asks, so the list, the tips and the keys cannot drift apart. The window's keys (Mod+, opens the settings, F1 the shortcuts,
//! Escape closes them) are the kit's (`azul_appkit::ui::handle_key`, asked first). Pure: no azul types, unit-tested here.

use azul_appkit::Shortcut;

/// What a key does. All but the two devices act in a call only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// The microphone on or off.
    ToggleMic,
    /// The camera on or off.
    ToggleCamera,
    /// The screen shared or not.
    ToggleShare,
    /// The menu of reactions.
    Reactions,
    /// The captions on or off.
    ToggleCaptions,
    /// The hand up or down.
    ToggleHand,
    /// The gallery or the speaker view.
    ToggleView,
    /// The chat, the people and the tools at the side.
    Chat,
    People,
    Tools,
    /// The meeting's link.
    Details,
    /// The call is left.
    Leave,
}

/// AzMeet's own shortcuts, as the settings list them ("Mod" is Cmd on macOS, Ctrl elsewhere); the kit lists its window keys after
/// them. In the order of [`COMMANDS`].
pub static SHORTCUTS: [Shortcut; 12] = [
    Shortcut::new("azmeet-shortcuts-call", "Mod+D", "azmeet-shortcut-mic"),
    Shortcut::new("azmeet-shortcuts-call", "Mod+E", "azmeet-shortcut-camera"),
    Shortcut::new("azmeet-shortcuts-call", "Mod+Shift+S", "azmeet-share-screen"),
    Shortcut::new("azmeet-shortcuts-call", "Mod+Shift+R", "azmeet-react"),
    Shortcut::new("azmeet-shortcuts-call", "Mod+Shift+T", "azmeet-captions"),
    Shortcut::new("azmeet-shortcuts-call", "Mod+Shift+H", "azmeet-raise-hand"),
    Shortcut::new("azmeet-shortcuts-call", "Mod+Shift+G", "azmeet-shortcut-view"),
    Shortcut::new("azmeet-shortcuts-call", "Mod+Shift+C", "azmeet-tab-chat"),
    Shortcut::new("azmeet-shortcuts-call", "Mod+Shift+P", "azmeet-tab-people"),
    Shortcut::new("azmeet-shortcuts-call", "Mod+Shift+O", "azmeet-tools"),
    Shortcut::new("azmeet-shortcuts-call", "Mod+Shift+I", "azmeet-details"),
    Shortcut::new("azmeet-shortcuts-call", "Mod+Shift+L", "azmeet-shortcut-leave"),
];

/// What each entry of [`SHORTCUTS`] does.
static COMMANDS: [Command; 12] = [
    Command::ToggleMic,
    Command::ToggleCamera,
    Command::ToggleShare,
    Command::Reactions,
    Command::ToggleCaptions,
    Command::ToggleHand,
    Command::ToggleView,
    Command::Chat,
    Command::People,
    Command::Tools,
    Command::Details,
    Command::Leave,
];

/// The keys of `command` as the table writes them.
#[must_use]
pub fn keys_of(command: Command) -> &'static str {
    COMMANDS.iter().position(|c| *c == command).map_or("", |at| SHORTCUTS[at].keys)
}

/// What the letter `key` (upper case) does; `primary`: the platform's shortcut modifier is held (`KeyModifiers::primary_down`).
#[must_use]
pub fn command_for(key: char, primary: bool, shift: bool) -> Option<Command> {
    if !primary {
        return None;
    }
    SHORTCUTS
        .iter()
        .position(|s| s.keys.ends_with(key) && s.keys.contains("Shift") == shift)
        .map(|at| COMMANDS[at])
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod keys_test;
