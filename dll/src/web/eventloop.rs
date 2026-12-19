//! Eventloop and headless window simulator C-ABI surface (`AzStartup_*`).
//!
//! Lifted into `azul-mini.wasm` for browser-side event execution:
//! - [`AzStartup_init`] heap-allocates [`EventloopState`] via `__rust_alloc` and returns
//!   its wasm offset (JS passes this pointer back into all subsequent calls; heap state
//!   avoids `adrp+add+ldr` static addressing mismatches in lifted AArch64 IR).
//! - [`AzStartup_dispatchEvent`] decodes event bytes, hit-tests the hydrated DOM,
//!   resolves node callbacks to `WebAssembly.Table` indices via `__az_resolve_callback`,
//!   invokes them via `call_indirect`, and on `Update::RefreshDom` runs layout/diff and
//!   returns TLV patches via `*out_len_ptr`.

use std::{
    alloc::{alloc, dealloc, Layout},
    collections::BTreeMap,
    ffi::c_void,
    sync::atomic::AtomicUsize,
};

use azul_core::{
    dom::Dom,
    refany::{RefAny, RefCount, RefCountInner},
    styled_dom::StyledDom,
};
use azul_css::{css::Css, AzString};

/// Embedded 226 KiB fallback font exposed at module level so the transpiler can force-mirror
/// its entire byte range into wasm (static page collection alone only mirrors the header when
/// bytes are indexed dynamically).
pub(crate) const AZ_WEB_FALLBACK_FONT_BYTES: &[u8] =
    include_bytes!("../../../examples/assets/fonts/SourceSerifPro-Regular.ttf");

/// Native `(address, len)` of [`AZ_WEB_FALLBACK_FONT_BYTES`] in this process, used by the
/// in-process transpiler to mirror all font pages into wasm linear memory.
pub(crate) fn az_web_fallback_font_native() -> (usize, usize) {
    (
        AZ_WEB_FALLBACK_FONT_BYTES.as_ptr() as usize,
        AZ_WEB_FALLBACK_FONT_BYTES.len(),
    )
}

// Runtime fallback font buffer registered from JS via `AzStartup_alloc` + `AzStartup_setFallbackFont`
// (plain scalar statics survive lifting reliably, avoiding partial const-page mirroring).
// `web_fallback_font_bytes()` prefers this JS buffer over the embedded const.
static mut WEB_FONT_PTR: usize = 0;
static mut WEB_FONT_LEN: usize = 0;

/// Register a fallback font buffer that the JS harness has written into wasm linear memory.
/// `ptr` is a wasm memory offset (e.g. from [`AzStartup_alloc`]); `len` is the byte count.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_setFallbackFont(ptr: u32, len: u32) {
    WEB_FONT_PTR = ptr as usize;
    WEB_FONT_LEN = len as usize;
}

/// Returns the JS-registered fallback font bytes if set via [`AzStartup_setFallbackFont`],
/// otherwise the embedded fallback font slice.
fn web_fallback_font_bytes() -> &'static [u8] {
    unsafe {
        if WEB_FONT_PTR != 0 && WEB_FONT_LEN != 0 {
            core::slice::from_raw_parts(WEB_FONT_PTR as *const u8, WEB_FONT_LEN)
        } else {
            AZ_WEB_FALLBACK_FONT_BYTES
        }
    }
}

// Event-buffer layout (fixed 256-byte buffer per dispatch; must match listener.js).

/// Fixed event-buffer size. 256 bytes leaves headroom for IME
/// composition + future touch events beyond hello-world's mouse/key
/// needs.
pub const EVENT_BYTES_LEN: u32 = 256;

/// Event-kind discriminator passed as the first non-state arg to
/// `AzStartup_dispatchEvent`. Indices match azul's existing
/// EventFilter ordering for the cases that map directly.
pub mod event_kind {
    pub const CLICK: u32 = 0;
    pub const MOUSEDOWN: u32 = 1;
    pub const MOUSEUP: u32 = 2;
    pub const MOUSEMOVE: u32 = 3;
    pub const DBLCLICK: u32 = 4;
    pub const WHEEL: u32 = 5;
    pub const KEYDOWN: u32 = 6;
    pub const KEYUP: u32 = 7;
    pub const FOCUSIN: u32 = 8;
    pub const FOCUSOUT: u32 = 9;
    pub const RESIZE: u32 = 10;
    pub const SCROLL: u32 = 11;
    // S1 — non-bubbling pointer events routed by DOM target,
    // plus right-click. Mirrors azul HoverEventFilter::MouseEnter /
    // MouseLeave / RightMouseUp.
    pub const MOUSEENTER: u32 = 12;
    pub const MOUSELEAVE: u32 = 13;
    pub const CONTEXTMENU: u32 = 14;
}

/// Common event-bytes layout offsets. JS writes these with
/// `DataView.setUint32/Float32(off, val, /*LE=*/ true)`. Per-kind
/// extras live past `MODIFIERS`.
pub mod event_offset {
    pub const NODE_IDX: u32 = 0;
    pub const X: u32 = 4;
    pub const Y: u32 = 8;
    pub const BUTTON_OR_KEY: u32 = 12;
    pub const MODIFIERS: u32 = 16;
}

// AzUpdate status values (mirrors dll_api_internal.rs).

pub const UPDATE_DO_NOTHING: u32 = 0;
pub const UPDATE_REFRESH_DOM: u32 = 1;
pub const UPDATE_REFRESH_DOM_ALL_WINDOWS: u32 = 2;

/// Browser-side App state. One per page. Returned from
/// [`AzStartup_init`] as a heap pointer that JS threads back through
/// every subsequent call.
pub struct EventloopState {
    /// Materialized app data from the registered JSON deserializer during [`AzStartup_init`],
    /// or `None` if deserialization was unavailable or failed.
    pub app_data: Option<RefAny>,
    /// Wasm offset of the hydrated `AzRefAny` set via [`AzStartup_setRefAny`] after
    /// `AzStartup_hydrate` so [`AzStartup_initLayoutCache`] can access it directly.
    pub refany_ptr: u32,
    /// User-supplied `<Type>_fromJson` fn-pointer set via
    /// [`AzStartup_registerStateDeserializer`]. Zero = unset.
    pub state_deserializer: u64,
    /// Cached node-to-callback fn-pointer map harvested from `StyledDom` on first
    /// hit-test and cleared on `RefreshDom`.
    pub cb_fn_cache: BTreeMap<u32, u64>,

    // Layout-callback state
    /// `WebAssembly.Table` index of the lifted layout callback export, set via
    /// [`AzStartup_setLayoutCbTableIdx`] and invoked by [`AzStartup_initLayoutCache`].
    pub layout_cb_table_idx: u32,
    /// Wasm offset of the buffer holding the latest `AzDom` returned by the layout
    /// callback (via hidden-pointer return); `0` until initialized.
    pub current_dom_ptr: u32,
    /// Status code returned by the latest layout-callback invocation (`0` = ok)
    /// for distinguishing callback errors from uninitialized state.
    pub last_layout_status: u32,

    // Hit-test and callback-kind registration
    /// Most recently registered callback `node_idx` via [`AzStartup_registerCbNode`];
    /// used as fallback by [`AzStartup_hitTest`] before layout rects exist.
    pub last_registered_cb_node_idx: u32,
    /// Registered event kind per `node_idx` (set via `AzStartup_registerCbNodeKind`
    /// from `data-az-ev`); `0xFF` = unregistered (fires on any event kind).
    pub cb_node_kinds: [u8; 64],

    // Display patch buffer
    /// Wasm offset of the user-data model wrapped by the hydrated `RefAny`
    /// (set via [`AzStartup_setModelPtr`]), read on `RefreshDom` to encode `SetText` patches.
    pub model_ptr: u32,
    /// Target `node_idx` for text updates (set via [`AzStartup_setDisplayNode`]).
    pub display_text_node_idx: u32,
    /// Lazily allocated 32-byte patch scratch buffer for [`AzStartup_dispatchEvent`];
    /// pointer remains valid until the next dispatch.
    pub patch_buf_ptr: u32,

    // Hydration state
    /// `1` once [`AzStartup_hydrateStyledDom`] has validated [`Self::current_dom_ptr`]
    /// for hit-test and diff (used as a marker while full cascade lifting is staged).
    pub current_dom_hydrated: u32,
    /// Node count of [`Self::current_dom_ptr`] computed by [`AzStartup_hydrateStyledDom`];
    /// `0` until hydrated.
    pub current_dom_node_count: u32,
    /// Wasm offset of the previous `AzDom` captured before `RefreshDom` relayout
    /// for `reconcile_dom_with_changes`; `0` initially.
    pub prev_dom_ptr: u32,
    /// Wasm offset of the heap-allocated `StyledDom` from [`AzStartup_hydrateStyledDom`];
    /// `0` until hydrated.
    pub current_dom_styled_ptr: u32,

    // Positioned-rect cache
    /// `1` once `AzStartup_solveLayout` has populated
    /// [`Self::positioned_rects_ptr`]. JS reads this to know hit-
    /// test has authoritative coordinates.
    pub layout_solved: u32,
    /// Wasm offset of the per-node positioned-rect cache (`4 x u32` per entry:
    /// `x, y, w, h` in CSS pixels).
    pub positioned_rects_ptr: u32,
    /// Number of (16-byte) entries currently cached at
    /// [`Self::positioned_rects_ptr`]. Equals the AzDom node count
    /// after the most recent layout pass.
    pub positioned_rects_len: u32,

    // VirtualView configuration
    /// Per-state auto-virtualize threshold (defaults to [`AZ_AUTO_VIRTUALIZE_THRESHOLD`],
    /// `0` disables); configurable via `AzStartup_setAutoVirtualizeThreshold`.
    pub auto_virtualize_threshold: u32,
    /// `WebAssembly.Table` slot of the registered `VirtualViewCallback` wasm, or `0` if none.
    pub virtual_view_provider_table_idx: u32,

    // Input-event state
    /// Currently focused `node_idx` (`u32::MAX` = none), updated on `FocusIn`/`FocusOut`;
    /// `KeyDown`/`KeyUp` route here when set, else broadcast to kind-registered nodes.
    pub focused_node_idx: u32,
    /// Latest viewport size in CSS pixels from `Resize` dispatches (`0` until first resize).
    pub viewport_w: u32,
    pub viewport_h: u32,

    // Requests the host answers (B3 R4)
    /// `WebAssembly.Table` slot of the lifted `AzRequest_hostAnswer` module, set by
    /// [`AzStartup_setRequestEntries`]; `0` = not loaded.
    pub request_answer_table_idx: u32,
    /// `WebAssembly.Table` slot of the lifted `AzRequest_pump` module; `0` = not loaded.
    pub request_pump_table_idx: u32,
    /// Lazily allocated, zeroed [`EVENT_BYTES_LEN`] buffer handed to the pump as the resumes'
    /// `CallbackInfo` (the web has no window to describe; see `request_entry`).
    pub request_info_ptr: u32,
    /// `REQUEST_STATUS_*` bits of the last call that ran the pump ([`AzStartup_getRequestStatus`]).
    pub request_status: u32,
}

/// [`EventloopState::request_status`] bit: the last [`AzStartup_answer`] reached a request that
/// was waiting for it.
pub const REQUEST_STATUS_ANSWERED: u32 = 1;
/// [`EventloopState::request_status`] bit: a resume returned no valid `Update`. Its function is
/// not among the lifted pump's indirect targets (an unmatched dispatch returns garbage).
pub const REQUEST_STATUS_PUMP_FAILED: u32 = 2;
/// [`EventloopState::request_status`] bit: the page loaded no request entries
/// ([`AzStartup_setRequestEntries`] was not called), so the answer went nowhere.
pub const REQUEST_STATUS_NO_ENTRIES: u32 = 4;

// Host imports satisfied by JS at instantiation time (loader.js).

/// Resolves a native callback fn-pointer address to its `WebAssembly.Table` index
/// (`0xFFFFFFFF` if unregistered), using JS's bootstrap `addr -> table_idx` map.
///
/// The native body is a linker stub replaced at lift time by an import call to
/// `env.__az_resolve_callback`. Both args pass through `core::hint::black_box` so
/// dead-arg elimination does not drop `X0` at native call sites before lifting.
#[no_mangle]
#[inline(never)]
pub unsafe extern "C" fn __az_resolve_callback(cb_fn_addr: u64) -> u32 {
    let _ = core::hint::black_box(cb_fn_addr);
    core::hint::black_box(u32::MAX)
}

/// Wasm `call_indirect` bridge for per-callback wrappers `(i64, i64, i32) -> i32`.
///
/// The native no-op stub is replaced at lift time by
/// [`transpiler_remill::emit_helper_ir`] with a wasm `call_indirect` into `WebAssembly.Table`.
#[no_mangle]
#[inline(never)]
pub unsafe extern "C" fn __az_call_indirect(
    table_idx: u32,
    refany_lo: u64,
    refany_hi: u64,
    info_ptr: u32,
) -> u32 {
    // Linker stub replaced at lift time; `black_box` prevents dead-arg elimination.
    let _ = core::hint::black_box(table_idx);
    let _ = core::hint::black_box(refany_lo);
    let _ = core::hint::black_box(refany_hi);
    let _ = core::hint::black_box(info_ptr);
    core::hint::black_box(0)
}

/// Four-argument `call_indirect` bridge for layout callbacks using `Pcs::HiddenPtrReturn`:
/// `(refany_lo: i64, refany_hi: i64, info_ptr: i32, out_ptr: i32) -> i32`.
/// Replaced with a wasm `call_indirect` in helper IR; kept separate from [`__az_call_indirect`].
#[no_mangle]
#[inline(never)]
pub unsafe extern "C" fn __az_call_indirect_layout4(
    table_idx: u32,
    refany_lo: u64,
    refany_hi: u64,
    info_ptr: u32,
    out_ptr: u32,
) -> u32 {
    let _ = core::hint::black_box(table_idx);
    let _ = core::hint::black_box(refany_lo);
    let _ = core::hint::black_box(refany_hi);
    let _ = core::hint::black_box(info_ptr);
    let _ = core::hint::black_box(out_ptr);
    core::hint::black_box(0)
}

// Bump-allocator C-ABI wrappers backed by helper-IR `__rust_alloc`.

/// Allocate `size` bytes of zero-initialised storage and return the
/// linear-memory offset. Returns 0 on failure.
#[no_mangle]
pub extern "C" fn AzStartup_alloc(size: u32) -> u32 {
    if size == 0 {
        return 0;
    }
    // Use unchecked layout (`align = 8` is always valid) because checked `from_size_align`
    // calls `Layout::is_size_align_valid`, which leaf-stubs to false in lifted wasm.
    let layout = unsafe { Layout::from_size_align_unchecked(size as usize, 8) };
    let ptr = unsafe { alloc(layout) };
    ptr as usize as u32
}

/// Free a buffer previously returned by [`AzStartup_alloc`].
#[no_mangle]
pub extern "C" fn AzStartup_free(ptr: u32, size: u32) {
    if ptr == 0 || size == 0 {
        return;
    }
    // unchecked: matches AzStartup_alloc — is_size_align_valid is Leaf-stubbed in the web lift.
    let layout = unsafe { Layout::from_size_align_unchecked(size as usize, 8) };
    unsafe { dealloc(ptr as usize as *mut u8, layout) };
}

// Lifecycle

/// Allocates [`EventloopState`] via the helper-IR `__rust_alloc` bump allocator
/// and returns its wasm linear-memory pointer (or `0` on failure).
#[no_mangle]
pub unsafe extern "C" fn AzStartup_init(_json_ptr: u32, _json_len: u32) -> u32 {
    let state = Box::new(EventloopState {
        app_data: None,
        refany_ptr: 0,
        state_deserializer: 0,
        cb_fn_cache: BTreeMap::new(),
        layout_cb_table_idx: 0,
        current_dom_ptr: 0,
        last_layout_status: 0,
        last_registered_cb_node_idx: u32::MAX,
        cb_node_kinds: [0xFF; 64],
        model_ptr: 0,
        display_text_node_idx: u32::MAX,
        patch_buf_ptr: 0,
        current_dom_hydrated: 0,
        current_dom_node_count: 0,
        prev_dom_ptr: 0,
        current_dom_styled_ptr: 0,
        layout_solved: 0,
        positioned_rects_ptr: 0,
        positioned_rects_len: 0,
        auto_virtualize_threshold: AZ_AUTO_VIRTUALIZE_THRESHOLD,
        virtual_view_provider_table_idx: 0,
        focused_node_idx: u32::MAX,
        viewport_w: 0,
        viewport_h: 0,
        request_answer_table_idx: 0,
        request_pump_table_idx: 0,
        request_info_ptr: 0,
        request_status: 0,
    });
    Box::into_raw(state) as usize as u32
}

/// No-op destructor placeholder for [`AzStartup_hydrate`]'s `RefCountInner`
/// (`run_destructor` is `false` for instance-lifetime wasm state).
extern "C" fn hydrate_noop_destructor(_ptr: *mut c_void) {}

/// Rebuilds `AzRefAny` from UTF-8 JSON (`json_ptr`/`json_len`) via the registered
/// [`AzStartup_registerStateDeserializer`] callback for models containing host pointers
/// that cannot be copied verbatim from native memory. Returns `0` on failure without
/// falling back to raw bytes.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_hydrateJson(state: u32, json_ptr: u32, json_len: u32) -> u32 {
    if state == 0 || json_ptr == 0 || json_len == 0 {
        return 0;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    let deser_fn = s.state_deserializer as usize;
    if deser_fn == 0 {
        return 0;
    }
    let text = core::slice::from_raw_parts(json_ptr as usize as *const u8, json_len as usize);
    let json = match azul_core::json::Json::parse_bytes(text) {
        Ok(j) => j,
        Err(_) => return 0,
    };
    let refany = match azul_layout::json::json_deserialize_to_refany(json, deser_fn) {
        azul_layout::json::ResultRefAnyString::Ok(r) => r,
        azul_layout::json::ResultRefAnyString::Err(_) => return 0,
    };
    let boxed = Box::new(refany);
    let ptr = Box::into_raw(boxed) as usize as u32;
    s.refany_ptr = ptr;
    ptr
}

/// Builds a bump-allocated `AzRefAny` (`run_destructor = false`) from a split 64-bit
/// `type_id` (avoiding BigInt parameters in JS) and raw `data_size` buffer allocated via
/// [`AzStartup_alloc`].
#[no_mangle]
pub unsafe extern "C" fn AzStartup_hydrate(
    type_id_lo: u32,
    type_id_hi: u32,
    data_ptr: u32,
    data_size: u32,
) -> u32 {
    let type_id: u64 = (type_id_lo as u64) | ((type_id_hi as u64) << 32);
    if data_size == 0 || data_ptr == 0 {
        return 0;
    }

    // Allocate fixed upper-bound sizes (128B for `RefCountInner`, 32B for `AzRefAny`)
    // and populate fields individually instead of `Box::new(StructLiteral)`, whose
    // `sizeof`/`alignof` const-pool loads (`adrp+ldr`) do not lift cleanly.
    let inner_ptr_u32 = AzStartup_alloc(128);
    let refany_ptr_u32 = AzStartup_alloc(32);
    if inner_ptr_u32 == 0 || refany_ptr_u32 == 0 {
        return 0;
    }

    let inner = inner_ptr_u32 as usize as *mut RefCountInner;
    let refany = refany_ptr_u32 as usize as *mut RefAny;

    // RefCountInner. Field writes are direct stores at known offsets
    // — no struct literal, no Box::new.
    (*inner)._internal_ptr = data_ptr as usize as *const c_void;
    // AtomicUsize is `#[repr(transparent)]` over UnsafeCell<usize>;
    // writing a fresh value via assignment is equivalent to
    // AtomicUsize::new() + the lift sees a simple word store.
    core::ptr::write(
        core::ptr::addr_of_mut!((*inner).num_copies),
        AtomicUsize::new(1),
    );
    core::ptr::write(
        core::ptr::addr_of_mut!((*inner).num_refs),
        AtomicUsize::new(0),
    );
    core::ptr::write(
        core::ptr::addr_of_mut!((*inner).num_mutable_refs),
        AtomicUsize::new(0),
    );
    (*inner)._internal_len = data_size as usize;
    (*inner)._internal_layout_size = data_size as usize;
    (*inner)._internal_layout_align = 8;
    (*inner).type_id = type_id;
    core::ptr::write(
        core::ptr::addr_of_mut!((*inner).type_name),
        AzString::from_const_str(""),
    );
    (*inner).custom_destructor = hydrate_noop_destructor;
    (*inner).serialize_fn = 0;
    (*inner).deserialize_fn = 0;

    // AzRefAny.
    (*refany).sharing_info.ptr = inner as *const RefCountInner;
    (*refany).sharing_info.run_destructor = false;
    (*refany).instance_id = 0;

    refany_ptr_u32
}

/// Registers the `<Type>_fromJson` fn-pointer on `state` (`0` is a no-op); must be
/// called before [`AzStartup_init`]'s deserialization step to take effect.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_registerStateDeserializer(state: u32, fn_addr: u64) {
    if state == 0 {
        return;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    s.state_deserializer = fn_addr;
}

// Layout-callback support

/// Allocates a zero-initialized 512-byte `LayoutCallbackInfo` blob in wasm linear memory
/// (returns `0` on failure) to pass as the 3rd arg (`*const LayoutCallbackInfo`) to lifted
/// layout callbacks.
///
/// Uses a zeroed bump-allocated buffer covering `LayoutCallbackInfo` + `LayoutCallbackInfoRefData`
/// (`viewport_w`/`viewport_h`/`theme` are kept in the ABI signature for future field population).
#[no_mangle]
pub unsafe extern "C" fn AzStartup_buildLayoutInfo(
    viewport_w: u32,
    viewport_h: u32,
    theme: u32,
) -> u32 {
    let _ = (viewport_w, viewport_h, theme);
    // 512 bytes covers AArch64 `sizeof(LayoutCallbackInfo)` (~64) +
    // `sizeof(LayoutCallbackInfoRefData)` (~40) so by-value copies never over-read.
    AzStartup_alloc(512)
}

/// Records the `WebAssembly.Table` index of the lifted layout callback export for
/// [`AzStartup_initLayoutCache`] (`state == 0` is a no-op).
#[no_mangle]
pub unsafe extern "C" fn AzStartup_setLayoutCbTableIdx(state: u32, idx: u32) {
    if state == 0 {
        return;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    s.layout_cb_table_idx = idx;
}

/// Record the wasm offset of the hydrated AzRefAny. JS calls this
/// once after [`AzStartup_hydrate`] returns the refany pointer.
/// [`AzStartup_initLayoutCache`] reads it to pass to the layout cb.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_setRefAny(state: u32, refany_ptr: u32) {
    if state == 0 {
        return;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    s.refany_ptr = refany_ptr;
}

/// Invokes the layout callback in wasm and stores the returned `AzDom` offset in
/// [`EventloopState::current_dom_ptr`].
///
/// Status codes:
/// - `0`: success
/// - `1`: null state pointer
/// - `2`: `layout_cb_table_idx` is 0
/// - `3`: `refany_ptr` is 0
/// - `4`: `AzStartup_buildLayoutInfo` failed
/// - `5`: destination buffer allocation failed
/// - `100..=199`: layout callback returned non-zero status (`100 + status`)
#[no_mangle]
pub unsafe extern "C" fn AzStartup_initLayoutCache(
    state: u32,
    viewport_w: u32,
    viewport_h: u32,
    theme: u32,
) -> u32 {
    let _ = (viewport_w, viewport_h, theme);
    if state == 0 {
        return 1;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    let table_idx = s.layout_cb_table_idx;
    let refany_ptr = s.refany_ptr;
    if table_idx == 0 {
        return 2;
    }
    let info_ptr = AzStartup_alloc(512);
    let out_ptr = AzStartup_alloc(4096);
    let cb_status = __az_call_indirect_layout4(table_idx, refany_ptr as u64, 0, info_ptr, out_ptr);
    s.last_layout_status = cb_status;
    if cb_status != 0 {
        return 100 + cb_status;
    }
    s.current_dom_ptr = out_ptr;
    0
}

/// Reads [`EventloopState::current_dom_ptr`] without JS knowing the struct layout
/// (`0` if `state` is null or layout cache is uninitialized).
#[no_mangle]
pub unsafe extern "C" fn AzStartup_getCurrentDomPtr(state: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    let s = &*(state as usize as *mut EventloopState);
    s.current_dom_ptr
}

/// Read [`EventloopState::last_layout_status`] for JS-side debugging.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_getLastLayoutStatus(state: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    let s = &*(state as usize as *mut EventloopState);
    s.last_layout_status
}

/// Writes `value` into `last_layout_status` so JS can verify state writeback via
/// [`AzStartup_getLastLayoutStatus`] independently of the cascade call path.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_pokeLastLayout(state: u32, value: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    use core::ptr;
    let p = &mut s.last_layout_status as *mut u32;
    ptr::write_volatile(p, value);
    1
}

/// Cascade probe reading `display_text_node_idx` around `StyledDom::create`:
/// - `0xCAFE`: cascade started and did not return
/// - `0xBABE`: cascade completed and post-call writes succeeded
/// - `u32::MAX`: hydrate has not run
/// - other values: written by app code (shared with display-node UI hook)
#[no_mangle]
pub unsafe extern "C" fn AzStartup_getCascadeProbe(state: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    let s = &*(state as usize as *mut EventloopState);
    s.display_text_node_idx
}

// Hit-test

/// Records a callback-bearing `node_idx` (`data-az-cb`) on `state` as fallback target
/// for [`AzStartup_hitTest`] when layout rects have not yet been computed.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_registerCbNode(state: u32, node_idx: u32) {
    if state == 0 {
        return;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    s.last_registered_cb_node_idx = node_idx;
    s.cb_fn_cache.insert(node_idx, node_idx as u64);
}

/// Registers `node_idx` alongside its `EVT_*` event kind (from `data-az-ev`) so
/// [`AzStartup_dispatchEvent`] filters invocations by matching event kind instead of
/// firing on every mousedown/mouseup/click.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_registerCbNodeKind(state: u32, node_idx: u32, kind: u32) {
    if state == 0 {
        return;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    s.last_registered_cb_node_idx = node_idx;
    s.cb_fn_cache.insert(node_idx, node_idx as u64);
    if (node_idx as usize) < s.cb_node_kinds.len() {
        s.cb_node_kinds[node_idx as usize] = kind as u8;
    }
}

/// Record the wasm offset of the user-data model that the hydrated
/// AzRefAny wraps. M9-6: lets [`AzStartup_dispatchEvent`] read the
/// updated counter on RefreshDom without a JS round-trip.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_setModelPtr(state: u32, model_ptr: u32) {
    if state == 0 {
        return;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    s.model_ptr = model_ptr;
}

/// Records the `node_idx` of the text display node to target with `SetText` patches on `RefreshDom`.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_setDisplayNode(state: u32, node_idx: u32) {
    if state == 0 {
        return;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    s.display_text_node_idx = node_idx;
}

/// Hit-tests `state.positioned_rects` in reverse paint order at `(x_f32_bits, y_f32_bits)`
/// and returns the matching `node_idx`, or `u32::MAX` on miss. Falls back to
/// `last_registered_cb_node_idx` only when the positioned-rect cache is empty.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_hitTest(state: u32, x_f32_bits: u32, y_f32_bits: u32) -> u32 {
    if state == 0 {
        return u32::MAX;
    }
    let s = &*(state as usize as *mut EventloopState);
    if s.positioned_rects_ptr == 0 || s.positioned_rects_len == 0 {
        // Fallback to the legacy stub when layout hasn't run.
        return s.last_registered_cb_node_idx;
    }
    // Treat inputs as pre-truncated integer CSS pixels (`Math.floor` in JS) to keep
    // the i32 ABI without lifting `f32::from_bits`.
    let x = x_f32_bits;
    let y = y_f32_bits;
    let buf = s.positioned_rects_ptr as usize as *const u32;
    // Walk in reverse so later (front-most) nodes win when rects
    // overlap. Each entry = 4 × u32 = 16 bytes.
    let mut i = s.positioned_rects_len;
    while i > 0 {
        i -= 1;
        let off = (i.wrapping_mul(4)) as usize;
        let rx = *buf.add(off);
        let ry = *buf.add(off + 1);
        let rw = *buf.add(off + 2);
        let rh = *buf.add(off + 3);
        // Skip sentinel/unpositioned rects (display:none, anonymous, or
        // not-yet-laid-out nodes carry u32::MAX coords).
        if rx == u32::MAX {
            continue;
        }
        if x >= rx && x < rx.wrapping_add(rw) && y >= ry && y < ry.wrapping_add(rh) {
            return i;
        }
    }
    // No rect matched: return `u32::MAX` (miss) so `dispatchEvent` treats it as a no-op
    // rather than dispatching to `last_registered_cb_node_idx`.
    u32::MAX
}

// Wasm-side StyledDom hydration
//
// `AzStartup_hydrateStyledDom` validates `state.current_dom_ptr`, records node count, and
// runs `StyledDom::create` while respecting web-lift constraints:
// - Avoid `Box::new(StructLiteral)` (its `sizeof`/`alignof` `adrp+ldr` loads need extra mirroring).
// - Use fixed-size stack arrays instead of recursion/reallocs to limit bump-allocator slab growth.
// - Use `core::mem::offset_of!` with direct pointer arithmetic for struct fields.

/// Iterative DFS over the `AzDom` tree at `root` returning total node count (`0` if null).
/// Uses a fixed 256-entry stack to stay allocation-free (deeper trees cap at 256 depth).
unsafe fn count_az_dom_nodes(root: *const u8) -> u32 {
    if root.is_null() {
        return 0;
    }
    // Children offset inside `#[repr(C)] Dom` (compile-time literal or mirrored rodata load).
    let children_off: usize = core::mem::offset_of!(azul_core::dom::Dom, children);
    // Each Dom child in the children DomVec is `size_of::<Dom>()`
    // bytes (the AzVec stores them inline). Same compile-time path
    // as `children_off`.
    let dom_size: usize = core::mem::size_of::<azul_core::dom::Dom>();

    let mut stack: [*const u8; 256] = [core::ptr::null(); 256];
    stack[0] = root;
    let mut sp: usize = 1;
    let mut count: u32 = 0;

    while sp > 0 {
        sp -= 1;
        let node = stack[sp];
        if node.is_null() {
            continue;
        }
        // saturating_add keeps the count well-defined even if a
        // malicious blob claimed billions of children — we'd run out
        // of stack first, but be defensive.
        count = count.saturating_add(1);

        // DomVec is `#[repr(C)]`: { ptr, len, cap, destructor }.
        // We only need ptr@0 and len@8. The destructor enum past
        // offset 16 we ignore.
        let dvec = node.add(children_off);
        let child_ptr_raw = core::ptr::read_unaligned(dvec as *const usize) as *const u8;
        let child_len = core::ptr::read_unaligned(dvec.add(8) as *const usize);
        if child_ptr_raw.is_null() || child_len == 0 {
            continue;
        }

        let mut i: usize = 0;
        while i < child_len {
            if sp >= 256 {
                break;
            }
            stack[sp] = child_ptr_raw.add(i * dom_size);
            sp += 1;
            i += 1;
        }
    }

    count
}

/// Runs `StyledDom::create` on `state.current_dom_ptr` and stores the result in
/// `state.current_dom_styled_ptr`.
///
/// Status codes:
/// - `0`: success (`current_dom_hydrated = 1`, `current_dom_node_count` populated)
/// - `1`: null state pointer
/// - `2`: `current_dom_ptr` is 0
/// - `3`: pre-cascade walk returned 0 (unreadable `AzDom`); state remains unhydrated
///
/// Idempotent when `current_dom_hydrated == 1` (`StyledDom::create` consumes the source
/// `Dom`, so a second pass would overwrite with a 1-node tree).
#[no_mangle]
pub unsafe extern "C" fn AzStartup_hydrateStyledDom(state: u32) -> u32 {
    if state == 0 {
        return 1;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    if s.current_dom_ptr == 0 {
        return 2;
    }
    // Idempotency: skip re-running if we've already hydrated. The
    // walk consumed the source Dom (or `StyledDom::create` did);
    // a second pass would see an empty tree.
    if s.current_dom_hydrated == 1 {
        return 0;
    }
    // Count nodes before `StyledDom::create` consumes the source `Dom` (`AzStartup_getDomNodeCount`).
    let count = count_az_dom_nodes(s.current_dom_ptr as usize as *const u8);
    if count == 0 {
        return 3;
    }
    // Reinterpret the hidden-sret `AzDom` buffer via the host `#[repr(C)]` layout
    // (matches the lifted AArch64 ABI).
    let dom_ref: &mut Dom = &mut *(s.current_dom_ptr as usize as *mut Dom);
    s.current_dom_node_count = count;
    s.current_dom_hydrated = 1;

    // Run cascade with empty CSS so UA CSS and inheritance still apply widget defaults.
    let styled = StyledDom::create(dom_ref, Css::empty());
    let boxed = Box::new(styled);
    let ptr_val = Box::into_raw(boxed) as usize as u32;
    finalize_hydrate(state, ptr_val);
    0
}

/// Finalize hydrate via fresh function frame (X-regs reset).
#[inline(never)]
#[no_mangle]
unsafe extern "C" fn finalize_hydrate(state_u32: u32, styled_ptr: u32) {
    if state_u32 == 0 {
        return;
    }
    let s = &mut *(state_u32 as usize as *mut EventloopState);
    s.current_dom_styled_ptr = styled_ptr;
}

/// Reads `state.current_dom_hydrated` without JS dereferencing `EventloopState`
/// (`1` if hydrated, `0` if null state or unhydrated).
#[no_mangle]
pub unsafe extern "C" fn AzStartup_isStyledDomHydrated(state: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    let s = &*(state as usize as *mut EventloopState);
    s.current_dom_hydrated
}

/// Read [`EventloopState::current_dom_node_count`] for JS-side
/// debugging + Sprint 3 diff arena sizing. Returns `0` when
/// hydrate hasn't run.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_getDomNodeCount(state: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    let s = &*(state as usize as *mut EventloopState);
    s.current_dom_node_count
}

/// Node count in `state.current_dom` (`0` before hydration); matches
/// [`AzStartup_getDomNodeCount`] when the cascade preserves every layout node.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_getStyledDomNodeCount(state: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    let s = &*(state as usize as *mut EventloopState);
    if s.current_dom_styled_ptr == 0 {
        return 0;
    }
    let styled = &*(s.current_dom_styled_ptr as usize as *const StyledDom);
    styled.node_data.len() as u32
}

/// Returns the raw `current_dom_styled_ptr` so JS can verify `Box::into_raw` succeeded.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_getStyledDomPtr(state: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    let s = &*(state as usize as *mut EventloopState);
    s.current_dom_styled_ptr
}

// JS hardcodes the build-independent struct layout constants (`size_of(Dom)=240`,
// `offset_of(Dom,children)=152`, `size_of(NodeData)=152`, `offset_of(NodeData,node_type)=0`,
// `offset_of(StyledDom,node_data)=48`) because adding `AzStartup_writeStructConsts` altered
// lifted cascade codegen.

// VirtualView configuration hooks
// - `AzStartup_setAutoVirtualizeThreshold`: configures the subtree node threshold (default 500; `0` disables).
// - `AzStartup_setVirtualViewProvider`: records the `VirtualViewCallback` table slot for `NodeType::VirtualView`.

/// Default auto-virtualize threshold: subtrees with more than this
/// many direct children get auto-wrapped as `VirtualView`.
pub const AZ_AUTO_VIRTUALIZE_THRESHOLD: u32 = 500;

/// Set the auto-virtualize threshold. `0` disables. Defaults to
/// [`AZ_AUTO_VIRTUALIZE_THRESHOLD`].
#[no_mangle]
pub unsafe extern "C" fn AzStartup_setAutoVirtualizeThreshold(state: u32, threshold: u32) {
    if state == 0 {
        return;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    s.auto_virtualize_threshold = threshold;
}

/// Read the current auto-virtualize threshold.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_getAutoVirtualizeThreshold(state: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    let s = &*(state as usize as *mut EventloopState);
    s.auto_virtualize_threshold
}

/// Records the `WebAssembly.Table` index of the `VirtualViewCallback` wasm for
/// `NodeType::VirtualView` layout and scroll-edge events.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_setVirtualViewProvider(state: u32, table_idx: u32) {
    if state == 0 {
        return;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    s.virtual_view_provider_table_idx = table_idx;
}

// Simple block-flow fallback solver and positioned-rect cache (`AzStartup_solveLayout`),
// assigning non-overlapping `DEFAULT_NODE_HEIGHT_PX` rects stacked vertically at `viewport_w`
// so `AzStartup_hitTest` has unique node bounds when full CSS layout is unavailable.

/// Default per-node height in CSS pixels. Picked to be large enough
/// to make node boundaries unambiguous for hit-test without
/// requiring real CSS measurement.
pub const DEFAULT_NODE_HEIGHT_PX: u32 = 30;

/// Per-node positioned-rect entry size (`(x, y, w, h)` as `u32` CSS pixels; avoids `f32::from_bits` in JS):
///
/// - offset 0: `x` (`u32`, CSS pixels)
/// - offset 4: `y` (`u32`)
/// - offset 8: `w` (`u32`)
/// - offset 12: `h` (`u32`)
pub const POSITIONED_RECT_BYTES: u32 = 16;

/// Computes positioned rects for `current_dom_ptr` and writes them to `state.positioned_rects_ptr`
/// (reusing the buffer if capacity matches).
///
/// Status codes:
/// - `0`: success
/// - `1`: null state pointer
/// - `2`: `current_dom_ptr` is 0
/// - `3`: unreadable `AzDom` (0 nodes)
/// - `4`: allocator failure
#[no_mangle]
pub unsafe extern "C" fn AzStartup_solveLayout(
    state: u32,
    viewport_w: u32,
    _viewport_h: u32,
) -> u32 {
    if state == 0 {
        return 1;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    if s.current_dom_ptr == 0 {
        return 2;
    }
    let node_count = s.current_dom_node_count;
    if node_count == 0 {
        return 3;
    }
    let buf_size = node_count.saturating_mul(POSITIONED_RECT_BYTES);
    let buf = AzStartup_alloc(buf_size);
    if buf == 0 {
        return 4;
    }
    // Simple block flow: each node gets (0, y, viewport_w, H)
    // where y increments per node. Doesn't reflect CSS layout but
    // gives unique rects per node so hit-test can dispatch.
    let h = DEFAULT_NODE_HEIGHT_PX;
    let mut i: u32 = 0;
    while i < node_count {
        let off = (i * POSITIONED_RECT_BYTES) as usize;
        let p = (buf as usize + off) as *mut u32;
        core::ptr::write_unaligned(p, 0); // x
        core::ptr::write_unaligned(p.add(1), i * h); // y
        core::ptr::write_unaligned(p.add(2), viewport_w); // w
        core::ptr::write_unaligned(p.add(3), h); // h
        i += 1;
    }
    s.positioned_rects_ptr = buf;
    s.positioned_rects_len = node_count;
    s.layout_solved = 1;
    0
}

// Full layout solver (`AzStartup_solveLayoutReal`): runs `LayoutWindow::layout_dom_recursive`
// (`solver3::layout_document` -> taffy) on `current_dom_styled_ptr` and writes per-node
// 16-byte `(x, y, w, h)` quads to `state.positioned_rects_ptr`. Registered in
// `EVENTLOOP_SYMBOLS` and `CallbackSignature` so transitive lifting pulls in box-solving
// without reaching display-list or a11y code.

/// Solves CSS layout for `current_dom_styled_ptr` (taking ownership and clearing the slot)
/// and populates `positioned_rects_ptr` with one `(x, y, w, h)` `u32` quad per DOM node.
///
/// Status codes:
/// - `0`: success
/// - `1`: null state pointer
/// - `2`: `current_dom_styled_ptr` is 0
/// - `3`: `StyledDom` has 0 nodes
/// - `4`: `LayoutWindow::new` failed
/// - `5`: `layout_and_generate_display_list` returned `Err`
/// - `6`: allocator failure
#[no_mangle]
pub unsafe extern "C" fn AzStartup_solveLayoutReal(
    state: u32,
    viewport_w: u32,
    viewport_h: u32,
) -> u32 {
    use azul_core::{
        dom::{DomId, DomNodeId},
        geom::LogicalSize,
        id::NodeId,
        resources::RendererResources,
        styled_dom::NodeHierarchyItemId,
    };
    use azul_layout::{
        callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
    };
    use rust_fontconfig::FcFontCache;

    if state == 0 {
        return 1;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    if s.current_dom_styled_ptr == 0 {
        return 2;
    }

    // Take ownership of the boxed cascaded StyledDom (layout consumes
    // `root_dom` by value). Zero the slot so the diagnostic getters
    // don't read freed memory, and so a second solve is a clean no-op.
    let styled: StyledDom = *Box::from_raw(s.current_dom_styled_ptr as usize as *mut StyledDom);
    s.current_dom_styled_ptr = 0;
    let node_count = styled.node_data.len() as u32;
    if node_count == 0 {
        return 3;
    }

    // Register an in-memory fallback font (`with_memory_fonts` via `FontBytes::Owned`,
    // preferring the JS-registered runtime buffer) so layout never fails on missing
    // filesystem fonts (`FontNotFound`) and text nodes receive real glyph metrics.
    let az_web_fallback_font: &[u8] = web_fallback_font_bytes();
    let fc_cache = FcFontCache::default();
    // `rust-fontconfig` matches family/name by substring (`contains`), so registering all
    // generic families ("serif sans-serif monospace") on both fields acts as universal
    // fallback. Populate `unicode_ranges` (non-empty required by `resolve_char`) via
    // `Vec::new() + push` because `vec![...]` of nested structs drops elements during lifting.
    let mut fc_unicode = Vec::new();
    fc_unicode.push(rust_fontconfig::UnicodeRange {
        start: 0,
        end: 0x10FFFF,
    });
    let fc_pattern = rust_fontconfig::FcPattern {
        name: Some("serif sans-serif monospace".to_string()),
        family: Some("serif sans-serif monospace".to_string()),
        unicode_ranges: fc_unicode,
        ..Default::default()
    };
    let fc_font = rust_fontconfig::FcFont {
        bytes: az_web_fallback_font.into(),
        font_index: 0,
        id: "az_web_fallback".to_string(),
    };
    let mut fc_fonts = Vec::new();
    fc_fonts.push((fc_pattern, fc_font));
    fc_cache.with_memory_fonts(fc_fonts);
    let mut lw = match LayoutWindow::new(fc_cache) {
        Ok(lw) => lw,
        Err(_) => return 4,
    };
    // Skip GPU transform/opacity sync (`GpuValueCache::synchronize` mis-lifts OOB);
    // stored as a struct field rather than a static.
    lw.skip_gpu_sync = true;
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(viewport_w as f32, viewport_h as f32);
    let rr = RendererResources::default();
    let sc = ExternalSystemCallbacks::rust_internal();
    let mut dbg = None;

    // Skip display-list generation so transitive lifting omits Leaf-classified painter
    // functions; node positions are still computed before the skipped display-list step.
    lw.display_list_options.skip = true;

    // Call positioning solver directly (skips virtual-view scan and scrollbar GPU setup)
    // so results land in `layout_cache.calculated_positions`.
    if let Err(_e) = lw.layout_dom_recursive(styled, &ws, &rr, &sc, &mut dbg) {
        // Layout failed before producing block geometry; report failure status.
        return 5;
    }

    // Extract per-DOM-node rects (x, y, w, h) into the positioned-rect
    // cache, indexed by node_idx. `get_node_layout_rect` returns logical
    // (CSS-pixel) coordinates already divided by the hidpi factor.
    let buf_size = node_count.saturating_mul(POSITIONED_RECT_BYTES);
    let buf = AzStartup_alloc(buf_size);
    if buf == 0 {
        return 6;
    }
    // `buf` is alloc-aligned and each node's quad is 4-byte aligned, so a
    // plain `&mut [u32]` (4 lanes per node) is sound — no unaligned writes.
    let rects =
        core::slice::from_raw_parts_mut(buf as usize as *mut u32, (node_count * 4) as usize);
    for i in 0..node_count as usize {
        let node_id = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(i))),
        };
        let lane = &mut rects[i * 4..i * 4 + 4];
        // Read `layout_results` via `get_node_position`/`get_node_size` (rather than
        // `get_node_layout_rect` which reads `layout_cache.tree`); write `0xFFFFFFFF`
        // (`SENTINEL_NO_NODE`) when absent to distinguish missing nodes from zero size.
        match lw.get_node_position(node_id) {
            Some(p) => {
                lane[0] = p.x.max(0.0).round() as u32;
                lane[1] = p.y.max(0.0).round() as u32;
            }
            None => {
                lane[0] = u32::MAX;
                lane[1] = u32::MAX;
            }
        }
        match lw.get_node_size(node_id) {
            Some(sz) => {
                lane[2] = sz.width.max(0.0).round() as u32;
                lane[3] = sz.height.max(0.0).round() as u32;
            }
            None => {
                lane[2] = u32::MAX;
                lane[3] = u32::MAX;
            }
        }
    }

    s.positioned_rects_ptr = buf;
    s.positioned_rects_len = node_count;
    s.layout_solved = 1;
    0
}

/// Read [`EventloopState::layout_solved`] for the new
/// layout-hydrate gate.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_isLayoutSolved(state: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    let s = &*(state as usize as *mut EventloopState);
    s.layout_solved
}

/// Number of positioned-rect entries currently cached. `0` until
/// `AzStartup_solveLayout` has run.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_getPositionedRectsLen(state: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    let s = &*(state as usize as *mut EventloopState);
    s.positioned_rects_len
}

/// Wasm offset of the positioned-rect cache (4 u32s per node, 16
/// bytes total per node). `0` until `AzStartup_solveLayout` has run.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_getPositionedRectsPtr(state: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    let s = &*(state as usize as *mut EventloopState);
    s.positioned_rects_ptr
}

// TLV patch emission (wire-compatible with `azApplyPatches` in `loader_js.rs`):
//   kind        : u8 (1=SetText, 2=SetAttr, 3=SetInlineStyle, 4=RemoveNode,
//                     5=InsertNode, 6=MoveNode, 7=ReplaceSubtree)
//   node_idx    : u32 LE
//   payload_len : u32 LE
//   payload     : [u8; payload_len]

const TLV_HEADER_BYTES: u32 = 1 + 4 + 4;
pub const PATCH_KIND_SET_TEXT: u8 = 1;
pub const PATCH_KIND_SET_ATTR: u8 = 2;
pub const PATCH_KIND_REMOVE_ATTR: u8 = 3;
pub const PATCH_KIND_SET_INLINE_STYLE: u8 = 4;
pub const PATCH_KIND_REMOVE_NODE: u8 = 5;
pub const PATCH_KIND_INSERT_NODE: u8 = 6;
pub const PATCH_KIND_MOVE_NODE: u8 = 7;
pub const PATCH_KIND_REPLACE_SUBTREE: u8 = 8;
pub const PATCH_KIND_FOCUS: u8 = 9;
pub const PATCH_KIND_SCROLL_TO: u8 = 10;
pub const PATCH_KIND_ADD_CLASS: u8 = 11;
pub const PATCH_KIND_REMOVE_CLASS: u8 = 12;

/// Writes a little-endian `u32` into `out` at `offset` (lowers to a single `i32.store`
/// without const-pool loads).
unsafe fn write_u32_le(out: *mut u8, offset: u32, value: u32) {
    let p = (out as usize + offset as usize) as *mut u32;
    core::ptr::write_unaligned(p, value);
}

/// Formats `n` as ASCII decimal bytes into `out[0..]` and returns the byte count (`1..=10`),
/// using only integer arithmetic and byte stores (no libc or const-pool loads).
unsafe fn write_u32_decimal(out: *mut u8, mut n: u32) -> u32 {
    if n == 0 {
        *out = b'0';
        return 1;
    }
    let mut buf = [0u8; 10];
    let mut i = 0usize;
    while n > 0 && i < 10 {
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        i += 1;
    }
    // Reverse into output.
    let len = i;
    let mut j = 0usize;
    while j < len {
        *out.add(j) = buf[len - 1 - j];
        j += 1;
    }
    len as u32
}

/// Encodes a `SetText` TLV patch for `node_idx` with decimal `counter_value` into
/// `out_buf` (recommended `>= 32` bytes), returning bytes written or `0` if invalid.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_buildCounterPatch(
    out_buf: u32,
    out_buf_cap: u32,
    node_idx: u32,
    counter_value: u32,
) -> u32 {
    if out_buf == 0 || out_buf_cap < TLV_HEADER_BYTES + 10 {
        return 0;
    }
    let out = out_buf as usize as *mut u8;
    // Encode the decimal text into a scratch region at the tail of
    // the buffer, then memcpy into the payload position once we know
    // the length. Avoids needing two passes over the buffer.
    let max_text = (out_buf_cap - TLV_HEADER_BYTES) as usize;
    let mut scratch = [0u8; 10];
    let scratch_ptr = scratch.as_mut_ptr();
    let text_len = write_u32_decimal(scratch_ptr, counter_value);
    if text_len as usize > max_text {
        return 0;
    }
    // Header: kind(1) | node_idx(4) | payload_len(4)
    *out = PATCH_KIND_SET_TEXT;
    write_u32_le(out, 1, node_idx);
    write_u32_le(out, 5, text_len);
    // Payload: text bytes.
    let payload_dst = out.add(TLV_HEADER_BYTES as usize);
    let mut k = 0u32;
    while k < text_len {
        *payload_dst.add(k as usize) = scratch[k as usize];
        k += 1;
    }
    TLV_HEADER_BYTES + text_len
}

/// Encodes a TLV patch (`kind(1) | node_idx(4) | payload_len(4) | payload[payload_len]`)
/// into `out_buf`, returning bytes written or `0` on invalid pointers/capacity.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_buildPatch(
    out_buf: u32,
    out_buf_cap: u32,
    kind: u32,
    node_idx: u32,
    payload_ptr: u32,
    payload_len: u32,
) -> u32 {
    if out_buf == 0 {
        return 0;
    }
    let total = TLV_HEADER_BYTES.wrapping_add(payload_len);
    if out_buf_cap < total {
        return 0;
    }
    if payload_len > 0 && payload_ptr == 0 {
        return 0;
    }
    // Direct address arithmetic on u32 — no helper calls, no
    // intermediate usize.
    let out0 = out_buf as usize as *mut u8;
    *out0 = kind as u8;
    let out1 = out_buf.wrapping_add(1) as usize as *mut u32;
    core::ptr::write_unaligned(out1, node_idx);
    let out5 = out_buf.wrapping_add(5) as usize as *mut u32;
    core::ptr::write_unaligned(out5, payload_len);
    // Byte copy via plain u32 indexes.
    let mut k: u32 = 0;
    while k < payload_len {
        let src_addr = payload_ptr.wrapping_add(k) as usize as *const u8;
        let dst_addr = out_buf.wrapping_add(TLV_HEADER_BYTES).wrapping_add(k) as usize as *mut u8;
        *dst_addr = *src_addr;
        k = k.wrapping_add(1);
    }
    total
}

/// Re-runs the layout callback against the current `RefAny`, moves `current_dom_ptr`
/// to `prev_dom_ptr`, stores the new `AzDom` offset, and clears hydration/layout flags.
///
/// Status codes:
/// - `0`: success
/// - `1`: null state pointer
/// - `2`: `layout_cb_table_idx` or `refany_ptr` unset
/// - `3`: `buildLayoutInfo` / alloc failure
/// - `100..=199`: layout callback returned non-zero status (`100 + status`)
#[no_mangle]
pub unsafe extern "C" fn AzStartup_relayout(state: u32) -> u32 {
    if state == 0 {
        return 1;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    if s.layout_cb_table_idx == 0 || s.refany_ptr == 0 {
        return 2;
    }
    let info_ptr = AzStartup_alloc(512);
    let new_out_ptr = AzStartup_alloc(4096);
    if info_ptr == 0 || new_out_ptr == 0 {
        return 3;
    }
    let cb_status = __az_call_indirect_layout4(
        s.layout_cb_table_idx,
        s.refany_ptr as u64,
        0,
        info_ptr,
        new_out_ptr,
    );
    s.last_layout_status = cb_status;
    if cb_status != 0 {
        return 100 + cb_status;
    }
    // Move the prior tree to prev_dom_ptr; new tree owns
    // current_dom_ptr. JS hit-test consumers continue to use the
    // cached positioned_rects until the next solveLayout runs.
    s.prev_dom_ptr = s.current_dom_ptr;
    s.current_dom_ptr = new_out_ptr;
    s.current_dom_hydrated = 0;
    s.layout_solved = 0;
    // Recount the new tree's nodes for diff arena sizing.
    s.current_dom_node_count = count_az_dom_nodes(new_out_ptr as usize as *const u8);
    0
}

// Event dispatch

/// Fallback `RefAny.lo` passed when `state.refany_ptr == 0`: sets bit 0 (validity flag
/// checked by lifted downcast helpers) and points into aligned wasm data-section memory.
const FAKE_REFANY_LO: u64 = 0x101;
const FAKE_REFANY_HI: u64 = 0;

/// Resolves `node_idx`'s callback to a table index and invokes it with the hydrated
/// `RefAny` and `event_bytes_ptr`; returns the `Update` discriminant or `0` if unresolved.
unsafe fn invoke_node_cb(s: &mut EventloopState, node_idx: u32, event_bytes_ptr: u32) -> u32 {
    let table_idx = __az_resolve_callback(node_idx as u64);
    if table_idx == u32::MAX {
        return 0;
    }
    let refany_lo = if s.refany_ptr != 0 {
        s.refany_ptr as u64
    } else {
        FAKE_REFANY_LO
    };
    __az_call_indirect(table_idx, refany_lo, FAKE_REFANY_HI, event_bytes_ptr)
}

#[no_mangle]
pub unsafe extern "C" fn AzStartup_dispatchEvent(
    state: u32,
    _kind: u32,
    event_bytes_ptr: u32,
    event_bytes_len: u32,
    out_len_ptr: u32,
) -> u32 {
    if state == 0 || out_len_ptr == 0 {
        return 0;
    }
    if event_bytes_len < event_offset::MODIFIERS + 4 {
        core::ptr::write_unaligned(out_len_ptr as usize as *mut u32, 0);
        return 0;
    }
    let s = &mut *(state as usize as *mut EventloopState);

    // Hit-test via `AzStartup_hitTest` when JS passes sentinel `0xFFFFFFFF`; otherwise honor
    // the JS-supplied `node_idx` (e.g., `focusin`/`focusout`/`mouseenter`/`mouseleave`, whose
    // `mouseleave` coordinates lie outside the target bounds).
    let event_node_idx_ptr =
        (event_bytes_ptr as usize + event_offset::NODE_IDX as usize) as *const u32;
    let event_node_idx = core::ptr::read(event_node_idx_ptr);
    let x_bits_ptr = (event_bytes_ptr as usize + event_offset::X as usize) as *const u32;
    let y_bits_ptr = (event_bytes_ptr as usize + event_offset::Y as usize) as *const u32;

    // Record `(w, h)` from `RESIZE` x/y slots; window-level resize events are not hit-tested.
    if _kind == event_kind::RESIZE {
        s.viewport_w = *x_bits_ptr;
        s.viewport_h = *y_bits_ptr;
    }

    // Broadcast `Resize`/`Scroll`/`KeyDown`/`KeyUp` to matching kind-registered nodes
    // (window-filter semantics); other events use the DOM target or bbox hit-test on sentinel.
    let is_broadcast_kind = _kind == event_kind::RESIZE
        || _kind == event_kind::SCROLL
        || _kind == event_kind::KEYDOWN
        || _kind == event_kind::KEYUP;
    let node_idx = if is_broadcast_kind {
        u32::MAX
    } else if event_node_idx == u32::MAX {
        AzStartup_hitTest(state, *x_bits_ptr, *y_bits_ptr)
    } else {
        event_node_idx
    };

    // Focus tracking — drives the keyboard routing above.
    if _kind == event_kind::FOCUSIN {
        s.focused_node_idx = node_idx;
    } else if _kind == event_kind::FOCUSOUT && s.focused_node_idx == node_idx {
        s.focused_node_idx = u32::MAX;
    }

    let mut update = 0u32;
    if node_idx != u32::MAX {
        // Single-target path: match registered event kind if present (`0xFF` = any kind).
        let mut kind_ok = true;
        if (node_idx as usize) < s.cb_node_kinds.len() {
            let reg = s.cb_node_kinds[node_idx as usize];
            if reg != 0xFF && reg as u32 != _kind {
                kind_ok = false;
            }
        }
        if kind_ok {
            update = invoke_node_cb(s, node_idx, event_bytes_ptr);
        }
    } else if is_broadcast_kind {
        // Broadcast path: every node registered for exactly this kind.
        // Pointer kinds never broadcast — a bbox miss stays a miss.
        let mut i = 0usize;
        while i < s.cb_node_kinds.len() {
            if s.cb_node_kinds[i] as u32 == _kind {
                let u = invoke_node_cb(s, i as u32, event_bytes_ptr);
                if u > update {
                    update = u;
                }
            }
            i += 1;
        }
    }
    // A pointer miss invokes nothing; `update` stays 0 and only the pump below can change it.

    // Synchronous completions: a request the callback issued and that completed at once (a kind
    // the host cannot serve is answered with `decode(&[], false)` straight away) resumes now,
    // after the callback returned, never inside it.
    s.request_status = 0;
    let pumped = run_request_pump(s);
    if pumped > update {
        update = pumped;
    }
    finish_with_update(s, update, out_len_ptr)
}

/// Turns the strongest `Update` of a call into its patches: on `RefreshDom`, a `SetText` TLV patch
/// from the updated `u32` at `state.model_ptr` for `display_text_node_idx` (returns the patch
/// pointer and writes its length); otherwise no patches, and `update` goes into `*out_len_ptr` so JS
/// can log it. The same tail for a dispatch, an answer and a pump.
unsafe fn finish_with_update(s: &mut EventloopState, update: u32, out_len_ptr: u32) -> u32 {
    if update >= UPDATE_REFRESH_DOM && s.model_ptr != 0 && s.display_text_node_idx != u32::MAX {
        // Lazy-allocate the patch buffer (32 bytes covers any
        // SetText: 9 header + ≤10 ASCII digits + slack).
        if s.patch_buf_ptr == 0 {
            s.patch_buf_ptr = AzStartup_alloc(32);
        }
        if s.patch_buf_ptr != 0 {
            let counter = core::ptr::read_unaligned(s.model_ptr as usize as *const u32);
            let used =
                AzStartup_buildCounterPatch(s.patch_buf_ptr, 32, s.display_text_node_idx, counter);
            core::ptr::write_unaligned(out_len_ptr as usize as *mut u32, used);
            return s.patch_buf_ptr;
        }
    }

    // No patches — surface `update` so JS can log it.
    core::ptr::write_unaligned(out_len_ptr as usize as *mut u32, update);
    0
}

// Requests the host answers (B3 R4).
//
// The request queue is a static of the lifted app image, and mini is a lift of its own: mini must
// not touch `azul_layout::request` itself. It only forwards, through the shared table, to the two
// lifted entries of `super::request_entry` and turns their `Update` into patches like a dispatch.
// Both entries have the table type of `__az_call_indirect`, `(i64, i64, i32) -> i32`.

/// Tells mini the table slots of the lifted request entries (`AzRequest_hostAnswer`,
/// `AzRequest_pump`). `0` leaves an entry unloaded.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_setRequestEntries(
    state: u32,
    answer_table_idx: u32,
    pump_table_idx: u32,
) {
    if state == 0 {
        return;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    s.request_answer_table_idx = answer_table_idx;
    s.request_pump_table_idx = pump_table_idx;
}

/// The `REQUEST_STATUS_*` bits of the last [`AzStartup_answer`], [`AzStartup_pump`] or dispatch.
#[no_mangle]
pub unsafe extern "C" fn AzStartup_getRequestStatus(state: u32) -> u32 {
    if state == 0 {
        return 0;
    }
    (*(state as usize as *const EventloopState)).request_status
}

/// Runs the lifted pump once (it drains the queue in rounds itself) and returns the strongest
/// `Update` of the resumes it ran; a resume that returned no valid `Update` sets
/// [`REQUEST_STATUS_PUMP_FAILED`] and counts as `DoNothing`.
unsafe fn run_request_pump(s: &mut EventloopState) -> u32 {
    if s.request_pump_table_idx == 0 {
        return 0;
    }
    if s.request_info_ptr == 0 {
        s.request_info_ptr = AzStartup_alloc(EVENT_BYTES_LEN);
        if s.request_info_ptr == 0 {
            return 0;
        }
    }
    // An empty `CallbackInfo` for every resume: no window, no hit node, no cursor.
    core::ptr::write_bytes(
        s.request_info_ptr as usize as *mut u8,
        0,
        EVENT_BYTES_LEN as usize,
    );
    let raw = __az_call_indirect(s.request_pump_table_idx, 0, 0, s.request_info_ptr);
    if raw & super::request_entry::REQUEST_PUMP_FAILED != 0 {
        s.request_status |= REQUEST_STATUS_PUMP_FAILED;
    }
    let update = raw & !super::request_entry::REQUEST_PUMP_FAILED;
    if update > UPDATE_REFRESH_DOM_ALL_WINDOWS {
        // the pump itself came back with garbage: its module is not what the loader put there
        s.request_status |= REQUEST_STATUS_PUMP_FAILED;
        return 0;
    }
    update
}

/// The host's answer to the request `request_id`: `answer_len` bytes at `answer_ptr` (the page
/// wrote them into linear memory), `ok = 0` when it had no handler or the handler failed. Hands
/// them to the lifted `AzRequest_hostAnswer`, runs the pump and returns the patches like
/// [`AzStartup_dispatchEvent`] (pointer, length in `*out_len_ptr`).
///
/// An answer for an id that is not waiting changes nothing ([`REQUEST_STATUS_ANSWERED`] stays clear).
#[no_mangle]
pub unsafe extern "C" fn AzStartup_answer(
    state: u32,
    request_id: u64,
    answer_ptr: u32,
    answer_len: u32,
    ok: u32,
    out_len_ptr: u32,
) -> u32 {
    if state == 0 || out_len_ptr == 0 {
        return 0;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    s.request_status = 0;
    if s.request_answer_table_idx == 0 {
        s.request_status = REQUEST_STATUS_NO_ENTRIES;
        core::ptr::write_unaligned(out_len_ptr as usize as *mut u32, 0);
        return 0;
    }
    let (answer_ptr, answer_len) = if answer_ptr == 0 { (0, 0) } else { (answer_ptr, answer_len) };
    let answered = __az_call_indirect(
        s.request_answer_table_idx,
        request_id,
        super::request_entry::pack_answer_bytes(answer_ptr, answer_len),
        u32::from(ok != 0),
    );
    if answered != 0 {
        s.request_status |= REQUEST_STATUS_ANSWERED;
    }
    let update = run_request_pump(s);
    finish_with_update(s, update, out_len_ptr)
}

/// Runs the pump outside any event (a page that wants deferred completions delivered) and returns
/// the patches like [`AzStartup_dispatchEvent`].
#[no_mangle]
pub unsafe extern "C" fn AzStartup_pump(state: u32, out_len_ptr: u32) -> u32 {
    if state == 0 || out_len_ptr == 0 {
        return 0;
    }
    let s = &mut *(state as usize as *mut EventloopState);
    s.request_status = 0;
    if s.request_pump_table_idx == 0 {
        s.request_status = REQUEST_STATUS_NO_ENTRIES;
    }
    let update = run_request_pump(s);
    finish_with_update(s, update, out_len_ptr)
}
