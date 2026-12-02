//! Windows clipboard transport between the Win32 clipboard and [`ClipboardPayload`].
//!
//! Uses `clipboard-win`'s `raw` API rather than typed single-format helpers to transport
//! multi-flavor payloads without decoding format contents here (`rich-clipboard` handles codecs).
//!
//! - Clipboard access goes through [`with_clipboard`] with bounded retries and RAII close.
//! - Multi-format writes empty once before looping with `set_without_clear`.
//! - Predefined formats map via [`WindowsFormat::name`]; only registered formats query Win32 names.
//! - Handle-based formats (`CF_BITMAP`, `CF_ENHMETAFILE`) are skipped because `GlobalSize` is invalid.
//! - `GlobalSize` is checked before copying to skip oversized flavors cheaply.
//! - Untested on live Windows Win32; verify carefully on first Windows run.

use clipboard_win::{formats, raw, Clipboard};
use rich_clipboard::{ClipboardItem, ClipboardPayload, Flavor, Platform};

use super::super::common::{clipboard::MAX_FLAVOR_BYTES, debug_server::LogCategory};
use crate::{log_debug, log_warn};

/// Maximum `OpenClipboard` retries (~tens of ms worst case on the UI thread) so transient
/// locks from other apps succeed without stalling the frame loop.
const OPEN_ATTEMPTS: usize = 10;

/// Clipboard formats holding GDI/metafile handles rather than global memory blocks
/// (`GlobalSize` is meaningless; decoding requires `GetDIBits`/`GetEnhMetaFileBits`).
const HANDLE_FORMATS: &[u32] = &[
    formats::CF_BITMAP,
    formats::CF_ENHMETAFILE,
    formats::CF_METAFILEPICT,
    formats::CF_PALETTE,
    formats::CF_OWNERDISPLAY,
];

/// Run `f` with the clipboard open, closing it afterwards.
fn with_clipboard<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    // `Clipboard`'s Drop calls CloseClipboard, so an early return inside `f`
    // cannot leak the global lock.
    let _guard = Clipboard::new_attempts(OPEN_ATTEMPTS).ok()?;
    f()
}

/// Read every format currently on the clipboard.
///
/// `None` for an empty or unreachable clipboard.
pub fn read_payload() -> Option<ClipboardPayload> {
    with_clipboard(|| {
        let mut payload = ClipboardPayload::new(Platform::Windows);
        // Windows has one selection with many formats and no notion of items,
        // so everything belongs to item 0.
        for format in raw::EnumFormats::new() {
            if HANDLE_FORMATS.contains(&format) {
                log_debug!(
                    LogCategory::Resources,
                    "[Windows] skipping clipboard format {format}: a handle, not bytes"
                );
                continue;
            }
            let Some(native) = format_name(format) else {
                continue;
            };
            // Query GlobalSize before copying payload bytes.
            let size = raw::size(format).map_or(0, |s| s.get() as u64);
            if size > MAX_FLAVOR_BYTES {
                log_warn!(
                    LogCategory::Resources,
                    "[Windows] skipping clipboard format `{native}`: {size} bytes exceeds the \
                     {MAX_FLAVOR_BYTES}-byte cap"
                );
                continue;
            }

            let mut bytes = Vec::new();
            if raw::get_vec(format, &mut bytes).is_err() || bytes.is_empty() {
                // A format that is advertised but not readable — a delayed
                // render whose owner declined. Normal; skip it.
                continue;
            }
            payload.push(ClipboardItem::new(native, bytes));
        }
        (!payload.is_empty()).then_some(payload)
    })
}

/// Resolves the canonical flavor name expected by `Flavor::from_windows_name`.
///
/// Uses predefined `CF_*` names from the registry first, falling back to Win32 registered
/// format names (`None` for unnamed predefined formats).
fn format_name(format: u32) -> Option<String> {
    use rclip_core::flavor::WindowsFormat;

    if let Some(name) = WindowsFormat::Predefined(format).name() {
        return Some(name.to_owned());
    }
    // Unnamed predefined IDs below CF_MAX are not registered formats; avoid inventing names.
    raw::format_name_big(format)
}

/// Writes all payload flavors to the clipboard, returning `true` if at least one succeeded
/// (used by `CutToClipboard` before deleting selected text).
pub fn write_payload(payload: &ClipboardPayload) -> bool {
    if payload.is_empty() {
        return false;
    }
    with_clipboard(|| {
        // Empty once before writing multiple formats (`raw::set` clears on every call).
        if raw::empty().is_err() {
            return None;
        }
        let mut written = 0usize;
        for entry in payload.items() {
            let Some(format) = format_id(&entry.native) else {
                continue;
            };
            if raw::set_without_clear(format, &entry.bytes).is_ok() {
                written += 1;
            }
        }
        (written > 0).then_some(())
    })
    .is_some()
}

/// Resolves a payload flavor name to its Win32 format ID, registering custom names
/// idempotently via `RegisterClipboardFormat`.
fn format_id(native: &str) -> Option<u32> {
    use rclip_core::flavor::WindowsFormat;

    match Flavor::from_windows_name(native).windows() {
        Some(WindowsFormat::Predefined(id)) => Some(id),
        Some(WindowsFormat::Registered(name)) => raw::register_format(name).map(|id| id.get()),
        // An identifier the registry does not know — a private format carried
        // through verbatim by `RichItem::Unknown`. Register it under the name
        // it arrived with.
        None => raw::register_format(native).map(|id| id.get()),
    }
}

/// Write text to the Windows system clipboard.
pub fn write_to_clipboard(text: &str) -> Result<(), ()> {
    let payload = rich_clipboard::encode(
        &rich_clipboard::RichItem::Text(text.to_owned()),
        Platform::Windows,
    )
    .map_err(|_| ())?;
    if write_payload(&payload) {
        Ok(())
    } else {
        Err(())
    }
}

/// Reads plain text via [`read_payload`] so RTF/`CF_HTML`-only clipboards also decode.
pub fn get_clipboard_content() -> Option<String> {
    let payload = read_payload()?;
    rich_clipboard::decode_payload(&payload)
        .ok()?
        .plain_text()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ensures predefined format names round-trip with `Flavor::from_windows_name`
    /// (fails if `format_name_big` runs before registry lookup, where `CF_DIB` yields `None`).
    #[test]
    fn predefined_format_names_round_trip_through_the_registry() {
        for (id, flavor) in [
            (formats::CF_UNICODETEXT, Flavor::PlainText),
            (formats::CF_DIB, Flavor::Dib),
            (formats::CF_DIBV5, Flavor::DibV5),
            (formats::CF_HDROP, Flavor::FileList),
        ] {
            let name = super::format_name(id).expect("a predefined format must have a name");
            assert_eq!(
                Flavor::from_windows_name(&name),
                flavor,
                "{name} did not resolve back to the flavor it names"
            );
        }
    }

    /// Ensures handle-backed formats are never read via `GlobalSize` as raw byte blocks.
    #[test]
    fn handle_formats_are_not_byte_formats() {
        assert!(HANDLE_FORMATS.contains(&formats::CF_BITMAP));
        assert!(HANDLE_FORMATS.contains(&formats::CF_ENHMETAFILE));
        // CF_DIB *is* bytes and must not be in the list — it is the format
        // rclip-dib decodes.
        assert!(!HANDLE_FORMATS.contains(&formats::CF_DIB));
    }
}
