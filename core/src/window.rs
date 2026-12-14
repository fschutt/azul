//! Window configuration, input state (`KeyboardState`, `MouseState`, `TouchState`),
//! monitor metadata, virtual key codes, and platform-specific window options consumed by
//! `dll/src/desktop/shell2/` and `layout/src/window_state.rs`.

#[cfg(not(feature = "std"))]
use alloc::string::{String, ToString};
use alloc::{
    boxed::Box,
    collections::{btree_map::BTreeMap, btree_set::BTreeSet},
    vec::Vec,
};
use core::{
    cmp::Ordering,
    ffi::c_void,
    hash::{Hash, Hasher},
    ops,
    sync::atomic::{AtomicUsize, Ordering as AtomicOrdering},
};

use azul_css::{
    css::CssPath,
    props::{
        basic::{ColorU, FloatValue, LayoutPoint, LayoutRect, LayoutSize},
        property::CssProperty,
    },
    AzString, LayoutDebugMessage, OptionF32, OptionI32, OptionString, OptionU32, U8Vec,
};

use crate::{
    callbacks::{LayoutCallback, LayoutCallbackType, Update},
    dom::{DomId, DomNodeId, NodeHierarchy},
    geom::{
        LogicalPosition, LogicalRect, LogicalSize, OptionLogicalPosition, OptionLogicalSize,
        PhysicalPositionI32, PhysicalSize,
    },
    gl::OptionGlContextPtr,
    hit_test::{ExternalScrollId, OverflowingScrollNode},
    id::{NodeDataContainer, NodeId},
    refany::OptionRefAny,
    resources::{
        DpiScaleFactor, Epoch, GlTextureCache, IdNamespace, ImageCache, ImageMask, ImageRef,
        RendererResources, ResourceUpdate,
    },
    selection::SelectionState,
    styled_dom::NodeHierarchyItemId,
    task::{Instant, ThreadId, TimerId},
    FastBTreeSet, OrderedMap,
};

pub const DEFAULT_TITLE: &str = "Azul App";

// Process-wide: an `IconKey` made anywhere must differ from every other whichever window or tray
// icon holds it, and `IconKey::default()` is a C-API entry point (api.json) with no owner to ask.
static LAST_ICON_KEY: AtomicUsize = AtomicUsize::new(0);

/// Key that is used for checking whether a window icon has changed -
/// this way azul doesn't need to diff the actual bytes, just the icon key.
/// Use `IconKey::new()` to generate a new, unique key
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Eq, Ord, Hash)]
#[repr(C)]
pub struct IconKey {
    /// Unique numeric identifier distinguishing cached window icon bitmaps.
    icon_id: usize,
}

impl Default for IconKey {
    fn default() -> Self {
        Self::new()
    }
}

impl IconKey {
    pub fn new() -> Self {
        Self {
            icon_id: LAST_ICON_KEY.fetch_add(1, AtomicOrdering::SeqCst),
        }
    }
}

/// Window graphics backend options controlling vsync, sRGB color space, hardware acceleration, and frame pacing.
#[repr(C)]
#[derive(PartialEq, Copy, Clone, Debug, PartialOrd, Ord, Eq, Hash)]
pub struct RendererOptions {
    /// Vertical synchronization preference for presenting swapchain frames.
    pub vsync: Vsync,
    /// Whether the window framebuffer should use an sRGB color format.
    pub srgb: Srgb,
    /// Whether hardware GPU acceleration should be requested for this window.
    pub hw_accel: HwAcceleration,
    /// Maximum frame rate this window paces at in Hz, or `None` to match the current monitor's refresh rate.
    ///
    /// Frame-paced drivers (animation clock, caret tween, frame pump) run at the lower of this cap and the monitor refresh rate; see `RendererOptions::frame_interval_nanos`.
    pub max_frame_rate: OptionU32,
}

impl_option!(
    RendererOptions,
    OptionRendererOptions,
    [PartialEq, Copy, Clone, Debug, PartialOrd, Ord, Eq, Hash]
);

impl Default for RendererOptions {
    fn default() -> Self {
        Self {
            vsync: Vsync::Enabled,
            srgb: Srgb::Disabled,
            // DontCare defers the choice to AZ_BACKEND / the desktop default,
            // which is now CPU (software) rendering on all platforms — matching
            // what the headless e2e tests render. GPU is re-selectable via
            // AZ_BACKEND=gpu / AZ_BACKEND=auto or HwAcceleration::Enabled.
            hw_accel: HwAcceleration::DontCare,
            max_frame_rate: OptionU32::None,
        }
    }
}

impl RendererOptions {
    #[must_use]
    pub const fn new(vsync: Vsync, srgb: Srgb, hw_accel: HwAcceleration) -> Self {
        Self {
            vsync,
            srgb,
            hw_accel,
            max_frame_rate: OptionU32::None,
        }
    }

    /// The frame interval, in ns, of a window with these options on a
    /// monitor refreshing at `monitor_hz` (see [`frame_interval_nanos`]).
    #[must_use]
    pub fn frame_interval_nanos(&self, monitor_hz: Option<u32>) -> u64 {
        frame_interval_nanos(monitor_hz, self.max_frame_rate.into_option())
    }
}

/// The refresh rate a window paces at while its monitor reports none, in Hz.
pub const FALLBACK_REFRESH_RATE_HZ: u32 = 60;

/// Computes the frame interval in nanoseconds from `monitor_hz` (falling back to
/// [`FALLBACK_REFRESH_RATE_HZ`] if absent or out of range) capped by `max_frame_rate`.
#[must_use]
pub fn frame_interval_nanos(monitor_hz: Option<u32>, max_frame_rate: Option<u32>) -> u64 {
    // A reading outside what any display runs at (0 from a driver that
    // does not know, garbage from a broken EDID) must neither stall nor
    // spin a pacer.
    let monitor_hz = monitor_hz
        .filter(|hz| (MIN_PLAUSIBLE_REFRESH_RATE_HZ..=MAX_PLAUSIBLE_REFRESH_RATE_HZ).contains(hz))
        .unwrap_or(FALLBACK_REFRESH_RATE_HZ);
    let hz = match max_frame_rate {
        Some(cap) if cap > 0 => monitor_hz.min(cap),
        _ => monitor_hz,
    };
    1_000_000_000 / u64::from(hz)
}

/// The lowest refresh rate a monitor reading is believed at, in Hz.
pub const MIN_PLAUSIBLE_REFRESH_RATE_HZ: u32 = 20;
/// The highest refresh rate a monitor reading is believed at, in Hz.
pub const MAX_PLAUSIBLE_REFRESH_RATE_HZ: u32 = 1000;

/// Vertical blank synchronization policy for swapchain presentation.
#[repr(C)]
#[derive(PartialEq, Copy, Clone, Debug, PartialOrd, Ord, Eq, Hash)]
pub enum Vsync {
    /// Synchronize buffer swaps to vertical blank to avoid tearing.
    Enabled,
    /// Present frames immediately without waiting for vertical blank.
    Disabled,
    /// Use the platform default vertical synchronization setting.
    DontCare,
}

impl Vsync {
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        matches!(self, Self::Enabled)
    }
}

/// Window swapchain sRGB color-space request (`Enabled`, `Disabled`, or `DontCare`).
#[repr(C)]
#[derive(PartialEq, Copy, Clone, Debug, PartialOrd, Ord, Eq, Hash)]
pub enum Srgb {
    /// Request an sRGB framebuffer format.
    Enabled,
    /// Disable sRGB framebuffer conversion.
    Disabled,
    /// Use the backend default color format.
    DontCare,
}
impl Srgb {
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        matches!(self, Self::Enabled)
    }
}

/// Preference controlling hardware GPU vs. software rasterizer window creation.
#[repr(C)]
#[derive(PartialEq, Copy, Clone, Debug, PartialOrd, Ord, Eq, Hash)]
pub enum HwAcceleration {
    /// Require hardware-accelerated GPU rendering.
    Enabled,
    /// Disable hardware GPU acceleration and force software rendering.
    Disabled,
    /// Allow the backend to select hardware or software rendering automatically.
    DontCare,
}
impl HwAcceleration {
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        matches!(self, Self::Enabled)
    }
}

/// Platform-tagged union exposing underlying OS window handles for FFI, WebGPU/Vulkan surface creation, and native embedding.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
pub enum RawWindowHandle {
    /// iOS UIKit native window handles (`UIWindow`, `UIView`, `UIViewController`).
    IOS(IOSHandle),
    /// macOS AppKit native window handles (`NSWindow`, `NSView`).
    MacOS(MacOSHandle),
    /// Linux/Unix Xlib window ID and `Display` pointer.
    Xlib(XlibHandle),
    /// Linux/Unix XCB window ID and `xcb_connection_t` pointer.
    Xcb(XcbHandle),
    /// Linux Wayland `wl_surface` and `wl_display` pointers.
    Wayland(WaylandHandle),
    /// Microsoft Windows `HWND` and `HINSTANCE` handles.
    Windows(WindowsHandle),
    /// WebAssembly DOM canvas handle identifier.
    Web(WebHandle),
    /// Android NDK `ANativeWindow` surface pointer.
    Android(AndroidHandle),
    /// Platform or headless backend with no native window handle.
    Unsupported,
}

// SAFETY: RawWindowHandle contains raw pointers that are only used as opaque
// identifiers for platform window handles. The handle values are not
// dereferenced across threads; they are passed to platform APIs on the main thread.
unsafe impl Send for RawWindowHandle {}

/// Native UIKit object pointers backing an iOS window (`UIWindow`, `UIView`, `UIViewController`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct IOSHandle {
    /// Pointer to the underlying `UIWindow` object (`*mut c_void`).
    pub ui_window: *mut c_void,
    /// Pointer to the underlying `UIView` surface (`*mut c_void`).
    pub ui_view: *mut c_void,
    /// Pointer to the owning `UIViewController` (`*mut c_void`, null if unattached).
    pub ui_view_controller: *mut c_void,
}

/// Native AppKit pointers backing a macOS window (`NSWindow` and `NSView`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct MacOSHandle {
    /// Pointer to the underlying `NSWindow` instance (`*mut c_void`).
    pub ns_window: *mut c_void,
    /// Pointer to the window's root content `NSView` (`*mut c_void`).
    pub ns_view: *mut c_void,
}

/// Native Xlib `Window` ID and `Display` pointer on X11.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct XlibHandle {
    /// An Xlib Window
    pub window: u64,
    /// Pointer to the open Xlib `Display` connection (`*mut c_void`).
    pub display: *mut c_void,
}

/// Native XCB window and connection pointers on X11.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct XcbHandle {
    /// An X11 `xcb_window_t`.
    pub window: u32,
    /// A pointer to an X server `xcb_connection_t`.
    pub connection: *mut c_void,
}

/// Native Wayland `wl_surface` and `wl_display` pointers.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct WaylandHandle {
    /// A pointer to a `wl_surface`
    pub surface: *mut c_void,
    /// A pointer to a `wl_display`.
    pub display: *mut c_void,
}

/// Native Win32 `HWND` window handle and `HINSTANCE` module handle.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct WindowsHandle {
    /// A Win32 HWND handle.
    pub hwnd: *mut c_void,
    /// The HINSTANCE associated with this type's HWND.
    pub hinstance: *mut c_void,
}

/// DOM canvas identifier used to attach a rendering surface in WebAssembly.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct WebHandle {
    /// Unique canvas identifier inserted into the canvas element's `raw-handle` data attribute (exposed to JS as `rawHandle`).
    ///
    /// Each canvas created by the windowing system must have a distinct ID; `0` is reserved for invalid or null IDs.
    pub id: u32,
}

/// Native Android NDK `ANativeWindow` surface pointer.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct AndroidHandle {
    /// A pointer to an `ANativeWindow`.
    pub a_native_window: *mut c_void,
}

/// Platform mouse pointer cursor shape displayed over a window or hit node.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
#[derive(Default)]
pub enum MouseCursorType {
    /// Default platform arrow cursor.
    #[default]
    Default,
    /// Precise crosshair target cursor.
    Crosshair,
    /// Pointing hand cursor typically shown for clickable links and controls.
    Hand,
    /// Standard directional pointer arrow cursor.
    Arrow,
    /// Four-way move cursor indicating a draggable element.
    Move,
    /// Horizontal I-beam text selection cursor.
    Text,
    /// Busy hourglass/spinner cursor indicating the application is unresponsive.
    Wait,
    /// Help cursor (arrow accompanied by a question mark).
    Help,
    /// Background activity cursor (arrow combined with small spinner).
    Progress,
    /// Prohibited action cursor indicating drop or click is disallowed.
    NotAllowed,
    /// Cursor indicating a context menu can be opened at this location.
    ContextMenu,
    /// Plus-shaped cell selection cursor used in spreadsheets and grids.
    Cell,
    /// Vertical I-beam cursor for selecting vertical text.
    VerticalText,
    /// Cursor indicating an alias or shortcut will be created on drop.
    Alias,
    /// Cursor indicating the dragged item will be copied on drop.
    Copy,
    /// No-drop cursor indicating the dragged payload cannot be dropped here.
    NoDrop,
    /// Open hand cursor indicating content can be grabbed.
    Grab,
    /// Closed hand cursor indicating content is actively being dragged.
    Grabbing,
    /// Omnidirectional pan/scroll cursor.
    AllScroll,
    /// Magnifying glass with plus cursor indicating zoom-in action.
    ZoomIn,
    /// Magnifying glass with minus cursor indicating zoom-out action.
    ZoomOut,
    /// East (right edge) horizontal resize cursor.
    EResize,
    /// North (top edge) vertical resize cursor.
    NResize,
    /// North-east (top-right corner) diagonal resize cursor.
    NeResize,
    /// North-west (top-left corner) diagonal resize cursor.
    NwResize,
    /// South (bottom edge) vertical resize cursor.
    SResize,
    /// South-east (bottom-right corner) diagonal resize cursor.
    SeResize,
    /// South-west (bottom-left corner) diagonal resize cursor.
    SwResize,
    /// West (left edge) horizontal resize cursor.
    WResize,
    /// East-west bidirectional horizontal resize cursor.
    EwResize,
    /// North-south bidirectional vertical resize cursor.
    NsResize,
    /// North-east/south-west diagonal bidirectional resize cursor.
    NeswResize,
    /// North-west/south-east diagonal bidirectional resize cursor.
    NwseResize,
    /// Vertical divider cursor for resizing table/pane columns horizontally.
    ColResize,
    /// Horizontal divider cursor for resizing table/pane rows vertically.
    RowResize,
}

/// Hardware-dependent keyboard scan code.
pub type ScanCode = u32;

/// Toggle state of lock keys (such as Caps Lock, Num Lock, and Scroll Lock).
///
/// Unlike modifier keys (which are held), lock keys remain engaged after release and are not carried by individual key events.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct KeyLocks {
    /// Whether Caps Lock is currently toggled on.
    pub caps_lock: bool,
    /// Whether Num Lock is currently toggled on.
    pub num_lock: bool,
    /// Whether Scroll Lock is currently toggled on.
    pub scroll_lock: bool,
}

/// Key identified by its physical position on the keyboard, independent of layout.
///
/// Companion to `VirtualKeyCode`, which represents the logical key produced by the active layout (analogous to `KeyboardEvent.code` vs. `.key` on the web, or `PhysicalKey` vs. `Key` in winit).
///
/// - Provides portable, named variants instead of raw platform-specific `ScanCode` (`u32`) values.
/// - Names follow W3C UI Events `code` values based on US ANSI layout positions (for example, `KeyW` refers to the top-left letter position even on AZERTY where it prints Z).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum PhysicalKey {
    /// The platform reported a position this enum does not name.
    Unidentified,
    /// Physical key in the US ANSI `A` position.
    // Positional letter keys by physical US ANSI placement (e.g. `KeyW` is the W
    // position even on AZERTY layouts, unlike `VirtualKeyCode`).
    KeyA,
    /// Physical key in the US ANSI `B` position.
    KeyB,
    /// Physical key in the US ANSI `C` position.
    KeyC,
    /// Physical key in the US ANSI `D` position.
    KeyD,
    /// Physical key in the US ANSI `E` position.
    KeyE,
    /// Physical key in the US ANSI `F` position.
    KeyF,
    /// Physical key in the US ANSI `G` position.
    KeyG,
    /// Physical key in the US ANSI `H` position.
    KeyH,
    /// Physical key in the US ANSI `I` position.
    KeyI,
    /// Physical key in the US ANSI `J` position.
    KeyJ,
    /// Physical key in the US ANSI `K` position.
    KeyK,
    /// Physical key in the US ANSI `L` position.
    KeyL,
    /// Physical key in the US ANSI `M` position.
    KeyM,
    /// Physical key in the US ANSI `N` position.
    KeyN,
    /// Physical key in the US ANSI `O` position.
    KeyO,
    /// Physical key in the US ANSI `P` position.
    KeyP,
    /// Physical key in the US ANSI `Q` position.
    KeyQ,
    /// Physical key in the US ANSI `R` position.
    KeyR,
    /// Physical key in the US ANSI `S` position.
    KeyS,
    /// Physical key in the US ANSI `T` position.
    KeyT,
    /// Physical key in the US ANSI `U` position.
    KeyU,
    /// Physical key in the US ANSI `V` position.
    KeyV,
    /// Physical key in the US ANSI `W` position.
    KeyW,
    /// Physical key in the US ANSI `X` position.
    KeyX,
    /// Physical key in the US ANSI `Y` position.
    KeyY,
    /// Physical key in the US ANSI `Z` position.
    KeyZ,
    /// Physical key in the US ANSI top-row digit `0` position.
    // Number row.
    Digit0,
    /// Physical key in the US ANSI top-row digit `1` position.
    Digit1,
    /// Physical key in the US ANSI top-row digit `2` position.
    Digit2,
    /// Physical key in the US ANSI top-row digit `3` position.
    Digit3,
    /// Physical key in the US ANSI top-row digit `4` position.
    Digit4,
    /// Physical key in the US ANSI top-row digit `5` position.
    Digit5,
    /// Physical key in the US ANSI top-row digit `6` position.
    Digit6,
    /// Physical key in the US ANSI top-row digit `7` position.
    Digit7,
    /// Physical key in the US ANSI top-row digit `8` position.
    Digit8,
    /// Physical key in the US ANSI top-row digit `9` position.
    Digit9,
    /// Physical key in the US ANSI backquote / tilde (`~`) position.
    // Punctuation, by position on the US ANSI board.
    Backquote,
    /// Physical key in the US ANSI minus / underscore (`-_`) position.
    Minus,
    /// Physical key in the US ANSI equals / plus (`=+`) position.
    Equal,
    /// Physical key in the US ANSI left bracket (`[{`) position.
    BracketLeft,
    /// Physical key in the US ANSI right bracket (`]}`) position.
    BracketRight,
    /// Physical key in the US ANSI backslash / pipe (`\|`) position.
    Backslash,
    /// Physical key in the US ANSI semicolon / colon (`;:`) position.
    Semicolon,
    /// Physical key in the US ANSI apostrophe / quote (`'"`) position.
    Quote,
    /// Physical key in the US ANSI comma / less-than (`,<`) position.
    Comma,
    /// Physical key in the US ANSI period / greater-than (`.>`) position.
    Period,
    /// Physical key in the US ANSI slash / question mark (`/?`) position.
    Slash,
    /// Primary Return / Enter key.
    // Whitespace and editing.
    Enter,
    /// Tab key.
    Tab,
    /// Spacebar key.
    Space,
    /// Backspace key.
    Backspace,
    /// Escape (`Esc`) key.
    Escape,
    /// Caps Lock toggle key.
    CapsLock,
    /// Left Shift modifier key.
    // Left and right modifier keys distinguished separately (unlike `KeyModifiers`).
    ShiftLeft,
    /// Right Shift modifier key.
    ShiftRight,
    /// Left Control modifier key.
    ControlLeft,
    /// Right Control modifier key.
    ControlRight,
    /// Left Alt (or Option on macOS) modifier key.
    AltLeft,
    /// Right Alt (or Option / AltGr) modifier key.
    AltRight,
    /// Left Super / Command / Windows modifier key.
    MetaLeft,
    /// Right Super / Command / Windows modifier key.
    MetaRight,
    /// Application / Context Menu key between right modifiers and right Control.
    ContextMenu,
    /// Insert navigation key.
    // Navigation.
    Insert,
    /// Forward Delete key.
    Delete,
    /// Home navigation key.
    Home,
    /// End navigation key.
    End,
    /// Page Up navigation key.
    PageUp,
    /// Page Down navigation key.
    PageDown,
    /// Up directional arrow key.
    ArrowUp,
    /// Down directional arrow key.
    ArrowDown,
    /// Left directional arrow key.
    ArrowLeft,
    /// Right directional arrow key.
    ArrowRight,
    /// Function key `F1`.
    // Function row.
    F1,
    /// Function key `F2`.
    F2,
    /// Function key `F3`.
    F3,
    /// Function key `F4`.
    F4,
    /// Function key `F5`.
    F5,
    /// Function key `F6`.
    F6,
    /// Function key `F7`.
    F7,
    /// Function key `F8`.
    F8,
    /// Function key `F9`.
    F9,
    /// Function key `F10`.
    F10,
    /// Function key `F11`.
    F11,
    /// Function key `F12`.
    F12,
    /// Function key `F13`.
    F13,
    /// Function key `F14`.
    F14,
    /// Function key `F15`.
    F15,
    /// Function key `F16`.
    F16,
    /// Function key `F17`.
    F17,
    /// Function key `F18`.
    F18,
    /// Function key `F19`.
    F19,
    /// Function key `F20`.
    F20,
    /// Function key `F21`.
    F21,
    /// Function key `F22`.
    F22,
    /// Function key `F23`.
    F23,
    /// Function key `F24`.
    F24,
    /// Print Screen / SysRq key.
    // System.
    PrintScreen,
    /// Scroll Lock toggle key.
    ScrollLock,
    /// Pause / Break key.
    Pause,
    /// Numeric keypad Num Lock toggle key.
    // Numpad — always positional, and distinct from the number row even when
    // both produce the same character.
    NumLock,
    /// Numeric keypad division (`/`) key.
    NumpadDivide,
    /// Numeric keypad multiplication (`*`) key.
    NumpadMultiply,
    /// Numeric keypad subtraction (`-`) key.
    NumpadSubtract,
    /// Numeric keypad addition (`+`) key.
    NumpadAdd,
    /// Numeric keypad Enter key.
    NumpadEnter,
    /// Numeric keypad decimal point (`.`) key.
    NumpadDecimal,
    /// Numeric keypad comma (`,`) key found on JIS/Brazilian layouts.
    NumpadComma,
    /// Numeric keypad equals (`=`) key found on Apple extended keyboards.
    NumpadEqual,
    /// Numeric keypad digit `0` key.
    Numpad0,
    /// Numeric keypad digit `1` key.
    Numpad1,
    /// Numeric keypad digit `2` key.
    Numpad2,
    /// Numeric keypad digit `3` key.
    Numpad3,
    /// Numeric keypad digit `4` key.
    Numpad4,
    /// Numeric keypad digit `5` key.
    Numpad5,
    /// Numeric keypad digit `6` key.
    Numpad6,
    /// Numeric keypad digit `7` key.
    Numpad7,
    /// Numeric keypad digit `8` key.
    Numpad8,
    /// Numeric keypad digit `9` key.
    Numpad9,
    /// Extra key between Left Shift and Z on ISO keyboards.
    // ISO/JIS keys that ANSI boards do not have.
    IntlBackslash,
    /// JIS Ro (`_`) key next to Right Shift.
    IntlRo,
    /// JIS Yen key left of Backspace.
    IntlYen,
    /// Hangul / Kana / Lang1 IME toggle key.
    Lang1,
    /// Hanja / Eisu / Lang2 IME toggle key.
    Lang2,
    /// Japanese Henkan / Convert key.
    Convert,
    /// Japanese Muhenkan / Non-Convert key.
    NonConvert,
    /// Japanese Katakana/Hiragana key.
    KanaMode,
}

/// Determines which keys are pressed currently (modifiers, etc.)
#[derive(Default, Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct KeyboardState {
    /// Currently pressed virtual keycode; do not use this field for text input.
    ///
    /// Use the `text_input` parameter in callbacks for text input instead, because dead-key composition (such as `VirtualKeyCode::Grave` followed by `VirtualKeyCode::A`) is handled internally by the framework.
    pub current_virtual_keycode: OptionVirtualKeyCode,
    /// Read-only list of all currently pressed virtual keycodes (multiple keys may be held simultaneously).
    ///
    /// Includes non-character keys such as `ArrowRight` and `PgUp`. Pressing a character key such as `"a"` inserts `VirtualKeyCode::A` here and also triggers text composition handling for `contenteditable` nodes.
    pub pressed_virtual_keycodes: VirtualKeyCodeVec,
    /// Currently pressed physical key scancodes, independent of the host keyboard layout.
    ///
    /// Scancodes remain fixed if the user remaps the keyboard layout, making them suitable for position-based bindings (for example, German `Z` vs. UK `Y` positions).
    pub pressed_scancodes: ScanCodeVec,
    /// Read-only modifier keys currently held.
    ///
    /// Avoids scanning `pressed_virtual_keycodes` in callers and enables emitting `ModifiersChanged` events directly.
    pub modifiers: crate::events::KeyModifiers,
    /// Read-only state of engaged lock keys read from the OS.
    ///
    /// Lock keys are toggles that remain active after release, so they cannot be derived from pressed key events.
    pub locks: KeyLocks,
    /// Read-only flag indicating whether the current key event is an OS auto-repeat rather than an initial key press.
    pub is_repeat: bool,
    /// Read-only physical position of the currently pressed key.
    pub current_physical_key: OptionPhysicalKey,
}

/// Raised by [`use_linux_shortcuts_on_macos`]; see there.
///
/// Process-wide because it describes the windowing backend the whole process runs on (X11 on a
/// macOS host), is raised once before the first window, and is read by every shortcut decision.
static LINUX_SHORTCUTS_ON_MACOS: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

/// Switches macOS shortcut handling to Linux conventions (Ctrl as primary/word modifier).
///
/// Called once before window creation by the `x11-macos` backend where XQuartz delivers
/// Command as `Meta` and Ctrl should match Linux behavior.
#[doc(hidden)]
pub fn use_linux_shortcuts_on_macos() {
    LINUX_SHORTCUTS_ON_MACOS.store(true, core::sync::atomic::Ordering::Relaxed);
}

/// Returns `true` when macOS shortcut conventions apply (Cmd primary, Option word),
/// which is true on macOS unless [`use_linux_shortcuts_on_macos`] was called.
#[doc(hidden)]
#[must_use]
pub fn mac_shortcut_conventions() -> bool {
    cfg!(target_os = "macos")
        && !LINUX_SHORTCUTS_ON_MACOS.load(core::sync::atomic::Ordering::Relaxed)
}

impl KeyboardState {
    /// Returns whether either Shift key is held.
    ///
    /// # Returns
    ///
    /// `true` if `shift_down` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn shift_down(&self) -> bool {
        self.is_key_down(VirtualKeyCode::LShift) || self.is_key_down(VirtualKeyCode::RShift)
    }
    /// Returns whether either Ctrl key is held (use `primary_down` for cross-platform Cmd/Ctrl shortcuts).
    ///
    /// # Returns
    ///
    /// `true` if `ctrl_down` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn ctrl_down(&self) -> bool {
        self.is_key_down(VirtualKeyCode::LControl) || self.is_key_down(VirtualKeyCode::RControl)
    }
    /// Returns whether either Alt (Option) key is held.
    ///
    /// # Returns
    ///
    /// `true` if `alt_down` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn alt_down(&self) -> bool {
        self.is_key_down(VirtualKeyCode::LAlt) || self.is_key_down(VirtualKeyCode::RAlt)
    }
    /// Returns whether either Super key (Cmd on macOS, Windows key elsewhere) is held.
    ///
    /// # Returns
    ///
    /// `true` if `super_down` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn super_down(&self) -> bool {
        self.is_key_down(VirtualKeyCode::LWin) || self.is_key_down(VirtualKeyCode::RWin)
    }
    /// Returns whether the platform primary shortcut modifier is held (Cmd on macOS, Ctrl on other platforms).
    ///
    /// # Returns
    ///
    /// `true` if `primary_down` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn primary_down(&self) -> bool {
        self.derived_modifiers().primary_down()
    }
    /// Returns whether `key` is currently pressed.
    ///
    /// # Arguments
    ///
    /// * `key` - Keyboard virtual key code (`VirtualKeyCode`) (for example `VirtualKeyCode::Return`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn is_key_down(&self, key: VirtualKeyCode) -> bool {
        self.pressed_virtual_keycodes.iter().any(|k| *k == key)
    }

    /// Computes the active [`KeyModifiers`] solely from `pressed_virtual_keycodes`
    /// (`modifiers` should only be updated via [`Self::sync_modifiers`]).
    #[must_use]
    pub fn derived_modifiers(&self) -> crate::events::KeyModifiers {
        crate::events::KeyModifiers {
            shift: self.shift_down(),
            ctrl: self.ctrl_down(),
            alt: self.alt_down(),
            meta: self.super_down(),
        }
    }

    /// Synchronizes `self.modifiers` with `pressed_virtual_keycodes`.
    ///
    /// Backends must call this after every change to `pressed_virtual_keycodes` so callbacks
    /// and `ModifiersChanged` diffs observe up-to-date modifier state.
    pub fn sync_modifiers(&mut self) {
        self.modifiers = self.derived_modifiers();
    }

    /// Returns `true` iff every entry of `chord` is currently active in this
    /// keyboard state. Used by accelerator/keymap registrations to evaluate
    /// shortcuts like `[Ctrl, Shift, Key(VirtualKeyCode::S)]`.
    ///
    /// An empty chord matches trivially.
    #[must_use]
    pub fn matches_accelerator(&self, chord: &[AcceleratorKey]) -> bool {
        chord.iter().all(|a| a.matches(self))
    }
}

impl_option!(
    KeyboardState,
    OptionKeyboardState,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

// char is not ABI-stable, use u32 instead
impl_option!(
    u32,
    OptionChar,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);
impl_option!(
    VirtualKeyCode,
    OptionVirtualKeyCode,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);
impl_option!(
    PhysicalKey,
    OptionPhysicalKey,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    VirtualKeyCode,
    VirtualKeyCodeVec,
    VirtualKeyCodeVecDestructor,
    VirtualKeyCodeVecDestructorType,
    VirtualKeyCodeVecSlice,
    OptionVirtualKeyCode
);
impl_vec_debug!(VirtualKeyCode, VirtualKeyCodeVec);
impl_vec_partialord!(VirtualKeyCode, VirtualKeyCodeVec);
impl_vec_ord!(VirtualKeyCode, VirtualKeyCodeVec);
impl_vec_clone!(
    VirtualKeyCode,
    VirtualKeyCodeVec,
    VirtualKeyCodeVecDestructor
);
impl_vec_partialeq!(VirtualKeyCode, VirtualKeyCodeVec);
impl_vec_eq!(VirtualKeyCode, VirtualKeyCodeVec);
impl_vec_hash!(VirtualKeyCode, VirtualKeyCodeVec);
impl_vec_mut!(VirtualKeyCode, VirtualKeyCodeVec);

impl_vec_as_hashmap!(VirtualKeyCode, VirtualKeyCodeVec);

impl_vec!(
    ScanCode,
    ScanCodeVec,
    ScanCodeVecDestructor,
    ScanCodeVecDestructorType,
    ScanCodeVecSlice,
    OptionU32
);
impl_vec_debug!(ScanCode, ScanCodeVec);
impl_vec_partialord!(ScanCode, ScanCodeVec);
impl_vec_ord!(ScanCode, ScanCodeVec);
impl_vec_clone!(ScanCode, ScanCodeVec, ScanCodeVecDestructor);
impl_vec_partialeq!(ScanCode, ScanCodeVec);
impl_vec_eq!(ScanCode, ScanCodeVec);
impl_vec_hash!(ScanCode, ScanCodeVec);
impl_vec_mut!(ScanCode, ScanCodeVec);

impl_vec_as_hashmap!(ScanCode, ScanCodeVec);

/// Mouse position, cursor type, user scroll input, etc.
#[derive(Debug, Copy, Clone, PartialOrd, PartialEq, Eq)]
#[repr(C)]
pub struct MouseState {
    // Fields are ordered by decreasing alignment (`u64` first, `bool` fields last)
    // to avoid struct padding under `#[repr(C)]`.
    /// Read-only identifier of the physical pointing device driving the cursor, or `0` when the platform does not report one.
    pub pointer_device_id: u64,
    /// Read-write cursor position within the window, or `None` when the window is unfocused.
    pub cursor_position: CursorPosition,
    /// Read-write mouse cursor icon type, or `None` when the cursor is hidden.
    pub mouse_cursor_type: OptionMouseCursorType,
    /// Read-only kind of pointing device currently driving the cursor.
    ///
    /// Stored on `MouseState` rather than individual pointer events so any callback can query the active device (for example, checking whether a trackpad is in use).
    pub pointer_source: crate::events::PointerSource,
    /// Read-write flag controlling whether the mouse cursor is locked to the current window (used by applications such as games).
    pub is_cursor_locked: bool,
    /// Read-only flag indicating whether the left mouse button is currently held down.
    pub left_down: bool,
    /// Read-only flag indicating whether the right mouse button is currently held down.
    pub right_down: bool,
    /// Read-only flag indicating whether the middle mouse button is currently held down.
    pub middle_down: bool,
    /// Read-only bitmask of auxiliary mouse buttons currently held (`MouseButton::Other(n)`).
    ///
    /// - Bit 0 is back (`MOUSE_OTHER_MASK_BACK`) and bit 1 is forward (`MOUSE_OTHER_MASK_FORWARD`).
    /// - Prefer `MouseState::back_down` and `MouseState::forward_down` over testing bits directly.
    pub other_down: u8,
}

impl MouseState {
    /// Whether the thumb "back" button is held.
    #[must_use]
    pub const fn back_down(&self) -> bool {
        self.other_down & crate::events::MOUSE_OTHER_MASK_BACK != 0
    }

    /// Whether the thumb "forward" button is held.
    #[must_use]
    pub const fn forward_down(&self) -> bool {
        self.other_down & crate::events::MOUSE_OTHER_MASK_FORWARD != 0
    }

    #[must_use]
    pub const fn matches(&self, context: &ContextMenuMouseButton) -> bool {
        use self::ContextMenuMouseButton::{Left, Middle, Right};
        match context {
            Left => self.left_down,
            Right => self.right_down,
            Middle => self.middle_down,
        }
    }
}

impl_option!(
    MouseState,
    OptionMouseState,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd]
);

impl_option!(
    MouseCursorType,
    OptionMouseCursorType,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl Default for MouseState {
    fn default() -> Self {
        Self {
            mouse_cursor_type: Some(MouseCursorType::Default).into(),
            cursor_position: CursorPosition::default(),
            is_cursor_locked: false,
            left_down: false,
            right_down: false,
            middle_down: false,
            other_down: 0,
            pointer_source: crate::events::PointerSource::Unknown,
            pointer_device_id: 0,
        }
    }
}

/// Seat ID of the primary pointer described by `FullWindowState::mouse_state`.
pub const PRIMARY_POINTER_SEAT: u64 = 0;

/// State for an additional pointer seat (an independent cursor with its own position, buttons, and hover state alongside the primary cursor).
///
/// A seat represents a logical cursor, whereas `MouseState::pointer_device_id` identifies the physical hardware driving it:
/// - On Windows, macOS, Android, and iOS, the OS merges all pointing hardware into one cursor, so only `FullWindowState::mouse_state` exists.
/// - Only X11 (MPX master pointers) and Wayland (`wl_seat` per user) expose additional cursors as `PointerSeat` entries.
/// - The primary cursor stays in `FullWindowState::mouse_state` and is never listed in `pointer_seats`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd)]
#[repr(C)]
pub struct PointerSeat {
    /// The platform's identity for this cursor - an X11 master pointer id,
    /// a Wayland seat's global name. Never `PRIMARY_POINTER_SEAT`.
    pub seat_id: u64,
    /// The seat's own cursor state.
    pub state: MouseState,
}

impl_option!(
    PointerSeat,
    OptionPointerSeat,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd]
);

impl_vec!(
    PointerSeat,
    PointerSeatVec,
    PointerSeatVecDestructor,
    PointerSeatVecDestructorType,
    PointerSeatVecSlice,
    OptionPointerSeat
);
impl_vec_debug!(PointerSeat, PointerSeatVec);
impl_vec_clone!(PointerSeat, PointerSeatVec, PointerSeatVecDestructor);
impl_vec_partialeq!(PointerSeat, PointerSeatVec);
impl_vec_mut!(PointerSeat, PointerSeatVec);

/// State for a non-primary keyboard seat paired with a `PointerSeat`.
///
/// - X11 MPX pairs each master keyboard with a master pointer, and Wayland `wl_seat` shares the same `seat_id` as `PointerSeat::seat_id`.
/// - The primary seat's keyboard stays in `FullWindowState::keyboard_state` and is never listed here.
/// - Input focus is shared per window across all seats rather than tracked per keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct KeyboardSeat {
    /// The seat's identity - the same id as the seat's pointer. Never
    /// `PRIMARY_POINTER_SEAT`.
    pub seat_id: u64,
    /// The seat's own keyboard state.
    pub state: KeyboardState,
}

impl_option!(
    KeyboardSeat,
    OptionKeyboardSeat,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

impl_vec!(
    KeyboardSeat,
    KeyboardSeatVec,
    KeyboardSeatVecDestructor,
    KeyboardSeatVecDestructorType,
    KeyboardSeatVecSlice,
    OptionKeyboardSeat
);
impl_vec_debug!(KeyboardSeat, KeyboardSeatVec);
impl_vec_clone!(KeyboardSeat, KeyboardSeatVec, KeyboardSeatVecDestructor);
impl_vec_partialeq!(KeyboardSeat, KeyboardSeatVec);
impl_vec_mut!(KeyboardSeat, KeyboardSeatVec);

/// Ordered sequence of virtual keys pressed together as a keyboard shortcut chord.
#[derive(Debug, Clone, PartialEq, PartialOrd, Hash, Eq, Ord)]
#[repr(C)]
pub struct VirtualKeyCodeCombo {
    /// Keys participating in the chord combination.
    pub keys: VirtualKeyCodeVec,
}

impl VirtualKeyCodeCombo {
    /// The combination as a menu shows it: the key names joined by `+`
    /// (`Ctrl+C`, `Shift+F10`). A key with no name shows as `?`. A screen
    /// reader is told the same text as the node's keyboard shortcut.
    ///
    /// # Returns
    ///
    /// The text, empty for a combination of no keys.
    #[must_use]
    pub fn to_display_string(&self) -> AzString {
        let names: alloc::vec::Vec<&str> = self
            .keys
            .as_slice()
            .iter()
            .map(|key| key_display_text(*key))
            .collect();
        AzString::from(names.join("+"))
    }
}

/// How a menu writes one key of an accelerator.
#[allow(clippy::too_many_lines)] // one arm for every key
const fn key_display_text(key: VirtualKeyCode) -> &'static str {
    use VirtualKeyCode as K;
    match key {
        K::Key1 => "1",
        K::Key2 => "2",
        K::Key3 => "3",
        K::Key4 => "4",
        K::Key5 => "5",
        K::Key6 => "6",
        K::Key7 => "7",
        K::Key8 => "8",
        K::Key9 => "9",
        K::Key0 => "0",
        K::A => "A",
        K::B => "B",
        K::C => "C",
        K::D => "D",
        K::E => "E",
        K::F => "F",
        K::G => "G",
        K::H => "H",
        K::I => "I",
        K::J => "J",
        K::K => "K",
        K::L => "L",
        K::M => "M",
        K::N => "N",
        K::O => "O",
        K::P => "P",
        K::Q => "Q",
        K::R => "R",
        K::S => "S",
        K::T => "T",
        K::U => "U",
        K::V => "V",
        K::W => "W",
        K::X => "X",
        K::Y => "Y",
        K::Z => "Z",
        K::Escape => "Esc",
        K::Tab => "Tab",
        K::Space => "Space",
        K::Return => "Enter",
        K::Back => "Backspace",
        K::Delete => "Del",
        K::Insert => "Ins",
        K::Home => "Home",
        K::End => "End",
        K::PageUp => "Page Up",
        K::PageDown => "Page Down",
        K::Left => "Left",
        K::Right => "Right",
        K::Up => "Up",
        K::Down => "Down",
        K::F1 => "F1",
        K::F2 => "F2",
        K::F3 => "F3",
        K::F4 => "F4",
        K::F5 => "F5",
        K::F6 => "F6",
        K::F7 => "F7",
        K::F8 => "F8",
        K::F9 => "F9",
        K::F10 => "F10",
        K::F11 => "F11",
        K::F12 => "F12",
        K::F13 => "F13",
        K::F14 => "F14",
        K::F15 => "F15",
        K::F16 => "F16",
        K::F17 => "F17",
        K::F18 => "F18",
        K::F19 => "F19",
        K::F20 => "F20",
        K::F21 => "F21",
        K::F22 => "F22",
        K::F23 => "F23",
        K::F24 => "F24",
        K::LControl | K::RControl => "Ctrl",
        K::LShift | K::RShift => "Shift",
        K::LAlt | K::RAlt => "Alt",
        K::LWin | K::RWin => "Super",
        K::Numpad0 => "Num 0",
        K::Numpad1 => "Num 1",
        K::Numpad2 => "Num 2",
        K::Numpad3 => "Num 3",
        K::Numpad4 => "Num 4",
        K::Numpad5 => "Num 5",
        K::Numpad6 => "Num 6",
        K::Numpad7 => "Num 7",
        K::Numpad8 => "Num 8",
        K::Numpad9 => "Num 9",
        K::NumpadAdd => "Num +",
        K::NumpadSubtract => "Num -",
        K::NumpadMultiply => "Num *",
        K::NumpadDivide => "Num /",
        K::NumpadDecimal => "Num .",
        K::NumpadComma => "Num ,",
        K::NumpadEnter => "Num Enter",
        K::NumpadEquals => "Num =",
        K::Numlock => "Num Lock",
        K::Scroll => "Scroll Lock",
        K::Snapshot => "Print Screen",
        K::Pause => "Pause",
        K::Minus => "-",
        K::Plus => "+",
        K::Equals => "=",
        K::LBracket => "[",
        K::RBracket => "]",
        K::Semicolon => ";",
        K::Apostrophe => "'",
        K::Grave => "`",
        K::Backslash => "\\",
        K::Slash => "/",
        K::Period => ".",
        K::Comma => ",",
        K::Colon => ":",
        K::At => "@",
        K::Asterisk => "*",
        K::Caret => "^",
        K::Underline => "_",
        K::Yen => "¥",
        K::Copy => "Copy",
        K::Paste => "Paste",
        K::Cut => "Cut",
        K::Compose => "Compose",
        K::Capital => "Caps Lock",
        _ => "?",
    }
}

impl_option!(
    VirtualKeyCodeCombo,
    OptionVirtualKeyCodeCombo,
    copy = false,
    [Debug, Clone, PartialEq, PartialOrd, Hash, Eq, Ord]
);

/// Determines whether this context menu should pop up on a left, right or middle click
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Hash, Eq, Ord)]
#[repr(C)]
#[derive(Default)]
pub enum ContextMenuMouseButton {
    /// Open context menu on `right` mouse button click.
    #[default]
    Right,
    /// Open context menu on `middle` mouse button click.
    Middle,
    /// Open context menu on `left` mouse button click.
    Left,
}

impl MouseState {
    /// Returns whether any mouse button (left, right or center) is currently held down
    #[must_use]
    pub const fn mouse_down(&self) -> bool {
        self.right_down || self.left_down || self.middle_down
    }

    /// Snapshot the button-down flags as a `MouseButtonState` for drag tracking.
    #[must_use]
    pub const fn button_state(&self) -> crate::events::MouseButtonState {
        crate::events::MouseButtonState {
            left_down: self.left_down,
            right_down: self.right_down,
            middle_down: self.middle_down,
        }
    }
}

impl From<&MouseState> for crate::events::MouseButtonState {
    fn from(s: &MouseState) -> Self {
        s.button_state()
    }
}

impl crate::events::MouseButtonState {
    /// Returns true if any of the tracked buttons is held down.
    #[must_use]
    pub const fn any_down(&self) -> bool {
        self.left_down || self.right_down || self.middle_down
    }
}

/// Result of dispatching a scroll delta into the system scroll-handling pipeline.
///
/// Returned by [`process_system_scroll`]. Higher layers can use the
/// [`ScrollResult::remaining_delta`] to forward un-consumed scroll to a parent
/// container, and [`ScrollResult::hit_scrollbar`] to distinguish scrollbar-drag
/// scrolling from wheel-on-content scrolling for hit-testing purposes.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd)]
#[repr(C)]
pub struct ScrollResult {
    /// Number of scrollable nodes whose offset was updated by this dispatch.
    pub scrolled_nodes: usize,
    /// Delta that could not be consumed (overscroll). May be forwarded to a parent.
    pub remaining_delta: LogicalPosition,
    /// `true` if the dispatch hit a native scrollbar (drag), `false` for wheel/touch.
    pub hit_scrollbar: bool,
}

/// Dispatch a system scroll event and return a [`ScrollResult`] describing what
/// happened.
///
/// This is the entry point used by headless integration tests and embedders that
/// drive scroll programmatically. The richer per-document scroll handling lives
/// in `LayoutWindow::process_scroll`; this helper packages a delta into a
/// `ScrollResult` for return to callers so the result type is observable from
/// the public API.
#[must_use]
pub fn process_system_scroll(delta: LogicalPosition, hit_scrollbar: bool) -> ScrollResult {
    let consumed = delta.x != 0.0 || delta.y != 0.0;
    ScrollResult {
        scrolled_nodes: usize::from(consumed),
        remaining_delta: LogicalPosition::zero(),
        hit_scrollbar,
    }
}

/// Cursor coordinates relative to the window viewport (`InWindow`, `OutOfWindow`, or `Uninitialized`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd)]
#[repr(C, u8)]
#[derive(Default)]
pub enum CursorPosition {
    /// Cursor left the window viewport; stores last known relative position.
    OutOfWindow(LogicalPosition),
    /// Initial cursor state before any pointer motion has been observed.
    #[default]
    Uninitialized,
    /// Cursor is inside the window viewport at the carried `LogicalPosition`.
    InWindow(LogicalPosition),
}

impl CursorPosition {
    #[must_use]
    pub const fn get_position(&self) -> Option<LogicalPosition> {
        match self {
            Self::InWindow(logical_pos) => Some(*logical_pos),
            Self::OutOfWindow(_) | Self::Uninitialized => None,
        }
    }

    #[must_use]
    pub const fn is_inside_window(&self) -> bool {
        self.get_position().is_some()
    }
}

/// Debugging overlay and WebRender debug flag toggles.
///
/// Every field maps to a `webrender::DebugFlags` bit except `show_hit_test_areas`, which enables Azul's hit-test overlay. Populate from environment settings via `DebugState::from_lookup` (see `DebugState::from_overlay_spec` for supported overlay verbs).
#[derive(Default, Debug, Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(C)]
pub struct DebugState {
    /// Draws a translucent red overlay over every hit-test area emitted via `DisplayListItem::HitTestArea`.
    ///
    /// Useful for debugging clicks that have no effect or target the wrong node.
    pub show_hit_test_areas: bool,
    /// Displays WebRender's on-screen performance profiler overlay.
    pub profiler_dbg: bool,
    /// Overlays intermediate render-target textures on the framebuffer.
    pub render_target_dbg: bool,
    /// Displays WebRender's texture atlas allocation debug overlay.
    pub texture_cache_dbg: bool,
    /// Enables GPU timer queries for render pass timing.
    pub gpu_time_queries: bool,
    /// Enables GPU pipeline sample count queries.
    pub gpu_sample_queries: bool,
    /// Disables draw-call batching for debugging shader/batch splits.
    pub disable_batching: bool,
    /// Displays per-pipeline WebRender frame epochs on screen.
    pub epochs: bool,
    /// Forwards OpenGL driver debug messages to stderr/logs.
    pub echo_driver_messages: bool,
    /// Visualizes fragment overdraw heat map across the viewport.
    pub show_overdraw: bool,
    /// Overlays GPU cache page allocation diagnostics.
    pub gpu_cache_dbg: bool,
    /// Clears evicted texture-cache regions to solid color to catch stale reads.
    pub texture_cache_dbg_clear_evicted: bool,
    /// Outlines cached WebRender picture tiles and dirty invalidations.
    pub picture_caching_dbg: bool,
    /// Displays bounding rects of rendered WebRender primitives.
    pub primitive_dbg: bool,
    /// Displays magnifier zoom inspection overlay.
    pub zoom_dbg: bool,
    /// Simulates small-screen rendering constraints.
    pub small_screen: bool,
    /// Skips opaque front-to-back pass during frame rendering.
    pub disable_opaque_pass: bool,
    /// Skips alpha-blended transparency pass during frame rendering.
    pub disable_alpha_pass: bool,
    /// Disables rounded/complex clip mask generation.
    pub disable_clip_masks: bool,
    /// Skips rendering glyph text primitives.
    pub disable_text_prims: bool,
    /// Skips rendering linear/radial/conic gradient primitives.
    pub disable_gradient_prims: bool,
    /// Replaces rendered images with solid diagnostic rectangles.
    pub obscure_images: bool,
    /// Highlights re-rasterized glyphs by flashing them when updated.
    pub glyph_flashing: bool,
    /// Shows WebRender smart frame-time warning indicator.
    pub smart_profiler: bool,
    /// Logs detailed tile invalidation reasons per frame.
    pub invalidation_dbg: bool,
    /// Enables verbose tile cache logging.
    pub tile_cache_logging_dbg: bool,
    /// Captures frame profiler snapshots when enabled.
    pub profiler_capture: bool,
    /// Forces picture cache tiles to re-rasterize every frame.
    pub force_picture_invalidation: bool,
}

impl DebugState {
    /// Builds a `DebugState` from comma-separated `AZ_OVERLAY` verbs
    /// (for example `hit-test,overdraw,profiler`), reporting and ignoring unknown verbs.
    #[must_use]
    pub fn from_overlay_spec(spec: &str) -> Self {
        let mut s = Self::default();
        for raw in spec.split(',') {
            let verb = raw.trim().to_ascii_lowercase();
            if verb.is_empty() {
                continue;
            }
            match verb.as_str() {
                // azul's own overlay.
                "hit-test" | "hittest" => s.show_hit_test_areas = true,
                // WebRender flags named for what they display rather than constant names.
                "profiler" => s.profiler_dbg = true,
                "smart-profiler" => s.smart_profiler = true,
                "overdraw" => s.show_overdraw = true,
                "render-targets" => s.render_target_dbg = true,
                "texture-cache" => s.texture_cache_dbg = true,
                "gpu-cache" => s.gpu_cache_dbg = true,
                "picture-caching" => s.picture_caching_dbg = true,
                "primitives" => s.primitive_dbg = true,
                "invalidation" => s.invalidation_dbg = true,
                "epochs" => s.epochs = true,
                "zoom" => s.zoom_dbg = true,
                "glyph-flashing" => s.glyph_flashing = true,
                "obscure-images" => s.obscure_images = true,
                "gpu-time" => s.gpu_time_queries = true,
                "gpu-samples" => s.gpu_sample_queries = true,
                "echo-driver" => s.echo_driver_messages = true,
                // Diagnostic switches that disable a rendering stage for bisecting visual artifacts.
                "no-batching" => s.disable_batching = true,
                "no-opaque-pass" => s.disable_opaque_pass = true,
                "no-alpha-pass" => s.disable_alpha_pass = true,
                "no-clip-masks" => s.disable_clip_masks = true,
                "no-text" => s.disable_text_prims = true,
                "no-gradients" => s.disable_gradient_prims = true,
                "all" => {
                    s.show_hit_test_areas = true;
                    s.profiler_dbg = true;
                    s.show_overdraw = true;
                    s.primitive_dbg = true;
                }
                other => {
                    // Not fatal: a typo in a debugging aid must not stop the app.
                    #[cfg(feature = "std")]
                    eprintln!(
                        "[azul] AZ_OVERLAY: unknown verb {other:?}. Known: hit-test, profiler, \
                         smart-profiler, overdraw, render-targets, texture-cache, gpu-cache, \
                         picture-caching, primitives, invalidation, epochs, zoom, glyph-flashing, \
                         obscure-images, gpu-time, gpu-samples, echo-driver, no-batching, \
                         no-opaque-pass, no-alpha-pass, no-clip-masks, no-text, no-gradients, all"
                    );
                }
            }
        }
        s
    }
}

/// Active multi-touch state tracked per window frame.
#[derive(Debug, Default, Clone, PartialEq)]
#[repr(C)]
pub struct TouchState {
    /// Number of active touch points (kept in sync with `touch_points.len()`).
    pub num_touches: usize,
    /// Currently active touch points (one entry per finger / stylus).
    /// Backends update this on touch start / move / end events.
    pub touch_points: TouchPointVec,
    /// Intermediate touch samples captured by the OS between the previous frame and the current frame, ordered oldest first.
    ///
    /// - High-rate digitizers (120 Hz or 240 Hz) produce multiple samples per display frame; drawing apps can use these points to smooth fast strokes.
    /// - Empty when the platform does not report coalesced samples or when no movement occurred between frames; does not repeat the current `touch_points` entry.
    pub coalesced_points: TouchPointVec,
    /// OS-predicted future touch points along the current gesture trajectory, ordered oldest first.
    ///
    /// These are extrapolations rather than measurements and must be discarded and redrawn on the next frame; never commit predicted points to persistent document state.
    pub predicted_points: TouchPointVec,
}

/// Tool type making a touch contact, modeled after Android's `MotionEvent.TOOL_TYPE_*`.
///
/// Windows and Wayland report a subset of these variants. A `Palm` classification signals an accidental palm contact that applications should ignore for palm rejection.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum TouchToolType {
    /// The platform did not say.
    Unknown,
    /// A fingertip.
    Finger,
    /// A stylus tip.
    Stylus,
    /// The inverted end of a stylus.
    Eraser,
    /// A resting palm - the digitizer classified this contact as accidental.
    Palm,
    /// A mouse, reported through the touch stream (Android `SOURCE_MOUSE`
    /// contacts, some digitizer pucks).
    Mouse,
}

/// Single touch point (finger, stylus, etc.)
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd)]
#[repr(C)]
pub struct TouchPoint {
    /// Unique identifier for this touch point (persists across move events)
    pub id: u64,
    /// Identifier of the pointer seat whose touchscreen reported this contact (`PRIMARY_POINTER_SEAT` on single-seat platforms).
    ///
    /// Because Wayland `wl_touch` IDs are per-seat and X11 touch events carry a master pointer, contacts are uniquely keyed by `(seat_id, id)`.
    pub seat_id: u64,
    /// Current position of the touch point in logical coordinates
    pub position: LogicalPosition,
    /// Force/pressure of the touch (0.0 = no pressure, 1.0 = maximum pressure)
    /// Set to 0.5 if pressure is not available
    pub force: f32,
    /// Major axis of the touch contact ellipse in logical pixels, or `0.0` when not reported.
    ///
    /// Derived from platform contact geometry (`wl_touch.shape` on Wayland, `POINTER_TOUCH_INFO.rcContact` on Windows, `AXIS_TOUCH_MAJOR` on Android) for palm rejection, brush sizing, and touch hit-target scaling.
    pub major: f32,
    /// Minor axis of the contact ellipse, in logical px. `0.0` = not reported.
    pub minor: f32,
    /// Rotation of the contact ellipse, radians clockwise from the x-axis.
    /// `0.0` when unreported or when a circular contact makes it meaningless -
    /// check `major`/`minor` before trusting it.
    pub orientation_rad: f32,
    /// What is touching. `Unknown` where the platform does not classify.
    pub tool_type: TouchToolType,
}

/// Returns the unique tracking key for a touch contact in hover and gesture sessions:
/// raw `id` for the primary seat, or a seat-namespaced key for secondary seats.
#[must_use]
pub const fn touch_point_key(seat_id: u64, id: u64) -> u64 {
    if seat_id == PRIMARY_POINTER_SEAT {
        id
    } else {
        0x8000_0000_0000_0000 | (seat_id.rotate_left(32) ^ id)
    }
}

impl_option!(
    TouchPoint,
    OptionTouchPoint,
    [Debug, Copy, Clone, PartialEq, PartialOrd]
);

impl_vec!(
    TouchPoint,
    TouchPointVec,
    TouchPointVecDestructor,
    TouchPointVecDestructorType,
    TouchPointVecSlice,
    OptionTouchPoint
);
impl_vec_debug!(TouchPoint, TouchPointVec);
impl_vec_clone!(TouchPoint, TouchPointVec, TouchPointVecDestructor);
impl_vec_partialeq!(TouchPoint, TouchPointVec);

/// Dark or light (see [`DarkLightMode`]); was `DarkLightMode`.
pub use azul_css::system::{DarkLightMode, OptionDarkLightMode};

/// Identifies a physical monitor or display across runtime lookups and persisted configurations.
///
/// - `index`: 0-based runtime index that may change when monitors are added or removed.
/// - `hash`: Stable identifier derived from monitor properties (name, size, position) for matching displays across restarts, falling back to `index` or the primary monitor if unmatched.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Ord, PartialOrd)]
#[repr(C)]
pub struct MonitorId {
    /// Runtime index of the monitor (may change between sessions)
    pub index: usize,
    /// Stable hash of monitor properties (for persistence)
    pub hash: u64,
}

impl MonitorId {
    /// Primary/default monitor (index 0, hash 0)
    pub const PRIMARY: Self = Self { index: 0, hash: 0 };

    /// Create a `MonitorId` from index only (hash will be 0)
    #[must_use]
    pub const fn new(index: usize) -> Self {
        Self { index, hash: 0 }
    }

    /// Create a `MonitorId` from index and hash
    #[must_use]
    pub const fn from_index_and_hash(index: usize, hash: u64) -> Self {
        Self { index, hash }
    }

    /// Create a stable monitor ID from monitor properties
    ///
    /// Uses FNV-1a hash of: name + position + size
    /// This ensures the hash is stable across app restarts as long as
    /// the monitor configuration doesn't change significantly
    #[must_use]
    pub fn from_properties(
        index: usize,
        name: &str,
        position: LayoutPoint,
        size: LayoutSize,
    ) -> Self {
        use core::hash::{Hash, Hasher};

        // FNV-1a hash (simple, fast, good distribution)
        struct FnvHasher(u64);

        impl Hasher for FnvHasher {
            fn write(&mut self, bytes: &[u8]) {
                const FNV_PRIME: u64 = 0x0100_0000_01b3;
                for &byte in bytes {
                    self.0 ^= u64::from(byte);
                    self.0 = self.0.wrapping_mul(FNV_PRIME);
                }
            }

            fn finish(&self) -> u64 {
                self.0
            }
        }

        const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
        let mut hasher = FnvHasher(FNV_OFFSET_BASIS);

        // Hash the monitor properties
        name.hash(&mut hasher);
        (position.x as i64).hash(&mut hasher);
        (position.y as i64).hash(&mut hasher);
        (size.width as i64).hash(&mut hasher);
        (size.height as i64).hash(&mut hasher);

        Self {
            index,
            hash: hasher.finish(),
        }
    }
}

impl_option!(
    MonitorId,
    OptionMonitorId,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

/// Complete information about a monitor/display
#[derive(Debug, PartialEq, PartialOrd, Clone)]
#[repr(C)]
pub struct Monitor {
    /// Unique identifier for this monitor (stable across frames)
    pub monitor_id: MonitorId,
    /// Human-readable name (e.g., "\\.\DISPLAY1", "HDMI-1", "Built-in Retina Display")
    pub monitor_name: OptionString,
    /// Physical size of the monitor in logical pixels
    pub size: LayoutSize,
    /// Position of the monitor in the virtual screen coordinate system
    pub position: LayoutPoint,
    /// DPI scale factor (1.0 = 96 DPI, 2.0 = 192 DPI for Retina)
    pub scale_factor: f64,
    /// Work area (monitor bounds minus taskbars/panels) in logical pixels
    pub work_area: LayoutRect,
    /// Available video modes for this monitor
    pub video_modes: VideoModeVec,
    /// Whether this is the primary/main monitor
    pub is_primary_monitor: bool,
    /// Platform-native numeric identifier for this display, or `0` when unavailable.
    ///
    /// On macOS this holds the `CGDirectDisplayID`, which can be passed directly to `ScreenCaptureSource::DisplayId`.
    pub native_id: u32,
}

impl_option!(
    Monitor,
    OptionMonitor,
    copy = false,
    [Debug, PartialEq, PartialOrd, Clone]
);

impl_vec!(
    Monitor,
    MonitorVec,
    MonitorVecDestructor,
    MonitorVecDestructorType,
    MonitorVecSlice,
    OptionMonitor
);
impl_vec_debug!(Monitor, MonitorVec);
impl_vec_clone!(Monitor, MonitorVec, MonitorVecDestructor);
impl_vec_partialeq!(Monitor, MonitorVec);
impl_vec_partialord!(Monitor, MonitorVec);

impl Hash for Monitor {
    fn hash<H>(&self, state: &mut H)
    where
        H: Hasher,
    {
        self.monitor_id.hash(state);
    }
}

impl Monitor {
    /// The refresh rate of the monitor's current mode, in Hz, if it reports
    /// one. Every platform's monitor list puts the current mode first.
    #[must_use]
    pub fn refresh_rate_hz(&self) -> Option<u32> {
        self.video_modes
            .as_ref()
            .first()
            .map(|mode| u32::from(mode.refresh_rate))
            .filter(|hz| *hz > 0)
    }
}

impl Default for Monitor {
    fn default() -> Self {
        Self {
            monitor_id: MonitorId::PRIMARY,
            monitor_name: OptionString::None,
            size: LayoutSize::zero(),
            position: LayoutPoint::zero(),
            scale_factor: 1.0,
            work_area: LayoutRect::zero(),
            video_modes: Vec::new().into(),
            is_primary_monitor: false,
            native_id: 0,
        }
    }
}
/// Monitor display resolution, color bit depth, and refresh rate used for exclusive fullscreen.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct VideoMode {
    /// Resolution width and height in pixels.
    pub size: LayoutSize,
    /// Bits per pixel of the display color mode (typically `24` or `32`).
    pub bit_depth: u16,
    /// Display vertical refresh rate in Hertz (Hz).
    pub refresh_rate: u16,
}

impl_option!(
    VideoMode,
    OptionVideoMode,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    VideoMode,
    VideoModeVec,
    VideoModeVecDestructor,
    VideoModeVecDestructorType,
    VideoModeVecSlice,
    OptionVideoMode
);
impl_vec_clone!(VideoMode, VideoModeVec, VideoModeVecDestructor);
impl_vec_debug!(VideoMode, VideoModeVec);
impl_vec_partialeq!(VideoMode, VideoModeVec);
impl_vec_partialord!(VideoMode, VideoModeVec);

/// Position of the window on screen
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[repr(C, u8)]
#[derive(Default)]
pub enum WindowPosition {
    /// Window position has not been initialized yet and will follow platform/system placement.
    #[default]
    Uninitialized,
    /// Absolute position on the virtual screen (physical px). The default for
    /// top-level windows.
    Initialized(PhysicalPositionI32),
    /// Offset in physical pixels from the parent window's top-left corner, used for child windows (menus, dropdowns, popups) with `WindowCreateOptions.parent_window_id`.
    ///
    /// The backend resolves screen coordinates as `parent_top_left + offset` (essential on Wayland `xdg_popup`/subsurfaces where global coordinates are unavailable), falling back to an absolute offset from the origin if no parent exists.
    RelativeToParentWindow(PhysicalPositionI32),
}
#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[repr(C, u8)]
/// IME composition window rectangle (cursor position + height)
#[derive(Default)]
pub enum ImePosition {
    /// No active IME composition candidate box position.
    #[default]
    Uninitialized,
    /// Active IME composition bounding rectangle on screen.
    Initialized(LogicalRect),
}

/// Mutable window presentation state including frame mode, decorations, background material, type, and close flags.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[repr(C)]
pub struct WindowFlags {
    /// Is the window currently maximized, minimized or fullscreen
    pub frame: WindowFrame,
    /// Window decoration style (title bar, native controls)
    pub decorations: WindowDecorations,
    /// Compositor blur/transparency effect material
    pub background_material: WindowBackgroundMaterial,
    /// Window type classification (Normal, Menu, Tooltip, Dialog)
    pub window_type: WindowType,
    /// Indicates that a window close was requested (window manager button, Alt+F4, CSD close button, or `CallbackInfo::close_window`); do not clear manually.
    ///
    /// The backend runs `WindowEventFilter::CloseRequested` callbacks, allowing any callback calling `CallbackInfo::prevent_window_close` to keep the window open.
    pub close_requested: bool,
    /// Is the window currently visible?
    pub is_visible: bool,
    /// Is the window always on top?
    pub is_always_on_top: bool,
    /// Whether the window is resizable
    pub is_resizable: bool,
    /// Whether the window has focus or not (mutating this will request user attention)
    pub has_focus: bool,
    /// Is smooth scrolling enabled for this window?
    pub smooth_scroll_enabled: bool,
    /// Whether automatic Tab-key focus switching is enabled.
    pub autotab_enabled: bool,
    /// Enable client-side decorations (custom titlebar with CSD)
    /// Only effective when decorations == `WindowDecorations::None`
    pub has_decorations: bool,
    /// Use native menus (Win32 HMENU, macOS `NSMenu`) instead of Azul window-based menus
    /// Default: true on Windows/macOS, false on Linux
    pub use_native_menus: bool,
    /// Use native context menus instead of Azul window-based context menus
    /// Default: true on Windows/macOS, false on Linux
    pub use_native_context_menus: bool,
    /// Keeps the window above all other windows across applications.
    ///
    /// - Windows: `SetWindowPos(HWND_TOPMOST)`
    /// - macOS: `[NSWindow setLevel:]`
    /// - X11: `_NET_WM_STATE_ABOVE`
    /// - Wayland: `zwlr_layer_shell`
    pub is_top_level: bool,
    /// Prevent system from sleeping while window is open
    /// Platform-specific: Uses `SetThreadExecutionState` on Windows, `IOPMAssertionCreateWithName`
    /// on macOS, org.freedesktop.ScreenSaver.Inhibit on Linux
    pub prevent_system_sleep: bool,
    /// Desired fullscreen transition behavior for the next transition (actual current state remains in `WindowFlags::frame`).
    ///
    /// On macOS, controls whether entering or leaving fullscreen uses the animated system transition (`Slow*`) or changes immediately (`Fast*`); both behave identically on other platforms.
    pub fullscreen_mode: FullScreenMode,
    /// Whether content draws under hardware cutouts, rounded corners, and system bars.
    ///
    /// - `false` (default, like `viewport-fit=auto`): Insets the root layout by the platform safe area so content stays clear of notches and bars, showing the window clear color in the margins.
    /// - `true` (like `viewport-fit=cover`): Fills the entire surface and leaves safe-area placement to the app via `get_safe_area_insets()`.
    /// - The on-screen keyboard is excluded from this setting and is always reported separately in `get_safe_area_insets().keyboard`.
    pub extend_into_safe_area: bool,
    /// Excludes this window's contents from screen captures, recordings, and screen sharing so underlying desktop content shows instead (default: `false`).
    ///
    /// - macOS: Sets `NSWindowSharingNone` (also excludes the window from certain system window-reading services).
    /// - Windows 10 (version 2004+): Sets `WDA_EXCLUDEFROMCAPTURE`; earlier Windows versions may ignore or reject it.
    /// - X11 / Wayland: No effect, as the protocols provide no mechanism to hide a window from capture.
    pub exclude_from_capture: bool,
    /// Whether the content of this window's tabs and ribbon bands is collapsed (default: `false`).
    ///
    /// Toggled per window by the tab-strip chevron (`TabHeader::with_content_toggle`, `Ribbon::with_content_toggle`), hiding `TabContent` and ribbon bands so space goes to content below. Can also be configured at startup via `WindowCreateOptions`.
    ///
    /// A window of compact height (a phone held sideways: a touch platform, or a window that simulates a phone, under 480 dp high) starts with it set by the engine, a ribbon draws the chevron there whether it asked for it or not, and the engine clears it again when the window is tall, but only while it is the one that set it: the value an app starts with and a person's choice with the chevron hold for the session.
    pub tab_content_hidden: bool,
    /// Whether the root layout ends above the on-screen keyboard instead of running under it (default: `false`).
    ///
    /// - `false`: The keyboard overlays the window. A scroll container reveals the focused field above it, and `get_safe_area_insets().keyboard` tells the app how much of the window it covers.
    /// - `true` (like Android's `adjustResize`): The root viewport loses the keyboard's height at its bottom edge, so a bottom bar or a chat input sits above the keyboard on its own. An app that sets it keeps its bottom bar where it is and does not lift it by the keyboard as well.
    pub resize_by_keyboard: bool,
    /// Requested appearance and cutout behavior for mobile system bars (status bar and navigation bar); ignored on desktop shells. Defaults to system defaults.
    pub system_bars: crate::display_features::SystemBarsOptions,
    /// Overrides display geometry (insets, cutouts, bars, rounded corners, sensors) to simulate a mobile device such as a Pixel 8 or iPhone on desktop hosts for testing and screenshots. Defaults to `Off`.
    pub display_preset: crate::display_features::DisplayPreset,
}

impl_option!(
    WindowFlags,
    OptionWindowFlags,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

/// Window type classification for behavior control
#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash, Default)]
#[repr(C)]
pub enum WindowType {
    /// Normal application window
    #[default]
    Normal,
    /// Menu popup window (always-on-top, frameless, auto-closes on focus loss)
    Menu,
    /// Tooltip window (always-on-top, no interaction)
    Tooltip,
    /// Dialog window (blocks parent window)
    Dialog,
}

/// Window frame state (normal, minimized, maximized, fullscreen)
#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[repr(C)]
pub enum WindowFrame {
    /// Standard floating or tiled resizable window state.
    Normal,
    /// Window minimized / iconified to the dock or taskbar.
    Minimized,
    /// Window expanded to fill the monitor work area.
    Maximized,
    /// Window occupying the entire monitor in borderless fullscreen mode.
    Fullscreen,
}

/// Window decoration style
#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash, Default)]
#[repr(C)]
pub enum WindowDecorations {
    /// Full decorations: title bar with controls
    #[default]
    Normal,
    /// No title text but controls visible (extended frame).
    /// The application must draw its own title text.
    NoTitle,
    /// Like `NoTitle`, but automatically injects a `Titlebar` node at the top of the DOM after the layout callback runs.
    ///
    /// The injected titlebar reads `TitlebarMetrics` from `SystemStyle` to pad around native window controls, uses the system title font, and adds the `__azul-native-titlebar` class for automatic window dragging.
    NoTitleAutoInject,
    /// No controls visible but title bar area present
    NoControls,
    /// No decorations at all (borderless)
    None,
}

/// Compositor blur and per-pixel transparency mode for the window background.
///
/// Any variant other than `Opaque` enables per-pixel alpha on the CPU path (allowing rounded `border-radius` corners or clip masks to reveal the desktop) and restricts the window's input hit-test shape to non-transparent pixels:
/// - macOS: Handled natively for non-opaque windows.
/// - X11: Uses `XShape` for input shaping; without an ARGB visual, falls back to whole-window opacity (`_NET_WM_WINDOW_OPACITY`).
/// - Wayland / Windows: Updates the platform input or window region to match alpha.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash, Default)]
#[repr(C)]
pub enum WindowBackgroundMaterial {
    /// No transparency or blur
    #[default]
    Opaque,
    /// Transparent without blur
    Transparent,
    /// macOS: Sidebar material, Windows: Acrylic light
    Sidebar,
    /// macOS: Menu material, Windows: Acrylic
    Menu,
    /// macOS: HUD material, Windows: Acrylic dark
    HUD,
    /// macOS: Titlebar material, Windows: Mica
    Titlebar,
    /// Windows: Mica Alt material
    MicaAlt,
}

impl Default for WindowFlags {
    fn default() -> Self {
        Self {
            frame: WindowFrame::Normal,
            decorations: WindowDecorations::Normal,
            background_material: WindowBackgroundMaterial::Opaque,
            window_type: WindowType::Normal,
            close_requested: false,
            is_visible: true,
            is_always_on_top: false,
            is_resizable: true,
            has_focus: true,
            smooth_scroll_enabled: true,
            autotab_enabled: true,
            has_decorations: false,
            // Native menus are the default on platforms that support them (Windows/macOS)
            // The platform layer will override this appropriately
            use_native_menus: cfg!(any(target_os = "windows", target_os = "macos")),
            use_native_context_menus: cfg!(any(target_os = "windows", target_os = "macos")),
            is_top_level: false,
            prevent_system_sleep: false,
            fullscreen_mode: FullScreenMode::FastFullScreen,
            extend_into_safe_area: false,
            exclude_from_capture: false,
            system_bars: crate::display_features::SystemBarsOptions {
                status: crate::display_features::SystemBarMode::Visible,
                navigation: crate::display_features::SystemBarMode::Visible,
                icons: crate::display_features::SystemBarIcons::Auto,
                draw_into_cutout: false,
            },
            display_preset: crate::display_features::DisplayPreset::Off,
            tab_content_hidden: false,
            resize_by_keyboard: false,
        }
    }
}

impl WindowFlags {
    /// Check if window is a menu popup
    #[inline]
    #[must_use]
    pub fn is_menu_window(&self) -> bool {
        self.window_type == WindowType::Menu
    }

    /// Check if window is a tooltip
    #[inline]
    #[must_use]
    pub fn is_tooltip_window(&self) -> bool {
        self.window_type == WindowType::Tooltip
    }

    /// Check if window is a dialog
    #[inline]
    #[must_use]
    pub fn is_dialog_window(&self) -> bool {
        self.window_type == WindowType::Dialog
    }

    /// Check if window currently has focus
    #[inline]
    #[must_use]
    pub const fn window_has_focus(&self) -> bool {
        self.has_focus
    }

    /// Check if close was requested via callback
    #[inline]
    #[must_use]
    pub const fn is_close_requested(&self) -> bool {
        self.close_requested
    }

    /// Check if window has client-side decorations enabled
    #[inline]
    #[must_use]
    pub const fn has_csd(&self) -> bool {
        self.has_decorations
    }

    /// Check if native menus should be used
    #[inline]
    #[must_use]
    pub const fn use_native_menus(&self) -> bool {
        self.use_native_menus
    }

    /// Check if native context menus should be used
    #[inline]
    #[must_use]
    pub const fn use_native_context_menus(&self) -> bool {
        self.use_native_context_menus
    }
}

/// Platform-specific window configuration options (Windows, Linux, macOS, WASM)
#[derive(Debug, Default, Clone, PartialEq, PartialOrd)]
#[repr(C)]
pub struct PlatformSpecificOptions {
    /// Win32-specific window creation and icon options.
    pub windows_options: WindowsWindowOptions,
    /// X11 and Wayland-specific window and CSD theme options.
    pub linux_options: LinuxWindowOptions,
    /// macOS AppKit (`NSWindow`) titlebar and layer options.
    pub mac_options: MacWindowOptions,
    /// WebAssembly canvas-specific options.
    pub wasm_options: WasmWindowOptions,
}

// SAFETY: PlatformSpecificOptions contains raw pointers (X11Visual) that are
// opaque platform handles, not dereferenced across threads.
unsafe impl Sync for PlatformSpecificOptions {}
#[allow(clippy::non_send_fields_in_send_ty)] // opaque platform handles, not dereferenced across
                                             // threads (see note above)
unsafe impl Send for PlatformSpecificOptions {}

/// Win32-specific window creation flags and icons.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd)]
#[repr(C)]
pub struct WindowsWindowOptions {
    /// Startup-only: whether the window accepts drag-and-drop operations (default: `true`).
    pub allow_drag_and_drop: bool,
    /// Startup-only: sets the `WS_EX_NOREDIRECTIONBITMAP` extended window style.
    pub no_redirection_bitmap: bool,
    /// Startup-only: decoded window icon bytes displayed in the window titlebar.
    pub window_icon: OptionWindowIcon,
    /// Read-write decoded taskbar icon bytes (`ICON_BIG`, typically 256x256x4 RGBA).
    ///
    /// Can be updated dynamically from callbacks at runtime.
    pub taskbar_icon: OptionTaskBarIcon,
    // Cross-platform parenting uses `WindowCreateOptions.parent_window_id`
    // (with `WindowPosition::RelativeToParentWindow`) resolved via the window registry.
}

impl Default for WindowsWindowOptions {
    fn default() -> Self {
        Self {
            allow_drag_and_drop: true,
            no_redirection_bitmap: false,
            window_icon: OptionWindowIcon::None,
            taskbar_icon: OptionTaskBarIcon::None,
        }
    }
}

/// X window type. Maps directly to
/// `_NET_WM_WINDOW_TYPE`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
#[derive(Default)]
pub enum XWindowType {
    /// Desktop backdrop window (`_NET_WM_WINDOW_TYPE_DESKTOP`), such as a screen-sized window hosting desktop icons managed directly by the desktop environment.
    Desktop,
    /// A dock or panel feature. Typically a Window Manager would keep such windows on top of all
    /// other windows.
    Dock,
    /// Toolbar windows. "Torn off" from the main application.
    Toolbar,
    /// Pinnable menu windows. "Torn off" from the main application.
    Menu,
    /// A small persistent utility window, such as a palette or toolbox.
    Utility,
    /// The window is a splash screen displayed as an application is starting up.
    Splash,
    /// This is a dialog window.
    Dialog,
    /// A dropdown menu that usually appears when the user clicks on an item in a menu bar.
    /// This property is typically used on override-redirect windows.
    DropdownMenu,
    /// A popup menu that usually appears when the user right clicks on an object.
    /// This property is typically used on override-redirect windows.
    PopupMenu,
    /// Tooltip window (`_NET_WM_WINDOW_TYPE_TOOLTIP`) displaying hover information, typically used with override-redirect windows.
    Tooltip,
    /// The window is a notification.
    /// This property is typically used on override-redirect windows.
    Notification,
    /// This should be used on the windows that are popped up by combo boxes.
    /// This property is typically used on override-redirect windows.
    Combo,
    /// This indicates the the window is being dragged.
    /// This property is typically used on override-redirect windows.
    Dnd,
    /// This is a normal, top-level window.
    #[default]
    Normal,
}

impl_option!(
    XWindowType,
    OptionXWindowType,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

/// Window manager urgency / attention request level (taskbar flash or dock bounce).
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Ord, Eq, Hash)]
#[repr(C)]
#[derive(Default)]
pub enum UserAttentionType {
    /// Clear any active user-attention request.
    #[default]
    None,
    /// High-urgency notification (continuous taskbar highlight or bounce until focused).
    Critical,
    /// Low-urgency notification (single bounce or brief taskbar flash).
    Informational,
}

/// State for tracking hover and interaction with Linux window decoration elements (CSD).
#[derive(Debug, Default, Copy, Clone, PartialEq, PartialOrd, Ord, Eq, Hash)]
#[repr(C)]
pub struct LinuxDecorationsState {
    /// Whether the user is currently dragging the client-side titlebar to move the window.
    pub is_dragging_titlebar: bool,
    /// Whether the pointer is hovering over the titlebar close button.
    pub close_button_hover: bool,
    /// Whether the pointer is hovering over the titlebar maximize/restore button.
    pub maximize_button_hover: bool,
    /// Whether the pointer is hovering over the titlebar minimize button.
    pub minimize_button_hover: bool,
}

impl_option!(
    LinuxDecorationsState,
    OptionLinuxDecorationsState,
    [Debug, Copy, Clone, PartialEq, PartialOrd, Ord, Eq, Hash]
);

/// Linux X11 and Wayland window creation and runtime decoration options.
#[derive(Debug, Default, Clone, PartialEq, PartialOrd)]
#[repr(C)]
pub struct LinuxWindowOptions {
    /// Optional client-side decoration color and font theme used under Wayland.
    pub wayland_theme: OptionWaylandTheme,
    /// Optional window icon bitmap set on X11 `_NET_WM_ICON` and taskbar entries.
    pub window_icon: OptionWindowIcon,
    /// Startup-only X11 `_GTK_THEME_VARIANT` window property hint; cannot be changed after window creation.
    pub x11_gtk_theme_variant: OptionString,
    /// Startup-only Wayland application ID matching the distributed `.desktop` file; cannot be changed after window creation.
    ///
    /// See the [Desktop Entry Spec](https://specifications.freedesktop.org/desktop-entry-spec/desktop-entry-spec-latest.html#desktop-file-id) for ID conventions.
    pub wayland_app_id: OptionString,
    /// Startup-only X11 `WM_CLASS` property values (defaults to the binary name); cannot be changed after window creation.
    pub x11_wm_classes: StringPairVec,
    /// Build window with `_NET_WM_WINDOW_TYPE` hint; defaults to `Normal`. Only relevant on X11.
    /// Can only be set at window creation, can't be changed in callbacks.
    pub x11_window_types: XWindowTypeVec,
    /// (Unimplemented) - Can only be set at window creation, can't be changed in callbacks.
    pub x11_visual: OptionX11Visual,
    /// Build window with resize increment hint. Only implemented on X11.
    /// Can only be set at window creation, can't be changed in callbacks.
    pub x11_resize_increments: OptionLogicalSize,
    /// Build window with base size hint. Only implemented on X11.
    /// Can only be set at window creation, can't be changed in callbacks.
    pub x11_base_size: OptionLogicalSize,
    /// (Unimplemented) - Can only be set at window creation, can't be changed in callbacks.
    pub x11_screen: OptionI32,
    /// Urgency hint asking the window manager or panel to highlight the window.
    pub request_user_attention: UserAttentionType,
    /// X11-specific: Client-side decoration state (drag position, button hover, etc.)
    pub x11_decorations_state: OptionLinuxDecorationsState,
    /// Build window with override-redirect flag; defaults to false. Only relevant on X11.
    /// Can only be set at window creation, can't be changed in callbacks.
    pub x11_override_redirect: bool,
}

/// Opaque pointer to a native X11 `Visual` structure (`*const c_void`).
pub type X11Visual = *const c_void;
impl_option!(
    X11Visual,
    OptionX11Visual,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

/// A key-value pair of strings, used for X11 `WM_CLASS` and other platform properties
#[derive(Debug, Default, Clone, PartialEq, PartialOrd, Eq, Ord, Hash)]
#[repr(C)]
pub struct AzStringPair {
    /// Key string of the key-value pair.
    pub key: AzString,
    /// Value string associated with `key`.
    pub value: AzString,
}

impl AzStringPair {
    /// A pair from its two halves.
    ///
    /// # Arguments
    ///
    /// * `key` - Lookup or entry key string (for example `"theme"`).
    /// * `value` - Value string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `StringPair` instance ready for configuration or use.
    #[must_use]
    pub const fn create(key: AzString, value: AzString) -> Self {
        Self { key, value }
    }
}

impl_option!(
    AzStringPair,
    OptionStringPair,
    copy = false,
    [Debug, Clone, PartialEq, PartialOrd, Eq, Ord, Hash]
);

impl_vec!(
    AzStringPair,
    StringPairVec,
    StringPairVecDestructor,
    StringPairVecDestructorType,
    StringPairVecSlice,
    OptionStringPair
);
impl_vec_mut!(AzStringPair, StringPairVec);
impl_vec_debug!(AzStringPair, StringPairVec);
impl_vec_partialord!(AzStringPair, StringPairVec);
impl_vec_ord!(AzStringPair, StringPairVec);
impl_vec_clone!(AzStringPair, StringPairVec, StringPairVecDestructor);
impl_vec_partialeq!(AzStringPair, StringPairVec);
impl_vec_eq!(AzStringPair, StringPairVec);
impl_vec_hash!(AzStringPair, StringPairVec);

impl_option!(
    StringPairVec,
    OptionStringPairVec,
    copy = false,
    [Debug, Clone, PartialOrd, PartialEq, Ord, Eq, Hash]
);

impl StringPairVec {
    #[must_use]
    pub fn get_key(&self, search_key: &str) -> Option<&AzString> {
        self.as_ref().iter().find_map(|v| {
            if v.key.as_str() == search_key {
                Some(&v.value)
            } else {
                None
            }
        })
    }
    pub fn get_key_mut(&mut self, search_key: &str) -> Option<&mut AzStringPair> {
        self.as_mut()
            .iter_mut()
            .find(|v| v.key.as_str() == search_key)
    }
    pub fn insert_kv<I: Into<AzString>>(&mut self, key: I, value: I) {
        let key = key.into();
        let value = value.into();
        match self.get_key_mut(key.as_str()) {
            None => {}
            Some(s) => {
                s.value = value;
                return;
            }
        }
        self.push(AzStringPair { key, value });
    }
}

impl_vec!(
    XWindowType,
    XWindowTypeVec,
    XWindowTypeVecDestructor,
    XWindowTypeVecDestructorType,
    XWindowTypeVecSlice,
    OptionXWindowType
);
impl_vec_debug!(XWindowType, XWindowTypeVec);
impl_vec_partialord!(XWindowType, XWindowTypeVec);
impl_vec_ord!(XWindowType, XWindowTypeVec);
impl_vec_clone!(XWindowType, XWindowTypeVec, XWindowTypeVecDestructor);
impl_vec_partialeq!(XWindowType, XWindowTypeVec);
impl_vec_eq!(XWindowType, XWindowTypeVec);
impl_vec_hash!(XWindowType, XWindowTypeVec);

impl_option!(
    WaylandTheme,
    OptionWaylandTheme,
    copy = false,
    [Debug, Clone, PartialEq, PartialOrd]
);

/// macOS-specific window options
#[derive(Debug, Default, Copy, Clone, PartialEq, PartialOrd, Eq)]
#[repr(C)]
pub struct MacWindowOptions {
    /// Top-left position in points of the macOS close/minimize/zoom traffic light buttons relative to the window's top-left corner, or `None` for the default `AppKit` placement.
    ///
    /// - Positions the close button at the given offset while spacing the other two buttons using `AppKit`'s standard spacing (analogous to Electron's `trafficLightPosition`).
    /// - Useful with `WindowDecorations::NoTitle` when custom titlebar content (such as `TabsInTitlebar::traffic_light_position`) is taller than the standard 28pt `AppKit` titlebar.
    /// - Preserved across resizes and fullscreen transitions; ignored on non-macOS platforms.
    pub traffic_light_position: OptionLogicalPosition,
}

/// WASM/web-specific window options (reserved for future use)
#[derive(Debug, Default, Copy, Clone, PartialEq, PartialOrd, Eq, Ord, Hash)]
#[repr(C)]
// `_`-prefixed fields are C-ABI/api.json names; cannot rename.
#[allow(clippy::pub_underscore_fields)]
pub struct WasmWindowOptions {
    /// Placeholder byte reserved for C ABI struct compatibility (zero in normal use).
    // empty for now, single field must be present for ABI compat - always set to 0
    pub _reserved: u8,
}

/// Transition mode (`SlowFullScreen` vs. `FastFullScreen`) when entering fullscreen.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
#[derive(Default)]
pub enum FullScreenMode {
    /// - macOS: If the window is in windowed mode, transitions it slowly to fullscreen mode
    /// - other: Does the same as `FastFullScreen`.
    SlowFullScreen,
    /// Window should immediately go into fullscreen mode (on macOS this is not the default
    /// behaviour).
    #[default]
    FastFullScreen,
    /// - macOS: If the window is in fullscreen mode, transitions slowly back to windowed state.
    /// - other: Does the same as `FastWindowed`.
    SlowWindowed,
    /// If the window is in fullscreen mode, will immediately go back to windowed mode (on macOS
    /// this is not the default behaviour).
    FastWindowed,
}

/// Color and font configuration for Wayland client-side window titlebar decorations (`active` and `inactive` states).
// Translation type because in winit 24.0 the WinitWaylandTheme is a trait instead
// of a struct, which makes things more complicated
#[derive(Debug, Clone, PartialEq, PartialOrd)]
#[repr(C)]
pub struct WaylandTheme {
    /// Wayland titlebar background color when the window is active.
    pub title_bar_active_background_color: ColorU,
    /// Wayland titlebar separator color when the window is active.
    pub title_bar_active_separator_color: ColorU,
    /// Wayland titlebar text color when the window is active.
    pub title_bar_active_text_color: ColorU,
    /// Wayland titlebar background color when the window is inactive.
    pub title_bar_inactive_background_color: ColorU,
    /// Wayland titlebar separator color when the window is inactive.
    pub title_bar_inactive_separator_color: ColorU,
    /// Wayland titlebar text color when the window is inactive.
    pub title_bar_inactive_text_color: ColorU,
    /// Foreground color of the maximize titlebar button when idle in an inactive window.
    pub maximize_idle_foreground_inactive_color: ColorU,
    /// Foreground color of the minimize titlebar button when idle in an inactive window.
    pub minimize_idle_foreground_inactive_color: ColorU,
    /// Foreground color of the close titlebar button when idle in an inactive window.
    pub close_idle_foreground_inactive_color: ColorU,
    /// Foreground color of the maximize titlebar button when hovered in an inactive window.
    pub maximize_hovered_foreground_inactive_color: ColorU,
    /// Foreground color of the minimize titlebar button when hovered in an inactive window.
    pub minimize_hovered_foreground_inactive_color: ColorU,
    /// Foreground color of the close titlebar button when hovered in an inactive window.
    pub close_hovered_foreground_inactive_color: ColorU,
    /// Foreground color of the maximize titlebar button when disabled in an inactive window.
    pub maximize_disabled_foreground_inactive_color: ColorU,
    /// Foreground color of the minimize titlebar button when disabled in an inactive window.
    pub minimize_disabled_foreground_inactive_color: ColorU,
    /// Foreground color of the close titlebar button when disabled in an inactive window.
    pub close_disabled_foreground_inactive_color: ColorU,
    /// Background color of the maximize titlebar button when idle in an inactive window.
    pub maximize_idle_background_inactive_color: ColorU,
    /// Background color of the minimize titlebar button when idle in an inactive window.
    pub minimize_idle_background_inactive_color: ColorU,
    /// Background color of the close titlebar button when idle in an inactive window.
    pub close_idle_background_inactive_color: ColorU,
    /// Background color of the maximize titlebar button when hovered in an inactive window.
    pub maximize_hovered_background_inactive_color: ColorU,
    /// Background color of the minimize titlebar button when hovered in an inactive window.
    pub minimize_hovered_background_inactive_color: ColorU,
    /// Background color of the close titlebar button when hovered in an inactive window.
    pub close_hovered_background_inactive_color: ColorU,
    /// Background color of the maximize titlebar button when disabled in an inactive window.
    pub maximize_disabled_background_inactive_color: ColorU,
    /// Background color of the minimize titlebar button when disabled in an inactive window.
    pub minimize_disabled_background_inactive_color: ColorU,
    /// Background color of the close titlebar button when disabled in an inactive window.
    pub close_disabled_background_inactive_color: ColorU,
    /// Foreground color of the maximize titlebar button when idle in an active window.
    pub maximize_idle_foreground_active_color: ColorU,
    /// Foreground color of the minimize titlebar button when idle in an active window.
    pub minimize_idle_foreground_active_color: ColorU,
    /// Foreground color of the close titlebar button when idle in an active window.
    pub close_idle_foreground_active_color: ColorU,
    /// Foreground color of the maximize titlebar button when hovered in an active window.
    pub maximize_hovered_foreground_active_color: ColorU,
    /// Foreground color of the minimize titlebar button when hovered in an active window.
    pub minimize_hovered_foreground_active_color: ColorU,
    /// Foreground color of the close titlebar button when hovered in an active window.
    pub close_hovered_foreground_active_color: ColorU,
    /// Foreground color of the maximize titlebar button when disabled in an active window.
    pub maximize_disabled_foreground_active_color: ColorU,
    /// Foreground color of the minimize titlebar button when disabled in an active window.
    pub minimize_disabled_foreground_active_color: ColorU,
    /// Foreground color of the close titlebar button when disabled in an active window.
    pub close_disabled_foreground_active_color: ColorU,
    /// Background color of the maximize titlebar button when idle in an active window.
    pub maximize_idle_background_active_color: ColorU,
    /// Background color of the minimize titlebar button when idle in an active window.
    pub minimize_idle_background_active_color: ColorU,
    /// Background color of the close titlebar button when idle in an active window.
    pub close_idle_background_active_color: ColorU,
    /// Background color of the maximize titlebar button when hovered in an active window.
    pub maximize_hovered_background_active_color: ColorU,
    /// Background color of the minimize titlebar button when hovered in an active window.
    pub minimize_hovered_background_active_color: ColorU,
    /// Background color of the close titlebar button when hovered in an active window.
    pub close_hovered_background_active_color: ColorU,
    /// Background color of the maximize titlebar button when disabled in an active window.
    pub maximize_disabled_background_active_color: ColorU,
    /// Background color of the minimize titlebar button when disabled in an active window.
    pub minimize_disabled_background_active_color: ColorU,
    /// Background color of the close titlebar button when disabled in an active window.
    pub close_disabled_background_active_color: ColorU,
    /// Font family name used to render the window titlebar text on Wayland.
    pub title_bar_font: AzString,
    /// Font size in points/pixels used for the Wayland titlebar title.
    pub title_bar_font_size: f32,
}

/// Global CSS viewport width/height breakpoints for `@media`-style conditions.
///
/// Crossing any threshold on either axis re-invokes `layout()` during resize; staying
/// between thresholds reflows the existing DOM.
pub static CSS_BREAKPOINTS: &[f32] = &[320.0, 480.0, 640.0, 768.0, 1024.0, 1280.0, 1440.0, 1920.0];

/// Logical and physical dimensions plus min/max sizing constraints for a window.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd)]
#[repr(C)]
pub struct WindowSize {
    /// Width and height of the window, in logical
    /// units (may not correspond to the physical on-screen size)
    pub dimensions: LogicalSize,
    /// Actual DPI value (default: 96)
    pub dpi: u32,
    /// Minimum dimensions of the window
    pub min_dimensions: OptionLogicalSize,
    /// Maximum dimensions of the window
    pub max_dimensions: OptionLogicalSize,
}

impl WindowSize {
    #[allow(clippy::cast_possible_truncation)] // bounded DPI/dimension/number conversion
    #[must_use]
    pub fn get_layout_size(&self) -> LayoutSize {
        LayoutSize::new(
            libm::roundf(self.dimensions.width) as isize,
            libm::roundf(self.dimensions.height) as isize,
        )
    }

    /// Get the actual logical size
    #[must_use]
    pub const fn get_logical_size(&self) -> LogicalSize {
        self.dimensions
    }

    #[allow(clippy::cast_precision_loss)] // a DPI is far below 2^24
    #[must_use]
    pub fn get_physical_size(&self) -> PhysicalSize<u32> {
        // Use unrounded `dpi / 96.0` rather than `get_hidpi_factor()` (`FloatValue` truncates
        // to 3 decimal places, which would round 1575 * (128/96) down to 2099 px).
        let dpi = if self.dpi == 0 { 96 } else { self.dpi };
        self.dimensions.to_physical(dpi as f32 / 96.0)
    }

    #[allow(clippy::cast_precision_loss)] // bounded DPI/dimension/number conversion
    #[must_use]
    pub fn get_hidpi_factor(&self) -> DpiScaleFactor {
        // Guard against `dpi == 0` (uninitialized / misreporting platform),
        // which would yield a 0.0 scale factor and later divide-by-zero when
        // converting physical <-> logical sizes (`to_logical` divides by this).
        // Fall back to the standard 96 DPI (scale 1.0).
        let dpi = if self.dpi == 0 { 96 } else { self.dpi };
        DpiScaleFactor {
            inner: FloatValue::new(dpi as f32 / 96.0),
        }
    }
}

impl Default for WindowSize {
    fn default() -> Self {
        Self {
            dimensions: LogicalSize::new(640.0, 480.0),
            dpi: 96,
            min_dimensions: None.into(),
            max_dimensions: None.into(),
        }
    }
}

/// Rendering backend selection strategy (hardware GPU, software CPU, or both).
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Ord, Eq, Hash)]
pub enum RendererType {
    /// Force hardware rendering
    Hardware,
    /// Force software rendering
    Software,
}

impl_option!(
    RendererType,
    OptionRendererType,
    [Debug, Copy, Clone, PartialEq, PartialOrd, Ord, Eq, Hash]
);

#[derive(Debug, Clone, PartialEq, PartialOrd, Ord, Eq, Hash)]
pub enum UpdateFocusWarning {
    FocusInvalidDomId(DomId),
    FocusInvalidNodeId(NodeHierarchyItemId),
    CouldNotFindFocusNode(CssPath),
}

impl ::core::fmt::Display for UpdateFocusWarning {
    fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
        use self::UpdateFocusWarning::{
            CouldNotFindFocusNode, FocusInvalidDomId, FocusInvalidNodeId,
        };
        match self {
            FocusInvalidDomId(dom_id) => write!(f, "Focusing on DOM with invalid ID: {dom_id:?}"),
            FocusInvalidNodeId(node_id) => {
                write!(f, "Focusing on node with invalid ID: {node_id}")
            }
            CouldNotFindFocusNode(css_path) => {
                write!(f, "Could not find focus node for path: {css_path}")
            }
        }
    }
}

/// Utility function for easier creation of a keymap - i.e. `[vec![Ctrl, S], my_function]`
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
pub enum AcceleratorKey {
    Ctrl,
    Alt,
    Shift,
    Key(VirtualKeyCode),
}

impl AcceleratorKey {
    /// Checks if the current keyboard state contains the given char or modifier,
    /// i.e. if the keyboard state currently has the shift key pressed and the
    /// accelerator key is `Shift`, evaluates to true, otherwise to false.
    #[must_use]
    pub fn matches(&self, keyboard_state: &KeyboardState) -> bool {
        use self::AcceleratorKey::{Alt, Ctrl, Key, Shift};
        match self {
            Ctrl => keyboard_state.ctrl_down(),
            Alt => keyboard_state.alt_down(),
            Shift => keyboard_state.shift_down(),
            Key(k) => keyboard_state.is_key_down(*k),
        }
    }
}

/// Symbolic name for a keyboard key, does not take the keyboard locale into account
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum VirtualKeyCode {
    /// Top-row digit `1` virtual key.
    Key1,
    /// Top-row digit `2` virtual key.
    Key2,
    /// Top-row digit `3` virtual key.
    Key3,
    /// Top-row digit `4` virtual key.
    Key4,
    /// Top-row digit `5` virtual key.
    Key5,
    /// Top-row digit `6` virtual key.
    Key6,
    /// Top-row digit `7` virtual key.
    Key7,
    /// Top-row digit `8` virtual key.
    Key8,
    /// Top-row digit `9` virtual key.
    Key9,
    /// Top-row digit `0` virtual key.
    Key0,
    /// Letter `A` virtual key.
    A,
    /// Letter `B` virtual key.
    B,
    /// Letter `C` virtual key.
    C,
    /// Letter `D` virtual key.
    D,
    /// Letter `E` virtual key.
    E,
    /// Letter `F` virtual key.
    F,
    /// Letter `G` virtual key.
    G,
    /// Letter `H` virtual key.
    H,
    /// Letter `I` virtual key.
    I,
    /// Letter `J` virtual key.
    J,
    /// Letter `K` virtual key.
    K,
    /// Letter `L` virtual key.
    L,
    /// Letter `M` virtual key.
    M,
    /// Letter `N` virtual key.
    N,
    /// Letter `O` virtual key.
    O,
    /// Letter `P` virtual key.
    P,
    /// Letter `Q` virtual key.
    Q,
    /// Letter `R` virtual key.
    R,
    /// Letter `S` virtual key.
    S,
    /// Letter `T` virtual key.
    T,
    /// Letter `U` virtual key.
    U,
    /// Letter `V` virtual key.
    V,
    /// Letter `W` virtual key.
    W,
    /// Letter `X` virtual key.
    X,
    /// Letter `Y` virtual key.
    Y,
    /// Letter `Z` virtual key.
    Z,
    /// Escape (`Esc`) key.
    Escape,
    /// Function key `F1`.
    F1,
    /// Function key `F2`.
    F2,
    /// Function key `F3`.
    F3,
    /// Function key `F4`.
    F4,
    /// Function key `F5`.
    F5,
    /// Function key `F6`.
    F6,
    /// Function key `F7`.
    F7,
    /// Function key `F8`.
    F8,
    /// Function key `F9`.
    F9,
    /// Function key `F10`.
    F10,
    /// Function key `F11`.
    F11,
    /// Function key `F12`.
    F12,
    /// Function key `F13`.
    F13,
    /// Function key `F14`.
    F14,
    /// Function key `F15`.
    F15,
    /// Function key `F16`.
    F16,
    /// Function key `F17`.
    F17,
    /// Function key `F18`.
    F18,
    /// Function key `F19`.
    F19,
    /// Function key `F20`.
    F20,
    /// Function key `F21`.
    F21,
    /// Function key `F22`.
    F22,
    /// Function key `F23`.
    F23,
    /// Function key `F24`.
    F24,
    /// Print Screen / Snapshot key.
    Snapshot,
    /// Scroll Lock key.
    Scroll,
    /// Pause / Break key.
    Pause,
    /// Insert key.
    Insert,
    /// Home key.
    Home,
    /// Forward Delete key.
    Delete,
    /// End key.
    End,
    /// Page Down key.
    PageDown,
    /// Page Up key.
    PageUp,
    /// Left arrow key.
    Left,
    /// Up arrow key.
    Up,
    /// Right arrow key.
    Right,
    /// Down arrow key.
    Down,
    /// Backspace key.
    Back,
    /// Return / Enter key.
    Return,
    /// Spacebar key.
    Space,
    /// Multi-key Compose key.
    Compose,
    /// Circumflex / Caret (`^`) key.
    Caret,
    /// Numeric keypad Num Lock toggle key.
    Numlock,
    /// Numeric keypad digit `0` key.
    Numpad0,
    /// Numeric keypad digit `1` key.
    Numpad1,
    /// Numeric keypad digit `2` key.
    Numpad2,
    /// Numeric keypad digit `3` key.
    Numpad3,
    /// Numeric keypad digit `4` key.
    Numpad4,
    /// Numeric keypad digit `5` key.
    Numpad5,
    /// Numeric keypad digit `6` key.
    Numpad6,
    /// Numeric keypad digit `7` key.
    Numpad7,
    /// Numeric keypad digit `8` key.
    Numpad8,
    /// Numeric keypad digit `9` key.
    Numpad9,
    /// Numeric keypad addition (`+`) key.
    NumpadAdd,
    /// Numeric keypad division (`/`) key.
    NumpadDivide,
    /// Numeric keypad decimal (`.`) key.
    NumpadDecimal,
    /// Numeric keypad comma (`,`) key.
    NumpadComma,
    /// Numeric keypad Enter key.
    NumpadEnter,
    /// Numeric keypad equals (`=`) key.
    NumpadEquals,
    /// Numeric keypad multiplication (`*`) key.
    NumpadMultiply,
    /// Numeric keypad subtraction (`-`) key.
    NumpadSubtract,
    /// Brazilian ABNT2 C1 (`/?`) key.
    AbntC1,
    /// Brazilian ABNT2 C2 keypad dot key.
    AbntC2,
    /// Apostrophe (`'`) key.
    Apostrophe,
    /// Application / Context Menu key.
    Apps,
    /// Asterisk (`*`) key.
    Asterisk,
    /// Commercial at (`@`) key.
    At,
    /// Japanese AX key.
    Ax,
    /// Backslash (`\`) key.
    Backslash,
    /// Multimedia Calculator launch key.
    Calculator,
    /// Caps Lock key.
    Capital,
    /// Colon (`:`) key.
    Colon,
    /// Comma (`,`) key.
    Comma,
    /// Japanese Convert IME key.
    Convert,
    /// Equals (`=`) key.
    Equals,
    /// Grave accent / Backtick (`` ` ``) key.
    Grave,
    /// Japanese Kana IME key.
    Kana,
    /// Japanese Kanji IME key.
    Kanji,
    /// Left Alt modifier key.
    LAlt,
    /// Left square bracket (`[`) key.
    LBracket,
    /// Left Control modifier key.
    LControl,
    /// Left Shift modifier key.
    LShift,
    /// Left Windows / Super / Command modifier key.
    LWin,
    /// Multimedia Mail launch key.
    Mail,
    /// Multimedia Media Select key.
    MediaSelect,
    /// Multimedia Stop key.
    MediaStop,
    /// Minus / Hyphen (`-`) key.
    Minus,
    /// Audio volume Mute key.
    Mute,
    /// Multimedia My Computer launch key.
    MyComputer,
    /// Browser/application Forward navigation key.
    NavigateForward,
    /// Browser/application Back navigation key.
    NavigateBackward,
    /// Multimedia Next Track key.
    NextTrack,
    /// Japanese Non-Convert IME key.
    NoConvert,
    /// ISO 102nd key (`<>` / backslash beside Left Shift).
    OEM102,
    /// Period (`.`) key.
    Period,
    /// Multimedia Play/Pause toggle key.
    PlayPause,
    /// Plus (`+`) key.
    Plus,
    /// System Power key.
    Power,
    /// Multimedia Previous Track key.
    PrevTrack,
    /// Right Alt (or AltGr) modifier key.
    RAlt,
    /// Right square bracket (`]`) key.
    RBracket,
    /// Right Control modifier key.
    RControl,
    /// Right Shift modifier key.
    RShift,
    /// Right Windows / Super / Command modifier key.
    RWin,
    /// Semicolon (`;`) key.
    Semicolon,
    /// Forward slash (`/`) key.
    Slash,
    /// System Sleep key.
    Sleep,
    /// Stop key.
    Stop,
    /// SysRq / Print Screen key.
    Sysrq,
    /// Tab key.
    Tab,
    /// Japanese Underscore (`_`) key.
    Underline,
    /// Unlabeled vendor-specific key.
    Unlabeled,
    /// Audio Volume Down key.
    VolumeDown,
    /// Audio Volume Up key.
    VolumeUp,
    /// System Wake key.
    Wake,
    /// Web browser Back key.
    WebBack,
    /// Web browser Favorites / Bookmarks key.
    WebFavorites,
    /// Web browser Forward key.
    WebForward,
    /// Web browser Home key.
    WebHome,
    /// Web browser Refresh / Reload key.
    WebRefresh,
    /// Web browser Search key.
    WebSearch,
    /// Web browser Stop loading key.
    WebStop,
    /// Japanese Yen (`JPY`) key.
    Yen,
    /// Dedicated Copy key.
    Copy,
    /// Dedicated Paste key.
    Paste,
    /// Dedicated Cut key.
    Cut,
}

impl VirtualKeyCode {
    /// Reconstructs a `VirtualKeyCode` from its `as u32` discriminant.
    ///
    /// This enum is a fieldless `#[repr(C)]` enum with no explicit discriminants,
    /// so the discriminants are assigned sequentially in declaration order and
    /// `VariantN as u32` round-trips through this table. Used to recover the key
    /// of a keyboard *event* from its `key_code` (which is stored as
    /// `VirtualKeyCode as u32`) instead of reading live keyboard state.
    #[must_use]
    #[allow(clippy::too_many_lines)] // exhaustive keycode match table
    pub const fn from_u32(v: u32) -> Option<Self> {
        match v {
            0 => Some(Self::Key1),
            1 => Some(Self::Key2),
            2 => Some(Self::Key3),
            3 => Some(Self::Key4),
            4 => Some(Self::Key5),
            5 => Some(Self::Key6),
            6 => Some(Self::Key7),
            7 => Some(Self::Key8),
            8 => Some(Self::Key9),
            9 => Some(Self::Key0),
            10 => Some(Self::A),
            11 => Some(Self::B),
            12 => Some(Self::C),
            13 => Some(Self::D),
            14 => Some(Self::E),
            15 => Some(Self::F),
            16 => Some(Self::G),
            17 => Some(Self::H),
            18 => Some(Self::I),
            19 => Some(Self::J),
            20 => Some(Self::K),
            21 => Some(Self::L),
            22 => Some(Self::M),
            23 => Some(Self::N),
            24 => Some(Self::O),
            25 => Some(Self::P),
            26 => Some(Self::Q),
            27 => Some(Self::R),
            28 => Some(Self::S),
            29 => Some(Self::T),
            30 => Some(Self::U),
            31 => Some(Self::V),
            32 => Some(Self::W),
            33 => Some(Self::X),
            34 => Some(Self::Y),
            35 => Some(Self::Z),
            36 => Some(Self::Escape),
            37 => Some(Self::F1),
            38 => Some(Self::F2),
            39 => Some(Self::F3),
            40 => Some(Self::F4),
            41 => Some(Self::F5),
            42 => Some(Self::F6),
            43 => Some(Self::F7),
            44 => Some(Self::F8),
            45 => Some(Self::F9),
            46 => Some(Self::F10),
            47 => Some(Self::F11),
            48 => Some(Self::F12),
            49 => Some(Self::F13),
            50 => Some(Self::F14),
            51 => Some(Self::F15),
            52 => Some(Self::F16),
            53 => Some(Self::F17),
            54 => Some(Self::F18),
            55 => Some(Self::F19),
            56 => Some(Self::F20),
            57 => Some(Self::F21),
            58 => Some(Self::F22),
            59 => Some(Self::F23),
            60 => Some(Self::F24),
            61 => Some(Self::Snapshot),
            62 => Some(Self::Scroll),
            63 => Some(Self::Pause),
            64 => Some(Self::Insert),
            65 => Some(Self::Home),
            66 => Some(Self::Delete),
            67 => Some(Self::End),
            68 => Some(Self::PageDown),
            69 => Some(Self::PageUp),
            70 => Some(Self::Left),
            71 => Some(Self::Up),
            72 => Some(Self::Right),
            73 => Some(Self::Down),
            74 => Some(Self::Back),
            75 => Some(Self::Return),
            76 => Some(Self::Space),
            77 => Some(Self::Compose),
            78 => Some(Self::Caret),
            79 => Some(Self::Numlock),
            80 => Some(Self::Numpad0),
            81 => Some(Self::Numpad1),
            82 => Some(Self::Numpad2),
            83 => Some(Self::Numpad3),
            84 => Some(Self::Numpad4),
            85 => Some(Self::Numpad5),
            86 => Some(Self::Numpad6),
            87 => Some(Self::Numpad7),
            88 => Some(Self::Numpad8),
            89 => Some(Self::Numpad9),
            90 => Some(Self::NumpadAdd),
            91 => Some(Self::NumpadDivide),
            92 => Some(Self::NumpadDecimal),
            93 => Some(Self::NumpadComma),
            94 => Some(Self::NumpadEnter),
            95 => Some(Self::NumpadEquals),
            96 => Some(Self::NumpadMultiply),
            97 => Some(Self::NumpadSubtract),
            98 => Some(Self::AbntC1),
            99 => Some(Self::AbntC2),
            100 => Some(Self::Apostrophe),
            101 => Some(Self::Apps),
            102 => Some(Self::Asterisk),
            103 => Some(Self::At),
            104 => Some(Self::Ax),
            105 => Some(Self::Backslash),
            106 => Some(Self::Calculator),
            107 => Some(Self::Capital),
            108 => Some(Self::Colon),
            109 => Some(Self::Comma),
            110 => Some(Self::Convert),
            111 => Some(Self::Equals),
            112 => Some(Self::Grave),
            113 => Some(Self::Kana),
            114 => Some(Self::Kanji),
            115 => Some(Self::LAlt),
            116 => Some(Self::LBracket),
            117 => Some(Self::LControl),
            118 => Some(Self::LShift),
            119 => Some(Self::LWin),
            120 => Some(Self::Mail),
            121 => Some(Self::MediaSelect),
            122 => Some(Self::MediaStop),
            123 => Some(Self::Minus),
            124 => Some(Self::Mute),
            125 => Some(Self::MyComputer),
            126 => Some(Self::NavigateForward),
            127 => Some(Self::NavigateBackward),
            128 => Some(Self::NextTrack),
            129 => Some(Self::NoConvert),
            130 => Some(Self::OEM102),
            131 => Some(Self::Period),
            132 => Some(Self::PlayPause),
            133 => Some(Self::Plus),
            134 => Some(Self::Power),
            135 => Some(Self::PrevTrack),
            136 => Some(Self::RAlt),
            137 => Some(Self::RBracket),
            138 => Some(Self::RControl),
            139 => Some(Self::RShift),
            140 => Some(Self::RWin),
            141 => Some(Self::Semicolon),
            142 => Some(Self::Slash),
            143 => Some(Self::Sleep),
            144 => Some(Self::Stop),
            145 => Some(Self::Sysrq),
            146 => Some(Self::Tab),
            147 => Some(Self::Underline),
            148 => Some(Self::Unlabeled),
            149 => Some(Self::VolumeDown),
            150 => Some(Self::VolumeUp),
            151 => Some(Self::Wake),
            152 => Some(Self::WebBack),
            153 => Some(Self::WebFavorites),
            154 => Some(Self::WebForward),
            155 => Some(Self::WebHome),
            156 => Some(Self::WebRefresh),
            157 => Some(Self::WebSearch),
            158 => Some(Self::WebStop),
            159 => Some(Self::Yen),
            160 => Some(Self::Copy),
            161 => Some(Self::Paste),
            162 => Some(Self::Cut),
            _ => None,
        }
    }

    #[must_use]
    pub const fn get_lowercase(&self) -> Option<char> {
        use self::VirtualKeyCode::{
            Asterisk, At, Caret, Key0, Key1, Key2, Key3, Key4, Key5, Key6, Key7, Key8, Key9, Minus,
            Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8,
            Numpad9, Period, Semicolon, Slash, A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q,
            R, S, T, U, V, W, X, Y, Z,
        };
        match self {
            A => Some('a'),
            B => Some('b'),
            C => Some('c'),
            D => Some('d'),
            E => Some('e'),
            F => Some('f'),
            G => Some('g'),
            H => Some('h'),
            I => Some('i'),
            J => Some('j'),
            K => Some('k'),
            L => Some('l'),
            M => Some('m'),
            N => Some('n'),
            O => Some('o'),
            P => Some('p'),
            Q => Some('q'),
            R => Some('r'),
            S => Some('s'),
            T => Some('t'),
            U => Some('u'),
            V => Some('v'),
            W => Some('w'),
            X => Some('x'),
            Y => Some('y'),
            Z => Some('z'),
            Key0 | Numpad0 => Some('0'),
            Key1 | Numpad1 => Some('1'),
            Key2 | Numpad2 => Some('2'),
            Key3 | Numpad3 => Some('3'),
            Key4 | Numpad4 => Some('4'),
            Key5 | Numpad5 => Some('5'),
            Key6 | Numpad6 => Some('6'),
            Key7 | Numpad7 => Some('7'),
            Key8 | Numpad8 => Some('8'),
            Key9 | Numpad9 => Some('9'),
            Minus => Some('-'),
            Asterisk => Some('*'),
            At => Some('@'),
            Period => Some('.'),
            Semicolon => Some(';'),
            Slash => Some('/'),
            Caret => Some('^'),
            _ => None,
        }
    }
}

/// 16x16x4 bytes icon
#[derive(Debug, Clone)]
#[repr(C)]
pub struct SmallWindowIconBytes {
    /// Cache key identifying this 16x16 or 32x32 small window icon.
    pub key: IconKey,
    /// Raw RGBA8 pixel bytes for the small titlebar icon.
    pub rgba_bytes: U8Vec,
}

/// 32x32x4 bytes icon
#[derive(Debug, Clone)]
#[repr(C)]
pub struct LargeWindowIconBytes {
    /// Cache key identifying this large window icon.
    pub key: IconKey,
    /// Raw RGBA8 pixel bytes for the large window / alt-tab switcher icon.
    pub rgba_bytes: U8Vec,
}

/// Window icon bitmap wrapper holding small (titlebar) or large (switcher) RGBA icon data.
// Window icon that usually appears in the top-left corner of the window
#[derive(Debug, Clone)]
#[repr(C, u8)]
pub enum WindowIcon {
    /// Small window titlebar icon (typically 16x16 or 32x32 RGBA).
    Small(SmallWindowIconBytes),
    /// 32x32x4 bytes icon
    Large(LargeWindowIconBytes),
}

impl_option!(
    WindowIcon,
    OptionWindowIcon,
    copy = false,
    [Debug, Clone, PartialOrd, PartialEq, Eq, Hash, Ord]
);

impl WindowIcon {
    #[must_use]
    pub const fn get_key(&self) -> IconKey {
        match &self {
            Self::Small(SmallWindowIconBytes { key, .. })
            | Self::Large(LargeWindowIconBytes { key, .. }) => *key,
        }
    }
}
// -- Only compare the IconKey (for WindowIcon and TaskBarIcon)

impl PartialEq for WindowIcon {
    fn eq(&self, rhs: &Self) -> bool {
        self.get_key() == rhs.get_key()
    }
}

impl PartialOrd for WindowIcon {
    fn partial_cmp(&self, rhs: &Self) -> Option<Ordering> {
        Some((self.get_key()).cmp(&rhs.get_key()))
    }
}

impl Eq for WindowIcon {}

impl Ord for WindowIcon {
    fn cmp(&self, rhs: &Self) -> Ordering {
        (self.get_key()).cmp(&rhs.get_key())
    }
}

impl Hash for WindowIcon {
    fn hash<H>(&self, state: &mut H)
    where
        H: Hasher,
    {
        self.get_key().hash(state);
    }
}

/// 256x256x4 bytes window icon
#[derive(Debug, Clone)]
#[repr(C)]
pub struct TaskBarIcon {
    /// Cache key identifying this taskbar icon bitmap.
    pub key: IconKey,
    /// Raw RGBA8 pixel bytes (`width * height * 4`) for the Windows taskbar `ICON_BIG` icon.
    pub rgba_bytes: U8Vec,
}

impl_option!(
    TaskBarIcon,
    OptionTaskBarIcon,
    copy = false,
    [Debug, Clone, PartialOrd, PartialEq, Eq, Hash, Ord]
);

impl PartialEq for TaskBarIcon {
    fn eq(&self, rhs: &Self) -> bool {
        self.key == rhs.key
    }
}

impl PartialOrd for TaskBarIcon {
    fn partial_cmp(&self, rhs: &Self) -> Option<Ordering> {
        Some((self.key).cmp(&rhs.key))
    }
}

impl Eq for TaskBarIcon {}

impl Ord for TaskBarIcon {
    fn cmp(&self, rhs: &Self) -> Ordering {
        (self.key).cmp(&rhs.key)
    }
}

impl Hash for TaskBarIcon {
    fn hash<H>(&self, state: &mut H)
    where
        H: Hasher,
    {
        self.key.hash(state);
    }
}

/// Built-in system dialog types invoked via `CallbackInfo::invoke_system_dialog`.
///
/// Always rendered by Azul in a separate CPU-rendered window so diagnostics and consent dialogs remain usable even if GPU rendering fails.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum SysDialogType {
    /// "Report a problem" dialog collecting a user message plus optional screenshot and system info, sent to `AppConfig.report_problem` or saved to disk if unset.
    ReportProblem,
    /// "Check for updates" dialog that checks for releases in the background, displays the Markdown changelog, and applies self-updates when permitted and confirmed (or advises package-manager updates otherwise).
    UpdateVersion,
    /// "Data collection" consent dialog listing recordable instruments, signal toggles (crashes, logs, metrics, crash app state), and a machine-wide preference option across Azul apps.
    TelemetryConsent,
    /// "Graphics check" dialog showing the GPU probe result (vendor, renderer, verdict) and platform driver guidance when hardware acceleration is unusable.
    GpuCheck,
}

#[cfg(test)]
#[path = "window_test.rs"]
mod window_test;
