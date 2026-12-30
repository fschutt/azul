//! iOS clipboard transport: `UIPasteboard` <-> [`ClipboardPayload`].
//!
//! Reuses macOS UTI flavor names (`Platform::MacOs`) while adapting to `UIPasteboard`'s model:
//! - Items are dictionaries (`NSArray<NSDictionary<NSString, NSData>>`) passed in one `setItems:`
//!   call (no `NSPasteboardItem` objects or `clearContents`/`declareTypes:`).
//! - Values are materialized eagerly (no promised types).
//! - Reads are triggered only by explicit paste actions (never speculative) to avoid iOS 14+
//!   paste banners; convenience properties (`string`, `image`, `url`) are avoided so multi-flavor
//!   payloads are preserved.

use objc::{
    class, msg_send,
    runtime::{Object, YES},
    sel, sel_impl,
};
use azul_layout::managers::clipboard::CopyReceipt;
use rich_clipboard::{ClipboardItem, ClipboardPayload, Platform};

use super::super::common::clipboard::{ClipboardCopy, Published, Secrecy, MAX_FLAVOR_BYTES};

/// How long iOS keeps a copied secret, in seconds: as long as the apps leave it on the clipboard of a desktop.
const SECRET_LASTS_SECONDS: f64 = 60.0;

#[link(name = "UIKit", kind = "framework")]
extern "C" {
    /// The keys of `setItems:options:` (iOS 10+), linked rather than rebuilt from their conventional values.
    static UIPasteboardOptionLocalOnly: *mut Object;
    static UIPasteboardOptionExpirationDate: *mut Object;
}

/// `[UIPasteboard generalPasteboard]`.
unsafe fn general() -> *mut Object {
    let cls = class!(UIPasteboard);
    msg_send![cls, generalPasteboard]
}

/// Copy an `NSString` into a Rust `String`.
unsafe fn ns_string_to_rust(s: *mut Object) -> Option<String> {
    if s.is_null() {
        return None;
    }
    let utf8: *const core::ffi::c_char = msg_send![s, UTF8String];
    if utf8.is_null() {
        return None;
    }
    Some(
        core::ffi::CStr::from_ptr(utf8)
            .to_string_lossy()
            .into_owned(),
    )
}

/// Build an autoreleased `NSString` from a Rust `&str`.
unsafe fn ns_string(s: &str) -> *mut Object {
    let cstr = std::ffi::CString::new(s).unwrap_or_default();
    let cls = class!(NSString);
    msg_send![cls, stringWithUTF8String: cstr.as_ptr()]
}

/// Read the general pasteboard as a typed payload.
pub fn read_payload() -> Option<ClipboardPayload> {
    unsafe {
        let pb = general();
        if pb.is_null() {
            return None;
        }
        // `items` holds one dictionary per pasteboard item (matching macOS `pasteboardItems`
        // rather than flattened `types`).
        let items: *mut Object = msg_send![pb, items];
        if items.is_null() {
            return None;
        }
        let item_count: usize = msg_send![items, count];
        if item_count == 0 {
            return None;
        }

        // Same constructor the macOS transport uses: iOS shares the UTI
        // vocabulary, so the payload is tagged MacOs and every flavor lookup
        // downstream resolves identically.
        let mut payload = ClipboardPayload::new(Platform::MacOs);
        for index in 0..item_count {
            let dict: *mut Object = msg_send![items, objectAtIndex: index];
            if dict.is_null() {
                continue;
            }
            let keys: *mut Object = msg_send![dict, allKeys];
            if keys.is_null() {
                continue;
            }
            let key_count: usize = msg_send![keys, count];
            for k in 0..key_count {
                let key: *mut Object = msg_send![keys, objectAtIndex: k];
                let Some(uti) = ns_string_to_rust(key) else {
                    continue;
                };
                let value: *mut Object = msg_send![dict, objectForKey: key];
                if value.is_null() {
                    continue;
                }
                // Convert `NSString` values alongside `NSData` so convenience `pasteboard.string`
                // writes from other apps still decode.
                let is_data: bool = msg_send![value, isKindOfClass: class!(NSData)];
                let bytes: Vec<u8> = if is_data {
                    let len: usize = msg_send![value, length];
                    if len as u64 > MAX_FLAVOR_BYTES {
                        continue;
                    }
                    let ptr: *const u8 = msg_send![value, bytes];
                    if ptr.is_null() {
                        continue;
                    }
                    core::slice::from_raw_parts(ptr, len).to_vec()
                } else {
                    let is_str: bool = msg_send![value, isKindOfClass: class!(NSString)];
                    if !is_str {
                        continue;
                    }
                    match ns_string_to_rust(value) {
                        Some(s) => s.into_bytes(),
                        None => continue,
                    }
                };
                payload.push(ClipboardItem::in_item(index, uti, bytes));
            }
        }
        if payload.is_empty() {
            None
        } else {
            Some(payload)
        }
    }
}

/// What iOS does with a copied secret: it stays on this device (the shared clipboard does not take it to a Mac), and iOS
/// takes it off the pasteboard when its time is over, also when this app does not run any more. iOS has no list of what was
/// copied before, so this is its whole mark. Null when one of the two cannot be said.
unsafe fn options_of_a_secret() -> *mut Object {
    let options: *mut Object = msg_send![class!(NSMutableDictionary), dictionary];
    let local_only: *mut Object = msg_send![class!(NSNumber), numberWithBool: YES];
    let end: *mut Object =
        msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: SECRET_LASTS_SECONDS];
    if options.is_null() || local_only.is_null() || end.is_null() {
        return core::ptr::null_mut();
    }
    let () = msg_send![options, setObject: local_only forKey: UIPasteboardOptionLocalOnly];
    let () = msg_send![options, setObject: end forKey: UIPasteboardOptionExpirationDate];
    options
}

/// Puts `copy` on the general pasteboard.
///
/// Every flavor of the fan-out is published, which is what makes a paste land
/// in Pages or Mail as styled text rather than flattened plain text.
///
/// `setItems:` returns nothing, so what was handed over is [`Published::NotYet`]. There is no question that answers it here:
/// `changeCount` goes up only at the end of the current event loop (its documentation says so), a comparison at this place would
/// refuse every copy. [`copy_outcome`] makes it in a later pass. And reading the items shows the person a notice, or a question,
/// when they are those of another app.
pub fn write_copy(copy: &ClipboardCopy) -> Published {
    let payload = copy.payload();
    unsafe {
        let pb = general();
        if pb.is_null() {
            return Published::Refused;
        }

        // Group entries by pasteboard item preserving `encode` preference order.
        let mut groups: Vec<Vec<&ClipboardItem>> = Vec::new();
        for entry in payload.items() {
            if groups.len() <= entry.item {
                groups.resize_with(entry.item + 1, Vec::new);
            }
            groups[entry.item].push(entry);
        }

        let array_cls = class!(NSMutableArray);
        let items: *mut Object = msg_send![array_cls, array];

        for group in &groups {
            let dict_cls = class!(NSMutableDictionary);
            let dict: *mut Object = msg_send![dict_cls, dictionary];
            let mut wrote_any = false;

            for entry in group {
                let data_cls = class!(NSData);
                let data: *mut Object = msg_send![
                    data_cls,
                    dataWithBytes: entry.bytes.as_ptr() as *const core::ffi::c_void
                    length: entry.bytes.len()
                ];
                if data.is_null() {
                    continue;
                }
                let key = ns_string(&entry.native);
                let () = msg_send![dict, setObject: data forKey: key];
                wrote_any = true;
            }

            // Skip items with no representable flavors to avoid advertising empty dictionaries.
            if wrote_any {
                let () = msg_send![items, addObject: dict];
            }
        }

        let count: usize = msg_send![items, count];
        if count == 0 {
            return Published::Refused;
        }
        let handed_over = Published::NotYet(change_count(pb));
        match copy.secrecy() {
            Secrecy::Ordinary => {
                let () = msg_send![pb, setItems: items];
                handed_over
            }
            Secrecy::Secret => {
                let options = options_of_a_secret();
                if options.is_null() {
                    let () = msg_send![pb, setItems: items];
                    return Published::Unmarked;
                }
                let () = msg_send![pb, setItems: items options: options];
                handed_over
            }
        }
    }
}

/// How often the content of the pasteboard was replaced since the device started: the receipt of a copy is this number from
/// before it. Asking for it reads no content, so iOS shows nothing.
unsafe fn change_count(pb: *mut Object) -> CopyReceipt {
    let count: isize = msg_send![pb, changeCount];
    CopyReceipt(count as u64)
}

/// What became of the copy whose receipt is the change count from before it: iOS took it when the number is another one now.
pub fn copy_outcome(before: CopyReceipt) -> Published {
    unsafe {
        let pb = general();
        if pb.is_null() {
            return Published::Refused;
        }
        if change_count(pb) == before {
            Published::NotYet(before)
        } else {
            Published::Done
        }
    }
}

/// Returns `true` if the general pasteboard contains string data (`UIPasteboard.hasStrings`).
///
/// Uses `hasStrings` rather than reading `string` (avoiding copying megabytes or triggering iOS 14+
/// paste banners / iOS 16+ permission prompts during `canPerformAction:` menu validation), and
/// queries live instead of caching so background changes are seen.
#[must_use]
pub fn has_text() -> bool {
    unsafe {
        let pb = general();
        if pb.is_null() {
            return false;
        }
        let has_strings: bool = msg_send![pb, hasStrings];
        has_strings
    }
}

pub fn get_clipboard_content() -> Option<String> {
    unsafe {
        let pb = general();
        if pb.is_null() {
            return None;
        }
        let s: *mut Object = msg_send![pb, string];
        ns_string_to_rust(s)
    }
}
