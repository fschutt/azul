//! X11 clipboard backend for macOS hosts (`x11-macos`, XQuartz).
//!
//! Shares the `clipboard.rs` API without `x11-clipboard` (whose optional feature name cannot be
//! scoped solely to `x11-macos` targets). Instead, writes go through macOS `NSPasteboard`, which
//! XQuartz mirrors to/from X `CLIPBOARD`, while `PRIMARY` (middle-click paste) remains
//! process-local. Selection gestures and `common/event.rs` / `x11/events.rs` paths match Linux;
//! worker-thread deadlines and multi-target probes remain Linux-only.

use std::sync::Mutex;

use rich_clipboard::{decode_payload, encode, ClipboardPayload, Platform, RichItem};

/// Process-local `PRIMARY` selection buffer (no cross-process X selection on macOS).
static LAST_PRIMARY: Mutex<Option<String>> = Mutex::new(None);

/// Writes `text` to the macOS pasteboard (`CLIPBOARD` via XQuartz) and process-local `PRIMARY`.
pub fn write_to_clipboard(text: &str) -> Result<(), ClipboardError> {
    write_to_primary(text)?;
    let payload = encode(&RichItem::Text(text.to_owned()), Platform::MacOs)
        .map_err(|_| ClipboardError::WriteFailed)?;
    if crate::desktop::shell2::macos::clipboard::write_payload(&payload) {
        Ok(())
    } else {
        Err(ClipboardError::WriteFailed)
    }
}

/// Stores `text` in the process-local `PRIMARY` selection (X11 select-to-copy).
pub fn write_to_primary(text: &str) -> Result<(), ClipboardError> {
    let mut primary = LAST_PRIMARY
        .lock()
        .map_err(|_| ClipboardError::WriteFailed)?;
    *primary = Some(text.to_owned());
    Ok(())
}

/// Every flavor the clipboard offers, as the pasteboard reports them.
pub fn read_payload() -> Option<ClipboardPayload> {
    crate::desktop::shell2::macos::clipboard::read_payload()
}

/// The clipboard as plain text, through the full decode policy (richest
/// flavor first), so an RTF- or HTML-only clipboard still pastes as text.
pub fn get_clipboard_content() -> Option<String> {
    let payload = read_payload()?;
    let item = decode_payload(&payload).ok()?;
    item.plain_text().map(str::to_owned)
}

/// Returns the most recent process-local `PRIMARY` selection for middle-click paste.
pub fn get_primary_content() -> Option<String> {
    LAST_PRIMARY.lock().ok().and_then(|g| g.clone())
}

#[derive(Debug, Copy, Clone)]
pub enum ClipboardError {
    InitFailed,
    WriteFailed,
}

impl std::fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClipboardError::InitFailed => write!(f, "failed to initialize the clipboard"),
            ClipboardError::WriteFailed => write!(f, "failed to write to the clipboard"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{get_primary_content, write_to_primary};

    /// Verifies selection followed by middle-click paste round-trips via process-local `PRIMARY`.
    #[test]
    fn a_selection_is_what_a_middle_click_pastes() {
        write_to_primary("selected words").expect("parking PRIMARY cannot fail");
        assert_eq!(get_primary_content().as_deref(), Some("selected words"));
    }
}
