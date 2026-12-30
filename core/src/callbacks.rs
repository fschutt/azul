//! Callback types, layout context structs, and dependency recorders for Azul.
//!
//! - `CoreCallbackType` / `CoreRenderImageCallbackType`: `usize`-erased function pointers
//!   to avoid cyclic dependencies between `azul-core` and `azul-layout`.
//! - `ctx: OptionRefAny`: holds foreign FFI callables (`None` for native Rust callbacks).
//! - `LayoutCallbackInfo` / `VirtualViewCallbackInfo`: read-only context passed to callbacks.

#[cfg(not(feature = "std"))]
use alloc::string::ToString;
use alloc::{alloc::Layout, boxed::Box, collections::BTreeMap, sync::Arc, vec::Vec};
use core::{
    ffi::c_void,
    fmt,
    sync::atomic::{AtomicUsize, Ordering as AtomicOrdering},
};
#[cfg(feature = "std")]
use std::hash::Hash;

use azul_css::{
    css::{CssPath, CssPropertyValue},
    props::{
        basic::{
            AnimationInterpolationFunction, FontRef, InterpolateResolver, LayoutRect, LayoutSize,
        },
        property::{CssProperty, CssPropertyType},
    },
    system::SystemStyle,
    AzString,
};
#[cfg(feature = "system_fonts")]
use rust_fontconfig::{FcFontCache, OwnedFontSource};

use crate::{
    dom::{Dom, DomId, DomNodeId, EventFilter, OptionDom},
    geom::{
        LogicalPosition, LogicalRect, LogicalRectVec, LogicalSize, OptionLogicalPosition,
        PhysicalSize,
    },
    gl::OptionGlContextPtr,
    hit_test::OverflowingScrollNode,
    id::{NodeDataContainer, NodeDataContainerRef, NodeDataContainerRefMut, NodeId},
    prop_cache::CssPropertyCache,
    refany::{OptionRefAny, RefAny},
    resources::{
        DpiScaleFactor, FontInstanceKey, IdNamespace, ImageCache, ImageMask, ImageRef,
        RendererResources,
    },
    styled_dom::{NodeHierarchyItemId, NodeHierarchyItemVec, StyledNode, StyledNodeVec},
    task::{
        Duration as AzDuration, GetSystemTimeCallback, Instant as AzInstant, Instant,
        TerminateTimer, ThreadId, ThreadReceiver, ThreadSendMsg, TimerId,
    },
    window::{
        AzStringPair, KeyboardState, MouseState, OptionChar, RawWindowHandle, UpdateFocusWarning,
        WindowFlags, WindowFrame, WindowSize, DarkLightMode,
    },
    FastBTreeSet, OrderedMap,
};

/// Specifies if the screen should be updated after the callback function has returned
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Update {
    /// The screen does not need to redraw after the callback has been called
    DoNothing,
    /// After the callback is called, the screen needs to redraw (`layout()` function being called
    /// again)
    RefreshDom,
    /// The layout has to be re-calculated for all windows
    RefreshDomAllWindows,
}

impl Update {
    /// Escalates `self` to `other` if `other` requests a broader UI update (for example upgrading `DoNothing` to `RefreshDom` or `RefreshDomAllWindows`).
    ///
    /// # Arguments
    ///
    /// * `other` - Other parameter (`Update`, passed as `Update`).
    pub fn max_self(&mut self, other: Self) {
        if (*self == Self::DoNothing && other != Self::DoNothing)
            || (*self == Self::RefreshDom && other == Self::RefreshDomAllWindows)
        {
            *self = other;
        }
    }
}

// Layout callback

/// C-compatible callback function pointer type for building a window's `Dom` subtree.
///
/// - The callback must manage `RefAny` and `LayoutCallbackInfo` lifetimes across the FFI boundary (handled automatically by official bindings; see `LayoutCallback` and `LayoutCallbackInfo`).
///
/// # Arguments
///
/// * Caller-owned application state wrapped in a `RefAny` (for example `RefAny::new(MyAppState::default())`).
/// * Read-only layout query context (`LayoutCallbackInfo`) providing window size, scroll state, system style, and font access.
///
/// # Returns
///
/// Root `Dom` subtree built for this frame (for example `Dom::create_body().with_child(Dom::create_div())`).
pub type LayoutCallbackType = extern "C" fn(RefAny, LayoutCallbackInfo) -> Dom;

extern "C" fn default_layout_callback(_: RefAny, _: LayoutCallbackInfo) -> Dom {
    Dom::create_body()
}

/// FFI-safe wrapper around a layout callback function pointer.
///
/// - For FFI language bindings (such as Python or Java), the `RefAny` bundles both the user state and the foreign callable, which the trampoline in `cb` extracts and invokes.
#[repr(C)]
pub struct LayoutCallback {
    /// C function pointer invoked whenever the window needs its `StyledDom` laid out or rebuilt.
    pub cb: LayoutCallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}

impl_callback!(LayoutCallback, LayoutCallbackType);

impl LayoutCallback {
    /// Creates a `LayoutCallback` from a callable or `LayoutCallbackType` function pointer.
    ///
    /// # Arguments
    ///
    /// * `cb` - Callback of type `LayoutCallbackType` invoked by `LayoutCallback::create` (`LayoutCallbackType` callback wrapper).
    ///
    /// # Returns
    ///
    /// A newly constructed `LayoutCallback` instance ready for configuration or use.
    pub fn create<I: Into<Self>>(cb: I) -> Self {
        cb.into()
    }
}

// Host-invoker plumbing for managed-FFI bindings (Lua, Ruby, Perl, ...):
// expands to a static `az_layout_callback_thunk` (the `cb` we hand to the
// framework when the host calls `LayoutCallback::create_from_host_handle`),
// an `AzLayoutCallback_createFromHostHandle` C-ABI export, plus the
// `AzApp_setLayoutCallbackInvoker` setter the host calls once at module
// load. See `crate::host_invoker` for the design.
crate::impl_managed_callback! {
    wrapper:        LayoutCallback,
    info_ty:        LayoutCallbackInfo,
    return_ty:      Dom,
    default_ret:    Dom::create_body(),
    invoker_static: LAYOUT_CALLBACK_INVOKER,
    invoker_ty:     AzLayoutCallbackInvoker,
    thunk_fn:       az_layout_callback_thunk,
    setter_fn:      AzApp_setLayoutCallbackInvoker,
    from_handle_fn: AzLayoutCallback_createFromHostHandle,
    from_handle_byref_fn: AzLayoutCallback_createFromHostHandleByref,
}

impl Default for LayoutCallback {
    fn default() -> Self {
        Self {
            cb: default_layout_callback,
            ctx: OptionRefAny::None,
        }
    }
}

// Virtualized view callback

/// Callback signature invoked to populate or refresh a lazy-rendered `<virtual-view>` region when its visible scroll bounds or trigger state change.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example list backing data stored in `RefAny::new(RowsState::default())`).
/// * Virtual view context (`VirtualViewCallbackInfo`) containing visible clip bounds (`info.get_bounds()`) and measurement helpers.
///
/// # Returns
///
/// Populated `VirtualViewReturn` carrying the generated `Dom` slice for the requested bounds (or `VirtualViewReturn::default()` if unchanged).
pub type VirtualViewCallbackType =
    extern "C" fn(RefAny, VirtualViewCallbackInfo) -> VirtualViewReturn;

/// Callback that, given a rectangle area on the screen, returns the DOM
/// appropriate for that bounds (useful for infinite lists)
#[repr(C)]
pub struct VirtualViewCallback {
    /// C function pointer invoked when a `VirtualView` needs materialization or scrolling updates.
    pub cb: VirtualViewCallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}
impl_callback!(VirtualViewCallback, VirtualViewCallbackType);

// Host-invoker plumbing for VirtualViewCallback. See `crate::host_invoker`.
crate::impl_managed_callback! {
    wrapper:        VirtualViewCallback,
    info_ty:        VirtualViewCallbackInfo,
    return_ty:      VirtualViewReturn,
    default_ret:    VirtualViewReturn::default(),
    invoker_static: VIRTUAL_VIEW_CALLBACK_INVOKER,
    invoker_ty:     AzVirtualViewCallbackInvoker,
    thunk_fn:       az_virtual_view_callback_thunk,
    setter_fn:      AzApp_setVirtualViewCallbackInvoker,
    from_handle_fn: AzVirtualViewCallback_createFromHostHandle,
    from_handle_byref_fn: AzVirtualViewCallback_createFromHostHandleByref,
}

impl VirtualViewCallback {
    pub fn create(cb: VirtualViewCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

// Transient window content callback

/// Callback signature invoked to build the inner `Dom` tree of a `<transient-window>` (popup, menu, or tooltip) when shown.
///
/// # Arguments
///
/// * Caller-owned popup state wrapped in a `RefAny` (for example `RefAny::new(MenuModel::default())`).
///
/// # Returns
///
/// Inner `Dom` content rendered inside the transient window (for example `Dom::create_div().with_child(Dom::create_text("Item"))`).
pub type TransientContentCallbackType = extern "C" fn(RefAny) -> Dom;

/// Lazy callback that builds the `Dom` content of a `<transient-window>` popup panel only when shown.
///
/// - Avoids constructing, styling, and reconciling closed popup subtrees on every frame rebuild (see `Dom::with_transient_content`).
#[repr(C)]
pub struct TransientContentCallback {
    /// C function pointer invoked to build the DOM for a transient window.
    pub cb: TransientContentCallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}
impl_callback!(TransientContentCallback, TransientContentCallbackType);

// Host-invoker plumbing for TransientContentCallback. See `crate::host_invoker`.
// No argument carries a context: the thunk reads it from the invocation slot
// `invoke` sets. Without a host to ask, the window shows an empty block.
crate::impl_managed_callback! {
    wrapper:        TransientContentCallback,
    ctx_field:      ctx,
    data:           data: RefAny,
    args:           [],
    return_ty:      Dom,
    default_ret:    Dom::create_div(),
    invoker_static: TRANSIENT_CONTENT_CALLBACK_INVOKER,
    invoker_ty:     AzTransientContentCallbackInvoker,
    thunk_fn:       az_transient_content_callback_thunk,
    setter_fn:      AzApp_setTransientContentCallbackInvoker,
    from_handle_fn: AzTransientContentCallback_createFromHostHandle,
    from_handle_byref_fn: AzTransientContentCallback_createFromHostHandleByref,
}

impl TransientContentCallback {
    pub fn create(cb: TransientContentCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

// Caret / selection tween callbacks: driven by a short timer with progress `t` in `0.0..=1.0`,
// configured via `AppConfig.system_animations`. Caret blink is suppressed during a tween.

/// Interpolation inputs for animated text caret movement: previous rect, target rect, and linear progress (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
#[repr(C)]
pub struct CaretTweenInfo {
    /// Caret rectangle rendered in the previous frame (mid-flight retargets start from the interpolated position rather than the previous logical position).
    pub past: LogicalRect,
    /// Caret rectangle the current layout actually wants.
    pub current: LogicalRect,
    /// Linear time progress `0.0..=1.0` (elapsed / configured duration).
    /// Easing/curves are this function's job.
    pub t: f32,
}

/// Returns the caret rectangle to render at progress `info.t`
///
/// # Arguments
///
/// * Caller-owned animation state wrapped in a `RefAny` (for example `RefAny::new(CaretStyle::default())`).
/// * Interpolation context (`CaretTweenInfo`) carrying previous/target caret boxes and progress `info.t` in `0.0..=1.0`.
///
/// # Returns
///
/// Interpolated `LogicalRect` at progress `info.t` (for example a smoothly sliding 2px-wide caret rectangle).
pub type CaretTweenCallbackType = extern "C" fn(RefAny, CaretTweenInfo) -> LogicalRect;

/// C-ABI wrapper over a `CaretTweenCallbackType` (user-settable caret tween math)
#[repr(C)]
pub struct CaretTweenCallback {
    /// C function pointer called to animate or interpolate text caret movement.
    pub cb: CaretTweenCallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}
impl_callback!(CaretTweenCallback, CaretTweenCallbackType);

impl CaretTweenCallback {
    pub fn create(cb: CaretTweenCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

// Host-invoker plumbing (see core/src/host_invoker.rs). `CaretTweenInfo`
// carries no context, so the thunk reads it from the invocation slot.
crate::impl_managed_callback! {
    wrapper:        CaretTweenCallback,
    ctx_field:      ctx,
    data:           data: RefAny,
    args:           [info: CaretTweenInfo],
    return_ty:      LogicalRect,
    default_ret:    info.current,
    invoker_static: CARET_TWEEN_INVOKER,
    invoker_ty:     AzCaretTweenCallbackInvoker,
    thunk_fn:       az_caret_tween_callback_thunk,
    setter_fn:      AzApp_setCaretTweenCallbackInvoker,
    from_handle_fn: AzCaretTweenCallback_createFromHostHandle,
    from_handle_byref_fn: AzCaretTweenCallback_createFromHostHandleByref,
}

/// Interpolation inputs for animated text selection transitions: previous band rectangles, target rectangles, and linear progress (`0.0..=1.0`).
#[derive(Debug, Clone, PartialEq, PartialOrd)]
#[repr(C)]
pub struct SelectionTweenInfo {
    /// Selection rectangles rendered in the previous frame.
    pub past: LogicalRectVec,
    /// Selection rectangles the current layout actually wants.
    pub current: LogicalRectVec,
    /// Linear time progress `0.0..=1.0` (elapsed / configured duration).
    pub t: f32,
}

/// Custom selection animation callback returning interpolated rectangles for progress `info.t` (must return `info.current.len()` items).
///
/// # Arguments
///
/// * Caller-owned animation state wrapped in a `RefAny` (for example `RefAny::new(SelectionStyle::default())`).
/// * Interpolation context (`SelectionTweenInfo`) carrying start/end rectangles and progress `info.t` in `0.0..=1.0`.
///
/// # Returns
///
/// `LogicalRectVec` of interpolated selection rectangles for progress `info.t` (must contain `info.current.len()` items).
pub type SelectionTweenCallbackType = extern "C" fn(RefAny, SelectionTweenInfo) -> LogicalRectVec;

/// C-ABI wrapper over a `SelectionTweenCallbackType` (user-settable selection tween math)
#[repr(C)]
pub struct SelectionTweenCallback {
    /// C function pointer called to animate or interpolate selection geometry.
    pub cb: SelectionTweenCallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}
impl_callback!(SelectionTweenCallback, SelectionTweenCallbackType);

impl SelectionTweenCallback {
    pub fn create(cb: SelectionTweenCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

// Host-invoker plumbing. An empty result means "not animated": the framework
// then renders `info.current`.
crate::impl_managed_callback! {
    wrapper:        SelectionTweenCallback,
    ctx_field:      ctx,
    data:           data: RefAny,
    args:           [info: SelectionTweenInfo],
    return_ty:      LogicalRectVec,
    default_ret:    info.current.clone(),
    invoker_static: SELECTION_TWEEN_INVOKER,
    invoker_ty:     AzSelectionTweenCallbackInvoker,
    thunk_fn:       az_selection_tween_callback_thunk,
    setter_fn:      AzApp_setSelectionTweenCallbackInvoker,
    from_handle_fn: AzSelectionTweenCallback_createFromHostHandle,
    from_handle_byref_fn: AzSelectionTweenCallback_createFromHostHandleByref,
}

/// Trapezoidal velocity easing: quadratic ease-in over the first `RAMP`, constant-velocity
/// linear middle, and quadratic ease-out over the final `RAMP`.
#[inline]
fn trapezoid_ease(t: f32) -> f32 {
    const RAMP: f32 = 0.25;
    // Peak velocity so the total distance integrates to exactly 1.
    const V: f32 = 1.0 / (1.0 - RAMP);
    let t = t.clamp(0.0, 1.0);
    if t < RAMP {
        V * t * t / (2.0 * RAMP)
    } else if t <= 1.0 - RAMP {
        V * (RAMP / 2.0 + (t - RAMP))
    } else {
        let inv = 1.0 - t;
        1.0 - V * inv * inv / (2.0 * RAMP)
    }
}

#[inline]
// Plain `a + (b - a) * e`, NOT mul_add: fused multiply-add changes f32
// results, and tween geometry must be bit-reproducible across builds (the
// e2e corpus pins pixel-exact frames).
#[allow(clippy::suboptimal_flops)]
fn lerp_rect(from: LogicalRect, to: LogicalRect, e: f32) -> LogicalRect {
    LogicalRect {
        origin: LogicalPosition {
            x: from.origin.x + (to.origin.x - from.origin.x) * e,
            y: from.origin.y + (to.origin.y - from.origin.y) * e,
        },
        size: LogicalSize {
            width: from.size.width + (to.size.width - from.size.width) * e,
            height: from.size.height + (to.size.height - from.size.height) * e,
        },
    }
}

/// Default caret tween using trapezoidal-velocity interpolation of origin and size (see [`trapezoid_ease`]).
#[must_use]
pub extern "C" fn default_caret_tween(_data: RefAny, info: CaretTweenInfo) -> LogicalRect {
    lerp_rect(info.past, info.current, trapezoid_ease(info.t))
}

/// Default selection tween using trapezoidal-velocity interpolation paired geometrically by line.
///
/// Pairs `past` and `current` rectangles by vertical line overlap (stable when extending a
/// selection upward) rather than list index; unmatched lines appear at their final geometry
/// immediately, and each `past` rectangle is consumed at most once for bidi-split lines.
#[must_use]
pub extern "C" fn default_selection_tween(
    _data: RefAny,
    info: SelectionTweenInfo,
) -> LogicalRectVec {
    let e = trapezoid_ease(info.t);
    let past = info.past.as_ref();
    let mut taken = alloc::vec![false; past.len()];
    let out: Vec<LogicalRect> = info
        .current
        .as_ref()
        .iter()
        .map(|cur| {
            take_same_line_rect(past, &mut taken, *cur).map_or(*cur, |p| lerp_rect(p, *cur, e))
        })
        .collect();
    out.into()
}

/// Consumes and returns the closest unconsumed `past` rectangle on the same line as `cur`, or `None`.
///
/// Two rectangles share a line when their vertical centers are within half the shorter
/// rectangle's height (using positive comparisons so NaN geometry never pairs).
fn take_same_line_rect(
    past: &[LogicalRect],
    taken: &mut [bool],
    cur: LogicalRect,
) -> Option<LogicalRect> {
    let cur_centre = cur.origin.y + cur.size.height / 2.0;
    let mut best: Option<(usize, f32)> = None;

    for (i, p) in past.iter().enumerate() {
        if taken.get(i).copied().unwrap_or(true) {
            continue;
        }
        let dy = (p.origin.y + p.size.height / 2.0 - cur_centre).abs();
        let tolerance = p.size.height.min(cur.size.height) / 2.0;
        if dy <= tolerance && best.is_none_or(|(_, best_dy)| dy < best_dy) {
            best = Some((i, dy));
        }
    }

    let (idx, _) = best?;
    if let Some(slot) = taken.get_mut(idx) {
        *slot = true;
    }
    past.get(idx).copied()
}

/// Reason why a `VirtualView` callback is being invoked.
///
/// This helps the callback optimize its behavior based on why it's being called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C, u8)]
pub enum VirtualViewCallbackReason {
    /// Initial render - first time the `VirtualView` appears
    InitialRender,
    /// Parent DOM was recreated (cache invalidated)
    DomRecreated,
    /// Window/VirtualView bounds expanded beyond current `scroll_size`
    BoundsExpanded,
    /// Scroll position is near an edge (within `EDGE_THRESHOLD`, currently 200px)
    EdgeScrolled(EdgeType),
    /// Scroll position extends beyond current `scroll_size`
    ScrollBeyondContent,
}

/// Which edge triggered a scroll-based re-invocation
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub enum EdgeType {
    /// Top border edge of a layout box.
    Top,
    /// Bottom border edge of a layout box.
    Bottom,
    /// Left border edge of a layout box.
    Left,
    /// Right border edge of a layout box.
    Right,
}

/// Read-only context passed to a `VirtualView` callback containing container bounds, scroll offset, materialized rect, and DOM measurement hooks.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct VirtualViewCallbackInfo {
    /// Event that caused this `VirtualView` callback invocation (initial mount, scroll, resize, etc.).
    pub reason: VirtualViewCallbackReason,
    /// The window's system font cache: rust-fontconfig's, so only with the
    /// `system_fonts` feature (rust-fontconfig needs std).
    #[cfg(feature = "system_fonts")]
    pub system_fonts: *const FcFontCache,
    /// Opaque pointer to the window's decoded `ImageCache`.
    pub image_cache: *const ImageCache,
    /// Current dark or light appearance mode of the host window.
    pub window_mode: DarkLightMode,
    /// Current window frame state (`normal`, `minimized`, `maximized`, or `fullscreen`).
    ///
    /// - Reflects live window-manager transitions (such as edge snapping or tiling shortcuts) directly during virtual view callbacks without stale cached state.
    pub window_frame: WindowFrame,
    /// On-screen container bounds of the `VirtualView` computed from the outer DOM (read-only viewport target to render into).
    pub bounds: HidpiAdjustedBounds,
    /// Currently materialized sub-rectangle in virtual space returned by the previous invocation (`origin` = document start, `size` = extent; zero-sized on the first call).
    pub materialized: LogicalRect,
    /// Total virtual document bounds last declared by the view, determining the scrollbar extent.
    pub virtual_rect: LogicalRect,
    /// Live scroll offset in virtual document space, used to determine which virtual slice to materialize.
    pub scroll_offset: LogicalPosition,
    /// Pointer to the callable (`OptionRefAny`) for FFI language bindings (Python, etc.)
    /// Set by the caller before invoking the callback. Native Rust callbacks have this as null.
    callable_ptr: *const OptionRefAny,
    /// Opaque `MeasureDomFn` layout trampoline injected at invocation time for `measure_dom`; null when measurement is unavailable (causing `measure_dom` to return zero).
    measure_dom_fn: *const c_void,
    /// Opaque context pointer passed alongside `measure_dom_fn` when measuring subtrees.
    measure_dom_ctx: *mut c_void,
    /// Extension for future ABI stability (mutable data)
    _abi_mut: *mut c_void,
    /// The call this info was handed to (`HostCtxCarrier::set_call_number`), 0 before that.
    call: u64,
}

/// Trampoline function pointer signature for `VirtualViewCallbackInfo::measure_dom` and `VirtualViewCallbackInfo::measure_dom_shrink_to_fit`.
///
/// - Moves and consumes the temporary `Dom` passed via `*mut Dom`.
///
/// # Arguments
///
/// * Opaque layout window context pointer (`*mut c_void`) provided by the layout engine.
/// * Mutable pointer (`*mut Dom`) to the temporary `Dom` to measure (consumed by the trampoline).
/// * Available constraint `LogicalSize` (for example `LogicalSize::new(320.0, f32::INFINITY)` for width-constrained text wrapping).
/// * `MeasureDomMode` selecting min-content, max-content, or constrained layout measurement.
///
/// # Returns
///
/// Measured intrinsic content extent as a `LogicalSize` (for example `LogicalSize::new(280.0, 44.0)`).
pub type MeasureDomFn =
    extern "C" fn(*mut c_void, *mut Dom, LogicalSize, MeasureDomMode) -> LogicalSize;

/// Which question a `MeasureDomFn` answers about a DOM.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[repr(C)]
pub enum MeasureDomMode {
    /// Lays out the DOM within the given constraint box and returns the union of all node bounds (block roots stretch to the box width, suited for measuring wrapped height at a fixed width).
    Extent,
    /// Lays out the DOM at its intrinsic max-content width clamped to the given box, suited for sizing labels or popups.
    ShrinkToFit,
}

impl VirtualViewCallbackInfo {
    /// Writes a diagnostic log entry at `level` to the application log sink.
    ///
    /// # Arguments
    ///
    /// * `level` - Level parameter (`AppLogLevel`, passed as `AppLogLevel`).
    /// * `message` - Message string (for example `"Hello"`).
    pub fn log(&mut self, level: crate::resources::AppLogLevel, message: impl Into<AzString>) {
        let level_str = match level {
            crate::resources::AppLogLevel::Off => "off",
            crate::resources::AppLogLevel::Error => "error",
            crate::resources::AppLogLevel::Warn => "warn",
            crate::resources::AppLogLevel::Info => "info",
            crate::resources::AppLogLevel::Debug => "debug",
            crate::resources::AppLogLevel::Trace => "trace",
        };
        if level != crate::resources::AppLogLevel::Off {
            crate::diagnostics::emit(alloc::format!(
                "[azul][{}] {}",
                level_str,
                message.into().as_str()
            ));
        }
    }

    #[must_use]
    pub const fn new<'a>(
        reason: VirtualViewCallbackReason,
        #[cfg(feature = "system_fonts")] system_fonts: &'a FcFontCache,
        image_cache: &'a ImageCache,
        window_theme: DarkLightMode,
        window_frame: WindowFrame,
        bounds: HidpiAdjustedBounds,
        materialized: LogicalRect,
        virtual_rect: LogicalRect,
        scroll_offset: LogicalPosition,
    ) -> Self {
        Self {
            reason,
            #[cfg(feature = "system_fonts")]
            system_fonts: core::ptr::from_ref::<FcFontCache>(system_fonts),
            image_cache: core::ptr::from_ref::<ImageCache>(image_cache),
            window_mode: window_theme,
            window_frame,
            bounds,
            materialized,
            virtual_rect,
            scroll_offset,
            callable_ptr: core::ptr::null(),
            measure_dom_fn: core::ptr::null(),
            measure_dom_ctx: core::ptr::null_mut(),
            _abi_mut: core::ptr::null_mut(),
            call: 0,
        }
    }

    /// Set the callable pointer for FFI language bindings
    pub const fn set_callable_ptr(&mut self, callable: &OptionRefAny) {
        self.callable_ptr = core::ptr::from_ref::<OptionRefAny>(callable);
    }

    /// Inject the headless-measure trampoline (called by the layout crate
    /// right before the user callback is invoked).
    pub fn set_measure_dom_fn(&mut self, f: MeasureDomFn, ctx: *mut c_void) {
        self.measure_dom_fn = f as *const c_void;
        self.measure_dom_ctx = ctx;
    }

    /// Styles and lays out `dom` off-screen against `available` constraints without touching the live tree (`LogicalSize::zero()` if unsupported).
    ///
    /// # Arguments
    ///
    /// * `dom` - Dom parameter (`Dom`, for example `Dom::create_div()`).
    /// * `available` - Available parameter (`LogicalSize`, for example `LogicalSize::new(320.0, 240.0)`).
    ///
    /// # Returns
    ///
    /// Resulting `LogicalSize` value from `VirtualViewCallbackInfo::measure_dom`.
    #[must_use]
    pub fn measure_dom(&self, dom: Dom, available: LogicalSize) -> LogicalSize {
        if self.measure_dom_fn.is_null() {
            return LogicalSize::zero();
        }
        crate::host_invoker::ensure_call_runs(self.call, "VirtualViewCallbackInfo");
        // SAFETY: measure_dom_fn is only ever set via set_measure_dom_fn,
        // which stores a valid MeasureDomFn.
        let f: MeasureDomFn = unsafe { core::mem::transmute(self.measure_dom_fn) };
        let mut dom = core::mem::ManuallyDrop::new(dom);
        f(
            self.measure_dom_ctx,
            core::ptr::from_mut::<Dom>(&mut dom),
            available,
            MeasureDomMode::Extent,
        )
    }

    /// Measures `dom` off-screen at its intrinsic content size bounded by `bound` (`LogicalSize::zero()` if unsupported).
    ///
    /// # Arguments
    ///
    /// * `dom` - Dom parameter (`Dom`, for example `Dom::create_div()`).
    /// * `bound` - Bound parameter (`LogicalSize`, for example `LogicalSize::new(320.0, 240.0)`).
    ///
    /// # Returns
    ///
    /// Resulting `LogicalSize` value from `VirtualViewCallbackInfo::measure_dom_shrink_to_fit`.
    #[must_use]
    pub fn measure_dom_shrink_to_fit(&self, dom: Dom, bound: LogicalSize) -> LogicalSize {
        if self.measure_dom_fn.is_null() {
            return LogicalSize::zero();
        }
        crate::host_invoker::ensure_call_runs(self.call, "VirtualViewCallbackInfo");
        // SAFETY: see `measure_dom`.
        let f: MeasureDomFn = unsafe { core::mem::transmute(self.measure_dom_fn) };
        let mut dom = core::mem::ManuallyDrop::new(dom);
        f(
            self.measure_dom_ctx,
            core::ptr::from_mut::<Dom>(&mut dom),
            bound,
            MeasureDomMode::ShrinkToFit,
        )
    }

    /// Get the callable for FFI language bindings (Python, etc.)
    ///
    /// # Returns
    ///
    /// `OptionRefAny::Some(RefAny)` when available, or `OptionRefAny::None` if absent.
    #[must_use]
    pub fn get_ctx(&self) -> OptionRefAny {
        if self.callable_ptr.is_null() {
            OptionRefAny::None
        } else {
            crate::host_invoker::ensure_call_runs(self.call, "VirtualViewCallbackInfo");
            unsafe { (*self.callable_ptr).clone() }
        }
    }

    /// Returns the HiDPI-adjusted layout bounds of the `VirtualView` container.
    ///
    /// # Returns
    ///
    /// The requested bounds as `HidpiAdjustedBounds` (passed as `HidpiAdjustedBounds`).
    #[must_use]
    pub const fn get_bounds(&self) -> HidpiAdjustedBounds {
        self.bounds
    }

    #[cfg(feature = "system_fonts")]
    fn internal_get_system_fonts(&self) -> &FcFontCache {
        crate::host_invoker::ensure_call_runs(self.call, "VirtualViewCallbackInfo");
        unsafe { &*self.system_fonts }
    }
    fn internal_get_image_cache(&self) -> &ImageCache {
        crate::host_invoker::ensure_call_runs(self.call, "VirtualViewCallbackInfo");
        unsafe { &*self.image_cache }
    }
}

/// Return value of a `VirtualView` callback pairing optional updated DOM content with its `materialized` region and total `virtual_rect` bounds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct VirtualViewReturn {
    /// Optional new `Dom` (`Some(dom)` replaces content; `None` keeps existing DOM and only updates scroll bounds).
    pub dom: OptionDom,

    /// Sub-rectangle of virtual space materialized by this callback (`origin` is the top-left offset in virtual space; `size` is the rendered extent).
    pub materialized: LogicalRect,

    /// Full virtual document bounds represented by the scrollbars (typically `origin` at `(0, 0)` and total virtual `size`).
    pub virtual_rect: LogicalRect,
}

impl Default for VirtualViewReturn {
    fn default() -> Self {
        Self {
            dom: OptionDom::None,
            materialized: LogicalRect::zero(),
            virtual_rect: LogicalRect::zero(),
        }
    }
}

impl VirtualViewReturn {
    /// Creates a `VirtualViewReturn` with `dom`, materialized region `materialized`, and total virtual bounds `virtual_rect`.
    ///
    /// # Arguments
    ///
    /// * `dom` - Dom parameter (`Dom`, for example `Dom::create_div()`).
    /// * `materialized` - Materialized parameter (`LogicalRect`, for example `LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(100.0, 40.0))`).
    /// * `virtual_rect` - Virtual rect parameter (`LogicalRect`, for example `LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(100.0, 40.0))`).
    ///
    /// # Returns
    ///
    /// A new `VirtualViewReturn` instance initialized via `with_dom` (for example `VirtualViewReturn::with_dom(...)`).
    #[must_use]
    pub const fn with_dom(dom: Dom, materialized: LogicalRect, virtual_rect: LogicalRect) -> Self {
        Self {
            dom: OptionDom::Some(dom),
            materialized,
            virtual_rect,
        }
    }

    /// Returns a `VirtualViewReturn` keeping the existing DOM unchanged while updating `materialized` and `virtual_rect` bounds.
    ///
    /// # Arguments
    ///
    /// * `materialized` - Materialized parameter (`LogicalRect`, for example `LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(100.0, 40.0))`).
    /// * `virtual_rect` - Virtual rect parameter (`LogicalRect`, for example `LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(100.0, 40.0))`).
    ///
    /// # Returns
    ///
    /// A new `VirtualViewReturn` instance initialized via `keep_current` (for example `VirtualViewReturn::keep_current(...)`).
    #[must_use]
    pub const fn keep_current(materialized: LogicalRect, virtual_rect: LogicalRect) -> Self {
        Self {
            dom: OptionDom::None,
            materialized,
            virtual_rect,
        }
    }
}

// Thread callback

// Timer callback

/// Value returned by a timer callback controlling whether the UI updates and whether the timer keeps running.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct TimerCallbackReturn {
    /// Controls whether the UI DOM should refresh or repaint after this timer tick.
    pub should_update: Update,
    /// Controls whether the timer continues running or terminates after this tick.
    pub should_terminate: TerminateTimer,
}

impl TimerCallbackReturn {
    /// Creates a new `TimerCallbackReturn` with the given update and terminate flags.
    ///
    /// # Arguments
    ///
    /// * `should_update` - Should update parameter (`Update`, passed as `Update`).
    /// * `should_terminate` - Should terminate parameter (`TerminateTimer`, passed as `TerminateTimer`).
    ///
    /// # Returns
    ///
    /// A newly constructed `TimerCallbackReturn` instance ready for configuration or use.
    #[must_use]
    pub const fn create(should_update: Update, should_terminate: TerminateTimer) -> Self {
        Self {
            should_update,
            should_terminate,
        }
    }

    /// Timer continues running, no DOM update needed.
    ///
    /// # Returns
    ///
    /// A new `TimerCallbackReturn` instance initialized via `continue_unchanged` (for example `TimerCallbackReturn::continue_unchanged(...)`).
    #[must_use]
    pub const fn continue_unchanged() -> Self {
        Self {
            should_update: Update::DoNothing,
            should_terminate: TerminateTimer::Continue,
        }
    }

    /// Timer continues running and DOM should be refreshed.
    ///
    /// # Returns
    ///
    /// A new `TimerCallbackReturn` instance initialized via `continue_and_refresh_dom` (for example `TimerCallbackReturn::continue_and_refresh_dom(...)`).
    #[must_use]
    pub const fn continue_and_refresh_dom() -> Self {
        Self {
            should_update: Update::RefreshDom,
            should_terminate: TerminateTimer::Continue,
        }
    }

    /// Timer should stop, no DOM update needed.
    ///
    /// # Returns
    ///
    /// A new `TimerCallbackReturn` instance initialized via `terminate_unchanged` (for example `TimerCallbackReturn::terminate_unchanged(...)`).
    #[must_use]
    pub const fn terminate_unchanged() -> Self {
        Self {
            should_update: Update::DoNothing,
            should_terminate: TerminateTimer::Terminate,
        }
    }

    /// Timer should stop and DOM should be refreshed.
    ///
    /// # Returns
    ///
    /// A new `TimerCallbackReturn` instance initialized via `terminate_and_refresh_dom` (for example `TimerCallbackReturn::terminate_and_refresh_dom(...)`).
    #[must_use]
    pub const fn terminate_and_refresh_dom() -> Self {
        Self {
            should_update: Update::RefreshDom,
            should_terminate: TerminateTimer::Terminate,
        }
    }
}

impl Default for TimerCallbackReturn {
    fn default() -> Self {
        Self::continue_unchanged()
    }
}

/// The writing direction of the active locale, as
/// [`LayoutCallbackInfo::is_rtl`] reports it.
#[repr(u8)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum TextDirection {
    LeftToRight,
    RightToLeft,
}

/// Stack-allocated read-only references passed to [`LayoutCallbackInfo`].
///
/// Bundles image cache, GL context, font/localizer handles, system style, route state,
/// and display snapshots so `LayoutCallbackInfo::new()` takes a compact reference.
#[derive(Debug)]
#[repr(C)]
pub struct LayoutCallbackInfoRefData<'a> {
    pub locale: &'a AzString,
    pub accessed_locale: core::cell::Cell<bool>,
    pub accessed_text_direction: core::cell::Cell<bool>,
    pub text_direction: TextDirection,

    /// Allows the `layout()` function to reference image IDs
    pub image_cache: &'a ImageCache,
    /// OpenGL context so that the `layout()` function can render textures
    pub gl_context: &'a OptionGlContextPtr,
    /// Reference to the system font cache (only with `system_fonts`, see
    /// `VirtualViewCallbackInfo::system_fonts`)
    #[cfg(feature = "system_fonts")]
    pub system_fonts: &'a FcFontCache,
    /// Host-provided `Arc<azul_layout::text3::fontreg::RegisteredFonts>` (opaque to `azul-core`),
    /// downcast via `FontCacheSnapshot::from_layout_info`, or `None` if unavailable.
    pub registered_fonts: Option<&'a (dyn core::any::Any + Send + Sync)>,
    /// Host-provided `azul_layout::fluent::FluentLocalizerHandle` (opaque to `azul-core`),
    /// downcast via `azul_layout::fluent::fluent_localizer_of`, or `None` if unavailable.
    pub localizer: Option<&'a (dyn core::any::Any + Send + Sync)>,
    /// Platform-specific system style (colors, spacing, etc.)
    /// Used for CSD rendering and menu windows.
    pub system_style: Arc<SystemStyle>,
    /// Active route match (if routing is configured).
    /// Contains the matched pattern and extracted parameters.
    pub active_route: Option<&'a crate::resources::RouteMatch>,
    /// Snapshot of system monitors cloned before the layout pass (`azul-core` is `no_std`),
    /// allowing callbacks to bound initial DOM size against monitor dimensions.
    pub monitors: crate::window::MonitorVec,
    /// Live safe-area insets (system bars, cutouts, on-screen keyboard) for the current pass.
    pub safe_area: azul_css::system::SafeAreaInsets,
    /// Snapshot of window-coordinate display feature bounds (cutouts, rounded corners, system bars,
    /// fingerprint sensor) for `LayoutCallbackInfo::get_display_features`.
    pub display_features: crate::display_features::DisplayFeatures,
    /// Snapshot of registered global hotkeys (relative to this window) for
    /// `LayoutCallbackInfo::get_global_hotkey_status`.
    pub global_hotkeys: crate::global_hotkey::GlobalHotkeyInfoVec,
    /// The id of the window this `layout()` builds (`FullWindowState::window_id`,
    /// the app's name for the window): what `LayoutCallbackInfo::get_window_id`
    /// answers.
    pub window_id: &'a AzString,
}

/// Reason the layout callback was invoked (`Resize`, `ThemeChange`, `RouteChange`, etc.).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
#[derive(Default)]
pub enum RelayoutReason {
    /// First layout call for this window.
    #[default]
    Initial = 0,
    /// A user callback returned `Update::RefreshDom`.
    RefreshDom = 1,
    /// Window dimensions crossed a CSS breakpoint or DPI scale changed; callbacks can branch on `info.window_size` or width helpers to adapt layout structure.
    Resize = 2,
    /// Window light or dark mode changed and the previous `layout()` call read `LayoutCallbackInfo::get_mode` (otherwise mode changes only restyle).
    ModeChange = 3,
    /// `CallbackInfo::switch_route` or `set_route_param` produced a new
    /// route match. The callback should branch on
    /// `info.get_active_route()`.
    RouteChange = 4,
    /// Catch-all for relayouts that don't fit one of the above categories.
    Other = 5,
    /// Application theme changed via `CallbackInfo::set_theme`, recreating every window's DOM for `info.get_theme()` so widgets can adapt their structure.
    ThemeChange = 6,
}

impl RelayoutReason {
    /// Returns `true` if nodes moved by this relayout should animate (`Initial`, `RefreshDom`,
    /// `RouteChange`, `Other`), or `false` to reflow in place (`Resize`, `ModeChange`, `ThemeChange`).
    #[must_use]
    pub const fn animates_moves(self) -> bool {
        match self {
            Self::Initial | Self::RefreshDom | Self::RouteChange | Self::Other => true,
            Self::Resize | Self::ModeChange | Self::ThemeChange => false,
        }
    }
}

/// Read-only context passed to the root layout callback providing window dimensions, theme mode, relayout reason, and font/image queries.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct LayoutCallbackInfo {
    /// Single reference to all readonly reference data
    /// This consolidates 4 individual parameters into 1, improving API ergonomics
    ref_data: *const LayoutCallbackInfoRefData<'static>,
    /// Current window dimensions passed to layout callbacks for responsive UI branching.
    pub window_size: WindowSize,
    /// The window's dark / light mode; reading it registers the UI as
    /// depending on it
    pub mode: DarkLightMode,
    /// What triggered this `layout()` call. Read via `relayout_reason()`.
    pub relayout_reason: RelayoutReason,
    /// Pointer to the callable (`OptionRefAny`) for FFI language bindings (Python, etc.)
    /// Set by the caller before invoking the callback. Native Rust callbacks have this as null.
    callable_ptr: *const OptionRefAny,
    /// Extension for future ABI stability (mutable data)
    _abi_mut: *mut c_void,
    /// The call this info was handed to (`HostCtxCarrier::set_call_number`), 0 before that.
    call: u64,
}

/// One recorded window-size query made by a `layout()` callback.
///
/// See [`LayoutCallbackInfo::window_width_less_than`] & co. The engine replays
/// these against a
/// prospective new size to decide whether a resize could change the DOM at
/// all: if no recorded answer flips (and no CSS breakpoint is crossed), the
/// callback is provably size-stable across that resize and is not re-invoked.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SizeQuery {
    pub axis: SizeQueryAxis,
    pub op: SizeQueryOp,
    pub threshold_px: f32,
    /// The answer given at recording time, evaluated against the size the
    /// callback actually saw.
    pub answer: bool,
}

/// Which window dimension a [`SizeQuery`] tested.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeQueryAxis {
    Width,
    Height,
}

/// Comparison operator recorded by a [`SizeQuery`].
///
/// Preserves exact `<` vs. `>=` boundary semantics for replay on resize.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeQueryOp {
    /// `dim < threshold` (`window_width_less_than` / `window_height_less_than`)
    LessThan,
    /// `dim > threshold` (`window_width_greater_than` / `window_height_greater_than`)
    GreaterThan,
    /// `dim >= threshold` (the lower bound of `window_*_between`)
    GreaterOrEqual,
    /// `dim <= threshold` (the upper bound of `window_*_between`)
    LessOrEqual,
}

impl SizeQuery {
    /// Evaluates this query at `size` to compare with [`Self::answer`]; must match the
    /// recording method operators in [`SizeQueryOp`] so boundary resizes are never skipped.
    #[must_use]
    pub fn answer_at(&self, size: LogicalSize) -> bool {
        let dim = match self.axis {
            SizeQueryAxis::Width => size.width,
            SizeQueryAxis::Height => size.height,
        };
        match self.op {
            SizeQueryOp::LessThan => dim < self.threshold_px,
            SizeQueryOp::GreaterThan => dim > self.threshold_px,
            SizeQueryOp::GreaterOrEqual => dim >= self.threshold_px,
            SizeQueryOp::LessOrEqual => dim <= self.threshold_px,
        }
    }

    /// Would this query's answer differ at `size` from the recorded one?
    #[must_use]
    pub fn flips_at(&self, size: LogicalSize) -> bool {
        self.answer_at(size) != self.answer
    }
}

/// Thread-local recorder backing [`LayoutCallbackInfo::window_width_less_than`] and siblings.
///
/// Drained synchronously on the calling thread right after `layout()` returns (`LayoutCallbackInfo`
/// is FFI-frozen). Exceeding the query cap latches an `overflowed` flag rather than dropping
/// queries, falling back to re-invoking `layout()` on every resize.
#[cfg(feature = "std")]
mod size_query_recorder {
    use super::SizeQuery;

    /// More distinct thresholds than any real breakpoint scheme uses; a
    /// callback exceeding this is generating them programmatically.
    pub(super) const SIZE_QUERY_CAP: usize = 256;

    std::thread_local! {
        // Thread-scoped, not a field: the layout callback runs synchronously on the calling
        // thread, and `LayoutCallbackInfo` is FFI-frozen (api.json), so it has no field to carry
        // what the callback records; the engine drains it right after the callback returns.
        static RECORDED: core::cell::RefCell<(Vec<SizeQuery>, bool)> =
            const { core::cell::RefCell::new((Vec::new(), false)) };
    }

    pub(super) fn record(q: SizeQuery) {
        RECORDED.with(|r| {
            let mut r = r.borrow_mut();
            // The same question twice is one dependency: a layout callback that reads the size in a dozen places
            // (a raw read records its two bounds each time) must not run into the cap by asking the same thing.
            if r.0.contains(&q) {
                return;
            }
            if r.0.len() >= SIZE_QUERY_CAP {
                r.1 = true; // overflowed: the drain must report "unbounded"
            } else {
                r.0.push(q);
            }
        });
    }

    /// Drains recorded queries as `(queries, overflowed)`; if `overflowed`, treat any resize as DOM-changing.
    pub(super) fn take() -> (Vec<SizeQuery>, bool) {
        RECORDED.with(|r| {
            let mut r = r.borrow_mut();
            let overflowed = r.1;
            r.1 = false;
            (core::mem::take(&mut r.0), overflowed)
        })
    }
}

#[cfg(feature = "std")]
fn record_size_query(q: SizeQuery) {
    size_query_recorder::record(q);
}

/// Without `std`, size queries evaluate accurately without recording, so breakpoint resizes re-invoke `layout()`.
#[cfg(not(feature = "std"))]
fn record_size_query(_q: SizeQuery) {}

/// Drains size queries recorded on the current thread since the last drain.
///
/// Call right after `layout()` returns; `overflowed == true` means the list is incomplete and
/// callers must treat the callback as size-dependent across all resizes.
#[cfg(feature = "std")]
#[must_use]
pub fn take_recorded_size_queries() -> (alloc::vec::Vec<SizeQuery>, bool) {
    size_query_recorder::take()
}

#[cfg(not(feature = "std"))]
#[must_use]
pub fn take_recorded_size_queries() -> (alloc::vec::Vec<SizeQuery>, bool) {
    (alloc::vec::Vec::new(), false)
}

/// Thread-local window size and UI state scope active while building a widget DOM without
/// [`LayoutCallbackInfo`] (recorded alongside callback queries via [`build_window_width_less_than`]).
#[cfg(feature = "std")]
mod build_window {
    use crate::geom::LogicalSize;

    std::thread_local! {
        /// Window size scoped to the current thread while [`super::WindowSizeScope`] is active.
        ///
        /// Thread-scoped because widget `dom()` builders run synchronously without [`LayoutCallbackInfo`].
        pub(super) static SIZE: core::cell::Cell<Option<LogicalSize>> =
            const { core::cell::Cell::new(None) };
        /// Whether that window has its tab content folded away (`WindowFlags::tab_content_hidden`).
        pub(super) static TAB_CONTENT_HIDDEN: core::cell::Cell<bool> =
            const { core::cell::Cell::new(false) };
        /// Whether a tab strip of the build in this scope has taken the window's one chevron.
        pub(super) static TAB_TOGGLE_TAKEN: core::cell::Cell<bool> =
            const { core::cell::Cell::new(false) };
        /// Whether the scoped window uses a simulated phone preset (`WindowFlags::display_preset` is not `Off`).
        pub(super) static SIMULATED_PHONE: core::cell::Cell<bool> =
            const { core::cell::Cell::new(false) };
    }
}

/// Thread-bound RAII guard binding the current DOM build to a specific window size
/// ([`build_window_width_less_than`]).
///
/// Entered around `layout()` calls; dropping restores the enclosing scope.
#[must_use = "the scope ends when the guard is dropped"]
pub struct WindowSizeScope {
    #[cfg(feature = "std")]
    previous: Option<LogicalSize>,
    #[cfg(feature = "std")]
    previous_hidden: bool,
    #[cfg(feature = "std")]
    previous_taken: bool,
    #[cfg(feature = "std")]
    previous_phone: bool,
    /// `!Send`: the scope belongs to the thread whose build it frames.
    _thread_bound: core::marker::PhantomData<*const ()>,
}

impl WindowSizeScope {
    /// Build for a window of `size` (logical px) until the returned guard is
    /// dropped.
    pub fn enter(size: LogicalSize) -> Self {
        Self::enter_with(size, false)
    }

    /// Enters a scope with `tab_content_hidden` (`WindowFlags::tab_content_hidden`) for
    /// [`build_tab_content_hidden`] and resets the tab-content toggle flag
    /// ([`build_take_tab_content_toggle`]).
    pub fn enter_with(size: LogicalSize, tab_content_hidden: bool) -> Self {
        Self::enter_for_window(size, tab_content_hidden, false)
    }

    /// Enters a scope with `tab_content_hidden` and `simulated_phone`
    /// (`WindowFlags::display_preset` is not `Off`) for [`build_window_simulates_phone`].
    pub fn enter_for_window(size: LogicalSize, tab_content_hidden: bool, simulated_phone: bool) -> Self {
        #[cfg(feature = "std")]
        let previous = build_window::SIZE
            .try_with(|scoped| scoped.replace(Some(size)))
            .ok()
            .flatten();
        #[cfg(feature = "std")]
        let previous_hidden = build_window::TAB_CONTENT_HIDDEN
            .try_with(|scoped| scoped.replace(tab_content_hidden))
            .unwrap_or(false);
        #[cfg(feature = "std")]
        let previous_taken = build_window::TAB_TOGGLE_TAKEN
            .try_with(|scoped| scoped.replace(false))
            .unwrap_or(false);
        #[cfg(feature = "std")]
        let previous_phone = build_window::SIMULATED_PHONE
            .try_with(|scoped| scoped.replace(simulated_phone))
            .unwrap_or(false);
        #[cfg(not(feature = "std"))]
        let _ = (size, tab_content_hidden, simulated_phone);
        Self {
            #[cfg(feature = "std")]
            previous,
            #[cfg(feature = "std")]
            previous_hidden,
            #[cfg(feature = "std")]
            previous_taken,
            #[cfg(feature = "std")]
            previous_phone,
            _thread_bound: core::marker::PhantomData,
        }
    }
}

impl Drop for WindowSizeScope {
    fn drop(&mut self) {
        #[cfg(feature = "std")]
        {
            let previous = self.previous.take();
            let _ = build_window::SIZE.try_with(|scoped| scoped.set(previous));
            let _ = build_window::TAB_CONTENT_HIDDEN.try_with(|scoped| scoped.set(self.previous_hidden));
            let _ = build_window::TAB_TOGGLE_TAKEN.try_with(|scoped| scoped.set(self.previous_taken));
            let _ = build_window::SIMULATED_PHONE.try_with(|scoped| scoped.set(self.previous_phone));
        }
    }
}

impl core::fmt::Debug for WindowSizeScope {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("WindowSizeScope").finish_non_exhaustive()
    }
}

/// Returns whether the scoped build window is narrower than `px` (logical px), or `None`
/// outside a [`WindowSizeScope`].
///
/// Queries are recorded for resize replay alongside [`LayoutCallbackInfo::window_width_less_than`].
#[must_use]
pub fn build_window_width_less_than(px: f32) -> Option<bool> {
    let width = build_window_size()?.width;
    let answer = width < px;
    record_size_query(SizeQuery {
        axis: SizeQueryAxis::Width,
        op: SizeQueryOp::LessThan,
        threshold_px: px,
        answer,
    });
    Some(answer)
}

/// Returns whether the scoped build window is shorter than `px` (logical px), or `None`
/// outside a [`WindowSizeScope`].
///
/// The height twin of [`build_window_width_less_than`], recorded the same way for resize replay
/// ([`LayoutCallbackInfo::window_height_less_than`]): a resize across `px` builds the DOM again.
#[must_use]
pub fn build_window_height_less_than(px: f32) -> Option<bool> {
    let height = build_window_size()?.height;
    let answer = height < px;
    record_size_query(SizeQuery {
        axis: SizeQueryAxis::Height,
        op: SizeQueryOp::LessThan,
        threshold_px: px,
        answer,
    });
    Some(answer)
}

/// Returns `WindowFlags::tab_content_hidden` for the active build window (`false` outside a scope;
/// toggling triggers a fresh layout directly rather than recording a resize query).
#[must_use]
pub fn build_tab_content_hidden() -> bool {
    #[cfg(feature = "std")]
    {
        build_window::TAB_CONTENT_HIDDEN.try_with(core::cell::Cell::get).unwrap_or(false)
    }
    #[cfg(not(feature = "std"))]
    {
        false
    }
}

/// Returns `true` if `WindowFlags::display_preset` simulates a phone layout in the active build
/// scope (`false` outside a scope).
#[must_use]
pub fn build_window_simulates_phone() -> bool {
    #[cfg(feature = "std")]
    {
        build_window::SIMULATED_PHONE.try_with(core::cell::Cell::get).unwrap_or(false)
    }
    #[cfg(not(feature = "std"))]
    {
        false
    }
}

/// Claims the single window-level tab-content toggle chevron for the first requesting tab strip
/// in the active build scope (`true` outside a scope).
#[must_use]
pub fn build_take_tab_content_toggle() -> bool {
    #[cfg(feature = "std")]
    {
        if build_window_size().is_none() {
            return true;
        }
        build_window::TAB_TOGGLE_TAKEN
            .try_with(|taken| !taken.replace(true))
            .unwrap_or(true)
    }
    #[cfg(not(feature = "std"))]
    {
        true
    }
}

/// The window the DOM being built on this thread is for ([`WindowSizeScope`]).
#[cfg(feature = "std")]
fn build_window_size() -> Option<LogicalSize> {
    build_window::SIZE
        .try_with(core::cell::Cell::get)
        .ok()
        .flatten()
}

/// Without `std` there is no thread-local scope: no DOM is ever built for a
/// window a widget can ask about.
#[cfg(not(feature = "std"))]
const fn build_window_size() -> Option<LogicalSize> {
    None
}

/// Identifies which aspects of `SystemStyle` a layout callback reads (`LayoutCallbackInfo::depends_on_system_style`) to avoid unnecessary full DOM rebuilds on unrelated theme changes.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SystemStyleDependency {
    /// The light/dark polarity alone (`LayoutCallbackInfo.get_theme()`).
    Theme,
    /// The color palette: text, background, accent, button, selection.
    Colors,
    /// The UI fonts - family, size, weight.
    Fonts,
    /// Sizing and spacing metrics: control sizes, scrollbar geometry, titlebar layout, input timings, focus ring.
    Metrics,
    /// The icon theme and the icon styling options.
    Icons,
    /// Accessibility and motion preferences - reduced motion, high contrast, animation speed.
    Accessibility,
    /// Everything: the callback took the whole `SystemStyle` and the engine
    /// cannot see which parts of it were read. The conservative answer, and
    /// what `LayoutCallbackInfo::get_system_style` records.
    Everything,
}

impl SystemStyleDependency {
    /// This facet's bit in a [`SystemStyleDependencies`] mask.
    #[must_use]
    pub const fn bit(self) -> u32 {
        match self {
            Self::Theme => 1 << 0,
            Self::Colors => 1 << 1,
            Self::Fonts => 1 << 2,
            Self::Metrics => 1 << 3,
            Self::Icons => 1 << 4,
            Self::Accessibility => 1 << 5,
            Self::Everything => u32::MAX,
        }
    }
}

/// Bitmask of [`SystemStyleDependency`] facets declared during a `layout()` call.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct SystemStyleDependencies {
    /// Bitmask over [`SystemStyleDependency::bit`] (`0` = undeclared; see [`Self::dom_depends_on_change`]).
    pub facets: u32,
}

impl SystemStyleDependencies {
    /// Empty dependency set (no facets declared).
    #[must_use]
    pub const fn empty() -> Self {
        Self { facets: 0 }
    }

    /// Dependency set matching all facets (default assumption for undeclared callbacks).
    #[must_use]
    pub const fn all() -> Self {
        Self { facets: u32::MAX }
    }

    /// Returns `true` if no dependency facets have been declared.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.facets == 0
    }

    /// Fold one facet in.
    pub const fn insert(&mut self, dep: SystemStyleDependency) {
        self.facets |= dep.bit();
    }

    /// Fold another set in.
    pub const fn union(&mut self, other: Self) {
        self.facets |= other.facets;
    }

    /// Was `dep` declared? `Everything` implies every facet.
    #[must_use]
    pub const fn contains(&self, dep: SystemStyleDependency) -> bool {
        let bit = dep.bit();
        self.facets & bit == bit
    }

    /// Returns `true` if changing from `old` to `new` requires a full `Update::RefreshDom`
    /// rather than a restyle.
    ///
    /// An empty set conservatively returns `old != new` so callbacks that do not opt into
    /// dependency tracking still rebuild when system colors or metrics change.
    #[must_use]
    pub fn dom_depends_on_change(&self, old: &SystemStyle, new: &SystemStyle) -> bool {
        if self.is_empty() {
            return old != new;
        }
        if self.contains(SystemStyleDependency::Theme) && old.mode != new.mode {
            return true;
        }
        if self.contains(SystemStyleDependency::Colors) && old.colors != new.colors {
            return true;
        }
        if self.contains(SystemStyleDependency::Fonts) && old.fonts != new.fonts {
            return true;
        }
        if self.contains(SystemStyleDependency::Metrics)
            && (old.metrics != new.metrics
                || old.input != new.input
                || old.focus_visuals != new.focus_visuals
                || old.scrollbar != new.scrollbar
                || old.scrollbar_preferences != new.scrollbar_preferences)
        {
            return true;
        }
        if self.contains(SystemStyleDependency::Icons)
            && (old.icon_style != new.icon_style
                || old.visual_hints != new.visual_hints
                || old.linux.icon_theme != new.linux.icon_theme)
        {
            return true;
        }
        if self.contains(SystemStyleDependency::Accessibility)
            && (old.accessibility != new.accessibility
                || old.preferences != new.preferences
                || old.animation != new.animation
                || old.prefers_reduced_motion != new.prefers_reduced_motion
                || old.prefers_high_contrast != new.prefers_high_contrast)
        {
            return true;
        }
        false
    }
}

/// Thread-local recorder backing [`LayoutCallbackInfo::depends_on_system_style`].
///
/// Drained synchronously on the calling thread after `layout()` returns (the FFI-frozen info
/// struct cannot hold this field). Unlike size queries, a bitmask cannot overflow.
#[cfg(feature = "std")]
mod style_dep_recorder {
    use super::SystemStyleDependencies;

    std::thread_local! {
        // Thread-scoped for the reason of the size-query recorder above: the FFI-frozen
        // `LayoutCallbackInfo` carries no field for it, and the callback runs on this thread.
        static DECLARED: core::cell::Cell<SystemStyleDependencies> =
            const { core::cell::Cell::new(SystemStyleDependencies { facets: 0 }) };
    }

    pub(super) fn record(dep: super::SystemStyleDependency) {
        DECLARED.with(|d| {
            let mut set = d.get();
            set.insert(dep);
            d.set(set);
        });
    }

    pub(super) fn take() -> SystemStyleDependencies {
        DECLARED.with(core::cell::Cell::take)
    }
}

#[cfg(feature = "std")]
fn record_style_dependency(dep: SystemStyleDependency) {
    style_dep_recorder::record(dep);
}

/// Without `std`, style dependency recording is a no-op and all system-style changes trigger a rebuild.
#[cfg(not(feature = "std"))]
fn record_style_dependency(_dep: SystemStyleDependency) {}

/// Drains system-style dependencies recorded on the current thread since the last drain.
///
/// Call right after `layout()` returns; an empty set causes
/// [`SystemStyleDependencies::dom_depends_on_change`] to assume full style dependence.
#[cfg(feature = "std")]
#[must_use]
pub fn take_recorded_style_dependencies() -> SystemStyleDependencies {
    style_dep_recorder::take()
}

#[cfg(not(feature = "std"))]
#[must_use]
pub fn take_recorded_style_dependencies() -> SystemStyleDependencies {
    SystemStyleDependencies::empty()
}

impl core::fmt::Debug for LayoutCallbackInfo {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LayoutCallbackInfo")
            .field("window_size", &self.window_size)
            .field("theme", &self.mode)
            .field("relayout_reason", &self.relayout_reason)
            .finish_non_exhaustive()
    }
}

impl LayoutCallbackInfo {
    /// Returns the active BCP 47 locale and subscribes this layout callback to re-run when the locale changes.
    ///
    /// # Returns
    ///
    /// The requested locale as `String` (for example `"Hello"`).
    #[must_use]
    pub fn get_locale(&self) -> &AzString {
        let data = self.live_data();
        data.accessed_locale.set(true);
        data.locale
    }

    /// Returns whether the active locale uses right-to-left text direction and subscribes this layout callback to direction changes.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_rtl(&self) -> bool {
        let data = self.live_data();
        data.accessed_text_direction.set(true);
        data.text_direction == TextDirection::RightToLeft
    }

    /// Writes a diagnostic log entry at `level` to the application log sink.
    ///
    /// # Arguments
    ///
    /// * `level` - Level parameter (`AppLogLevel`, passed as `AppLogLevel`).
    /// * `message` - Message string (for example `"Hello"`).
    pub fn log(&mut self, level: crate::resources::AppLogLevel, message: impl Into<AzString>) {
        let level_str = match level {
            crate::resources::AppLogLevel::Off => "off",
            crate::resources::AppLogLevel::Error => "error",
            crate::resources::AppLogLevel::Warn => "warn",
            crate::resources::AppLogLevel::Info => "info",
            crate::resources::AppLogLevel::Debug => "debug",
            crate::resources::AppLogLevel::Trace => "trace",
        };
        if level != crate::resources::AppLogLevel::Off {
            crate::diagnostics::emit(alloc::format!(
                "[azul][{}] {}",
                level_str,
                message.into().as_str()
            ));
        }
    }

    #[must_use]
    pub const fn new<'a>(
        ref_data: &'a LayoutCallbackInfoRefData<'a>,
        window_size: WindowSize,
        theme: DarkLightMode,
    ) -> Self {
        Self::new_with_reason(ref_data, window_size, theme, RelayoutReason::Initial)
    }

    // the `as *const ...<'static>` is a deliberate 'a -> 'static lifetime launder
    // on the raw pointer (see SAFETY note below), not a redundant cast.
    #[allow(clippy::unnecessary_cast)]
    #[must_use]
    pub const fn new_with_reason<'a>(
        ref_data: &'a LayoutCallbackInfoRefData<'a>,
        window_size: WindowSize,
        theme: DarkLightMode,
        relayout_reason: RelayoutReason,
    ) -> Self {
        Self {
            // SAFETY: We cast away the lifetime 'a to 'static because LayoutCallbackInfo
            // only lives for the duration of the callback, which is shorter than 'a
            ref_data: core::ptr::from_ref::<LayoutCallbackInfoRefData<'a>>(ref_data)
                as *const LayoutCallbackInfoRefData<'static>,
            window_size,
            mode: theme,
            relayout_reason,
            callable_ptr: core::ptr::null(),
            _abi_mut: core::ptr::null_mut(),
            call: 0,
        }
    }

    /// What the layout pass knows, as long as the callback runs.
    fn live_data(&self) -> &LayoutCallbackInfoRefData<'static> {
        crate::host_invoker::ensure_call_runs(self.call, "LayoutCallbackInfo");
        // SAFETY: the call runs, so the record on the stack of its caller is alive.
        unsafe { &*self.ref_data }
    }

    /// Returns what triggered the current `layout()` invocation.
    ///
    /// # Returns
    ///
    /// Resulting `RelayoutReason` value from `LayoutCallbackInfo::relayout_reason`.
    #[must_use]
    pub const fn relayout_reason(&self) -> RelayoutReason {
        self.relayout_reason
    }

    /// Returns the `window_id` identifier configured in `WindowCreateOptions` (empty if unset).
    ///
    /// # Returns
    ///
    /// The requested window id as `String` (for example `"Hello"`).
    #[must_use]
    pub fn get_window_id(&self) -> AzString {
        self.live_data().window_id.clone()
    }

    /// Returns whether the window's logical viewport width exceeds `width_px` (a recorded query, as
    /// [`Self::window_width_greater_than`]: the layout callback is called again when a resize flips the answer).
    ///
    /// # Arguments
    ///
    /// * `width_px` - Width px value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// `true` if `viewport_bigger_than` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn viewport_bigger_than(&self, width_px: f32) -> bool {
        self.window_width_greater_than(width_px)
    }

    /// Returns safe-area insets (system bars, notches, and on-screen keyboard) in logical pixels for layout positioning.
    ///
    /// # Returns
    ///
    /// The requested safe area insets as `SafeAreaInsets` (passed as `SafeAreaInsets`).
    #[must_use]
    pub fn get_safe_area_insets(&self) -> azul_css::system::SafeAreaInsets {
        // SAFETY: same contract as `get_monitors` above — `ref_data` is set
        // for the duration of the layout call.
        self.live_data().safe_area
    }

    /// Returns physical display feature geometries (camera cutouts, notches, rounded corners, system bars, fingerprint sensor) in logical window pixels from top-left.
    ///
    /// - Unlike `get_safe_area_insets` (which merges obstructions into per-side insets), this provides exact shapes for laying out content around cutouts.
    /// - Updated by the platform shell on rotation or window geometry changes; empty on desktop windows.
    ///
    /// # Returns
    ///
    /// The current `DisplayFeatures` geometry collection for this window.
    #[must_use]
    pub fn get_display_features(&self) -> crate::display_features::DisplayFeatures {
        // SAFETY: same contract as `get_safe_area_insets` above.
        self.live_data().display_features.clone()
    }

    /// Set the callable pointer for FFI language bindings
    pub const fn set_callable_ptr(&mut self, callable: &OptionRefAny) {
        self.callable_ptr = core::ptr::from_ref::<OptionRefAny>(callable);
    }

    /// Get the callable for FFI language bindings (Python, etc.)
    ///
    /// # Returns
    ///
    /// `OptionRefAny::Some(RefAny)` when available, or `OptionRefAny::None` if absent.
    #[must_use]
    pub fn get_ctx(&self) -> OptionRefAny {
        if self.callable_ptr.is_null() {
            OptionRefAny::None
        } else {
            crate::host_invoker::ensure_call_runs(self.call, "LayoutCallbackInfo");
            unsafe { (*self.callable_ptr).clone() }
        }
    }

    /// Declares a system-wide `hotkey` for this layout pass, releasing any previously declared hotkeys omitted from the pass.
    ///
    /// # Arguments
    ///
    /// * `hotkey` - Global keyboard shortcut definition (`GlobalHotkey`) (for example Ctrl+Shift+K).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `LayoutCallbackInfo::add_global_hotkey` (`CallbackType` callback wrapper).
    pub fn add_global_hotkey<C: Into<CoreCallback>>(
        &self,
        hotkey: crate::global_hotkey::GlobalHotkey,
        data: RefAny,
        callback: C,
    ) {
        crate::global_hotkey::record_declaration(
            crate::global_hotkey::GlobalHotkeyCallbackData::create(hotkey, data, callback.into()),
        );
    }

    /// `add_global_hotkey` with the text the desktop shows for it:
    /// the Wayland portal asks the user with it and lists it in the
    /// desktop's shortcut settings.
    ///
    /// # Arguments
    ///
    /// * `hotkey` - Global keyboard shortcut definition (`GlobalHotkey`) (for example Ctrl+Shift+K).
    /// * `description` - Description string (for example `"Hello"`).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `LayoutCallbackInfo::add_global_hotkey_with_description` (`CallbackType` callback wrapper).
    pub fn add_global_hotkey_with_description<C: Into<CoreCallback>>(
        &self,
        hotkey: crate::global_hotkey::GlobalHotkey,
        description: AzString,
        data: RefAny,
        callback: C,
    ) {
        crate::global_hotkey::record_declaration(crate::global_hotkey::GlobalHotkeyCallbackData {
            hotkey,
            description,
            callback: callback.into(),
            refany: data,
        });
    }

    /// Returns `hotkey`'s registration status and subscribes this layout callback to status updates.
    ///
    /// # Arguments
    ///
    /// * `hotkey` - Global keyboard shortcut definition (`GlobalHotkey`) (for example Ctrl+Shift+K).
    ///
    /// # Returns
    ///
    /// The requested global hotkey status as `GlobalHotkeyStatus` (passed as `GlobalHotkeyStatus`).
    #[must_use]
    pub fn get_global_hotkey_status(
        &self,
        hotkey: crate::global_hotkey::GlobalHotkey,
    ) -> crate::global_hotkey::GlobalHotkeyStatus {
        crate::global_hotkey::record_status_read();
        let snapshot = &self.live_data().global_hotkeys;
        crate::global_hotkey::status_in(snapshot.as_ref(), &hotkey)
    }

    /// Returns all registered global hotkeys with their current status and owner, and subscribes this callback to status updates.
    ///
    /// # Returns
    ///
    /// The requested global hotkeys as `GlobalHotkeyInfoVec` (passed as `GlobalHotkeyInfoVec`).
    #[must_use]
    pub fn get_global_hotkeys(&self) -> crate::global_hotkey::GlobalHotkeyInfoVec {
        crate::global_hotkey::record_status_read();
        self.live_data().global_hotkeys.clone()
    }

    /// Declares that the DOM built by this layout callback depends on `dep` so unrelated system style changes only trigger a restyle instead of a full DOM rebuild.
    /// Calling this narrows tracking; callbacks that never call it are rebuilt on every system-style change.
    ///
    /// # Arguments
    ///
    /// * `dep` - Dep parameter (`SystemStyleDependency`, passed as `SystemStyleDependency`).
    #[allow(clippy::unused_self)] // C-ABI-shaped method: receiver kept for API symmetry
    pub fn depends_on_system_style(&self, dep: SystemStyleDependency) {
        record_style_dependency(dep);
    }

    /// Returns the window's effective light/dark mode and subscribes this layout callback to re-run on mode changes (see `get_theme` for theme names).
    ///
    /// # Returns
    ///
    /// The requested mode as `DarkLightMode` (passed as `DarkLightMode`).
    #[must_use]
    pub fn get_mode(&self) -> DarkLightMode {
        self.depends_on_system_style(SystemStyleDependency::Theme);
        self.mode
    }

    /// Returns the active UI theme name (`"flat"`, `"flora"`, etc.; distinct from `get_mode` for light/dark polarity).
    ///
    /// # Returns
    ///
    /// The requested theme as `String` (for example `"Hello"`).
    #[allow(clippy::unused_self)] // C-ABI-shaped method: receiver kept for API symmetry
    #[must_use]
    pub fn get_theme(&self) -> AzString {
        crate::app_theme::current_theme()
    }

    /// Returns the window's `SystemStyle` and registers a dependency on all system style changes (use `depends_on_system_style` + `get_system_style_untracked` to narrow).
    ///
    /// # Returns
    ///
    /// The requested system style as `SystemStyle` (passed as `SystemStyle`).
    #[must_use]
    pub fn get_system_style(&self) -> Arc<SystemStyle> {
        self.depends_on_system_style(SystemStyleDependency::Everything);
        self.get_system_style_untracked()
    }

    /// Returns `SystemStyle` without automatically adding `SystemStyleDependency::Everything` (pair with explicit `depends_on_system_style` calls).
    ///
    /// # Returns
    ///
    /// The requested system style untracked as `SystemStyle` (passed as `SystemStyle`).
    #[must_use]
    pub fn get_system_style_untracked(&self) -> Arc<SystemStyle> {
        self.live_data().system_style.clone()
    }

    /// Returns the user's accessibility and display settings (text size, contrast, reduced motion, ...) and declares that `layout()` depends on them.
    ///
    /// An option the platform does not report is `Unknown`. When one changes, `layout()` runs again; an app that only styles itself with `@media (prefers-contrast: more)` and its siblings needs no call, because the cascade reads them.
    ///
    /// # Returns
    ///
    /// The typed `AccessibilityPreferences` the window lays out under.
    #[must_use]
    pub fn get_accessibility_preferences(&self) -> azul_css::accessibility::AccessibilityPreferences {
        self.depends_on_system_style(SystemStyleDependency::Accessibility);
        self.get_system_style_untracked().preferences
    }

    /// Returns a snapshot of connected system monitors captured immediately before this layout pass.
    ///
    /// - Empty when monitor enumeration is unavailable (headless, web, or early startup).
    ///
    /// # Returns
    ///
    /// `MonitorVec` containing the detected monitors.
    #[must_use]
    pub fn get_monitors(&self) -> crate::window::MonitorVec {
        self.live_data().monitors.clone()
    }

    /// Returns the largest connected monitor size in physical pixels to bound initial virtualized layouts, or `None` if unavailable.
    ///
    /// # Returns
    ///
    /// `OptionLayoutSize::Some(LayoutSize)` when available, or `OptionLayoutSize::None` if absent.
    #[must_use]
    pub fn get_max_monitor_size(&self) -> azul_css::props::basic::OptionLayoutSize {
        let monitors = &self.live_data().monitors;
        let mut best: Option<LayoutSize> = None;
        for m in monitors.as_ref() {
            let s = m.size;
            let better = best.is_none_or(|b| (s.width * s.height) > (b.width * b.height));
            if better {
                best = Some(s);
            }
        }
        best.into()
    }

    fn internal_get_image_cache(&self) -> &ImageCache {
        self.live_data().image_cache
    }
    #[cfg(feature = "system_fonts")]
    fn internal_get_system_fonts(&self) -> &FcFontCache {
        self.live_data().system_fonts
    }
    fn internal_get_gl_context(&self) -> &OptionGlContextPtr {
        self.live_data().gl_context
    }

    /// Returns the OpenGL context handle associated with this window if GPU rendering is initialized, or `None` otherwise.
    ///
    /// # Returns
    ///
    /// `OptionGlContextPtr::Some(GlContextPtr)` when available, or `OptionGlContextPtr::None` if absent.
    #[must_use]
    pub fn get_gl_context(&self) -> OptionGlContextPtr {
        self.internal_get_gl_context().clone()
    }

    #[cfg(feature = "system_fonts")]
    #[must_use]
    pub fn get_system_fonts(&self) -> Vec<AzStringPair> {
        let fc_cache = self.internal_get_system_fonts();

        fc_cache
            .list()
            .into_iter()
            .filter_map(|(pattern, font_id)| {
                let source = fc_cache.get_font_by_id(&font_id)?;
                match source {
                    OwnedFontSource::Memory(_) => None,
                    OwnedFontSource::Disk(d) => Some((pattern.name.as_ref()?.clone(), d.path)),
                }
            })
            .map(|(k, v)| AzStringPair {
                key: k.into(),
                value: v.into(),
            })
            .collect()
    }

    /// Returns a handle to the window's existing system font cache (`Arc<RwLock<_>>` internally,
    /// so cloning avoids rescanning system fonts during layout).
    #[cfg(feature = "system_fonts")]
    #[must_use]
    pub fn get_font_cache(&self) -> FcFontCache {
        self.internal_get_system_fonts().clone()
    }

    /// App-registered fonts passed to this layout pass ([`LayoutCallbackInfoRefData::registered_fonts`]),
    /// downcast by `azul-layout` (`FontCacheSnapshot::from_layout_info`), or `None`.
    #[must_use]
    pub fn registered_fonts(&self) -> Option<&(dyn core::any::Any + Send + Sync)> {
        self.live_data().registered_fonts
    }

    /// Window Fluent localizer passed to this layout pass ([`LayoutCallbackInfoRefData::localizer`]),
    /// downcast by `azul-layout` (`fluent_localizer_of`), or `None`.
    #[must_use]
    pub fn localizer(&self) -> Option<&(dyn core::any::Any + Send + Sync)> {
        self.live_data().localizer
    }

    #[must_use]
    pub fn get_image(&self, image_id: &AzString) -> Option<ImageRef> {
        self.internal_get_image_cache()
            .get_css_image_id(image_id)
            .cloned()
    }

    /// Get the active route match (pattern + extracted parameters).
    ///
    /// Returns `None` if no routes are configured or no route is active.
    #[must_use]
    pub fn get_active_route(&self) -> Option<&crate::resources::RouteMatch> {
        self.live_data().active_route
    }

    /// Get a route parameter by key (e.g. `get_route_param("id")` for `/user/:id`).
    ///
    /// Returns `None` if no route is active or the parameter doesn't exist.
    #[must_use]
    pub fn get_route_param(&self, key: &str) -> Option<&AzString> {
        self.get_active_route()?.get_param(key)
    }

    /// Returns the active route pattern (such as `"/user/:id"`, defaulting to `"/"` when no routes are configured).
    ///
    /// # Returns
    ///
    /// The requested route pattern as `String` (for example `"Hello"`).
    #[must_use]
    pub fn get_route_pattern(&self) -> AzString {
        self.get_active_route().map_or_else(
            || AzString::from_const_str("/"),
            |route| route.pattern.clone(),
        )
    }

    /// Returns the value of route parameter `key` (for example `"id"` in `/user/:id`), or an empty string if missing.
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    ///
    /// # Returns
    ///
    /// The requested route param as `String` (for example `"Hello"`).
    #[allow(clippy::needless_pass_by_value)]
    #[must_use]
    pub fn get_route_param_or_empty(&self, key: AzString) -> AzString {
        self.get_route_param(key.as_str())
            .cloned()
            .unwrap_or_else(|| AzString::from_const_str(""))
    }

    // Responsive layout helpers record queries so resizes that flip no recorded answer
    // (and cross no CSS breakpoint) can reflow without re-invoking `layout()`.

    #[allow(clippy::unused_self)] // C-ABI-shaped method: receiver kept for API symmetry
    fn record_width_query(&self, op: SizeQueryOp, threshold_px: f32, answer: bool) -> bool {
        record_size_query(SizeQuery {
            axis: SizeQueryAxis::Width,
            op,
            threshold_px,
            answer,
        });
        answer
    }

    #[allow(clippy::unused_self)] // C-ABI-shaped method: receiver kept for API symmetry
    fn record_height_query(&self, op: SizeQueryOp, threshold_px: f32, answer: bool) -> bool {
        record_size_query(SizeQuery {
            axis: SizeQueryAxis::Height,
            op,
            threshold_px,
            answer,
        });
        answer
    }

    /// Records that the DOM this callback returns depends on the EXACT size of one axis: the two bounds `value <= size <=
    /// value` (as [`Self::window_width_between`] records them), so every size that differs from the one read flips an answer and
    /// the callback is called again for it. Both answers are recorded as `true` whatever `value` is: a size that is no number
    /// (`NaN`) answers `false` to both bounds at every other size, which flips them.
    #[allow(clippy::unused_self)] // C-ABI-shaped method: receiver kept for API symmetry
    fn record_exact_query(&self, axis: SizeQueryAxis, value: f32) {
        record_size_query(SizeQuery {
            axis,
            op: SizeQueryOp::GreaterOrEqual,
            threshold_px: value,
            answer: true,
        });
        record_size_query(SizeQuery {
            axis,
            op: SizeQueryOp::LessOrEqual,
            threshold_px: value,
            answer: true,
        });
    }

    /// Returns whether the window width is narrower than `px` logical pixels.
    ///
    /// # Arguments
    ///
    /// * `px` - Px value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// `true` if `window_width_less_than` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn window_width_less_than(&self, px: f32) -> bool {
        let answer = self.window_size.dimensions.width < px;
        self.record_width_query(SizeQueryOp::LessThan, px, answer)
    }

    /// Returns true if the window width is greater than the given pixel value.
    /// Recorded - see the note above these helpers.
    ///
    /// # Arguments
    ///
    /// * `px` - Px value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// `true` if `window_width_greater_than` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn window_width_greater_than(&self, px: f32) -> bool {
        let answer = self.window_size.dimensions.width > px;
        self.record_width_query(SizeQueryOp::GreaterThan, px, answer)
    }

    /// Returns true if the window width is between min and max (inclusive).
    /// Recorded as its two bounds - see the note above these helpers.
    ///
    /// # Arguments
    ///
    /// * `min_px` - Min px value as `f32` (for example `1.0`).
    /// * `max_px` - Max px value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// `true` if `window_width_between` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn window_width_between(&self, min_px: f32, max_px: f32) -> bool {
        let width = self.window_size.dimensions.width;
        self.record_width_query(SizeQueryOp::GreaterOrEqual, min_px, width >= min_px)
            & self.record_width_query(SizeQueryOp::LessOrEqual, max_px, width <= max_px)
    }

    /// Returns true if the window height is less than the given pixel value.
    /// Recorded - see the note above these helpers.
    ///
    /// # Arguments
    ///
    /// * `px` - Px value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// `true` if `window_height_less_than` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn window_height_less_than(&self, px: f32) -> bool {
        let answer = self.window_size.dimensions.height < px;
        self.record_height_query(SizeQueryOp::LessThan, px, answer)
    }

    /// Returns true if the window height is greater than the given pixel value.
    /// Recorded - see the note above these helpers.
    ///
    /// # Arguments
    ///
    /// * `px` - Px value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// `true` if `window_height_greater_than` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn window_height_greater_than(&self, px: f32) -> bool {
        let answer = self.window_size.dimensions.height > px;
        self.record_height_query(SizeQueryOp::GreaterThan, px, answer)
    }

    /// Returns true if the window height is between min and max (inclusive).
    /// Recorded as its two bounds - see the note above these helpers.
    ///
    /// # Arguments
    ///
    /// * `min_px` - Min px value as `f32` (for example `1.0`).
    /// * `max_px` - Max px value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// `true` if `window_height_between` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn window_height_between(&self, min_px: f32, max_px: f32) -> bool {
        let height = self.window_size.dimensions.height;
        self.record_height_query(SizeQueryOp::GreaterOrEqual, min_px, height >= min_px)
            & self.record_height_query(SizeQueryOp::LessOrEqual, max_px, height <= max_px)
    }

    /// Returns the current window width in pixels.
    ///
    /// A read of the exact size is a dependency of the DOM this callback returns, and the engine records it as one: the
    /// callback is called again for EVERY width that differs from this one, not only for a width that crosses a breakpoint
    /// or turns the window on its side (the two bounds `window_width_between(w, w)` records). That is what a layout that
    /// computes with the size (a drawer's width, a sheet's height in px) needs, and it costs a rebuild for each step of a
    /// resize drag. A callback that only decides between layouts (a phone's or a desktop's) asks
    /// [`Self::window_width_less_than`] instead: the engine re-flows the DOM it has until an answer flips.
    ///
    /// # Returns
    ///
    /// The requested window width as `f32` (for example `1.0`).
    #[must_use]
    pub fn get_window_width(&self) -> f32 {
        let width = self.window_size.dimensions.width;
        self.record_exact_query(SizeQueryAxis::Width, width);
        width
    }

    /// Returns the current window height in pixels.
    ///
    /// A read of the exact size is a dependency of the DOM this callback returns, and the engine records it as one: see
    /// [`Self::get_window_width`]. A callback that only decides between layouts asks [`Self::window_height_less_than`].
    ///
    /// # Returns
    ///
    /// The requested window height as `f32` (for example `1.0`).
    #[must_use]
    pub fn get_window_height(&self) -> f32 {
        let height = self.window_size.dimensions.height;
        self.record_exact_query(SizeQueryAxis::Height, height);
        height
    }

    /// Returns the current window DPI scale factor (1.0 = 96 DPI, 2.0 = 192 DPI)
    ///
    /// # Returns
    ///
    /// The requested dpi factor as `f32` (for example `1.0`).
    #[allow(clippy::cast_precision_loss)] // bounded DPI/dimension/number conversion
    #[must_use]
    pub fn get_dpi_factor(&self) -> f32 {
        self.window_size.dpi as f32 / 96.0
    }
}

/// Laid-out HiDPI-adjusted bounds of a DOM node, passed to `VirtualView` and `RenderImage` callbacks so they can size their rendered content.
#[derive(Debug, Copy, Clone)]
#[repr(C)]
pub struct HidpiAdjustedBounds {
    /// Bounding dimensions in device-independent logical pixels.
    pub logical_size: LogicalSize,
    /// Display scale multiplier converting logical pixels to physical framebuffer pixels.
    pub hidpi_factor: DpiScaleFactor,
}

impl HidpiAdjustedBounds {
    /// Constructs `HidpiAdjustedBounds` from integer `LayoutSize` bounds and a `DpiScaleFactor`.
    ///
    /// # Arguments
    ///
    /// * `bounds` - Bounds parameter (`LayoutSize`, passed as `LayoutSize`).
    /// * `hidpi_factor` - Hidpi factor parameter (`DpiScaleFactor`, passed as `DpiScaleFactor`).
    ///
    /// # Returns
    ///
    /// A new `HidpiAdjustedBounds` instance initialized via `from_bounds` (for example `HidpiAdjustedBounds::from_bounds(...)`).
    #[inline]
    #[allow(clippy::cast_precision_loss)] // bounded DPI/dimension/number conversion
    #[must_use]
    pub const fn from_bounds(bounds: LayoutSize, hidpi_factor: DpiScaleFactor) -> Self {
        let logical_size = LogicalSize::new(bounds.width as f32, bounds.height as f32);
        Self {
            logical_size,
            hidpi_factor,
        }
    }

    /// Returns the physical pixel dimensions computed as `logical_size * hidpi_factor`.
    ///
    /// # Returns
    ///
    /// The requested physical size as `PhysicalSizeU32` (passed as `PhysicalSizeU32`).
    #[must_use]
    pub fn get_physical_size(&self) -> PhysicalSize<u32> {
        self.get_logical_size()
            .to_physical(self.get_hidpi_factor().inner.get())
    }

    /// Returns the HiDPI-independent logical size.
    ///
    /// # Returns
    ///
    /// The requested logical size as `LogicalSize` (for example `LogicalSize::new(320.0, 240.0)`).
    #[must_use]
    pub const fn get_logical_size(&self) -> LogicalSize {
        self.logical_size
    }

    /// Returns the associated display DPI scale factor.
    ///
    /// # Returns
    ///
    /// The requested hidpi factor as `DpiScaleFactor` (passed as `DpiScaleFactor`).
    #[must_use]
    pub const fn get_hidpi_factor(&self) -> DpiScaleFactor {
        self.hidpi_factor
    }
}

/// Defines the `focus_targeted` node ID for the next frame
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
pub enum FocusTarget {
    /// Move focus directly to a specific `DomNodeId`.
    Id(DomNodeId),
    /// Move focus to the first node matching a `FocusTargetPath` CSS selector.
    Path(FocusTargetPath),
    /// Move focus backward along tab order to the previous focusable node.
    Previous,
    /// Move focus forward along tab order to the next focusable node.
    Next,
    /// Move focus to the first focusable node in the DOM.
    First,
    /// Move focus to the last focusable node in the DOM.
    Last,
    /// Clear keyboard focus from all nodes in the window.
    NoFocus,
    /// Moves focus geometrically in a 2D spatial direction rather than linearly along tab order.
    ///
    /// - Implements CSS Spatial Navigation Level 1 (`css-nav-1`) over the computed focusable element set for two-dimensional layouts (grids, TV menus, transport bars) driven by D-pads, game controllers, jog dials, or switch access (for example Android `SOURCE_DPAD`).
    Directional(FocusDirection),
}

/// Which way `FocusTarget::Directional` should move.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum FocusDirection {
    /// Move spatial keyboard focus upward.
    Up,
    /// Move spatial keyboard focus downward.
    Down,
    /// Move spatial keyboard focus leftward.
    Left,
    /// Move spatial keyboard focus rightward.
    Right,
}

/// Which focusable areas a css-nav-1 query returns - the `mode` of
/// `element.focusableAreas({ mode })` (CSS Spatial Navigation Level 1 Section 5.2).
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum FocusableAreaSearchMode {
    /// Only focusable areas at least partially visible inside the window viewport and every enclosing scrollport (spec default).
    #[default]
    Visible,
    /// Every focusable area, scrolled out of view or not.
    All,
}

/// Options for `CallbackInfo::spatial_navigation_search` (CSS Spatial Navigation Level 1 Section 5.2).
///
/// - When both fields are `None`, searches visible focusable areas within the element's nearest spatial navigation container without climbing to ancestor containers if no target is found in that direction.
#[derive(Debug, Default, Clone, PartialEq, PartialOrd)]
#[repr(C)]
pub struct SpatialNavigationSearchOptions {
    /// Explicit candidate node IDs to search (`None` uses the container's focusable areas; `Some` with an empty list yields no match per spec).
    pub candidates: crate::dom::OptionDomNodeIdVec,
    /// The container to search in: itself if it is a spatial navigation
    /// container, else its nearest container ancestor. `None`: the element's
    /// nearest container ancestor.
    pub container: crate::dom::OptionDomNodeId,
}

/// Target DOM tree plus CSS selector path identifying a node to focus.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct FocusTargetPath {
    /// Target DOM identifier (`DomId`).
    pub dom: DomId,
    /// CSS selector path resolved within `dom`.
    pub css_path: CssPath,
}

// Normal callback

// Core callback placeholders use `usize` instead of function pointers to break cycles between
// `azul-core` and `azul-layout`; layout transmutes them back (layouts must match identically).

/// Type-erased function pointer representation for callbacks stored inside DOM nodes.
pub type CoreCallbackType = usize;

/// Type-erased DOM callback pairing a function pointer (`usize`) with an optional FFI callable context.
///
/// - Stores the function pointer as `usize` (`CoreCallbackType`) to break crate dependency cycles; callers must cast it back to the expected callback signature (returning `Update`) before invocation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct CoreCallback {
    /// C function pointer invoked when the registered event fires.
    pub cb: CoreCallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}

/// Allow creating `CoreCallback` from a raw function pointer (as usize)
/// Sets callable to None (for native Rust/C usage)
impl From<CoreCallbackType> for CoreCallback {
    fn from(cb: CoreCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

impl_option!(
    CoreCallback,
    OptionCoreCallback,
    [Debug, Eq, Clone, PartialEq, PartialOrd, Ord, Hash]
);

/// Data associated with a callback (event filter, callback, and user data)
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct CoreCallbackData {
    /// Filter specifying which DOM or window event activates `callback`.
    pub event: EventFilter,
    /// Function pointer invoked when `event` matches this node.
    pub callback: CoreCallback,
    /// Type-erased application state passed to `callback`.
    pub refany: RefAny,
}

impl CoreCallbackData {
    /// Creates a callback binding pairing `event`, `refany`, and `callback` (either a raw
    /// `extern "C" fn` address or a `CoreCallback` preserving its foreign context).
    #[inline]
    #[must_use]
    pub fn create<C: Into<CoreCallback>>(event: EventFilter, refany: RefAny, callback: C) -> Self {
        Self {
            event,
            callback: callback.into(),
            refany,
        }
    }
}

impl crate::refany::RefAnyHolder for CoreCallbackData {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        visit(&mut self.refany);
    }
}

impl crate::refany::RefAnyHolder for CoreImageCallback {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        visit(&mut self.refany);
    }
}

impl_option!(
    CoreCallbackData,
    OptionCoreCallbackData,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    CoreCallbackData,
    CoreCallbackDataVec,
    CoreCallbackDataVecDestructor,
    CoreCallbackDataVecDestructorType,
    CoreCallbackDataVecSlice,
    OptionCoreCallbackData
);
impl_vec_clone!(
    CoreCallbackData,
    CoreCallbackDataVec,
    CoreCallbackDataVecDestructor
);
impl_vec_mut!(CoreCallbackData, CoreCallbackDataVec);
impl_vec_debug!(CoreCallbackData, CoreCallbackDataVec);
impl_vec_partialord!(CoreCallbackData, CoreCallbackDataVec);
impl_vec_ord!(CoreCallbackData, CoreCallbackDataVec);
impl_vec_partialeq!(CoreCallbackData, CoreCallbackDataVec);
impl_vec_eq!(CoreCallbackData, CoreCallbackDataVec);
impl_vec_hash!(CoreCallbackData, CoreCallbackDataVec);

impl CoreCallbackDataVec {
    #[inline]
    #[must_use]
    pub fn as_container(&self) -> NodeDataContainerRef<'_, CoreCallbackData> {
        NodeDataContainerRef {
            internal: self.as_ref(),
        }
    }
    #[inline]
    pub fn as_container_mut(&mut self) -> NodeDataContainerRefMut<'_, CoreCallbackData> {
        NodeDataContainerRefMut {
            internal: self.as_mut(),
        }
    }
}

// Image rendering callback

/// Image rendering callback type - uses usize instead of function pointer
pub type CoreRenderImageCallbackType = usize;

/// Callback that returns a rendered OpenGL texture (usize placeholder)
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct CoreRenderImageCallback {
    /// C function pointer invoked to render procedural `ImageRef` pixel or texture content.
    pub cb: CoreRenderImageCallbackType,
    /// For FFI: stores the foreign callable (e.g., `PyFunction`)
    /// Native Rust code sets this to None
    pub ctx: OptionRefAny,
}

/// Allow creating `CoreRenderImageCallback` from a raw function pointer (as usize)
/// Sets callable to None (for native Rust/C usage)
impl From<CoreRenderImageCallbackType> for CoreRenderImageCallback {
    fn from(cb: CoreRenderImageCallbackType) -> Self {
        Self {
            cb,
            ctx: OptionRefAny::None,
        }
    }
}

/// Image callback with associated data
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct CoreImageCallback {
    /// User data passed to `callback` when rendering the image.
    pub refany: RefAny,
    /// Callback function generating the image contents.
    pub callback: CoreRenderImageCallback,
}

impl_option!(
    CoreImageCallback,
    OptionCoreImageCallback,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

#[cfg(test)]
#[path = "callbacks_test.rs"]
mod callbacks_test;

impl crate::host_invoker::HostCtxCarrier for LayoutCallbackInfo {
    fn install_host_ctx(&mut self, ctx: &OptionRefAny) {
        // Points at the wrapper's own `ctx`, which `<Wrapper>::invoke`
        // borrows for the whole call.
        self.set_callable_ptr(ctx);
    }

    fn set_call_number(&mut self, call: u64) {
        self.call = call;
    }
}

impl crate::host_invoker::HostCtxCarrier for VirtualViewCallbackInfo {
    fn install_host_ctx(&mut self, ctx: &OptionRefAny) {
        self.set_callable_ptr(ctx);
    }

    fn set_call_number(&mut self, call: u64) {
        self.call = call;
    }
}
