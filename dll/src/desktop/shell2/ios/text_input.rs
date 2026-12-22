//! `UITextInput` conformance for iOS IME composition, selection handles, edit menu, and dictation.
//!
//! Models the focused document as `committed[..caret] + preedit + committed[caret..]` with
//! UTF-16 offsets in `AzulTextPosition` / `AzulTextRange` (matching `NSString` and `NSRange`),
//! bridging to engine UTF-8 byte offsets via `azul_layout::window::{utf16_offset_to_byte,
//! byte_offset_to_utf16, utf16_range_to_bytes}`.
//!
//! Preedit is spliced inline so `textInRange:` agrees with `markedTextRange`. All positions are
//! clamped into `0..=len`, ranges are normalized on construction, and non-null protocol methods
//! never return nil when unfocused because UIKit treats unexpected nil as fatal.

use objc::{
    class,
    declare::ClassDecl,
    msg_send,
    rc::WeakPtr,
    runtime::{Class, Object, Sel},
    sel, sel_impl, Encode, Encoding,
};

use azul_core::{dom::DomNodeId, selection::Selection};
use azul_layout::window::{byte_offset_to_utf16, utf16_offset_to_byte, utf16_range_to_bytes};

use super::{azul_ios_window, ns_string_to_rust, settle, CGPoint, CGRect, CGSize, IOSWindow};
use crate::{
    desktop::shell2::{
        android_core::{
            ime::{ime_news, ImeMirror, ImeNews},
            ime_edit::{
                apply_edit, delete_selected, hints_of, is_line_break, is_password, keep_marked_text, mirror_of, preedit, Composition,
                FieldNumber, ImeEdit,
            },
        },
        common::{
            debug_server::LogCategory,
            event::PlatformWindow,
            ios_logic::{keyboard_traits, one_character_around, position_from_offset, text_with, utf16_len, KeyboardTraits},
        },
    },
    log_debug,
};

/// `NSRange` (`NSUInteger` = 64-bit on iOS targets); `Encode` must match `{_NSRange=QQ}` so the
/// ObjC runtime marshals `setMarkedText:selectedRange:` properly.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NSRange {
    pub location: u64,
    pub length: u64,
}

unsafe impl Encode for NSRange {
    fn encode() -> Encoding {
        unsafe { Encoding::from_str("{_NSRange=QQ}") }
    }
}

/// Fallback zero rectangle when no editable node is focused.
const ZERO_RECT: CGRect = CGRect {
    origin: CGPoint { x: 0.0, y: 0.0 },
    size: CGSize {
        width: 0.0,
        height: 0.0,
    },
};

/// Allocates an autoreleased `NSString` from a UTF-8 Rust `&str`.
unsafe fn ns_string(s: &str) -> *mut Object {
    let bytes = s.as_bytes();
    let cls = class!(NSString);
    let obj: *mut Object = msg_send![
        cls,
        stringWithBytes: bytes.as_ptr()
                 length: bytes.len()
               encoding: 4usize // NSUTF8StringEncoding
    ];
    obj
}

const POSITION_IVAR: &str = "azOffset";
const RANGE_START_IVAR: &str = "azStart";
const RANGE_END_IVAR: &str = "azEnd";

/// `NSComparisonResult`.
const ORDERED_ASCENDING: i64 = -1;
const ORDERED_SAME: i64 = 0;
const ORDERED_DESCENDING: i64 = 1;

/// `UITextLayoutDirection` -- the first four values alias `UITextStorageDirection`.
const DIRECTION_RIGHT: i64 = 0;
const DIRECTION_LEFT: i64 = 1;
const DIRECTION_UP: i64 = 2;
const DIRECTION_DOWN: i64 = 3;

/// `NSWritingDirection.natural`.
const WRITING_DIRECTION_NATURAL: i64 = -1;

// Document state

/// Returns the focused node's text with preedit spliced at the caret and its optional byte range.
fn document(window: &IOSWindow) -> (String, Option<(usize, usize)>) {
    // Shared engine document layout matching macOS NSTextInputClient.
    window
        .common
        .layout_window
        .as_ref()
        .map_or((String::new(), None), |lw| lw.ime_document())
}

fn document_len(window: &IOSWindow) -> usize {
    document(window).0.len()
}

// AzulTextPosition / AzulTextRange

/// Returns `None` if class registration failed (unique name resolution is handled by [`super::declare_class`]).
fn position_class() -> Option<&'static Class> {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    static mut CLS: *const Class = core::ptr::null();
    ONCE.call_once(|| unsafe {
        let Some(mut decl) = super::declare_class("AzulTextPosition", class!(UITextPosition))
        else {
            return;
        };
        decl.add_ivar::<i64>(POSITION_IVAR);
        CLS = decl.register();
    });
    // SAFETY: a registered class is never freed; null when it could not be declared.
    unsafe { CLS.as_ref() }
}

fn range_class() -> Option<&'static Class> {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    static mut CLS: *const Class = core::ptr::null();
    ONCE.call_once(|| unsafe {
        let Some(mut decl) = super::declare_class("AzulTextRange", class!(UITextRange)) else {
            return;
        };
        decl.add_ivar::<i64>(RANGE_START_IVAR);
        decl.add_ivar::<i64>(RANGE_END_IVAR);
        // `start`, `end` and `isEmpty` are the three readonly properties
        // UITextRange declares. UIKit reads them constantly.
        decl.add_method(
            sel!(start),
            range_start as extern "C" fn(&Object, Sel) -> *mut Object,
        );
        decl.add_method(
            sel!(end),
            range_end as extern "C" fn(&Object, Sel) -> *mut Object,
        );
        decl.add_method(
            sel!(isEmpty),
            range_is_empty as extern "C" fn(&Object, Sel) -> bool,
        );
        CLS = decl.register();
    });
    // SAFETY: a registered class is never freed; null when it could not be declared.
    unsafe { CLS.as_ref() }
}

/// Allocates an autoreleased `AzulTextPosition` (always non-nil when registration succeeded, as UIKit requires).
fn make_position(offset: usize) -> *mut Object {
    unsafe {
        let Some(cls) = position_class() else {
            return core::ptr::null_mut();
        };
        let obj: *mut Object = msg_send![cls, alloc];
        let obj: *mut Object = msg_send![obj, init];
        if obj.is_null() {
            return obj;
        }
        let ob: &mut Object = &mut *obj;
        ob.set_ivar::<i64>(POSITION_IVAR, i64::try_from(offset).unwrap_or(i64::MAX));
        msg_send![obj, autorelease]
    }
}

/// Creates a UTF-16 `AzulTextRange` from UTF-8 byte offsets in `text`.
fn make_range_at_bytes(text: &str, start: usize, end: usize) -> *mut Object {
    make_range(
        byte_offset_to_utf16(text, start),
        byte_offset_to_utf16(text, end),
    )
}

/// `make_range` in UTF-16 units.
fn make_range(start: usize, end: usize) -> *mut Object {
    // Normalize reversed selection bounds from backward UIKit drags.
    let (start, end) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    unsafe {
        let Some(cls) = range_class() else {
            return core::ptr::null_mut();
        };
        let obj: *mut Object = msg_send![cls, alloc];
        let obj: *mut Object = msg_send![obj, init];
        if obj.is_null() {
            return obj;
        }
        let ob: &mut Object = &mut *obj;
        ob.set_ivar::<i64>(RANGE_START_IVAR, i64::try_from(start).unwrap_or(i64::MAX));
        ob.set_ivar::<i64>(RANGE_END_IVAR, i64::try_from(end).unwrap_or(i64::MAX));
        // Autoreleased, like `make_position`.
        msg_send![obj, autorelease]
    }
}

/// Reads a position's UTF-16 offset (`None` for nil or foreign objects to prevent invalid ivar reads).
unsafe fn position_offset(pos: *mut Object) -> Option<usize> {
    if pos.is_null() {
        return None;
    }
    let cls = position_class()?;
    let is_ours: bool = msg_send![pos, isKindOfClass: cls];
    if !is_ours {
        return None;
    }
    let v: i64 = *(*pos).get_ivar::<i64>(POSITION_IVAR);
    usize::try_from(v).ok()
}

/// A range's bounds in UTF-16 units.
unsafe fn range_bounds(range: *mut Object) -> Option<(usize, usize)> {
    if range.is_null() {
        return None;
    }
    let cls = range_class()?;
    let is_ours: bool = msg_send![range, isKindOfClass: cls];
    if !is_ours {
        return None;
    }
    let s: i64 = *(*range).get_ivar::<i64>(RANGE_START_IVAR);
    let e: i64 = *(*range).get_ivar::<i64>(RANGE_END_IVAR);
    Some((usize::try_from(s).ok()?, usize::try_from(e).ok()?))
}

extern "C" fn range_start(this: &Object, _cmd: Sel) -> *mut Object {
    let v: i64 = unsafe { *this.get_ivar::<i64>(RANGE_START_IVAR) };
    make_position(usize::try_from(v).unwrap_or(0))
}

extern "C" fn range_end(this: &Object, _cmd: Sel) -> *mut Object {
    let v: i64 = unsafe { *this.get_ivar::<i64>(RANGE_END_IVAR) };
    make_position(usize::try_from(v).unwrap_or(0))
}

extern "C" fn range_is_empty(this: &Object, _cmd: Sel) -> bool {
    unsafe {
        let s: i64 = *this.get_ivar::<i64>(RANGE_START_IVAR);
        let e: i64 = *this.get_ivar::<i64>(RANGE_END_IVAR);
        s == e
    }
}

// UITextInput: reading and writing text

extern "C" fn text_in_range(_this: &Object, _cmd: Sel, range: *mut Object) -> *mut Object {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return unsafe { ns_string("") };
    };
    let Some((start, end)) = (unsafe { range_bounds(range) }) else {
        return unsafe { ns_string("") };
    };
    let (text, _) = document(window);
    // UTF-16 units to bytes: always a character boundary, so the slice cannot panic.
    let start = utf16_offset_to_byte(&text, start);
    let end = utf16_offset_to_byte(&text, end).max(start);
    unsafe { ns_string(&text[start..end]) }
}

extern "C" fn replace_range_with_text(
    _this: &Object,
    _cmd: Sel,
    range: *mut Object,
    text: *mut Object,
) {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return;
    };
    let replacement = unsafe { ns_string_to_rust(text) };
    let Some((start16, end16)) = (unsafe { range_bounds(range) }) else {
        return;
    };
    let document_text = document(window).0;
    let doc_len = document_text.len();
    // The range is in UTF-16 units; the engine takes bytes.
    let start = utf16_offset_to_byte(&document_text, start16);
    let end = utf16_offset_to_byte(&document_text, end16).max(start);
    let expected = text_with(&document_text, (start, end), &replacement);
    if let Some(lw) = window.common.layout_window.as_mut() {
        if lw.set_focused_selection_from_byte_range(start, end) {
            delete_selected(lw);
            if !replacement.is_empty() {
                let _ = lw.record_text_input(&replacement);
            }
        } else if end >= doc_len && start <= doc_len {
            // Fallback when selection fails on a trailing range: delete one Unicode scalar per character, then insert.
            if let Some(focused) = lw.focus_manager.get_focused_node().copied() {
                for _ in 0..document_text[start..end].chars().count() {
                    lw.delete_selection(focused, false);
                }
                if !replacement.is_empty() {
                    let _ = lw.record_text_input(&replacement);
                }
            }
        } else {
            // No live editable to select in - the correction is lost rather
            // than applied at the wrong place, which is still the right trade.
            log_debug!(
                LogCategory::Input,
                "[iOS] replaceRange {}..{}: no focused editable to select in",
                start,
                end
            );
        }
    }
    let result = window.process_window_events(0);
    settle(window, result);
    window.ime.wrote(expected);
}

// Selection and marked text

extern "C" fn selected_text_range(_this: &Object, _cmd: Sel) -> *mut Object {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return core::ptr::null_mut();
    };
    let (text, _) = document(window);
    let Some(lw) = window.common.layout_window.as_ref() else {
        return core::ptr::null_mut();
    };
    // Return nil when unfocused per UITextInput nullability contract.
    if lw.focus_manager.get_focused_node().is_none() {
        return core::ptr::null_mut();
    }
    // Return the live selection range, falling back to a caret at document end so IME queries stay active.
    match lw.focused_selection_byte_range() {
        Some((start, end)) => make_range_at_bytes(&text, start, end),
        None => {
            let caret = text.len();
            make_range_at_bytes(&text, caret, caret)
        }
    }
}

extern "C" fn set_selected_text_range(_this: &Object, _cmd: Sel, range: *mut Object) {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return;
    };
    // Resolve byte offsets against the shaped layout via set_focused_selection_from_byte_range.
    let Some((start16, end16)) = (unsafe { range_bounds(range) }) else {
        return;
    };
    let text = document(window).0;
    let start = utf16_offset_to_byte(&text, start16);
    let end = utf16_offset_to_byte(&text, end16).max(start);
    let changed = window
        .common
        .layout_window
        .as_mut()
        .is_some_and(|lw| lw.set_focused_selection_from_byte_range(start, end));
    if changed {
        let result = window.process_window_events(0);
        settle(window, result);
        window.ime.wrote(None);
    }
}

extern "C" fn marked_text_range(_this: &Object, _cmd: Sel) -> *mut Object {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return core::ptr::null_mut();
    };
    // nil = "no composition open", which is what UIKit expects and is why
    // this one is nullable in the header.
    let (text, marked) = document(window);
    match marked {
        Some((start, end)) => make_range_at_bytes(&text, start, end),
        None => core::ptr::null_mut(),
    }
}

extern "C" fn marked_text_style(_this: &Object, _cmd: Sel) -> *mut Object {
    // nil = "style the marked text however you normally would". Returning an
    // empty dictionary instead would suppress the preedit underline, which is
    // the one piece of UI that tells the user a composition is open.
    core::ptr::null_mut()
}

extern "C" fn set_marked_text_style(_this: &Object, _cmd: Sel, _style: *mut Object) {}

/// Updates the active IME composition (`setMarkedText:selectedRange:`).
extern "C" fn set_marked_text(
    _this: &Object,
    _cmd: Sel,
    marked_text: *mut Object,
    selected_range: NSRange,
) {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return;
    };
    let text = unsafe { ns_string_to_rust(marked_text) };
    window.snapshot_window_state_baseline("ios.set_marked_text");
    if let Some(lw) = window.common.layout_window.as_mut() {
        if text.is_empty() {
            lw.ime_cancel();
        } else {
            // A composition that opens takes the place of the selected text.
            if preedit(lw).is_none() {
                delete_selected(lw);
            }
            // `selectedRange` is relative to the marked text in UTF-16 units; the engine takes bytes.
            let location = usize::try_from(selected_range.location).unwrap_or(usize::MAX);
            let length = usize::try_from(selected_range.length).unwrap_or(0);
            let (begin, end) = utf16_range_to_bytes(&text, location, length);
            lw.ime_set_preedit(
                text,
                i32::try_from(begin).unwrap_or(i32::MAX),
                i32::try_from(end).unwrap_or(i32::MAX),
            );
        }
    }
    let result = window.process_window_events(0);
    settle(window, result);
    window.ime.wrote(None);
}

/// `unmarkText`: the composition ends and its text stays.
extern "C" fn unmark_text(_this: &Object, _cmd: Sel) {
    if let Some(window) = unsafe { azul_ios_window() } {
        keep_marked_text(window, settle);
        window.ime.wrote(None);
    }
}

// Positions and ranges

extern "C" fn beginning_of_document(_this: &Object, _cmd: Sel) -> *mut Object {
    make_position(0)
}

extern "C" fn end_of_document(_this: &Object, _cmd: Sel) -> *mut Object {
    let len = unsafe { azul_ios_window() }.map_or(0, |w| utf16_len(&document(w).0));
    make_position(len)
}

extern "C" fn text_range_from_position_to_position(
    _this: &Object,
    _cmd: Sel,
    from: *mut Object,
    to: *mut Object,
) -> *mut Object {
    unsafe {
        match (position_offset(from), position_offset(to)) {
            (Some(a), Some(b)) => make_range(a, b),
            _ => core::ptr::null_mut(),
        }
    }
}

extern "C" fn position_from_position_offset(
    _this: &Object,
    _cmd: Sel,
    position: *mut Object,
    offset: i64,
) -> *mut Object {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return core::ptr::null_mut();
    };
    let Some(base) = (unsafe { position_offset(position) }) else {
        return core::ptr::null_mut();
    };
    let (text, _) = document(window);
    // In UTF-16 units, as UIKit measures. Out of bounds returns nil, which the header allows and
    // UIKit relies on to discover where the document ends. Saturating to the end instead would
    // make it walk forever.
    match position_from_offset(&text, base, offset) {
        Some(target) => make_position(target),
        None => core::ptr::null_mut(),
    }
}

extern "C" fn position_from_position_in_direction_offset(
    this: &Object,
    cmd: Sel,
    position: *mut Object,
    direction: i64,
    offset: i64,
) -> *mut Object {
    // Treat vertical directions as horizontal moves so UIKit does not mistake nil for end-of-document.
    let signed = match direction {
        DIRECTION_LEFT | DIRECTION_UP => -offset,
        DIRECTION_RIGHT | DIRECTION_DOWN => offset,
        _ => offset,
    };
    position_from_position_offset(this, cmd, position, signed)
}

extern "C" fn compare_position_to_position(
    _this: &Object,
    _cmd: Sel,
    a: *mut Object,
    b: *mut Object,
) -> i64 {
    unsafe {
        match (position_offset(a), position_offset(b)) {
            (Some(x), Some(y)) if x < y => ORDERED_ASCENDING,
            (Some(x), Some(y)) if x > y => ORDERED_DESCENDING,
            _ => ORDERED_SAME,
        }
    }
}

extern "C" fn offset_from_position_to_position(
    _this: &Object,
    _cmd: Sel,
    from: *mut Object,
    to: *mut Object,
) -> i64 {
    unsafe {
        match (position_offset(from), position_offset(to)) {
            (Some(a), Some(b)) => i64::try_from(b).unwrap_or(0) - i64::try_from(a).unwrap_or(0),
            _ => 0,
        }
    }
}

extern "C" fn position_within_range_farthest_in_direction(
    _this: &Object,
    _cmd: Sel,
    range: *mut Object,
    direction: i64,
) -> *mut Object {
    let Some((start, end)) = (unsafe { range_bounds(range) }) else {
        return core::ptr::null_mut();
    };
    match direction {
        DIRECTION_LEFT | DIRECTION_UP => make_position(start),
        _ => make_position(end),
    }
}

extern "C" fn character_range_by_extending_position_in_direction(
    _this: &Object,
    _cmd: Sel,
    position: *mut Object,
    direction: i64,
) -> *mut Object {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return core::ptr::null_mut();
    };
    let Some(base) = (unsafe { position_offset(position) }) else {
        return core::ptr::null_mut();
    };
    let (text, _) = document(window);
    // Step by one Unicode scalar from a clamped char boundary (UIKit may pass stale offsets after edits).
    let toward_start = matches!(direction, DIRECTION_LEFT | DIRECTION_UP);
    let base_byte = utf16_offset_to_byte(&text, base);
    let (start, end) = one_character_around(&text, base_byte, toward_start);
    make_range_at_bytes(&text, start, end)
}

// Writing direction

extern "C" fn base_writing_direction_for_position(
    _this: &Object,
    _cmd: Sel,
    _position: *mut Object,
    _direction: i64,
) -> i64 {
    // `natural` defers to the paragraph's own resolved direction, which the
    // engine already computes during shaping. Reporting a hard LTR here would
    // put the caret on the wrong side of Arabic and Hebrew text.
    WRITING_DIRECTION_NATURAL
}

extern "C" fn set_base_writing_direction_for_range(
    _this: &Object,
    _cmd: Sel,
    _direction: i64,
    _range: *mut Object,
) {
    // No per-range writing-direction override; ignoring is valid per UITextInput.
}

// Geometry queries (caret, selection, candidate window, hit testing)

extern "C" fn first_rect_for_range(_this: &Object, _cmd: Sel, range: *mut Object) -> CGRect {
    // Resolve per-glyph bounds for IME candidate window placement.
    let bounds = unsafe { range_bounds(range) };
    let rect = bounds.and_then(|(start16, end16)| {
        let window = unsafe { azul_ios_window() }?;
        let lw = window.common.layout_window.as_ref()?;
        // UTF-16 units to the engine's bytes.
        let text = lw.ime_document().0;
        let start = utf16_offset_to_byte(&text, start16);
        let end = utf16_offset_to_byte(&text, end16).max(start);
        lw.focused_rect_for_byte_range(start, end)
    });
    match rect {
        Some(r) => to_cgrect(r),
        // Fall back to the focused node rect when no text layout exists yet so the candidate window stays anchored near the field.
        None => focused_node_rect().unwrap_or(ZERO_RECT),
    }
}

extern "C" fn caret_rect_for_position(_this: &Object, _cmd: Sel, position: *mut Object) -> CGRect {
    let offset = unsafe { position_offset(position) };
    let rect = offset.and_then(|offset16| {
        let window = unsafe { azul_ios_window() }?;
        let lw = window.common.layout_window.as_ref()?;
        let text = lw.ime_document().0;
        lw.focused_rect_for_byte_offset(utf16_offset_to_byte(&text, offset16))
    });
    let mut r = match rect {
        Some(r) => to_cgrect(r),
        None => focused_node_rect().unwrap_or(ZERO_RECT),
    };
    // Keep a thin caret width and non-zero height (UIKit hides the magnifier on zero-height rects).
    r.size.width = 2.0;
    if r.size.height <= 0.0 {
        r.size.height = 1.0;
    }
    r
}

/// `selectionRectsForRange:`: one rect for each line. The system draws the handles and the highlight of the selection from them;
/// never nil, UIKit enumerates it unasked.
extern "C" fn selection_rects_for_range(_this: &Object, _cmd: Sel, range: *mut Object) -> *mut Object {
    let rects = (|| {
        let (start16, end16) = unsafe { range_bounds(range) }?;
        let window = unsafe { azul_ios_window() }?;
        let lw = window.common.layout_window.as_ref()?;
        let text = lw.ime_document().0;
        Some(lw.focused_rects_for_byte_range(utf16_offset_to_byte(&text, start16), utf16_offset_to_byte(&text, end16)))
    })()
    .unwrap_or_default();
    let last = rects.len().saturating_sub(1);
    unsafe {
        let array: *mut Object = msg_send![class!(NSMutableArray), array];
        for (i, rect) in rects.into_iter().enumerate() {
            let line = make_selection_rect(to_cgrect(rect), i == 0, i == last);
            if !line.is_null() {
                let _: () = msg_send![array, addObject: line];
            }
        }
        array
    }
}

const RECT_IVARS: [&str; 4] = ["azX", "azY", "azWidth", "azHeight"];
const CONTAINS_START_IVAR: &str = "azContainsStart";
const CONTAINS_END_IVAR: &str = "azContainsEnd";

/// `UITextSelectionRect` is abstract: what it says is asked by its five readonly properties.
fn selection_rect_class() -> Option<&'static Class> {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    static mut CLS: *const Class = core::ptr::null();
    ONCE.call_once(|| unsafe {
        let Some(mut decl) = super::declare_class("AzulTextSelectionRect", class!(UITextSelectionRect)) else {
            return;
        };
        for name in RECT_IVARS {
            decl.add_ivar::<f64>(name);
        }
        decl.add_ivar::<bool>(CONTAINS_START_IVAR);
        decl.add_ivar::<bool>(CONTAINS_END_IVAR);
        decl.add_method(sel!(rect), selection_rect_rect as extern "C" fn(&Object, Sel) -> CGRect);
        decl.add_method(sel!(writingDirection), selection_rect_direction as extern "C" fn(&Object, Sel) -> i64);
        decl.add_method(sel!(containsStart), selection_rect_contains_start as extern "C" fn(&Object, Sel) -> bool);
        decl.add_method(sel!(containsEnd), selection_rect_contains_end as extern "C" fn(&Object, Sel) -> bool);
        decl.add_method(sel!(isVertical), selection_rect_is_vertical as extern "C" fn(&Object, Sel) -> bool);
        CLS = decl.register();
    });
    // SAFETY: a registered class is never freed; null when it could not be declared.
    unsafe { CLS.as_ref() }
}

/// One line of a selection, autoreleased; null when the class could not be registered.
unsafe fn make_selection_rect(rect: CGRect, contains_start: bool, contains_end: bool) -> *mut Object {
    let Some(cls) = selection_rect_class() else {
        return core::ptr::null_mut();
    };
    let obj: *mut Object = msg_send![cls, alloc];
    let obj: *mut Object = msg_send![obj, init];
    if obj.is_null() {
        return obj;
    }
    let ob: &mut Object = &mut *obj;
    let numbers = [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height];
    for (name, number) in RECT_IVARS.into_iter().zip(numbers) {
        ob.set_ivar::<f64>(name, number);
    }
    ob.set_ivar::<bool>(CONTAINS_START_IVAR, contains_start);
    ob.set_ivar::<bool>(CONTAINS_END_IVAR, contains_end);
    msg_send![obj, autorelease]
}

extern "C" fn selection_rect_rect(this: &Object, _cmd: Sel) -> CGRect {
    let [x, y, width, height] = RECT_IVARS.map(|name| unsafe { *this.get_ivar::<f64>(name) });
    CGRect { origin: CGPoint { x, y }, size: CGSize { width, height } }
}

extern "C" fn selection_rect_direction(_this: &Object, _cmd: Sel) -> i64 {
    WRITING_DIRECTION_NATURAL
}

extern "C" fn selection_rect_contains_start(this: &Object, _cmd: Sel) -> bool {
    unsafe { *this.get_ivar::<bool>(CONTAINS_START_IVAR) }
}

extern "C" fn selection_rect_contains_end(this: &Object, _cmd: Sel) -> bool {
    unsafe { *this.get_ivar::<bool>(CONTAINS_END_IVAR) }
}

extern "C" fn selection_rect_is_vertical(_this: &Object, _cmd: Sel) -> bool {
    false
}

extern "C" fn closest_position_to_point(_this: &Object, _cmd: Sel, point: CGPoint) -> *mut Object {
    // Hit-test via layout for loupe and tap-to-place.
    let hit = (|| {
        let window = unsafe { azul_ios_window() }?;
        let lw = window.common.layout_window.as_ref()?;
        let byte = lw.focused_byte_offset_for_point(azul_core::geom::LogicalPosition::new(
            point.x as f32,
            point.y as f32,
        ))?;
        // The engine answers in bytes; positions are UTF-16 units.
        Some(byte_offset_to_utf16(&lw.ime_document().0, byte))
    })();
    match hit {
        Some(offset) => make_position(offset),
        // The end of the document remains the fallback for a field with no
        // text layout. Nil would break the loupe entirely.
        None => {
            let len = unsafe { azul_ios_window() }.map_or(0, |w| utf16_len(&document(w).0));
            make_position(len)
        }
    }
}

extern "C" fn closest_position_to_point_within_range(
    _this: &Object,
    _cmd: Sel,
    point: CGPoint,
    range: *mut Object,
) -> *mut Object {
    let Some((start, end)) = (unsafe { range_bounds(range) }) else {
        return core::ptr::null_mut();
    };
    // Hit-test and clamp within the requested range.
    let hit = (|| {
        let window = unsafe { azul_ios_window() }?;
        let lw = window.common.layout_window.as_ref()?;
        let byte = lw.focused_byte_offset_for_point(azul_core::geom::LogicalPosition::new(
            point.x as f32,
            point.y as f32,
        ))?;
        Some(byte_offset_to_utf16(&lw.ime_document().0, byte))
    })();
    let (lo, hi) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    make_position(hit.map_or(hi, |o| o.clamp(lo, hi)))
}

extern "C" fn character_range_at_point(_this: &Object, _cmd: Sel, _point: CGPoint) -> *mut Object {
    core::ptr::null_mut()
}

/// Widens an Azul `LogicalRect` to `CGRect` without rescaling (UIKit already uses logical points).
fn to_cgrect(r: azul_core::geom::LogicalRect) -> CGRect {
    CGRect {
        origin: CGPoint {
            x: f64::from(r.origin.x),
            y: f64::from(r.origin.y),
        },
        size: CGSize {
            width: f64::from(r.size.width),
            height: f64::from(r.size.height),
        },
    }
}

/// The focused node's rect in view coordinates, if there is one.
fn focused_node_rect() -> Option<CGRect> {
    let window = unsafe { azul_ios_window() }?;
    let lw = window.common.layout_window.as_ref()?;
    let focused = lw.focus_manager.get_focused_node().copied()?;
    let node_id = focused.node.into_crate_internal()?;
    let _ = node_id;
    let position = lw.get_node_position(focused)?;
    let size = lw.get_node_size(focused)?;
    Some(CGRect {
        origin: CGPoint {
            x: f64::from(position.x),
            y: f64::from(position.y),
        },
        size: CGSize {
            width: f64::from(size.width),
            height: f64::from(size.height),
        },
    })
}

// Typing (UIKeyInput)

/// `hasText`: whether there is a field to delete in.
extern "C" fn has_text(_this: &Object, _cmd: Sel) -> bool {
    unsafe { azul_ios_window() }
        .and_then(|window| window.common.layout_window.as_ref())
        .is_some_and(|lw| lw.text_edit_manager.get_editing_node_id().is_some())
}

/// `insertText:`: what the keyboard types. Enter is a key, as on every other keyboard: a field hears it, a form is sent, a
/// paragraph is split. It comes for each repeat of a held hardware key too, and for one the person presses on a button, which is
/// no text (`handle_presses` has it).
extern "C" fn insert_text(_this: &Object, _cmd: Sel, text: *mut Object) {
    let typed = unsafe { ns_string_to_rust(text) };
    type_text(ImeEdit::Commit(typed));
}

/// `deleteBackward`: the Backspace key, once for each repeat.
extern "C" fn delete_backward(_this: &Object, _cmd: Sel) {
    type_text(ImeEdit::Backspace);
}

fn type_text(edit: ImeEdit) {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return;
    };
    if !is_editing(window) {
        return;
    }
    let mut composition = Composition::default();
    let believes = match &edit {
        ImeEdit::Commit(typed) if !is_line_break(typed) => None,
        // The keyboard takes a key for the edit it stands for in a plain text.
        key => window.common.layout_window.as_ref().map(|lw| {
            let text = lw.ime_document().0;
            let caret = lw.focused_selection_byte_range().unwrap_or((text.len(), text.len()));
            let (range, typed) = match key {
                ImeEdit::Backspace if caret.0 == caret.1 => (one_character_around(&text, caret.0, true), ""),
                ImeEdit::Backspace => (caret, ""),
                _ => (caret, "\n"),
            };
            text_with(&text, range, typed).unwrap_or(text)
        }),
    };
    apply_edit(window, &mut composition, &edit, settle);
    window.ime.wrote(Some(believes.unwrap_or_else(|| composition.believes().to_string())));
}

/// A finger comes down: a marked text stays in its field, wherever the caret goes.
pub(super) fn keep_word(window: &mut IOSWindow) {
    keep_marked_text(window, settle);
}

/// Whether a text is being edited: Enter and Backspace come as text then (`insertText:`, `deleteBackward`).
pub(super) fn is_editing(window: &IOSWindow) -> bool {
    window
        .common
        .layout_window
        .as_ref()
        .is_some_and(|lw| lw.text_edit_manager.get_editing_node_id().is_some())
}

// What the keyboard is told (UITextInputTraits, UITextInputDelegate)

/// The keyboard's side of the focused field.
#[derive(Default)]
pub(super) struct Ime {
    field: FieldNumber,
    /// What the keyboard knows.
    told: ImeMirror,
    /// The keyboard wrote since; with the text it believes the field has now, when that is known.
    wrote: Option<Option<String>>,
    /// UIKit's side (`inputDelegate`), which it may let go of at any time.
    delegate: Option<WeakPtr>,
    /// What the last look at the field was taken for: the same again has nothing new to say.
    looked: Option<(Option<DomNodeId>, u64, u64, Option<Selection>, Option<String>)>,
}

impl Ime {
    /// The keyboard changed the field itself.
    fn wrote(&mut self, believes: Option<String>) {
        self.wrote = Some(believes);
    }
}

/// Tells UIKit what changed in the field without it: the app wrote, the caret was moved, another field has the focus. A keyboard
/// that hears nothing corrects a text that is gone, and keeps the keys of the field before. Once a display tick.
pub(super) fn tell_keyboard(window: &mut IOSWindow) {
    let Some(lw) = window.common.layout_window.as_ref() else {
        return;
    };
    let te = &lw.text_edit_manager;
    let look = (
        lw.focus_manager.get_focused_node().copied(),
        lw.document_text_revision(),
        window.common.regen_epoch(),
        te.multi_cursor.as_ref().and_then(|session| session.get_primary()).map(|primary| primary.selection),
        te.preedit_text().map(String::from),
    );
    if window.ime.wrote.is_none() && window.ime.looked.as_ref() == Some(&look) {
        return;
    }
    window.ime.looked = Some(look);
    let now = window
        .ime
        .field
        .of(lw)
        .map(|(field, node)| mirror_of(lw, &Composition::default(), field, hints_of(lw, node), None))
        .unwrap_or_default();
    let wrote = window.ime.wrote.take();
    let by_keyboard = wrote.is_some();
    let believes = match wrote {
        // (a password holds dots, and no keyboard has to believe in them)
        Some(Some(text)) if !is_password(now.hints) => text,
        Some(_) => now.text.clone(),
        None => window.ime.told.text.clone(),
    };
    let news = ime_news(&window.ime.told, &now, &believes, false);
    let other_keys = window.ime.told.field != now.field || window.ime.told.hints != now.hints;
    window.ime.told = now;
    let (text, selection) = match news {
        ImeNews::Nothing => return,
        // It moved the caret itself.
        ImeNews::Selection(_) if by_keyboard => return,
        ImeNews::Selection(_) => (false, true),
        ImeNews::Restart => (true, true),
    };
    let delegate = window.ime.delegate.as_ref().map(WeakPtr::load);
    let view = (&*window.ui_view as *const Object) as *mut Object;
    // UIKit asks for the text and the selection from inside of these calls (`azul_ios_window`): nothing of the window is held here.
    unsafe {
        if let Some(delegate) = delegate.filter(|delegate| !delegate.is_null()) {
            let delegate: *mut Object = *delegate;
            if text {
                let _: () = msg_send![delegate, textWillChange: view];
                let _: () = msg_send![delegate, textDidChange: view];
            }
            if selection {
                let _: () = msg_send![delegate, selectionWillChange: view];
                let _: () = msg_send![delegate, selectionDidChange: view];
            }
        }
        if other_keys {
            let _: () = msg_send![view, reloadInputViews];
        }
    }
}

/// The keyboard of the focused field.
fn traits() -> KeyboardTraits {
    let field = unsafe { azul_ios_window() }.and_then(|window| {
        let lw = window.common.layout_window.as_ref()?;
        let node = lw.focus_manager.get_focused_node().copied()?;
        let purpose = azul_layout::form::input_purpose(node, &lw.layout_results);
        Some((purpose, azul_layout::form::is_multiline(node, &lw.layout_results)))
    });
    let (purpose, many_lines) = field.unwrap_or_default();
    keyboard_traits(purpose, many_lines)
}

extern "C" fn keyboard_type(_this: &Object, _cmd: Sel) -> i64 {
    traits().keyboard
}

extern "C" fn return_key_type(_this: &Object, _cmd: Sel) -> i64 {
    traits().return_key
}

extern "C" fn is_secure_text_entry(_this: &Object, _cmd: Sel) -> bool {
    traits().secure
}

extern "C" fn autocapitalization_type(_this: &Object, _cmd: Sel) -> i64 {
    traits().capitals
}

extern "C" fn autocorrection_type(_this: &Object, _cmd: Sel) -> i64 {
    traits().correction
}

// Delegate and tokenizer

extern "C" fn input_delegate(_this: &Object, _cmd: Sel) -> *mut Object {
    unsafe { azul_ios_window() }
        .and_then(|window| window.ime.delegate.as_ref())
        .map_or(core::ptr::null_mut(), |delegate| delegate.load().autorelease())
}

extern "C" fn set_input_delegate(_this: &Object, _cmd: Sel, delegate: *mut Object) {
    // Weak, as UITextInput declares it: UIKit's object holds the view.
    if let Some(window) = unsafe { azul_ios_window() } {
        window.ime.delegate = (!delegate.is_null()).then(|| unsafe { WeakPtr::new(delegate) });
    }
}

static mut TOKENIZER: *mut Object = core::ptr::null_mut();

extern "C" fn tokenizer(this: &Object, _cmd: Sel) -> *mut Object {
    unsafe {
        if TOKENIZER.is_null() {
            // Use Apple's UITextInputStringTokenizer for locale-aware word and paragraph boundaries.
            let Some(cls) = Class::get("UITextInputStringTokenizer") else {
                return core::ptr::null_mut();
            };
            let t: *mut Object = msg_send![cls, alloc];
            let this_ptr = this as *const Object as *mut Object;
            TOKENIZER = msg_send![t, initWithTextInput: this_ptr];
        }
        TOKENIZER
    }
}

// UIResponderStandardEditActions (selection edit menu routed through SystemChange)

/// Returns which standard edit actions (`copy:`, `cut:`, `paste:`, `select:`, `selectAll:`) are valid for current state.
extern "C" fn can_perform_action(
    _this: &Object,
    _cmd: Sel,
    action: Sel,
    _sender: *mut Object,
) -> bool {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return false;
    };
    let has_selection = window
        .common
        .layout_window
        .as_ref()
        .and_then(azul_layout::window::LayoutWindow::focused_selection_byte_range)
        .is_some_and(|(start, end)| start != end);
    let doc_len = document_len(window);

    let name = action.name();
    match name {
        "copy:" | "cut:" => has_selection,
        // The pasteboard is the OS's, so this asks it rather than guessing.
        "paste:" => crate::desktop::shell2::ios::clipboard::has_text(),
        "select:" => doc_len > 0 && !has_selection,
        "selectAll:" => doc_len > 0,
        _ => false,
    }
}

/// Route one standard edit action through the shared `SystemChange` path.
fn perform_edit_action(change: azul_core::events::SystemChange) {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return;
    };
    window.snapshot_window_state_baseline("ios.edit_action");
    let result = window.apply_system_change(&change);
    settle(window, result);
}

extern "C" fn edit_copy(_this: &Object, _cmd: Sel, _sender: *mut Object) {
    perform_edit_action(azul_core::events::SystemChange::CopyToClipboard);
}

extern "C" fn edit_cut(_this: &Object, _cmd: Sel, _sender: *mut Object) {
    // Cut requires a focused target node; ignore when unfocused.
    let target = unsafe { azul_ios_window() }
        .and_then(|w| w.common.layout_window.as_ref())
        .and_then(|lw| lw.focus_manager.get_focused_node().copied());
    if let Some(target) = target {
        perform_edit_action(azul_core::events::SystemChange::CutToClipboard { target });
    }
}

extern "C" fn edit_paste(_this: &Object, _cmd: Sel, _sender: *mut Object) {
    perform_edit_action(azul_core::events::SystemChange::PasteFromClipboard);
}

extern "C" fn edit_select_all(_this: &Object, _cmd: Sel, _sender: *mut Object) {
    perform_edit_action(azul_core::events::SystemChange::SelectAllText);
}

/// Handles `select:` (long-press word selection at caret via `select_word_at_caret`, not `selectAll:`).
extern "C" fn edit_select(_this: &Object, _cmd: Sel, _sender: *mut Object) {
    let Some(window) = (unsafe { azul_ios_window() }) else {
        return;
    };
    let Some(lw) = window.common.layout_window.as_mut() else {
        return;
    };
    if !lw.select_word_at_caret() {
        return;
    }
    let result = window.process_window_events(0);
    settle(window, result);
}

// Registration

/// Registers all `UITextInput` and edit-menu selectors before `decl.register()` declares protocol conformance.
pub(super) fn register(decl: &mut ClassDecl) {
    unsafe {
        // UIKeyInput
        decl.add_method(sel!(hasText), has_text as extern "C" fn(&Object, Sel) -> bool);
        decl.add_method(sel!(insertText:), insert_text as extern "C" fn(&Object, Sel, *mut Object));
        decl.add_method(sel!(deleteBackward), delete_backward as extern "C" fn(&Object, Sel));
        // UITextInputTraits: UIKit asks when the keyboard comes and at `reloadInputViews`.
        decl.add_method(sel!(keyboardType), keyboard_type as extern "C" fn(&Object, Sel) -> i64);
        decl.add_method(sel!(returnKeyType), return_key_type as extern "C" fn(&Object, Sel) -> i64);
        decl.add_method(sel!(isSecureTextEntry), is_secure_text_entry as extern "C" fn(&Object, Sel) -> bool);
        decl.add_method(sel!(autocapitalizationType), autocapitalization_type as extern "C" fn(&Object, Sel) -> i64);
        decl.add_method(sel!(autocorrectionType), autocorrection_type as extern "C" fn(&Object, Sel) -> i64);
        decl.add_method(sel!(spellCheckingType), autocorrection_type as extern "C" fn(&Object, Sel) -> i64);
        // Edit menu actions share the first-responder view class with `UITextInput`.
        decl.add_method(
            sel!(canPerformAction:withSender:),
            can_perform_action as extern "C" fn(&Object, Sel, Sel, *mut Object) -> bool,
        );
        decl.add_method(
            sel!(copy:),
            edit_copy as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(cut:),
            edit_cut as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(paste:),
            edit_paste as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(select:),
            edit_select as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(selectAll:),
            edit_select_all as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(textInRange:),
            text_in_range as extern "C" fn(&Object, Sel, *mut Object) -> *mut Object,
        );
        decl.add_method(
            sel!(replaceRange:withText:),
            replace_range_with_text as extern "C" fn(&Object, Sel, *mut Object, *mut Object),
        );
        decl.add_method(
            sel!(selectedTextRange),
            selected_text_range as extern "C" fn(&Object, Sel) -> *mut Object,
        );
        decl.add_method(
            sel!(setSelectedTextRange:),
            set_selected_text_range as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(markedTextRange),
            marked_text_range as extern "C" fn(&Object, Sel) -> *mut Object,
        );
        decl.add_method(
            sel!(markedTextStyle),
            marked_text_style as extern "C" fn(&Object, Sel) -> *mut Object,
        );
        decl.add_method(
            sel!(setMarkedTextStyle:),
            set_marked_text_style as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(setMarkedText:selectedRange:),
            set_marked_text as extern "C" fn(&Object, Sel, *mut Object, NSRange),
        );
        decl.add_method(sel!(unmarkText), unmark_text as extern "C" fn(&Object, Sel));
        decl.add_method(
            sel!(beginningOfDocument),
            beginning_of_document as extern "C" fn(&Object, Sel) -> *mut Object,
        );
        decl.add_method(
            sel!(endOfDocument),
            end_of_document as extern "C" fn(&Object, Sel) -> *mut Object,
        );
        decl.add_method(
            sel!(textRangeFromPosition:toPosition:),
            text_range_from_position_to_position
                as extern "C" fn(&Object, Sel, *mut Object, *mut Object) -> *mut Object,
        );
        decl.add_method(
            sel!(positionFromPosition:offset:),
            position_from_position_offset
                as extern "C" fn(&Object, Sel, *mut Object, i64) -> *mut Object,
        );
        decl.add_method(
            sel!(positionFromPosition:inDirection:offset:),
            position_from_position_in_direction_offset
                as extern "C" fn(&Object, Sel, *mut Object, i64, i64) -> *mut Object,
        );
        decl.add_method(
            sel!(comparePosition:toPosition:),
            compare_position_to_position
                as extern "C" fn(&Object, Sel, *mut Object, *mut Object) -> i64,
        );
        decl.add_method(
            sel!(offsetFromPosition:toPosition:),
            offset_from_position_to_position
                as extern "C" fn(&Object, Sel, *mut Object, *mut Object) -> i64,
        );
        decl.add_method(
            sel!(inputDelegate),
            input_delegate as extern "C" fn(&Object, Sel) -> *mut Object,
        );
        decl.add_method(
            sel!(setInputDelegate:),
            set_input_delegate as extern "C" fn(&Object, Sel, *mut Object),
        );
        decl.add_method(
            sel!(tokenizer),
            tokenizer as extern "C" fn(&Object, Sel) -> *mut Object,
        );
        decl.add_method(
            sel!(positionWithinRange:farthestInDirection:),
            position_within_range_farthest_in_direction
                as extern "C" fn(&Object, Sel, *mut Object, i64) -> *mut Object,
        );
        decl.add_method(
            sel!(characterRangeByExtendingPosition:inDirection:),
            character_range_by_extending_position_in_direction
                as extern "C" fn(&Object, Sel, *mut Object, i64) -> *mut Object,
        );
        decl.add_method(
            sel!(baseWritingDirectionForPosition:inDirection:),
            base_writing_direction_for_position
                as extern "C" fn(&Object, Sel, *mut Object, i64) -> i64,
        );
        decl.add_method(
            sel!(setBaseWritingDirection:forRange:),
            set_base_writing_direction_for_range as extern "C" fn(&Object, Sel, i64, *mut Object),
        );
        decl.add_method(
            sel!(firstRectForRange:),
            first_rect_for_range as extern "C" fn(&Object, Sel, *mut Object) -> CGRect,
        );
        decl.add_method(
            sel!(caretRectForPosition:),
            caret_rect_for_position as extern "C" fn(&Object, Sel, *mut Object) -> CGRect,
        );
        decl.add_method(
            sel!(selectionRectsForRange:),
            selection_rects_for_range as extern "C" fn(&Object, Sel, *mut Object) -> *mut Object,
        );
        decl.add_method(
            sel!(closestPositionToPoint:),
            closest_position_to_point as extern "C" fn(&Object, Sel, CGPoint) -> *mut Object,
        );
        decl.add_method(
            sel!(closestPositionToPoint:withinRange:),
            closest_position_to_point_within_range
                as extern "C" fn(&Object, Sel, CGPoint, *mut Object) -> *mut Object,
        );
        decl.add_method(
            sel!(characterRangeAtPoint:),
            character_range_at_point as extern "C" fn(&Object, Sel, CGPoint) -> *mut Object,
        );
    }
}
