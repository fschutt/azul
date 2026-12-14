//! The keymap presets: which chord runs which command. Plain Rust, no window in it.
//!
//! A chord is one stroke (`Ctrl+Shift+A`) or several (`Ctrl+C Ctrl+B`, the strokes with a space
//! between). A stroke is its modifiers in the fixed order `Ctrl+Alt+Shift+Cmd+` and then the key's
//! name (a letter in capitals, `F8`, `Space`, `Backspace`, `Return`, `Left`, `PageUp`, ...). A
//! command is named by its id (`line-start`, `cargo-check`): [`crate::actions::Action::from_name`]
//! says what it runs.
//!
//! Two presets: [`Preset::Standard`] is VSCode's, kept in [`crate::commands::command_of`] (it has no
//! table here); [`Preset::Emacs`] is the owner's Emacs of 2017 (`briefs/azcode_emacs_2026-12-09.md`),
//! a table of (chord, command) with `Meta` standing for Alt, or on macOS for Command or Option as the
//! settings say. The user's own bindings (`keymap.json` in the data folder) are laid over the table:
//! a chord given again changes its command, an empty command takes the chord away.
//!
//! A binding whose command is `view` is a key the editor widget handles by itself (cut, paste,
//! undo); it is listed so the shortcuts page and the palette can show it, and it is never given to
//! the app ([`Keymap::app_keys`]).

use std::collections::{HashMap, HashSet};

/// The command id of a key the editor widget handles itself.
pub const VIEW: &str = "view";

/// The most strokes in one chord, and the most bindings read from a user's file.
pub const MAX_STROKES: usize = 4;
pub const MAX_USER_BINDINGS: usize = 2000;

/// Which keys the app listens to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Preset {
    /// VSCode's keys.
    #[default]
    Standard,
    /// The owner's Emacs.
    Emacs,
}

impl Preset {
    /// Every preset, in the order the settings list them.
    pub const ALL: [Preset; 2] = [Preset::Standard, Preset::Emacs];

    /// What the settings file keeps.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Preset::Standard => "standard",
            Preset::Emacs => "emacs",
        }
    }

    /// The key of the words that name it (`azcode-keymap-standard`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Preset::Standard => "azcode-keymap-standard",
            Preset::Emacs => "azcode-keymap-emacs",
        }
    }

    /// The preset a settings file names (anything else: the standard one).
    #[must_use]
    pub fn from_id(id: &str) -> Preset {
        Preset::ALL.into_iter().find(|p| p.id() == id.trim()).unwrap_or_default()
    }
}

/// What `Meta` is on macOS (it is Alt elsewhere).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MetaKey {
    /// The Command key (what the owner's Aquamacs did).
    #[default]
    Command,
    /// The Option key.
    Option,
}

impl MetaKey {
    /// What the settings file keeps.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            MetaKey::Command => "command",
            MetaKey::Option => "option",
        }
    }

    /// The one the settings file names (anything else: Command).
    #[must_use]
    pub fn from_id(id: &str) -> MetaKey {
        if id.trim() == "option" {
            MetaKey::Option
        } else {
            MetaKey::Command
        }
    }
}

/// The modifiers held with a key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Command on macOS, the Windows key elsewhere.
    pub cmd: bool,
}

/// The stroke of key `name` with `mods` held: `Ctrl+Alt+Shift+Cmd+` (those held) and the name.
#[must_use]
pub fn stroke(name: &str, mods: Mods) -> String {
    let mut out = String::new();
    if mods.ctrl {
        out.push_str("Ctrl+");
    }
    if mods.alt {
        out.push_str("Alt+");
    }
    if mods.shift {
        out.push_str("Shift+");
    }
    if mods.cmd {
        out.push_str("Cmd+");
    }
    out.push_str(name);
    out
}

/// The name a key goes by in a stroke: the aliases of the files and the tables mapped to one.
fn key_name(token: &str) -> String {
    let lower = token.to_ascii_lowercase();
    match lower.as_str() {
        "esc" | "escape" => "Escape".into(),
        "enter" | "return" => "Return".into(),
        "backspace" | "back" => "Backspace".into(),
        "del" | "delete" => "Delete".into(),
        "pgup" | "pageup" => "PageUp".into(),
        "pgdn" | "pagedn" | "pagedown" => "PageDown".into(),
        "backtick" | "`" | "grave" => "Grave".into(),
        "space" | "spacebar" => "Space".into(),
        "tab" => "Tab".into(),
        "left" | "right" | "up" | "down" | "home" | "end" | "insert" => {
            let mut c = lower.chars();
            c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
        }
        f if f.len() >= 2 && f.starts_with('f') && f[1..].chars().all(|c| c.is_ascii_digit()) => f.to_ascii_uppercase(),
        other if other.chars().count() == 1 => other.to_ascii_uppercase(),
        other => other.to_string(),
    }
}

/// The name a key goes by in a stroke, from the name the engine gives the key (`VirtualKeyCode`'s own:
/// `Key1`, `Back`, `Comma`): a digit and a punctuation key by their sign, the others as they are.
#[must_use]
pub fn key_token(engine_name: &str) -> String {
    let sign = match engine_name {
        "Back" => "Backspace",
        "Comma" => ",",
        "Period" => ".",
        "Semicolon" => ";",
        "Slash" => "/",
        "Backslash" => "\\",
        "Minus" => "-",
        "Equals" => "=",
        "Apostrophe" => "'",
        "LBracket" => "[",
        "RBracket" => "]",
        other => {
            return match other.strip_prefix("Key") {
                Some(digit) if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() => digit.to_string(),
                _ => other.to_string(),
            };
        }
    };
    sign.to_string()
}

/// A stroke written any way (`ctrl+shift+a`, `Meta+X`, `Mod+O`) as the stroke of the tables.
/// `None` when it has no key (`Ctrl+`), or names the same modifier twice with no key.
#[must_use]
pub fn normalize_stroke(text: &str, meta: Mods, mac: bool) -> Option<String> {
    let mut mods = Mods::default();
    let mut key: Option<String> = None;
    for part in text.split('+').filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods.ctrl = true,
            "alt" | "option" | "opt" => mods.alt = true,
            "shift" => mods.shift = true,
            "cmd" | "command" | "super" | "win" => mods.cmd = true,
            "mod" if mac => mods.cmd = true,
            "mod" => mods.ctrl = true,
            // Meta: what the settings say it is.
            "meta" => {
                mods.ctrl |= meta.ctrl;
                mods.alt |= meta.alt;
                mods.shift |= meta.shift;
                mods.cmd |= meta.cmd;
            }
            _ => key = Some(key_name(part)),
        }
    }
    key.map(|k| stroke(&k, mods))
}

/// Whether a normalized stroke types a character (a letter or a sign, with Shift at most): the editor takes
/// it as text before the window hears it.
#[must_use]
pub fn types_text(stroke: &str) -> bool {
    let mut parts: Vec<&str> = stroke.split('+').collect();
    let key = parts.pop().unwrap_or("");
    let typed = key == "Space" || key.chars().count() == 1;
    typed && parts.iter().all(|m| *m == "Shift")
}

/// A chord (strokes with spaces between) as the strokes of the tables; `None` when a stroke has no key,
/// or the chord is empty or longer than [`MAX_STROKES`], or a stroke after the first types a character (the
/// editor would type it while the chord waits: the later strokes need Ctrl, Alt or Cmd, or are a key like `F5`).
#[must_use]
pub fn normalize_chord(text: &str, meta: Mods, mac: bool) -> Option<String> {
    let strokes: Option<Vec<String>> = text.split_whitespace().map(|s| normalize_stroke(s, meta, mac)).collect();
    let strokes = strokes?;
    if strokes.is_empty() || strokes.len() > MAX_STROKES || strokes.iter().skip(1).any(|s| types_text(s)) {
        return None;
    }
    Some(strokes.join(" "))
}

/// The Emacs preset's bindings: (chord, command id). `Meta` is Alt, or on macOS what the settings
/// say. Where the owner's README and his elisp disagree on Shift, both are listed
/// (`Meta+Z` and `Meta+Shift+Z`).
pub static EMACS: &[(&str, &str)] = &[
    // Files and buffers.
    ("Ctrl+O", "quick-open"),
    ("Ctrl+S", "save"),
    ("Meta+R", "revert-file"),
    ("Meta+Shift+R", "revert-file"),
    ("Meta+Shift+B", "switch-buffer"),
    // The two panes: the other window, a file in it, only this one.
    ("Ctrl+D", "other-window"),
    ("Meta+W", "other-window"),
    ("Ctrl+Shift+O", "find-file-other-window"),
    ("Ctrl+T", "switch-buffer-other-window"),
    ("Meta+P", "only-this-window"),
    ("Meta+K", "close-editor"),
    ("Meta+Shift+K", "close-editor"),
    ("Meta+O", "open-folder"),
    ("Meta+X", "command-palette"),
    ("F1", "command-palette"),
    ("Ctrl+Shift+F", "find-in-files"),
    ("Ctrl+R", "find"),
    ("F8", "replace"),
    ("Meta+Shift+5", "replace"),
    ("Ctrl+G", "go-to-line"),
    ("Ctrl+,", "settings"),
    // The code index: definitions, back, symbols, usages, hover, items.
    ("F12", "go-to-definition"),
    ("Meta+,", "navigate-back"),
    ("Ctrl+J", "go-to-symbol-in-file"),
    ("Meta+T", "go-to-symbol"),
    ("Shift+F12", "find-usages"),
    ("Meta+I", "show-hover"),
    ("Ctrl+Alt+I", "complete"),
    ("Ctrl+Alt+A", "item-start"),
    ("Ctrl+Alt+E", "item-end"),
    // Compile and the list of places.
    ("F9", "first-error"),
    ("F10", "previous-error"),
    ("F11", "next-error"),
    ("Ctrl+Shift+B", "cargo-check"),
    ("Ctrl+Alt+B", "cargo-run"),
    ("Ctrl+C Ctrl+K", "cargo-check"),
    ("Ctrl+C Ctrl+Shift+K", "cargo-clippy"),
    ("Ctrl+C Ctrl+B", "cargo-build"),
    ("Ctrl+C Ctrl+R", "cargo-run"),
    ("Ctrl+C Ctrl+T", "cargo-test"),
    ("Ctrl+C Ctrl+M", "cargo-fmt"),
    ("Ctrl+C Ctrl+F", "test-at-caret"),
    ("Ctrl+C Ctrl+P", "test-package"),
    ("Ctrl+C Ctrl+Shift+F", "format-file"),
    ("Ctrl+C Ctrl+E", "cargo-bench"),
    ("Ctrl+C Ctrl+D", "cargo-doc"),
    ("Ctrl+C Ctrl+L", "cargo-clean"),
    ("Ctrl+C Ctrl+U", "cargo-update"),
    ("Ctrl+C Ctrl+C", "repeat-last-task"),
    ("Meta+Shift+3", "repeat-last-command"),
    ("Ctrl+C Ctrl+Q", "stop-run"),
    // Go: Ctrl+Shift+G builds, and Ctrl+C Ctrl+G is the prefix of the rest.
    ("Ctrl+Shift+G", "go-build"),
    ("Ctrl+C Ctrl+G Ctrl+B", "go-build"),
    ("Ctrl+C Ctrl+G Ctrl+V", "go-vet"),
    ("Ctrl+C Ctrl+G Ctrl+T", "go-test"),
    ("Ctrl+C Ctrl+G Ctrl+R", "go-run"),
    ("Ctrl+C Ctrl+G Ctrl+L", "go-lint"),
    ("Ctrl+C Ctrl+G Ctrl+F", "go-fmt"),
    ("Meta+5", "show-compile"),
    // The views and the side bar.
    ("Meta+1", "show-explorer"),
    ("Meta+2", "find-in-files"),
    ("Meta+3", "show-source-control"),
    ("Meta+4", "show-run"),
    ("Meta+0", "toggle-side-bar"),
    ("Ctrl+Grave", "toggle-terminal"),
    ("Meta+J", "toggle-terminal"),
    ("Ctrl+Shift+M", "show-problems"),
    ("Ctrl+Shift+U", "show-output"),
    // Motion.
    ("Ctrl+A", "line-start"),
    ("Ctrl+E", "line-end"),
    ("Ctrl+Shift+A", "buffer-start"),
    ("Ctrl+Shift+E", "buffer-end"),
    ("Ctrl+P", "line-up"),
    ("Ctrl+N", "line-down"),
    ("Ctrl+B", "char-left"),
    ("Ctrl+F", "char-right"),
    ("Meta+B", "word-left"),
    ("Meta+F", "word-right"),
    ("Ctrl+Shift+P", "blank-line-up"),
    ("Ctrl+Shift+N", "blank-line-down"),
    ("Ctrl+Space", "set-mark"),
    // The same, for the Mac whose Ctrl+Space is the input source switch (and the desktop whose input method takes it).
    ("Ctrl+Shift+Space", "set-mark"),
    ("Meta+;", "exchange-mark"),
    ("Meta+A", "select-all"),
    // Editing.
    ("Ctrl+Q", "copy"),
    ("Ctrl+X", VIEW),
    ("Ctrl+V", VIEW),
    ("Ctrl+Z", VIEW),
    ("Ctrl+Shift+Z", VIEW),
    ("Meta+Z", "kill-region"),
    ("Meta+Shift+Z", "kill-region"),
    ("Ctrl+K", "kill-line"),
    ("Meta+Backspace", "kill-word-back"),
    ("Meta+Delete", "kill-word"),
    ("Meta+D", "kill-word"),
    ("Ctrl+L", "select-line"),
    ("Ctrl+Shift+L", "duplicate-line"),
    ("Meta+6", "upcase-word"),
    ("Meta+C", "capitalize-word"),
    ("Meta+Shift+6", "capitalize-word"),
    ("Meta+.", "fill-paragraph"),
    ("Meta+Up", "move-line-up"),
    ("Meta+Down", "move-line-down"),
    ("Meta+/", "complete-word"),
    ("Ctrl+Tab", "reindent"),
    ("Ctrl+/", "toggle-comment"),
];

/// What a keystroke meant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// A binding: the command id.
    Command(String),
    /// The first strokes of a longer chord: wait for the next stroke.
    Prefix,
    /// Nothing is bound to it.
    Unbound,
}

/// A preset's bindings, with the user's laid over.
#[derive(Debug, Clone, Default)]
pub struct Keymap {
    preset: Preset,
    /// The whole chord (strokes joined by a space) to its command id.
    chords: HashMap<String, String>,
    /// Every chord that is the start of a longer one.
    prefixes: HashSet<String>,
    /// What [`Keymap::app_keys`] says, made once.
    app_keys: String,
}

/// The modifiers `Meta` stands for.
#[must_use]
pub fn meta_mods(mac: bool, meta: MetaKey) -> Mods {
    if mac && meta == MetaKey::Command {
        Mods { cmd: true, ..Mods::default() }
    } else {
        Mods { alt: true, ..Mods::default() }
    }
}

impl Keymap {
    /// The keymap of `preset` on this platform, with the user's bindings (chord, command id; an empty
    /// command unbinds the chord) laid over it.
    #[must_use]
    pub fn new(preset: Preset, mac: bool, meta: MetaKey, user: &[(String, String)]) -> Keymap {
        let mut keymap = Keymap { preset, chords: HashMap::new(), prefixes: HashSet::new(), app_keys: String::new() };
        let meta = meta_mods(mac, meta);
        if preset == Preset::Emacs {
            for (chord, command) in EMACS {
                if let Some(chord) = normalize_chord(chord, meta, mac) {
                    keymap.chords.insert(chord, (*command).to_string());
                }
            }
        }
        for (chord, command) in user.iter().take(MAX_USER_BINDINGS) {
            let Some(chord) = normalize_chord(chord, meta, mac) else {
                continue;
            };
            if command.trim().is_empty() {
                keymap.chords.remove(&chord);
            } else {
                keymap.chords.insert(chord, command.trim().to_string());
            }
        }
        keymap.prefixes = prefixes_of(&keymap.chords);
        keymap.app_keys = app_keys_of(&keymap.chords);
        keymap
    }

    /// Whether any chord is bound (the standard preset with no file of the user's has none).
    #[must_use]
    pub fn has_bindings(&self) -> bool {
        !self.chords.is_empty()
    }

    /// The preset it was made from.
    #[must_use]
    pub const fn preset(&self) -> Preset {
        self.preset
    }

    /// What `stroke_now` means after the strokes `pending` (none yet: an empty slice).
    #[must_use]
    pub fn lookup(&self, pending: &[String], stroke_now: &str) -> Lookup {
        let mut sequence = pending.join(" ");
        if !sequence.is_empty() {
            sequence.push(' ');
        }
        sequence.push_str(stroke_now);
        if let Some(command) = self.chords.get(&sequence) {
            return Lookup::Command(command.clone());
        }
        if self.prefixes.contains(&sequence) {
            return Lookup::Prefix;
        }
        Lookup::Unbound
    }

    /// The keys that show a command: its first chord (the shortest, then in order), as the palette
    /// and the shortcuts page say them (`Ctrl+X`); empty when none is bound.
    #[must_use]
    pub fn keys_of(&self, command: &str) -> String {
        let mut found: Vec<&String> = self.chords.iter().filter(|(_, c)| c.as_str() == command).map(|(k, _)| k).collect();
        found.sort_by(|a, b| a.split(' ').count().cmp(&b.split(' ').count()).then_with(|| a.len().cmp(&b.len())).then_with(|| a.cmp(b)));
        found.first().map(|k| (*k).clone()).unwrap_or_default()
    }

    /// Every (chord, command) of the keymap, sorted by chord: the shortcuts page.
    #[must_use]
    pub fn bindings(&self) -> Vec<(String, String)> {
        let mut all: Vec<(String, String)> = self.chords.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        all.sort();
        all
    }

    /// The strokes of every binding the editor widget does not handle by itself, as the `CodeView`'s
    /// `app_keys` takes them (space between; `Cmd` for the Command key): the widget leaves those keys to
    /// the window.
    #[must_use]
    pub fn app_keys(&self) -> &str {
        &self.app_keys
    }
}

/// Every stroke of every chord that is not the widget's own (`view`), sorted, one space between: the later
/// strokes of a chord too, or the widget would act on them (`Ctrl+K` deletes a line there) before the window
/// hears them. A stroke that is itself a key of the widget (`Ctrl+V`, `Ctrl+Z`) is left to it.
fn app_keys_of(chords: &HashMap<String, String>) -> String {
    let mut keys: Vec<&str> = Vec::new();
    for (chord, command) in chords {
        if command == VIEW {
            continue;
        }
        for stroke in chord.split(' ') {
            let widgets = chords.get(stroke).is_some_and(|c| c == VIEW);
            if !widgets && !keys.contains(&stroke) {
                keys.push(stroke);
            }
        }
    }
    keys.sort_unstable();
    keys.join(" ")
}

/// Every proper prefix (all but the last stroke) of the chords.
fn prefixes_of(chords: &HashMap<String, String>) -> HashSet<String> {
    let mut out = HashSet::new();
    for chord in chords.keys() {
        let strokes: Vec<&str> = chord.split(' ').collect();
        for n in 1..strokes.len() {
            out.insert(strokes[..n].join(" "));
        }
    }
    out
}

#[cfg(test)]
#[path = "keymap_test.rs"]
mod tests;
