//! The user's own bindings: `keymap.json` in the data folder, one object of chords and commands
//! (`{"Ctrl+Alt+K": "kill-line", "Meta+R": ""}`). A chord given again changes its command; an empty
//! command takes the chord away. Plain Rust over the text; the window's side of it is
//! [`crate::commands::load_user_keys`].

use crate::keymap::MAX_USER_BINDINGS;

/// The most bytes the file may have (a larger one is not read).
pub const MAX_BYTES: usize = 256 * 1024;

/// What a new file holds.
pub const TEMPLATE: &str = "{\n}\n";

/// The bindings of the file's text: (chord, command id), sorted by chord. An error says why the text is not an
/// object of strings. More than [`MAX_USER_BINDINGS`] are cut.
///
/// # Errors
///
/// A text that is not a JSON object, or has a value that is not a string.
pub fn parse(text: &str) -> Result<Vec<(String, String)>, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let Some(object) = value.as_object() else {
        return Err("not an object of chords and commands".to_string());
    };
    let mut out = Vec::new();
    for (chord, command) in object.iter().take(MAX_USER_BINDINGS) {
        let Some(command) = command.as_str() else {
            return Err(format!("the command of {chord} is not a string"));
        };
        out.push((chord.clone(), command.to_string()));
    }
    Ok(out)
}

#[cfg(test)]
#[path = "keyfile_test.rs"]
mod tests;
