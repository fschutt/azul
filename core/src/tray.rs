//! System tray / status icon  -  platform-agnostic model.
//!
//! The actual OS plumbing lives in `azul-dll` (`desktop/tray/`). This module
//! only defines the data the three backends agree on.
//!
//! # Why the API has this shape
//!
//! The three platforms share almost nothing below the "icon + retained menu
//! tree" level, and two of their constraints leak into any honest API:
//!
//! 1. **On Linux the menu is not a popup  -  it is a remote model.** SNI's `Menu` property points
//!    at a `com.canonical.dbusmenu` object, and the *panel* draws the menu, calling back into us
//!    with `GetLayout` / `AboutToShow`. So the menu must be a RETAINED tree with stable ids and a
//!    revision counter. An API shaped as `show_context_menu_at(x, y)` cannot be implemented on
//!    Linux and would have to be redone  -  hence [`TrayIconData::menu`] is state, not a call.
//!
//! 2. **`ContextMenu` is a REQUEST, not a command.** On Linux the panel may open the menu itself
//!    and never tell us; on Windows and macOS we open it. Callers must not assume their handler is
//!    the only thing that runs.
//!
//! Two more platform truths that the API deliberately does NOT hide:
//!
//! * **A tray may genuinely not exist.** On a vanilla GNOME there is no
//!   `org.kde.StatusNotifierWatcher` at all: registration fails silently and no icon ever appears.
//!   [`TrayIconData`] is therefore accepted on a best-effort basis and the app must have a story
//!   for "no tray"  -  see `App::tray_available()` in azul-dll.
//! * **Click semantics differ.** The SNI spec does not say which gesture activates an item; some
//!   desktops use single left click, some double. Never document a precise gesture for
//!   [`TrayEventType::Activate`].

use alloc::{string::String, vec::Vec};

use azul_css::{corety::U8Vec, AzString, OptionString};

use crate::{
    callbacks::CoreCallback,
    menu::{CoreMenuCallback, Menu, OptionCoreMenuCallback, OptionMenu},
    refany::RefAny,
    window::IconKey,
};

/// Straight (non-premultiplied) RGBA8 tray icon bitmap (`width * height * 4` bytes, top row first) at a specific pixel size.
///
/// Unlike fixed-size `WindowIcon` (16x16 / 32x32), tray icons use arbitrary sizes across backends:
/// - **Windows**: `GetSystemMetricsForDpi(SM_CXSMICON)` (16, 20, 24, or 32 px), converted to BGRA `HBITMAP` + mask.
/// - **macOS**: 18x18 pt template image (36x36 px at 2x scale), converted to `NSBitmapImageRep`.
/// - **Linux (SNI)**: Published as an array of sizes, byte-swapped to big-endian ARGB32 for `IconPixmap`.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct TrayIconImage {
    /// Cache key - lets a backend skip re-uploading an unchanged icon.
    pub key: IconKey,
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Tightly packed premultiplied or straight 8-bit RGBA pixel data (`width * height * 4` bytes).
    pub rgba: U8Vec,
}

impl PartialEq for TrayIconImage {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
impl Eq for TrayIconImage {}

impl TrayIconImage {
    /// Creates a tray icon image from RGBA8 pixel data (`width * height * 4` bytes), returning `None` if the buffer length does not match.
    ///
    /// # Arguments
    ///
    /// * `width` - Width in physical pixels (for example `800`).
    /// * `height` - Height in physical pixels (for example `600`).
    /// * `rgba` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    ///
    /// # Returns
    ///
    /// `OptionTrayIconImage::Some(TrayIconImage)` when available, or `OptionTrayIconImage::None` if absent.
    #[must_use]
    #[allow(
        clippy::new_ret_no_self,
        reason = "C-ABI: must return OptionTrayIconImage"
    )]
    pub fn new(width: u32, height: u32, rgba: U8Vec) -> OptionTrayIconImage {
        if width == 0 || height == 0 {
            return OptionTrayIconImage::None;
        }
        let Some(expected) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return OptionTrayIconImage::None;
        };
        if rgba.as_ref().len() != expected {
            return OptionTrayIconImage::None;
        }
        OptionTrayIconImage::Some(Self {
            key: IconKey::new(),
            width,
            height,
            rgba,
        })
    }

    /// Converts image pixels to big-endian ARGB32 byte order for `StatusNotifierItem` icon payloads.
    ///
    /// # Returns
    ///
    /// Resulting `U8Vec` value from `TrayIconImage::to_argb32_be`.
    #[must_use]
    pub fn to_argb32_be(&self) -> U8Vec {
        let src = self.rgba.as_ref();
        let mut out = Vec::with_capacity(src.len());
        for px in src.chunks_exact(4) {
            // RGBA -> ARGB, big-endian == [A, R, G, B] in memory order.
            out.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
        }
        U8Vec::from_vec(out)
    }
}

impl_option!(
    TrayIconImage,
    OptionTrayIconImage,
    copy = false,
    [Debug, Clone, PartialEq, Eq]
);

impl_vec!(
    TrayIconImage,
    TrayIconImageVec,
    TrayIconImageVecDestructor,
    TrayIconImageVecDestructorType,
    TrayIconImageVecSlice,
    OptionTrayIconImage
);
impl_vec_debug!(TrayIconImage, TrayIconImageVec);
impl_vec_clone!(TrayIconImage, TrayIconImageVec, TrayIconImageVecDestructor);
impl_vec_partialeq!(TrayIconImage, TrayIconImageVec);

/// Where a tray icon's pixels come from.
#[derive(Debug, Clone, PartialEq)]
#[repr(C, u8)]
#[derive(Default)]
pub enum TrayIconSource {
    /// No icon. Most desktops render this as an invisible item, so it is
    /// almost never what you want.
    #[default]
    None,
    /// Explicit RGBA bitmaps at one or more sizes for platform selection (see `TrayIconData::best_icon`).
    ///
    /// Intended for runtime-generated icons not present in the frozen icon registry after `App::run` consumes the provider handle.
    Rgba(TrayIconImageVec),
    /// Icon spec string matching `<icon>` DOM nodes: a bare name (`"settings"`), pack-qualified name (`"mypack:logo"`), or comma-separated fallbacks (`"mypack:logo, settings"`).
    ///
    /// Preferred over `Rgba` because it resolves through the shared icon registry (`Material Icons`, ZIP packs, or custom resolvers) into a `StyledDom` and renders on demand at any taskbar DPI or display scale (16/20/24/32 px on Windows, 18 pt / 36 px at 2x on macOS, or multi-size SNI arrays on Linux).
    Named(AzString),
}

/// Hint about what the tray item represents. Maps to SNI's `Category`; Windows
/// and macOS have no equivalent and ignore it.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
#[derive(Default)]
pub enum TrayCategory {
    /// General application status item (`ApplicationStatus`).
    #[default]
    ApplicationStatus,
    /// Messaging, VoIP, or communication status item (`Communications`).
    Communications,
    /// Background system daemon or service status item (`SystemServices`).
    SystemServices,
    /// Hardware device status item (`Hardware`).
    Hardware,
}

impl TrayCategory {
    /// The exact string the SNI `Category` property expects.
    #[must_use]
    pub const fn sni_name(self) -> &'static str {
        match self {
            Self::ApplicationStatus => "ApplicationStatus",
            Self::Communications => "Communications",
            Self::SystemServices => "SystemServices",
            Self::Hardware => "Hardware",
        }
    }
}

/// Tray icon attention state corresponding to SNI `Status`.
///
/// On Windows and macOS only `Passive` differs (hiding the icon); `Active` and `NeedsAttention` both show the icon normally.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
#[derive(Default)]
pub enum TrayStatus {
    /// The host may hide the tray item.
    Passive,
    /// Icon is visible in normal active state.
    #[default]
    Active,
    /// Draws attention; SNI hosts swap in `AttentionIcon`.
    NeedsAttention,
}

impl TrayStatus {
    #[must_use]
    pub const fn sni_name(self) -> &'static str {
        match self {
            Self::Passive => "Passive",
            Self::Active => "Active",
            Self::NeedsAttention => "NeedsAttention",
        }
    }
}

/// What the user did to the tray icon.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum TrayEventType {
    /// Primary tray activation (left click or Enter on Windows, click on macOS, desktop-dependent on Linux under SNI; do not assume a fixed gesture).
    Activate,
    /// Middle click on Windows/Linux; not emitted on macOS.
    SecondaryActivate,
    /// The user asked for the context menu. On Windows and macOS we then open
    /// it; **on Linux the panel already opened it itself** from the exported
    /// dbusmenu, so this is informational there.
    ContextMenu,
    /// Scroll wheel over the icon. Linux only (SNI `Scroll`); Windows and
    /// macOS never emit it.
    Scroll,
    /// A menu item was chosen. Carries the item's command id.
    MenuItem,
}

/// Scroll axis for `TrayEventType::Scroll`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
#[derive(Default)]
pub enum TrayScrollAxis {
    /// Vertical scroll wheel motion over the tray icon.
    #[default]
    Vertical,
    /// Horizontal tilt or touchpad scroll over the tray icon.
    Horizontal,
}

/// One thing that happened on the tray icon.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct TrayEvent {
    /// Kind of user interaction reported by the tray host.
    pub kind: TrayEventType,
    /// Set for `TrayEventType::MenuItem`; the chosen item's command id.
    pub menu_command: u32,
    /// Set for `TrayEventType::Scroll`.
    pub scroll_delta: i32,
    /// Axis along which the scroll wheel moved for `TrayEventType::Scroll` events.
    pub scroll_axis: TrayScrollAxis,
}

impl TrayEvent {
    /// Constructs a `TrayEvent` with zeroed menu command and scroll delta for `kind`.
    ///
    /// # Arguments
    ///
    /// * `kind` - Kind parameter (`TrayEventType`, passed as `TrayEventType`).
    ///
    /// # Returns
    ///
    /// A new `TrayEvent` instance initialized via `simple` (for example `TrayEvent::simple(...)`).
    #[must_use]
    pub const fn simple(kind: TrayEventType) -> Self {
        Self {
            kind,
            menu_command: 0,
            scroll_delta: 0,
            scroll_axis: TrayScrollAxis::Vertical,
        }
    }
    /// Constructs a `TrayEvent` representing activation of tray context-menu item `command`.
    ///
    /// # Arguments
    ///
    /// * `command` - Command value as `u32` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// A new `TrayEvent` instance initialized via `menu_item` (for example `TrayEvent::menu_item(...)`).
    #[must_use]
    pub const fn menu_item(command: u32) -> Self {
        Self {
            kind: TrayEventType::MenuItem,
            menu_command: command,
            scroll_delta: 0,
            scroll_axis: TrayScrollAxis::Vertical,
        }
    }
}

impl_option!(
    TrayEvent,
    OptionTrayEvent,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

/// Declarative state describing a tray icon, republished by the backend when mutated (required so Linux SNI hosts can answer `GetLayout` on demand).
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct TrayIconData {
    /// Stable reverse-DNS identifier for the tray item (e.g. `"org.example.myapp"`), used as SNI `Id` and macOS `NSStatusItem.autosaveName` to preserve menu bar position across launches.
    ///
    /// Must remain constant across runs; never derive it from filesystem paths or process IDs.
    pub id: AzString,
    /// Human-readable application name (SNI `Title`).
    pub title: AzString,
    /// Where the icon's pixels come from - a named icon-pack entry (preferred)
    /// or explicit RGBA bitmaps.
    pub icon: TrayIconSource,
    /// Shown when `status == NeedsAttention` on SNI hosts. Ignored elsewhere.
    pub attention_icon: TrayIconSource,
    /// Optional hover tooltip text displayed when the cursor rests over the tray icon.
    pub tooltip: OptionString,
    /// Semantic tray category reported to Linux StatusNotifierItem hosts.
    pub category: TrayCategory,
    /// Visibility and attention state (`Active`, `Passive`, or `NeedsAttention`).
    pub status: TrayStatus,
    /// Retained context menu, or `None` for no attached menu.
    ///
    /// When `None`, Windows and macOS emit `TrayEventType::ContextMenu`, while Linux leaves `Menu` unset so hosts invoke `ContextMenu()`.
    pub menu: OptionMenu,
    /// Fallback callback for unhandled `TrayEvent`s (`Activate`, middle-click, scroll, `ContextMenu`, or menu items without their own callback), or `None` to drop them.
    ///
    /// Reads the event via `CallbackInfo::get_tray_event` and runs against the most recently focused window (falling back to the oldest window).
    pub callback: OptionCoreMenuCallback,
}

impl Default for TrayIconData {
    fn default() -> Self {
        Self {
            id: AzString::from_const_str("azul.tray"),
            title: AzString::from_const_str(""),
            icon: TrayIconSource::None,
            attention_icon: TrayIconSource::None,
            tooltip: OptionString::None,
            category: TrayCategory::ApplicationStatus,
            status: TrayStatus::Active,
            menu: OptionMenu::None,
            callback: OptionCoreMenuCallback::None,
        }
    }
}

impl TrayIconData {
    /// Creates a tray icon configuration with a stable `id` and human-readable `title`, using default category, status, and no menu or icon.
    ///
    /// # Arguments
    ///
    /// * `id` - Id string (for example `"main-panel"`).
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `TrayIconData` instance ready for configuration or use.
    #[must_use]
    pub fn new(id: AzString, title: AzString) -> Self {
        Self {
            id,
            title,
            ..Self::default()
        }
    }

    /// Uses a registered icon by spec (`"settings"`, `"mypack:logo"`, or a fallback list), rendering at the platform's requested size.
    ///
    /// # Arguments
    ///
    /// * `spec` - Spec string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Updated `TrayIconData` with `named icon` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_named_icon(mut self, spec: AzString) -> Self {
        self.icon = TrayIconSource::Named(spec);
        self
    }

    /// Use an explicit RGBA bitmap. Prefer `with_named_icon` unless the
    /// icon genuinely is not in a pack.
    ///
    /// # Arguments
    ///
    /// * `icon` - Icon parameter (`TrayIconImage`, passed as `TrayIconImage`).
    ///
    /// # Returns
    ///
    /// Updated `TrayIconData` with `icon` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_icon(mut self, icon: TrayIconImage) -> Self {
        self.icon = TrayIconSource::Rgba(TrayIconImageVec::from_vec(alloc::vec![icon]));
        self
    }

    /// Attaches a retained context menu to the tray icon and returns the updated builder.
    ///
    /// # Arguments
    ///
    /// * `menu` - Menu hierarchy `Menu` to attach or open (for example `Menu::create(items)`).
    ///
    /// # Returns
    ///
    /// Updated `TrayIconData` with `menu` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_menu(mut self, menu: Menu) -> Self {
        self.menu = OptionMenu::Some(menu);
        self
    }

    /// Sets the tray icon hover tooltip text and returns the updated builder.
    ///
    /// # Arguments
    ///
    /// * `tooltip` - Tooltip string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Updated `TrayIconData` with `tooltip` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_tooltip(mut self, tooltip: AzString) -> Self {
        self.tooltip = OptionString::Some(tooltip);
        self
    }

    /// Sets the callback invoked with `data` for tray icon clicks and unhandled events (inspect via `CallbackInfo::get_tray_event`).
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `TrayIconData::with_callback` (`CallbackType` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `TrayIconData` with `callback` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_callback<I: Into<CoreCallback>>(mut self, data: RefAny, callback: I) -> Self {
        self.callback = OptionCoreMenuCallback::Some(CoreMenuCallback {
            refany: data,
            callback: callback.into(),
        });
        self
    }

    /// Selects the `Rgba` tray icon image closest to `target_px` (preferring the smallest size >= `target_px`, or `None` for named icons).
    ///
    /// # Arguments
    ///
    /// * `target_px` - Target px value as `u32` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// `OptionTrayIconImage::Some(TrayIconImage)` when available, or `OptionTrayIconImage::None` if absent.
    #[must_use]
    pub fn best_icon(&self, target_px: u32) -> OptionTrayIconImage {
        let TrayIconSource::Rgba(ref icons) = self.icon else {
            return OptionTrayIconImage::None;
        };
        let icons = icons.as_ref();
        icons
            .iter()
            .filter(|i| i.width >= target_px)
            .min_by_key(|i| i.width)
            .or_else(|| icons.iter().max_by_key(|i| i.width))
            .cloned()
            .into()
    }
}

#[cfg(test)]
#[path = "tray_test.rs"]
mod tray_test;
