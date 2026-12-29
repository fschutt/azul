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

use super::super::common::{
    clipboard::{is_secret_mark, ClipboardCopy, Published, MAX_FLAVOR_BYTES},
    debug_server::LogCategory,
};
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

/// Writes every flavour of `copy` to the clipboard, and the marks of a secret with them.
pub fn write_copy(copy: &ClipboardCopy) -> Published {
    let payload = copy.payload();
    if payload.is_empty() {
        return Published::Refused;
    }
    with_clipboard(|| {
        // Empty once before writing multiple formats (`raw::set` clears on every call).
        if raw::empty().is_err() {
            return None;
        }
        let mut landed = Landed::default();
        for entry in payload.items() {
            let took = format_id(&entry.native)
                .is_some_and(|format| raw::set_without_clear(format, &entry.bytes).is_ok());
            landed.count(&entry.native, took);
        }
        Some(landed.answer())
    })
    .unwrap_or(Published::Refused)
}

/// The plain text among the formats of a copy.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum PlainText {
    /// A copied picture or file has none.
    #[default]
    NotInTheCopy,
    Landed,
    Lost,
}

/// What Windows took of a copy. The marks are formats like the text, but a clipboard with only the marks holds no copy. And a
/// text without its plain form cannot be pasted into every program: a cut must not delete it, whatever became of the formatted
/// one.
#[derive(Default)]
struct Landed {
    flavours: usize,
    lost_marks: usize,
    plain_text: PlainText,
}

impl Landed {
    fn count(&mut self, native: &str, took: bool) {
        match (is_secret_mark(Platform::Windows, native), took) {
            (false, true) => self.flavours += 1,
            (true, false) => self.lost_marks += 1,
            (false, false) | (true, true) => {}
        }
        if Flavor::from_windows_name(native) == Flavor::PlainText {
            self.plain_text = if took {
                PlainText::Landed
            } else {
                PlainText::Lost
            };
        }
    }

    const fn answer(&self) -> Published {
        match (self.plain_text, self.flavours, self.lost_marks) {
            (PlainText::Lost, _, _) | (_, 0, _) => Published::Refused,
            (PlainText::Landed | PlainText::NotInTheCopy, _, 0) => Published::Done,
            (PlainText::Landed | PlainText::NotInTheCopy, _, _) => Published::Unmarked,
        }
    }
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
    use crate::desktop::shell2::common::clipboard::secret_marks;

    /// A cut deletes its text only when the text landed: the marks of a secret alone are no copy. And a secret whose text
    /// landed without one of the marks is reported, a history may keep it.
    #[test]
    fn the_marks_of_a_secret_do_not_count_as_the_copied_text() {
        let answer = |text: bool, last_mark: bool| {
            let mut landed = Landed::default();
            landed.count("CF_UNICODETEXT", text);
            let marks = secret_marks(Platform::Windows);
            for (index, (mark, _)) in marks.iter().enumerate() {
                landed.count(mark, last_mark || index + 1 < marks.len());
            }
            landed.answer()
        };
        assert_eq!(answer(true, true), Published::Done);
        assert_eq!(answer(true, false), Published::Unmarked);
        assert_eq!(answer(false, true), Published::Refused);
    }

    /// Windows took the formatted text and refused the plain one (no memory for it, for example). Most programs paste the plain
    /// one, so a cut keeps its text.
    #[test]
    fn a_cut_is_refused_when_only_the_formatted_text_landed() {
        let answer = |formats: &[(&str, bool)]| {
            let mut landed = Landed::default();
            for (native, took) in formats {
                landed.count(native, *took);
            }
            landed.answer()
        };
        let (rich, html, plain) = ("Rich Text Format", "HTML Format", "CF_UNICODETEXT");
        assert_eq!(
            answer(&[(rich, true), (html, true), (plain, false)]),
            Published::Refused
        );
        assert_eq!(
            answer(&[(rich, false), (html, false), (plain, true)]),
            Published::Done
        );
        // A picture and a list of files have no plain text to wait for.
        assert_eq!(answer(&[("CF_DIB", true)]), Published::Done);
        assert_eq!(answer(&[("CF_HDROP", false)]), Published::Refused);
    }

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
