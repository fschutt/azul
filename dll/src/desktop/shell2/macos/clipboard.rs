//! macOS clipboard transport between `NSPasteboard` and [`ClipboardPayload`].
//!
//! Reads and writes `pasteboardItems` (not the pasteboard-level `types` /
//! `dataForType:` API, which only reaches the first item and drops additional
//! items in multi-file copies). Format decoding/encoding lives in `rich-clipboard`
//! via `shell2/common/clipboard.rs`.
//!
//! Notable AppKit quirks handled here: lazy promises where `dataForType:`
//! returns nil are skipped; modern UTIs and their legacy twins resolve to the
//! same `Flavor` so per-item dedup drops duplicate spellings; and `-[NSData length]`
//! is checked before copying bytes so oversized flavors are skipped cheaply.

use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem};
use objc2_foundation::{NSArray, NSData, NSString};
use rich_clipboard::{ClipboardItem, ClipboardPayload, Flavor, Platform};

use super::super::common::{clipboard::MAX_FLAVOR_BYTES, debug_server::LogCategory};
use crate::log_warn;

/// Read every flavor on the general pasteboard, returning `None` if empty or unreachable.
pub fn read_payload() -> Option<ClipboardPayload> {
    let pasteboard = NSPasteboard::generalPasteboard();
    let mut payload = ClipboardPayload::new(Platform::MacOs);

    // Walk `pasteboardItems` even for single-item copies to keep one code path.
    let items = pasteboard.pasteboardItems()?;
    for (index, item) in items.iter().enumerate() {
        read_item(&item, index, &mut payload);
    }

    (!payload.is_empty()).then_some(payload)
}

/// Every representation of one pasteboard item, deduped by resolved flavor.
fn read_item(item: &NSPasteboardItem, index: usize, payload: &mut ClipboardPayload) {
    // Deduplicate per item rather than across the whole payload so multi-item
    // copies (such as multiple `public.file-url` items) keep every item.
    let mut seen: Vec<String> = Vec::new();

    for ty in item.types().iter() {
        let native = ty.to_string();
        // `Flavor::Other` carries the native name, so two unrecognised types
        // never collide with each other; two spellings of a known flavor do.
        let flavor = Flavor::from_uti(&native);
        let key = flavor_key(flavor, &native);
        if seen.iter().any(|s| *s == key) {
            continue;
        }

        let Some(data) = item.dataForType(&ty) else {
            // A promise the owner declined. Normal — do not warn.
            continue;
        };
        let Some(bytes) = take_bytes(&data, &native) else {
            continue;
        };

        seen.push(key);
        payload.push(ClipboardItem::in_item(index, native, bytes));
    }
}

/// A stable identity for "this flavor", for the dedupe.
fn flavor_key(flavor: Flavor<'_>, native: &str) -> String {
    match flavor {
        // Unrecognised: the native name IS the identity.
        Flavor::Other(_) => format!("other:{native}"),
        known => format!("{known:?}"),
    }
}

/// Copy an `NSData` out unless its byte length exceeds the per-flavor cap.
///
/// Checking `NSData::length` before `to_vec()` avoids allocating oversized
/// representations and lets decoding fall through to smaller flavors.
fn take_bytes(data: &NSData, native: &str) -> Option<Vec<u8>> {
    let len = data.len() as u64;
    if len > MAX_FLAVOR_BYTES {
        log_warn!(
            LogCategory::Resources,
            "[macOS] skipping pasteboard flavor `{native}`: {len} bytes exceeds the \
             {MAX_FLAVOR_BYTES}-byte cap"
        );
        return None;
    }
    Some(data.to_vec())
}

/// Publish a payload to the general pasteboard, creating one `NSPasteboardItem` per item index.
///
/// Returns `false` if empty or rejected (`CutToClipboard` gates text deletion on this).
pub fn write_payload(payload: &ClipboardPayload) -> bool {
    if payload.is_empty() {
        return false;
    }
    // Publish all items in a single `writeObjects:` call so multi-item payloads
    // are written atomically as separate pasteboard items.
    let objects: Vec<_> = pasteboard_items(payload)
        .into_iter()
        .map(ProtocolObject::from_retained)
        .collect();
    if objects.is_empty() {
        log_warn!(
            LogCategory::Resources,
            "[macOS] no representation of a {}-flavor payload could be set on a pasteboard item",
            payload.len()
        );
        return false;
    }

    let pasteboard = NSPasteboard::generalPasteboard();
    // `clearContents` invalidates the previous owner and bumps the change count.
    pasteboard.clearContents();
    let written = pasteboard.writeObjects(&NSArray::from_retained_slice(&objects));
    if !written {
        log_warn!(
            LogCategory::Resources,
            "[macOS] the pasteboard rejected a {}-item write",
            objects.len()
        );
    }
    written
}

/// Build `NSPasteboardItem` objects grouped by item index in representation order
/// (`os_drag` shares this helper; items with zero representations are omitted).
pub(super) fn pasteboard_items(
    payload: &ClipboardPayload,
) -> Vec<objc2::rc::Retained<NSPasteboardItem>> {
    let mut groups: Vec<Vec<&ClipboardItem>> = Vec::new();
    for entry in payload.items() {
        if groups.len() <= entry.item {
            groups.resize_with(entry.item + 1, Vec::new);
        }
        groups[entry.item].push(entry);
    }
    let mut items = Vec::with_capacity(groups.len());
    for group in &groups {
        let item = NSPasteboardItem::new();
        let mut any = false;
        for entry in group {
            let ty = NSString::from_str(&entry.native);
            let data = NSData::with_bytes(&entry.bytes);
            if item.setData_forType(&data, &ty) {
                any = true;
            }
        }
        if any {
            items.push(item);
        }
    }
    items
}

/// Read the pasteboard as plain text via [`read_payload`] (supports RTF/HTML fallbacks).
pub fn get_clipboard_content() -> Option<String> {
    let payload = read_payload()?;
    rich_clipboard::decode_payload(&payload)
        .ok()?
        .plain_text()
        .map(str::to_owned)
}

/// Write a plain string to the pasteboard.
pub fn write_to_clipboard(text: &str) -> Result<(), ClipboardError> {
    let payload = rich_clipboard::encode(
        &rich_clipboard::RichItem::Text(text.to_owned()),
        Platform::MacOs,
    )
    .map_err(|_| ClipboardError::WriteError)?;
    if write_payload(&payload) {
        Ok(())
    } else {
        Err(ClipboardError::WriteError)
    }
}

/// Errors that can occur during macOS clipboard operations.
#[derive(Debug, Copy, Clone)]
pub enum ClipboardError {
    /// The pasteboard refused every representation of the payload.
    WriteError,
}

impl core::fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::WriteError => write!(f, "the macOS pasteboard rejected the write"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Modern UTIs and their legacy twins on the same item share one dedupe key.
    #[test]
    fn legacy_uti_twins_share_one_key() {
        let modern = Flavor::from_uti("public.rtf");
        let legacy = Flavor::from_uti("NeXT Rich Text Format v1.0 pasteboard type");
        assert_eq!(modern, legacy, "the registry must resolve both to Rtf");
        assert_eq!(
            flavor_key(modern, "public.rtf"),
            flavor_key(legacy, "NeXT Rich Text Format v1.0 pasteboard type"),
            "two spellings of one flavor must dedupe against each other"
        );
    }

    /// Distinct `Flavor::Other` UTIs retain their native type names so they do not collide.
    #[test]
    fn unrecognised_flavors_keep_their_own_identity() {
        let a = "com.example.private-one";
        let b = "com.example.private-two";
        assert_ne!(
            flavor_key(Flavor::from_uti(a), a),
            flavor_key(Flavor::from_uti(b), b)
        );
    }

    /// Multi-item payloads group into one `NSPasteboardItem` per item index.
    #[test]
    fn a_file_list_encodes_to_one_item_per_file() {
        let files = rich_clipboard::FileList::of_paths(["/tmp/a.txt", "/tmp/b.txt", "/tmp/c.txt"]);
        let payload =
            rich_clipboard::encode(&rich_clipboard::RichItem::Files(files), Platform::MacOs)
                .expect("a file list is publishable on macOS");

        assert_eq!(
            payload.item_count(),
            3,
            "three files must become three pasteboard items"
        );
        for index in 0..3 {
            assert!(
                payload
                    .group(index)
                    .any(|i| Flavor::from_uti(&i.native) == Flavor::FileList),
                "item {index} must carry a file URL"
            );
        }
    }
}
