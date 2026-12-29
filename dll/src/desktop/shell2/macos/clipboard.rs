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
use objc2_app_kit::{NSPasteboard, NSPasteboardContentsOptions, NSPasteboardItem};
use objc2_foundation::{NSArray, NSData, NSString};
use rich_clipboard::{ClipboardItem, ClipboardPayload, Flavor, Platform};

use super::super::common::{
    clipboard::{
        is_secret_mark, secret_marks, ClipboardCopy, Published, Secrecy, MAX_FLAVOR_BYTES,
    },
    debug_server::LogCategory,
};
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

/// Puts `copy` on the general pasteboard, one `NSPasteboardItem` per item index.
///
/// A secret carries the mark that clipboard histories honour ([`secret_marks`]) and stays on this Mac: the shared clipboard
/// does not take it to the person's other devices.
pub fn write_copy(copy: &ClipboardCopy) -> Published {
    let payload = copy.payload();
    if payload.is_empty() {
        return Published::Refused;
    }
    // Publish all items in a single `writeObjects:` call so multi-item payloads
    // are written atomically as separate pasteboard items.
    let items = pasteboard_items(payload);
    if items.is_empty() {
        log_warn!(
            LogCategory::Resources,
            "[macOS] no representation of a {}-flavor payload could be set on a pasteboard item",
            payload.len()
        );
        return Published::Refused;
    }
    let answer = match copy.secrecy() {
        Secrecy::Ordinary => Published::Done,
        Secrecy::Secret if carries_the_mark(&items) => Published::Done,
        Secrecy::Secret => Published::Unmarked,
    };
    let objects: Vec<_> = items
        .into_iter()
        .map(ProtocolObject::from_retained)
        .collect();

    let pasteboard = NSPasteboard::generalPasteboard();
    // Both invalidate the previous owner and bump the change count.
    match copy.secrecy() {
        Secrecy::Ordinary => pasteboard.clearContents(),
        Secrecy::Secret => pasteboard
            .prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly),
    };
    if pasteboard.writeObjects(&NSArray::from_retained_slice(&objects)) {
        return answer;
    }
    log_warn!(
        LogCategory::Resources,
        "[macOS] the pasteboard rejected a {}-item write",
        objects.len()
    );
    Published::Refused
}

/// Whether one of `items` took every mark of a secret.
fn carries_the_mark(items: &[objc2::rc::Retained<NSPasteboardItem>]) -> bool {
    items.iter().any(|item| {
        let types: Vec<String> = item.types().iter().map(|ty| ty.to_string()).collect();
        secret_marks(Platform::MacOs)
            .iter()
            .all(|(mark, _)| types.iter().any(|ty| ty == mark))
    })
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
            // An item with nothing but the mark of a secret holds no copy.
            if item.setData_forType(&data, &ty) && !is_secret_mark(Platform::MacOs, &entry.native) {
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

#[cfg(test)]
mod tests {
    use azul_layout::managers::selection::ClipboardContent;

    use super::*;

    /// The items of a copied password carry the mark, those of an ordinary text do not. Only items: the pasteboard of the
    /// person at this Mac is not touched.
    #[test]
    fn the_item_of_a_copied_password_carries_the_mark() {
        for (concealed, marked) in [(true, true), (false, false)] {
            let copy = ClipboardCopy::of(&ClipboardContent {
                plain_text: "hunter2".into(),
                concealed,
                ..Default::default()
            })
            .expect("a text can be copied");
            assert_eq!(
                carries_the_mark(&pasteboard_items(copy.payload())),
                marked,
                "concealed: {concealed}"
            );
        }
    }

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
