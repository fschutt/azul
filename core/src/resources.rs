//! Resource management types for the application.
//!
//! This module contains the core types for managing application resources:
//! - `AppConfig`: application-level configuration (logging, fonts, routes, components)
//! - `ImageRef` / `ImageRefHash`: reference-counted decoded image handles
//! - `FontKey` / `FontInstanceKey` / `ImageKey`: renderer-scoped resource keys
//! - `RendererResources`: per-window font/image registry with frame-based GC
//! - `RawImage`: CPU-side pixel data with format conversion to BGRA8
//! - `build_add_font_resource_updates` / `build_add_image_resource_updates`: diff current frame
//!   against registered resources and produce WebRender updates

#[cfg(not(feature = "std"))]
use crate::float_math::FloatMath as _;
#[cfg(not(feature = "std"))]
use alloc::string::ToString;
use alloc::{boxed::Box, collections::btree_map::BTreeMap, string::String, vec::Vec};
use core::{
    fmt,
    hash::{Hash, Hasher},
    sync::atomic::{AtomicU64, AtomicUsize, Ordering as AtomicOrdering},
};

use azul_css::{
    hash::GetHash,
    props::{
        basic::{
            pixel::DEFAULT_FONT_SIZE, ColorU, FloatValue, FontRef, LayoutRect, LayoutSize,
            StyleFontFamily, StyleFontFamilyVec, StyleFontSize,
        },
        style::scrollbar::OptionScrollPhysics,
    },
    system::SystemStyle,
    AzString, F32Vec, LayoutDebugMessage, OptionI32, StringVec, U16Vec, U32Vec, U8Vec,
};
#[cfg(feature = "system_fonts")]
use rust_fontconfig::FcFontCache;

// Re-export Core* callback types for public use
pub use crate::callbacks::{
    CoreImageCallback, CoreRenderImageCallback, CoreRenderImageCallbackType,
};
use crate::{
    callbacks::{LayoutCallback, VirtualViewCallback},
    dom::{DomId, NodeData, NodeType},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    gl::{OptionGlContextPtr, Texture},
    hit_test::DocumentId,
    id::NodeId,
    prop_cache::CssPropertyCache,
    refany::RefAny,
    styled_dom::{
        NodeHierarchyItemId, StyleFontFamiliesHash, StyleFontFamilyHash, StyledDom, StyledNodeState,
    },
    ui_solver::GlyphInstance,
    window::{AzStringPair, OptionChar, StringPairVec},
    xml::{
        ComponentDef, ComponentDefVec, ComponentId, ComponentLibrary, ComponentLibraryVec,
        ComponentSource, RegisterComponentFn, RegisterComponentLibraryFn,
    },
    FastBTreeSet, OrderedMap,
};

/// Selects which image layer of an element a node-image update applies to.
///
/// Used by `CallbackInfo::change_node_image` to distinguish between replacing an
/// element's CSS `background` image and replacing its main content image (e.g. an
/// animated GL texture re-rendered on resize).
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Eq, Ord, Hash)]
#[repr(C)]
pub enum UpdateImageType {
    /// The update targets the element's background.
    Background,
    /// The update targets the element's main content.
    Content,
}

/// Ratio between physical device pixels and logical CSS pixels (for example `2.0` on Retina displays).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct DpiScaleFactor {
    /// Scale factor value stored as a `FloatValue`.
    pub inner: FloatValue,
}

impl DpiScaleFactor {
    #[must_use]
    pub fn new(f: f32) -> Self {
        Self {
            inner: FloatValue::new(f),
        }
    }
}

/// Determines what happens when all application windows are closed
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
#[derive(Default)]
pub enum AppTerminationBehavior {
    /// Return control to `main()` when all windows are closed (if platform supports it).
    /// On macOS, this exits the `NSApplication` run loop and returns to `main()`.
    /// This is useful if you want to clean up resources or restart the event loop.
    ReturnToMain,
    /// Keep the application running even when all windows are closed.
    /// This is the standard macOS behavior (app stays in dock until explicitly quit).
    RunForever,
    /// Immediately terminate the process when all windows are closed.
    /// Calls `std::process::exit(0)`.
    #[default]
    EndProcess,
}

/// An email address, e.g. a support mailbox problem reports go to.
///
/// Deliberately a thin wrapper (no RFC 5322 validation): the address is
/// app-configured, not user input, and the SMTP layer reports a bad one
/// loudly at send time.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct EmailAddress {
    /// The address, e.g. `support@myapp.example`.
    pub address: AzString,
}

impl_option!(
    EmailAddress,
    OptionEmailAddress,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl EmailAddress {
    /// Wraps an email address string in an `EmailAddress` value.
    ///
    /// # Arguments
    ///
    /// * `address` - Network socket address string (for example `"127.0.0.1:8080"` or `"[::1]:8080"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `EmailAddress` instance ready for configuration or use.
    #[must_use]
    pub const fn new(address: AzString) -> Self {
        Self { address }
    }
}

/// Requested update behaviour.
///
/// The EFFECTIVE behaviour is this clamped by what the installation permits:
/// a package-managed binary (dpkg-owned, `/usr`, snap, flatpak,
/// `WindowsApps`) never self-updates - `SelfUpdate` degrades to
/// `NotifyOnly` there ("update via your package manager").
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum UpdateMode {
    /// Check, notify, and - after the user consents - download and swap the
    /// binary. Staging may happen in the background; INSTALLING never does.
    SelfUpdate,
    /// Check and notify only ("new version available"); installing is the
    /// user's / packager's job. The mode packagers should ship.
    #[default]
    NotifyOnly,
    /// Never check for updates.
    Disabled,
}

/// Update configuration, part of `AppConfig`. With `manifest_url` unset
/// every check reports an error naming this field - nothing phones home
/// unless the app points it somewhere.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct UpdateSettings {
    /// URL of the update manifest (JSON: `{"latest": {"version", "download_url",
    /// "changelog_md", "digest"}}`). None = update checks disabled.
    pub manifest_url: azul_css::OptionString,
    /// The RUNNING version, compared against the manifest's `latest.version`
    /// (dotted-numeric compare). Apps typically pass `env!("CARGO_PKG_VERSION")`.
    pub current_version: AzString,
    /// Directory-safe application name; keys the updater's state directory
    /// (`{data_dir}/{app_name}/update-state.json`) and the staging area.
    pub app_name: AzString,
    /// RESERVED: the build's date, compiled in by the APP (e.g. a build
    /// script stamping `env!("BUILD_DATE")`). The engine only carries it -
    /// into telemetry resources, crash dumps and update checks.
    pub build_date: AzString,
    /// RESERVED: the build's VCS tag (or commit), compiled in by the APP.
    /// Same carriage as `build_date`.
    pub build_tag: AzString,
    /// Release channel followed by this build (`stable` by default when empty, `beta`, `nightly`, etc.).
    pub channel: AzString,
    /// Compiled-in Base64 minisign root public key(s) (comma-separated for key rotation) used to verify update manifests.
    pub root_public_key: AzString,
    /// Requested behaviour; clamped by the detected install kind at runtime. Declared after the
    /// 8-byte-aligned fields and before the `bool` (by decreasing alignment, as the FFI check of
    /// azul-doc wants), so the fields have no padding between them.
    pub mode: UpdateMode,
    /// Allows digest-pinned unsigned updates when `root_public_key` is empty (defaults to `false`).
    pub allow_unsigned: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            mode: UpdateMode::default(),
            manifest_url: azul_css::OptionString::None,
            current_version: AzString::from_const_str("0.0.0"),
            app_name: AzString::from_const_str("azul-app"),
            build_date: AzString::from_const_str(""),
            build_tag: AzString::from_const_str(""),
            channel: AzString::from_const_str(""),
            root_public_key: AzString::from_const_str(""),
            allow_unsigned: false,
        }
    }
}

/// Font bytes paired with the family name used to reference it in CSS (`font-family`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct NamedFont {
    /// The font family name to use in CSS (e.g. "Roboto", "MyCustomFont")
    pub name: AzString,
    /// Raw TTF or OTF font file bytes.
    pub bytes: U8Vec,
}

impl_option!(
    NamedFont,
    OptionNamedFont,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl NamedFont {
    /// Creates a `NamedFont` pairing a CSS font-family lookup `name` with raw font file `bytes`.
    #[must_use]
    pub const fn new(name: AzString, bytes: U8Vec) -> Self {
        Self { name, bytes }
    }
}

impl_vec!(
    NamedFont,
    NamedFontVec,
    NamedFontVecDestructor,
    NamedFontVecDestructorType,
    NamedFontVecSlice,
    OptionNamedFont
);
impl_vec_mut!(NamedFont, NamedFontVec);
impl_vec_debug!(NamedFont, NamedFontVec);
impl_vec_partialeq!(NamedFont, NamedFontVec);
impl_vec_eq!(NamedFont, NamedFontVec);
impl_vec_partialord!(NamedFont, NamedFontVec);
impl_vec_ord!(NamedFont, NamedFontVec);
impl_vec_hash!(NamedFont, NamedFontVec);
impl_vec_clone!(NamedFont, NamedFontVec, NamedFontVecDestructor);

/// Descriptor for a font that the layout engine currently has loaded in its
/// font cache.
///
/// Returned by `CallbackInfo::get_loaded_fonts()`. The `font_hash` field is
/// the same `u64` carried by `DisplayListItem::Text` glyph runs, so a callback
/// can correlate a loaded font with the text runs that use it and then fetch
/// the raw bytes via `CallbackInfo::get_loaded_font_bytes(font_hash)` (e.g. to
/// embed every font the layout actually used into a generated PDF).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct LoadedFont {
    /// Stable hash of the parsed font, identical to the `font_hash` stored on
    /// `DisplayListItem::Text` glyph runs. Use this to look up the bytes with
    /// `CallbackInfo::get_loaded_font_bytes`.
    pub font_hash: u64,
    /// PostScript / family name from the font's `name` table, or an empty
    /// string if the font did not provide one.
    pub family_name: AzString,
    /// Total number of glyphs in the font (from the `maxp` table).
    pub num_glyphs: u32,
    /// `true` if the source font bytes are retained and can be retrieved with
    /// `CallbackInfo::get_loaded_font_bytes(font_hash)`. Fonts loaded on the
    /// production (lazy mmap) path retain their bytes; some test-only fonts do
    /// not.
    pub has_bytes: bool,
}

impl_option!(
    LoadedFont,
    OptionLoadedFont,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl LoadedFont {
    /// Creates a `LoadedFont` metadata descriptor from its content hash, family name, glyph count, and backing-bytes flag.
    #[must_use]
    pub const fn new(
        font_hash: u64,
        family_name: AzString,
        num_glyphs: u32,
        has_bytes: bool,
    ) -> Self {
        Self {
            font_hash,
            family_name,
            num_glyphs,
            has_bytes,
        }
    }
}

impl_vec!(
    LoadedFont,
    LoadedFontVec,
    LoadedFontVecDestructor,
    LoadedFontVecDestructorType,
    LoadedFontVecSlice,
    OptionLoadedFont
);
impl_vec_mut!(LoadedFont, LoadedFontVec);
impl_vec_debug!(LoadedFont, LoadedFontVec);
impl_vec_partialeq!(LoadedFont, LoadedFontVec);
impl_vec_eq!(LoadedFont, LoadedFontVec);
impl_vec_partialord!(LoadedFont, LoadedFontVec);
impl_vec_ord!(LoadedFont, LoadedFontVec);
impl_vec_hash!(LoadedFont, LoadedFontVec);
impl_vec_clone!(LoadedFont, LoadedFontVec, LoadedFontVecDestructor);
#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
/// Configuration for how fonts should be loaded at app startup.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C, u8)]
#[derive(Default)]
pub enum FontLoadingConfig {
    /// Load all system fonts (default behavior, can be slow on systems with many fonts)
    #[default]
    LoadAllSystemFonts,
    /// Only load fonts for specific families (faster startup).
    /// Generic families like "sans-serif" are automatically expanded to OS-specific fonts.
    LoadOnlyFamilies(StringVec),
    /// Don't load any system fonts, only use bundled fonts
    BundledFontsOnly,
}

/// Mock environment for CSS evaluation.
///
/// Allows overriding auto-detected system properties for testing and development.
/// Any field set to `None` will use the auto-detected value.
/// Any field set to `Some(...)` will override the auto-detected value.
///
/// # Example
/// ```rust
/// # use azul_core::resources::CssMockEnvironment;
/// use azul_css::{
///  dynamic_selector::{OptionOsCondition, OptionOsVersion, OsCondition, OsVersion},
///  system::{DarkLightMode, OptionDarkLightMode},
/// };
///
/// // Mock a Linux dark-mode environment on any platform
/// let mock = CssMockEnvironment {
///  os: OptionOsCondition::Some(OsCondition::Linux),
///  mode: OptionDarkLightMode::Some(DarkLightMode::Dark),
///  ..Default::default()
/// };
///
/// // Mock Windows XP for retro testing
/// let mock = CssMockEnvironment {
///  os: OptionOsCondition::Some(OsCondition::Windows),
///  os_version: OptionOsVersion::Some(OsVersion::WIN_XP),
///  ..Default::default()
/// };
/// ```
#[derive(Debug, Clone, Default)]
#[repr(C)]
pub struct CssMockEnvironment {
    /// Override the current mode (light / dark)
    pub mode: azul_css::system::OptionDarkLightMode,
    /// Override the current language (BCP 47 tag, e.g., "de-DE", "en-US")
    pub language: azul_css::OptionString,
    /// Override the detected OS version
    pub os_version: azul_css::dynamic_selector::OptionOsVersion,
    /// Override the detected operating system
    pub os: azul_css::dynamic_selector::OptionOsCondition,
    /// Override the Linux desktop environment (only applies when os = Linux)
    pub desktop_env: azul_css::dynamic_selector::OptionLinuxDesktopEnv,
    /// Override viewport dimensions (for @media queries)
    /// Only use for testing - normally set by window size
    pub viewport_width: azul_css::OptionF32,
    /// Simulated viewport height in CSS pixels for `@media` height queries during tests.
    pub viewport_height: azul_css::OptionF32,
    /// Override the reduced motion preference
    pub prefers_reduced_motion: azul_css::OptionBool,
    /// Override the high contrast preference
    pub prefers_high_contrast: azul_css::OptionBool,
}

impl CssMockEnvironment {
    /// Create a mock for Linux environment
    #[must_use]
    pub fn linux() -> Self {
        Self {
            os: azul_css::dynamic_selector::OptionOsCondition::Some(
                azul_css::dynamic_selector::OsCondition::Linux,
            ),
            ..Default::default()
        }
    }

    /// Create a mock for Windows environment
    #[must_use]
    pub fn windows() -> Self {
        Self {
            os: azul_css::dynamic_selector::OptionOsCondition::Some(
                azul_css::dynamic_selector::OsCondition::Windows,
            ),
            ..Default::default()
        }
    }

    /// Create a mock for macOS environment
    #[must_use]
    pub fn macos() -> Self {
        Self {
            os: azul_css::dynamic_selector::OptionOsCondition::Some(
                azul_css::dynamic_selector::OsCondition::MacOS,
            ),
            ..Default::default()
        }
    }

    /// Create a mock for the dark mode
    #[must_use]
    pub fn dark_mode() -> Self {
        Self {
            mode: azul_css::system::OptionDarkLightMode::Some(azul_css::system::DarkLightMode::Dark),
            ..Default::default()
        }
    }

    /// Create a mock for the light mode
    #[must_use]
    pub fn light_mode() -> Self {
        Self {
            mode: azul_css::system::OptionDarkLightMode::Some(azul_css::system::DarkLightMode::Light),
            ..Default::default()
        }
    }

    /// Apply this mock to a `DynamicSelectorContext`
    pub fn apply_to(&self, ctx: &mut azul_css::dynamic_selector::DynamicSelectorContext) {
        if let azul_css::dynamic_selector::OptionOsCondition::Some(os) = self.os {
            ctx.os = os;
        }
        if let azul_css::dynamic_selector::OptionOsVersion::Some(os_version) = self.os_version {
            ctx.os_version = os_version;
        }
        if let azul_css::dynamic_selector::OptionLinuxDesktopEnv::Some(de) = self.desktop_env {
            ctx.desktop_env = azul_css::dynamic_selector::OptionLinuxDesktopEnv::Some(de);
        }
        if let azul_css::system::OptionDarkLightMode::Some(mode) = self.mode {
            if ctx.mode != mode {
                // The palette belongs to the mode being replaced: drop it,
                // so a `system:` keyword takes the mocked mode's defaults
                // instead of the other mode's colours.
                ctx.system_colors = azul_css::system::SystemColors::default();
            }
            ctx.mode = mode;
        }
        if let azul_css::OptionString::Some(ref lang) = self.language {
            ctx.language = lang.clone();
        }
        if let azul_css::OptionBool::Some(reduced) = self.prefers_reduced_motion {
            ctx.prefers_reduced_motion = if reduced {
                azul_css::dynamic_selector::BoolCondition::True
            } else {
                azul_css::dynamic_selector::BoolCondition::False
            };
        }
        if let azul_css::OptionBool::Some(high_contrast) = self.prefers_high_contrast {
            ctx.prefers_high_contrast = if high_contrast {
                azul_css::dynamic_selector::BoolCondition::True
            } else {
                azul_css::dynamic_selector::BoolCondition::False
            };
        }
        if let azul_css::OptionF32::Some(w) = self.viewport_width {
            ctx.viewport_width = w;
        }
        if let azul_css::OptionF32::Some(h) = self.viewport_height {
            ctx.viewport_height = h;
        }
    }
}

impl_option!(
    CssMockEnvironment,
    OptionCssMockEnvironment,
    copy = false,
    [Debug, Clone]
);

/// A route mapping a URL pattern to a layout callback.
///
/// Routes are cross-platform: on desktop, switching routes swaps the
/// active layout callback and triggers `RefreshDom`. On web, it also
/// calls `history.pushState()` for browser navigation.
///
/// # Pattern syntax
///
/// - `"/"` - exact root
/// - `"/about"` - exact path
/// - `"/user/:id"` - parameterized segment, `/user/42` yields `id = "42"`
///
/// # C API
/// ```c
/// AzAppConfig_addRoute(&config, AzString_fromConstStr("/user/:id"), layout_user);
/// ```
#[repr(C)]
pub struct Route {
    /// URL pattern (e.g. `"/"`, `"/about"`, `"/user/:id"`)
    pub pattern: AzString,
    /// Layout callback invoked when this route is active
    pub layout_callback: LayoutCallback,
}

impl Clone for Route {
    fn clone(&self) -> Self {
        Self {
            pattern: self.pattern.clone(),
            layout_callback: self.layout_callback.clone(),
        }
    }
}
impl fmt::Debug for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Route")
            .field("pattern", &self.pattern)
            .field("layout_callback", &self.layout_callback)
            .finish()
    }
}
impl PartialEq for Route {
    fn eq(&self, o: &Self) -> bool {
        self.pattern == o.pattern && self.layout_callback == o.layout_callback
    }
}
impl Eq for Route {}
impl PartialOrd for Route {
    fn partial_cmp(&self, o: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Route {
    fn cmp(&self, o: &Self) -> core::cmp::Ordering {
        self.pattern
            .cmp(&o.pattern)
            .then_with(|| self.layout_callback.cmp(&o.layout_callback))
    }
}
impl Hash for Route {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.pattern.hash(state);
        self.layout_callback.hash(state);
    }
}

impl_option!(
    Route,
    OptionRoute,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);
impl_vec!(
    Route,
    RouteVec,
    RouteVecDestructor,
    RouteVecDestructorType,
    RouteVecSlice,
    OptionRoute
);
impl_vec_mut!(Route, RouteVec);
impl_vec_debug!(Route, RouteVec);
impl_vec_clone!(Route, RouteVec, RouteVecDestructor);
impl_vec_partialeq!(Route, RouteVec);
impl_vec_eq!(Route, RouteVec);
impl_vec_partialord!(Route, RouteVec);
impl_vec_ord!(Route, RouteVec);
impl_vec_hash!(Route, RouteVec);

/// Result of matching a URL against a route pattern.
///
/// Stores the matched pattern and any extracted parameters.
/// Available to layout callbacks via `LayoutCallbackInfo::get_route_param()`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct RouteMatch {
    /// The matched route pattern (e.g. `"/user/:id"`)
    pub pattern: AzString,
    /// Extracted parameters (e.g. `[("id", "42")]`)
    pub params: StringPairVec,
}

impl RouteMatch {
    /// Get a route parameter by key.
    #[must_use]
    pub fn get_param(&self, key: &str) -> Option<&AzString> {
        self.params.get_key(key)
    }
}

impl_option!(
    RouteMatch,
    OptionRouteMatch,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

/// Match a URL path against a route pattern, extracting parameters.
///
/// Returns `Some(RouteMatch)` with extracted params on match, `None` otherwise.
///
/// # Examples
/// - pattern `"/user/:id"`, path `"/user/42"` → `Some(RouteMatch { params: [("id","42")] })`
/// - pattern `"/"`, path `"/"` → `Some(RouteMatch { params: [] })`
/// - pattern `"/about"`, path `"/settings"` → `None`
#[allow(clippy::similar_names)] // domain-standard coordinate/control-point names
#[must_use]
pub fn match_route(pattern: &str, path: &str) -> Option<RouteMatch> {
    let pat_segs: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let path_segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    if pat_segs.len() != path_segs.len() {
        return None;
    }

    let mut params = Vec::new();
    for (pat, val) in pat_segs.iter().zip(path_segs.iter()) {
        if let Some(param_name) = pat.strip_prefix(':') {
            params.push(AzStringPair {
                key: AzString::from(param_name.to_string()),
                value: AzString::from((*val).to_string()),
            });
        } else if pat != val {
            return None;
        }
    }

    Some(RouteMatch {
        pattern: AzString::from(pattern.to_string()),
        params: StringPairVec::from_vec(params),
    })
}

/// The zombie-specific half of what a native animation function receives.
///
/// The other half is a full `TimerCallbackInfo`,
/// so a callback can also reach the live dom, queue changes, read momentum,
/// measure any node... full customizability, not a keyhole.
///
/// The pointers here are borrowed for the duration of the call - a function
/// may walk the retained tree (e.g. measure its own component's text
/// mid-exit) but must not store them: for an exit the tree is the retained
/// zombie frame, freed when the animation completes.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct ZombieAnimInfo {
    /// The `StyledDom` the ANIMATED node lives in - the retained tree for
    /// exits, the live tree for enters. Never null during a call. (The live
    /// dom is separately reachable through the `TimerCallbackInfo`.)
    pub styled_dom: *const crate::styled_dom::StyledDom,
    /// The animated node's index in THAT tree.
    pub node_id: u64,
    /// The node's rect in logical px: the retained rect for exits, the
    /// solved rect for enters.
    pub rect: LogicalRect,
    /// The viewport the tree was laid out in.
    pub viewport: LogicalRect,
    /// Display scale factor (`physical_px / logical_px`) of the target window.
    pub dpi_factor: f32,
    /// raw LINEAR progress 0..=1. The engine does not pre-apply easing for
    /// native functions: the DECLARED timing arrives in `timing` below, and
    /// the callback owns the math - apply it via `AnimationTiming::evaluate`
    /// or substitute its own curve entirely.
    pub t: f32,
    /// The timing the CSS requested (`ease`, `spring`, a
    /// `cubic-bezier(...)` point list, ...).
    pub timing: azul_css::props::basic::animation::AnimationTiming,
    /// The animation's velocity ENTERING this frame, logical px/s - the
    /// derivative of the previous two samples (one-frame lag; zero on the
    /// first frame and for enter/live tracks today). The read half of the
    /// momentum API for native functions: reversing with continuity means
    /// producing frames that start at this speed.
    pub velocity_x: f32,
    /// Vertical pointer or scroll velocity in logical pixels per second at dismissal time.
    pub velocity_y: f32,
}

/// Per-frame animation output (`translation`, `opacity`, optional `width`, and clip toggle) returned by native presence animation callbacks.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct ZombieFrame {
    /// Translation in logical px, applied about the node's origin.
    pub translate_x: f32,
    /// Vertical pixel offset applied during an exit/zombie transition frame.
    pub translate_y: f32,
    /// 0.0 skips the node entirely this frame.
    pub opacity: f32,
    /// Absolute painted width in logical px (left-anchored narrowing for
    /// exits; the live layout already owns the vacated space). `None` keeps
    /// the full width. Ignored for enters (live width is layout's job).
    pub width: azul_css::OptionF32,
    /// Clip the exit to its frozen rect so the motion cannot paint over
    /// neighbouring components. Ignored for enters.
    pub clip_to_frozen_rect: bool,
}

impl Default for ZombieFrame {
    fn default() -> Self {
        Self {
            translate_x: 0.0,
            translate_y: 0.0,
            opacity: 1.0,
            width: azul_css::OptionF32::None,
            clip_to_frozen_rect: true,
        }
    }
}

// TYPE-ERASED `extern "C"` entry point of a native presence animation:
// stored as `usize` for the same reason as `crate::callbacks::CoreCallback` —
// the REAL signature takes a `&mut TimerCallbackInfo` (full live-dom access,
// USER ruling 2026-08-17), and that type lives in `azul-layout`, above this
// crate. azul-layout defines the typed alias and casts on invocation:
// `extern "C" fn(&mut RefAny, &mut TimerCallbackInfo, &ZombieAnimInfo) -> ZombieFrame`
// (Erased alias removed: the PUBLIC `ZombieAnimCallbackType` name now
// belongs to the GENERATED typed fn-pointer emitted from `ZombieAnimCallback`'s
// callback_typedef in api.json — two same-name exports collided in codegen.
// Internally the erasure is just `usize`.)

/// C-ABI wrapper over a `ZombieAnimCallbackType` (native presence-animation frame function)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ZombieAnimCallback {
    /// Type-erased function address invoked for each zombie exit animation frame.
    pub cb: usize,
}

impl fmt::Debug for ZombieAnimCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ZombieAnimCallback @ 0x{:x}", self.cb)
    }
}
impl Hash for ZombieAnimCallback {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_usize(self.cb);
    }
}
impl PartialEq for ZombieAnimCallback {
    fn eq(&self, other: &Self) -> bool {
        self.cb == other.cb
    }
}
impl Eq for ZombieAnimCallback {}
impl PartialOrd for ZombieAnimCallback {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for ZombieAnimCallback {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.cb.cmp(&other.cb)
    }
}

/// Node-local animation callback attached via `Dom::with_animation_callback` and referenced by name from `-azul-animation-in` / `-azul-animation-out`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct AnimationFunction {
    /// Name referenced in `-azul-animation-in` or `-azul-animation-out` CSS rules.
    pub name: AzString,
    /// Animation frame callback generating `ZombieFrame` transforms per tick.
    pub callback: ZombieAnimCallback,
    /// Passed to `callback` on every invocation.
    pub data: RefAny,
}

impl crate::refany::RefAnyHolder for AnimationFunction {
    fn for_each_refany(&mut self, visit: &mut dyn FnMut(&mut RefAny)) {
        visit(&mut self.data);
    }
}

/// Configuration for platform-driven animations, including momentum scrolling physics and caret/selection tweens.
/// A duration of `0` disables a tween; caret blinking is paused while a caret tween is active.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct SystemAnimations {
    // Field order: decreasing alignment (8-aligned callbacks/RefAny first,
    // then the 4-aligned option/durations, bool last) — the autofix padding
    // lint enforces this, and the api.json struct_fields order must match
    // (the field-order lint enforces THAT).
    /// The caret tween MATH: called every animation frame with the past /
    /// current caret rectangles and linear progress `t`; returns the
    /// rectangle to render. Default: ease-out cubic lerp.
    pub caret_tween: crate::callbacks::CaretTweenCallback,
    /// The selection tween MATH: called every animation frame with the
    /// past / current selection band rectangles and linear progress `t`;
    /// returns the rectangles to render (must match the current count).
    /// Default: ease-out cubic lerp, rectangles paired by index.
    pub selection_tween: crate::callbacks::SelectionTweenCallback,
    /// User data passed to `caret_tween` on every invocation.
    pub caret_tween_data: RefAny,
    /// User data passed to `selection_tween` on every invocation.
    pub selection_tween_data: RefAny,

    /// Overrides `SystemStyle.scroll_physics` (momentum, overscroll /
    /// rubber-band, wheel-vs-trackpad curves). `None` = platform default.
    pub scroll_physics: OptionScrollPhysics,
    /// Duration of the caret-move tween in ms. `0` disables the tween.
    /// While the tween runs, caret blinking is suppressed (caret stays
    /// solid while it moves).
    pub caret_tween_duration_ms: u32,
    /// Duration of the selection tween in ms. `0` disables the tween.
    pub selection_tween_duration_ms: u32,
    /// Glide duration in milliseconds for animated focus rings (`0` disables focus-ring animation).
    pub focus_ring_duration_ms: u32,
    /// Animates scroll-to-caret jumps with scroll physics when `true`, or jumps immediately when `false`.
    pub caret_scroll_glide: bool,
}

impl SystemAnimations {
    /// All system animations disabled: no scroll-physics override, tween
    /// durations 0 (caret / selection jump). Test drivers and deterministic
    /// harnesses use this so screenshots never catch geometry mid-glide.
    #[must_use]
    pub fn disabled() -> Self {
        Self {
            caret_tween_duration_ms: 0,
            selection_tween_duration_ms: 0,
            caret_scroll_glide: false,
            focus_ring_duration_ms: 0,
            ..Self::default()
        }
    }
}

impl Default for SystemAnimations {
    fn default() -> Self {
        Self {
            scroll_physics: OptionScrollPhysics::None,
            // Barely noticeable by design (user directive): a short glide,
            // not an animation the eye waits for.
            caret_tween_duration_ms: 60,
            caret_tween: crate::callbacks::CaretTweenCallback::create(
                crate::callbacks::default_caret_tween,
            ),
            caret_tween_data: RefAny::new(()),
            selection_tween_duration_ms: 60,
            selection_tween: crate::callbacks::SelectionTweenCallback::create(
                crate::callbacks::default_selection_tween,
            ),
            selection_tween_data: RefAny::new(()),
            caret_scroll_glide: true,
            // ON by default: keyboard focus MUST be visible, or Tab-navigating
            // an app is indistinguishable from Tab doing nothing (device
            // report, 2026-08-31 - focus and Enter/Space activation both
            // worked, but nothing on screen said which control had focus).
            // W3C/UA behaviour is to draw a focus indicator even with no
            // author CSS. A short glide, like the caret tween; `disabled()`
            // still zeroes it so e2e screenshots stay deterministic.
            focus_ring_duration_ms: 60,
        }
    }
}


/// Configuration for application localization, including known languages and their settings.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct LocalizationConfig {
    /// A list of known languages and their properties (such as whether they are RTL).
    /// Used to validate translations and provide a fallback list of languages.
    pub known_languages: azul_css::system::SystemLanguageVec,
}

impl Default for LocalizationConfig {
    fn default() -> Self {
        let mut languages = azul_css::system::SystemLanguageVec::new();
        // LTR defaults
        languages.push(azul_css::system::SystemLanguage::new("en-US", false));
        languages.push(azul_css::system::SystemLanguage::new("en-GB", false));
        languages.push(azul_css::system::SystemLanguage::new("de-DE", false));
        languages.push(azul_css::system::SystemLanguage::new("fr-FR", false));
        languages.push(azul_css::system::SystemLanguage::new("it-IT", false));
        languages.push(azul_css::system::SystemLanguage::new("es-ES", false));
        languages.push(azul_css::system::SystemLanguage::new("zh-CN", false));
        languages.push(azul_css::system::SystemLanguage::new("zh-TW", false));
        languages.push(azul_css::system::SystemLanguage::new("ja-JP", false));
        languages.push(azul_css::system::SystemLanguage::new("ko-KR", false));
        languages.push(azul_css::system::SystemLanguage::new("ru-RU", false));
        languages.push(azul_css::system::SystemLanguage::new("pt-BR", false));
        languages.push(azul_css::system::SystemLanguage::new("pt-PT", false));
        
        // RTL defaults
        languages.push(azul_css::system::SystemLanguage::new("ar-SA", true));
        languages.push(azul_css::system::SystemLanguage::new("ar-AE", true));
        languages.push(azul_css::system::SystemLanguage::new("ar-EG", true));
        languages.push(azul_css::system::SystemLanguage::new("he-IL", true));
        languages.push(azul_css::system::SystemLanguage::new("fa-IR", true));
        languages.push(azul_css::system::SystemLanguage::new("ur-PK", true));
        languages.push(azul_css::system::SystemLanguage::new("ug-CN", true));
        
        Self {
            known_languages: languages,
        }
    }
}

/// Configuration for optional features, such as whether to enable logging or panic hooks
#[derive(Debug, Clone)]
#[repr(C)]
pub struct AppConfig {
    // Field order: decreasing alignment (the 8-aligned handles, vecs and
    // strings first, then the 4-byte enums, the 2-aligned
    // `remote_control`, the bools last), so this repr(C) struct carries no
    // padding. The autofix padding lint enforces it, and the api.json
    // struct_fields order must match (the field-order lint enforces THAT).
    /// Icon provider for the application.
    /// Register icons here before calling `App::run()`.
    /// Each window will clone this provider (cheap, Arc-based).
    pub icon_provider: crate::icon::IconProviderHandle,
    /// Font faces the application ships (`add_font`): every window's font
    /// manager registers them (`App::create` hands them to the layout
    /// engine), each covering exactly its cmap and standing at its family's
    /// place in a stack; the web backend serves them as `@font-face`.
    pub bundled_fonts: NamedFontVec,
    /// Configuration for how system fonts should be loaded.
    /// Default: `LoadAllSystemFonts` (scan all system fonts at startup)
    pub font_loading: FontLoadingConfig,
    /// Optional mock environment for CSS evaluation.
    ///
    /// When set, this overrides the auto-detected system properties (OS, theme, etc.)
    /// for CSS @-rules and dynamic selectors. This is useful for:
    /// - Testing OS-specific styles on a different platform
    /// - Screenshot testing with consistent environment
    /// - Previewing how the app looks on different systems
    ///
    /// Default: None (use auto-detected system properties)
    pub mock_css_environment: OptionCssMockEnvironment,
    /// System style detected at startup (theme, colors, fonts, etc.)
    ///
    /// This is detected once at `AppConfig::create()` and passed to all windows.
    /// You can override this after creation to use a custom system style,
    /// for example to test how your app looks on a different platform.
    pub system_style: SystemStyle,
    /// Component libraries registered at startup.
    ///
    /// Use `add_component()` to register individual components, or
    /// `add_component_library()` to register entire libraries.
    /// User-registered (and built-in) component libraries.
    ///
    /// The 52 built-in HTML elements are automatically registered by
    /// `AppConfig::create()` via `register_builtin_components`.
    /// Additional libraries can be added with `add_component_library`.
    pub component_libraries: ComponentLibraryVec,
    /// Registered routes mapping URL patterns to layout callbacks.
    ///
    /// Cross-platform: on desktop, the active route determines which layout
    /// callback runs. On web, routes map to HTTP endpoints and browser URLs.
    ///
    /// The first route (or `"/"`) is the default. Use `add_route()` to register.
    pub routes: RouteVec,
    /// System-animation configuration (scroll physics override, caret /
    /// selection tween hooks). See `SystemAnimations`.
    pub system_animations: SystemAnimations,
    /// Handler for E2E ops the engine does not implement, letting a scenario
    /// drive application-level actions ("now load the document") that the
    /// engine cannot express on the app's behalf.
    ///
    /// The default recognises nothing, so a scenario naming a custom op fails
    /// unless the app installed a handler.
    pub custom_e2e_op: crate::events::CustomE2eOpCallback,
    /// The app's own E2E commands, by name (`add_e2e_command`). A scenario
    /// op no engine op takes is looked up here first, then handed to
    /// `custom_e2e_op`. Every window of the app takes a copy at its creation.
    pub e2e_commands: crate::events::E2eCommandVec,
    /// Update configuration: manifest URL, requested mode, the running
    /// version. Drives `CallbackInfo::check_for_updates` and the
    /// `SysDialogType::UpdateVersion` dialog. Default: no manifest (checks
    /// disabled), `NotifyOnly`.
    pub updates: UpdateSettings,
    /// URL of the app's changelog in Markdown. The `UpdateVersion` dialog
    /// shows it before installing when a release carries no changelog link
    /// of its own.
    pub changelog_md: azul_css::OptionString,
    /// Support mailbox that problem reports (`SysDialogType::ReportProblem`)
    /// and manual crash reports go to. None = the `ReportProblem` dialog saves
    /// reports to disk instead of mailing them.
    pub report_problem: OptionEmailAddress,
    /// Configuration for localization, tracking known languages.
    pub localization: LocalizationConfig,
    /// The app's Fluent translations: one `(locale, .ftl source)` pair per
    /// entry, e.g. `("de", <the text of the app's de.ftl>)`. Every window
    /// translates the `AzString::tr` keys of its DOM with them. Default: none
    /// (keys render as written).
    pub fluent_locales: StringPairVec,
    /// The APP-LEVEL notification handler: receives every notification event
    /// that no notification callback owns - a tap on a notification posted by
    /// an earlier run of the app (the cold launch that is the normal case on
    /// iOS and Android, a relaunch from macOS's Notification Center), and the
    /// events of a notification posted without `Notification::with_callback`.
    /// Inside it `CallbackInfo::get_notification_event` says what happened,
    /// and the event's `payload` which notification it was.
    ///
    /// Default: `None` - such events are dropped, as before.
    pub notification_handler: crate::notification::OptionNotificationCallback,
    /// App-level global hotkeys held whatever the state - a tray utility's
    /// summon key. Grabbed when `run()` starts, owned by no window: a press
    /// runs against the most recently focused window (the tray-only stub in
    /// a windowless app). A window's `layout()` declaring the same
    /// accelerator takes precedence. See `add_global_hotkey`.
    pub global_hotkeys: crate::global_hotkey::GlobalHotkeyCallbackDataVec,
    /// App-level global hotkeys DERIVED from the app's state, for an app
    /// with no `layout()` (tray-only, background) or hotkeys that belong to
    /// no window. Declared on top of `global_hotkeys`; see
    /// `GlobalHotkeysCallbackType` for when it runs.
    pub global_hotkeys_callback: crate::global_hotkey::OptionGlobalHotkeysCallback,
    /// The app THEME the app starts in: `"flat"` (the default,
    /// `azul_css::dynamic_selector::DEFAULT_APP_THEME`), `"flora"`, later
    /// `"native"` and user themes. `@theme(<name>)` blocks - every widget
    /// carries one per theme it knows - apply only while their name is the
    /// app's theme; `@theme(light)` / `@theme(dark)` stay the light / dark
    /// mode (`mode`), which this does not touch.
    ///
    /// Switch it at runtime with `CallbackInfo::set_theme`: every window's
    /// DOM is RECREATED (`layout()` runs again, `RelayoutReason::ThemeChange`),
    /// because a theme may change a widget's structure - unlike the mode,
    /// which only repaints. `CallbackInfo::get_theme` and
    /// `LayoutCallbackInfo::get_theme` read it back.
    ///
    /// 8-aligned (a string), so it sits with the other 8-aligned fields.
    pub theme: AzString,
    /// Reverse-DNS id of the app (`org.example.Editor`): the Windows toast
    /// AUMID (and the COM activator derived from it), the freedesktop
    /// `desktop-entry` hint, and the default Wayland `app_id` / X11
    /// `WM_CLASS`. macOS, iOS and Android keep the id their bundle / package
    /// declares, and a Flatpak its `FLATPAK_ID`; a different `app_id` there
    /// is logged as a warning. Set the same string as the bundle's
    /// `[package.metadata.bundle] identifier`, which the build tools
    /// (`azul-doc bundle macos`, `azul-doc mobile build`) default to.
    ///
    /// Empty (the default): not declared - the id is the platform's
    /// declaration, else `com.azul.<executable name>`. Read once, when the
    /// `App` is created.
    ///
    /// 8-aligned (a string), so it sits with the other 8-aligned fields.
    pub app_id: AzString,
    /// The typeface the app sets its theme in, a CSS `font-family` list
    /// (`"Calmet UI", "EB Garamond"`): the theme's widgets set their words
    /// and capitals in it, the theme's own faces after it for the characters
    /// it lacks. Empty (the default): the theme's own face (EB Garamond for
    /// flora). Register a face the app ships with `add_font`.
    ///
    /// 8-aligned (a string), so it sits with the other 8-aligned fields.
    pub theme_font: AzString,
    /// The certificate authorities every TLS connection of the app trusts that does not name
    /// its own (`TrustRoots::app_default`, the default of every HTTP, database and iroh
    /// config): the public roots (the default), a pinned set, and the roots it distrusts.
    /// `App::create` makes it the app's set; a connection's own config still overrides it.
    ///
    /// 8-aligned (two vecs), so it sits with the other 8-aligned fields.
    pub trust_roots: crate::tls::TrustRoots,
    /// The app's MODE: `None` (the default, "system") follows the desktop's
    /// light / dark setting, and every change of it; `Some(mode)` pins every
    /// window of the app to light or dark, whatever the desktop says. Not
    /// the app theme (`theme`).
    ///
    /// Switch it at runtime with `CallbackInfo::set_mode` (every window, and
    /// every window opened later); `CallbackInfo::get_mode` reads the choice
    /// back, `get_resolved_mode` the light / dark it gives. A switch is a
    /// restyle - colours only, the DOM is kept - unless a `layout()` read the
    /// mode (`LayoutCallbackInfo::get_mode`), which then runs again
    /// (`RelayoutReason::ModeChange`). The `AZ_THEME=light|dark` environment
    /// pin (screenshots, CI) outranks this; this outranks a window's own
    /// `WindowCreateOptions::theme`.
    ///
    /// 8 bytes, 4-aligned: it sits with the 4-byte enums below (a 4-byte
    /// `repr(C)` enum here would leave 4 bytes of tail padding).
    pub mode: crate::window::OptionDarkLightMode,
    /// The app's one light (`crate::light`): where the light every window's
    /// materials, bevels, cursor sheen and light-following shadows come from.
    /// Default: the sun at the top right, low (azimuth 45, elevation 36).
    /// Published when the app starts; `CallbackInfo::set_app_light` moves it
    /// for every window.
    ///
    /// 16 bytes, 4-aligned: it sits with the 4-byte enums.
    pub light: crate::light::Light,
    /// What makes a node of a rebuilt DOM another node, which unmounts and
    /// drops its state, focus and scroll. Default: React's rules - the same
    /// type at the same place among its siblings, or the same explicit key,
    /// is the same node, whatever its classes and its CSS id say. Every
    /// window takes it when it is created.
    ///
    /// 8 bytes, 4-aligned: it sits with the 4-byte enums.
    pub node_identity: crate::diff::NodeIdentityConfig,
    /// If enabled, logs error and info messages.
    ///
    /// Default is `LevelFilter::Error` to log all errors by default
    pub log_level: AppLogLevel,
    /// NATURAL SCROLLING (9b-ii-b-i-a; USER RULING 2026-09-04: a field here,
    /// default off, the app enables it or loads the system's setting).
    ///
    /// The engine's own scroll sign: `Disabled` never flips a delta, `Enabled`
    /// flips every wheel / trackpad delta (in-app natural scrolling regardless
    /// of the OS), `System` reads the platform's preference at startup and
    /// keeps it readable (`CallbackInfo::get_natural_scroll`) - without a
    /// second flip, because every desktop platform already applies the user's
    /// preference to the deltas it hands over (macOS, the Windows precision
    /// touchpad, libinput on Wayland and X11); flipping again would undo it.
    /// Where the platform reports nothing the answer is unknown and `System`
    /// behaves as `Disabled`.
    pub natural_scroll: NaturalScroll,
    /// Determines what happens when all windows are closed.
    /// Default: `EndProcess` (terminate when last window closes).
    pub termination_behavior: AppTerminationBehavior,
    /// How the text of every window of the app is anti-aliased by the CPU
    /// renderer. The `AppConfig::create` of the C API and of the `azul` crate (the dll's) fills it
    /// from the environment (`TextAntialiasing::from_lookup`: `AZ_TEXT_AA` and the `AZ_LCD_*`
    /// variables), which is the one time those are read; `azul_core`'s own `create` leaves the
    /// default, and an app that sets it decides for itself.
    pub text_antialiasing: TextAntialiasing,
    /// Configuration for the debug server and remote control capabilities.
    pub remote_control: RemoteControlConfig,
    /// If the app crashes / panics, a window with a message box pops up.
    /// Setting this to `false` disables the popup box.
    pub enable_visual_panic_hook: bool,
    /// If this is set to `true` (the default), a backtrace + error information
    /// gets logged to stdout and the logging file (only if logging is enabled).
    pub enable_logging_on_panic: bool,
    /// Whether Ctrl+wheel is synthesized into a pinch gesture. Default `true`.
    ///
    /// A Windows PRECISION TOUCHPAD does not deliver pinch through
    /// `WM_GESTURE` - that message is the touchSCREEN path. A touchpad reports
    /// pinch as Ctrl+`WM_MOUSEWHEEL`, which is the same thing every browser
    /// zooms on, so synthesizing a pinch from it is what makes pinch-to-zoom
    /// work on the overwhelming majority of Windows laptops.
    ///
    /// The cost of that is a real MOUSE with a real Ctrl key produces the same
    /// message, and cannot be told apart from a touchpad at this layer - so an
    /// app where Ctrl+wheel means something else (a CAD zoom step, a font-size
    /// nudge) receives a pinch it did not want. Setting this to `false` turns
    /// the synthesis off and leaves Ctrl+wheel as a plain wheel event with the
    /// Ctrl modifier set, which such an app can read directly.
    ///
    /// Windows and macOS. On a Mac a trackpad pinches by itself
    /// (`magnifyWithEvent:`), but a mouse has no other zoom gesture, and
    /// Ctrl + scroll is what browsers zoom on there too: a wheel notch is a
    /// pinch of its own, a trackpad's Ctrl + two-finger scroll one pinch from
    /// the fingers down to their lift. Wayland reports real pinch gestures,
    /// so nothing is inferred there.
    pub synthesize_pinch_from_ctrl_wheel: bool,
    /// Whether the app publishes itself to the OS as a media player.
    /// Default `false`.
    ///
    /// On Linux the desktop environment usually GRABS the media keys, so
    /// `XF86AudioPlay` and friends never reach the application as keysyms at
    /// all (the 9h-i table only sees them when nothing grabbed them). The
    /// transport in that case is MPRIS over D-Bus: the desktop calls
    /// `Play`/`Pause`/`Next` on whatever players are registered, and azul
    /// turns those calls back into ordinary `VirtualKeyCode` presses.
    ///
    /// OFF by default because registering has a VISIBLE side effect: the app
    /// appears in the desktop's media controls (GNOME's system menu, KDE's
    /// media applet) as a player. That is correct for a music app and wrong
    /// for a text editor, and no engine-side signal distinguishes them - so
    /// the app says which it is.
    ///
    /// macOS is the same bargain under a different name: `MPRemoteCommandCenter`
    /// delivers the media keys, but only to the app the system considers "now
    /// playing", so registering puts the app in Control Center and the Now
    /// Playing widget.
    ///
    /// Ignored on Windows, which delivers media keys as `WM_APPCOMMAND` to the
    /// focused window and publishes nothing.
    pub expose_system_media_controls: bool,
}

impl AppConfig {
    /// Registers an automated test/debug command handler under `name` with schema `op_def` (replaces any earlier command with the same name).
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `op_def` - Op def parameter (`Json`, passed as `Json`).
    /// * `callback` - Callback of type `E2eCommandCallbackType` invoked by `AppConfig::add_e2e_command` (`E2eCommandCallbackType` callback wrapper).
    pub fn add_e2e_command(
        &mut self,
        name: AzString,
        op_def: crate::json::Json,
        callback: crate::events::CoreE2eCommandCallback,
    ) {
        let mut list = self.e2e_commands.clone().into_library_owned_vec();
        list.retain(|command| command.name.as_str() != name.as_str());
        list.push(crate::events::E2eCommand {
            name,
            op_def,
            callback,
        });
        self.e2e_commands = crate::events::E2eCommandVec::from_vec(list);
    }

    /// Registers an application-wide `hotkey` that invokes `callback` with `data`, replacing any earlier entry for the same shortcut.
    ///
    /// # Arguments
    ///
    /// * `hotkey` - Global keyboard shortcut definition (`GlobalHotkey`) (for example Ctrl+Shift+K).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `AppConfig::add_global_hotkey` (`CallbackType` callback wrapper).
    pub fn add_global_hotkey<C: Into<crate::callbacks::CoreCallback>>(
        &mut self,
        hotkey: crate::global_hotkey::GlobalHotkey,
        data: RefAny,
        callback: C,
    ) {
        let mut list = self.global_hotkeys.clone().into_library_owned_vec();
        list.retain(|declared| declared.hotkey != hotkey);
        list.push(crate::global_hotkey::GlobalHotkeyCallbackData::create(
            hotkey,
            data,
            callback.into(),
        ));
        self.global_hotkeys = crate::global_hotkey::GlobalHotkeyCallbackDataVec::from_vec(list);
    }

    /// Sets a callback (`GlobalHotkeysCallbackType`) that derives app-wide global hotkeys from application state.
    ///
    /// # Arguments
    ///
    /// * `cb` - Callback of type `GlobalHotkeysCallbackType` invoked by `AppConfig::with_global_hotkeys_callback` (`GlobalHotkeysCallbackType` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `AppConfig` with `global hotkeys callback` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_global_hotkeys_callback<C: Into<crate::global_hotkey::GlobalHotkeysCallback>>(
        mut self,
        cb: C,
    ) -> Self {
        self.set_global_hotkeys_callback(cb);
        self
    }

    /// In-place version of `with_global_hotkeys_callback`.
    ///
    /// # Arguments
    ///
    /// * `cb` - Callback of type `GlobalHotkeysCallbackType` invoked by `AppConfig::set_global_hotkeys_callback` (`GlobalHotkeysCallbackType` callback wrapper).
    pub fn set_global_hotkeys_callback<C: Into<crate::global_hotkey::GlobalHotkeysCallback>>(
        &mut self,
        cb: C,
    ) {
        self.global_hotkeys_callback =
            crate::global_hotkey::OptionGlobalHotkeysCallback::Some(cb.into());
    }

    /// Pins the app to light or dark mode (`Some(mode)`), or follows the system setting (`None`, the default).
    /// See `mode`; switch at runtime with `CallbackInfo::set_mode`.
    ///
    /// # Arguments
    ///
    /// * `mode` - Optional `OptionDarkLightMode` specifying mode (pass `None` to use the default or omit).
    ///
    /// # Returns
    ///
    /// Updated `AppConfig` with `mode` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_mode(mut self, mode: crate::window::OptionDarkLightMode) -> Self {
        self.set_mode(mode);
        self
    }

    /// In-place version of `with_mode`.
    ///
    /// # Arguments
    ///
    /// * `mode` - Optional `OptionDarkLightMode` specifying mode (pass `None` to use the default or omit).
    pub const fn set_mode(&mut self, mode: crate::window::OptionDarkLightMode) {
        self.mode = mode;
    }

    /// Returns the config whose windows anti-alias their text as `settings` say
    /// (see `text_antialiasing`).
    ///
    /// # Arguments
    ///
    /// * `settings` - Settings parameter (`TextAntialiasing`, passed as `TextAntialiasing`).
    ///
    /// # Returns
    ///
    /// Updated `AppConfig` with `text antialiasing` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_text_antialiasing(mut self, settings: TextAntialiasing) -> Self {
        self.set_text_antialiasing(settings);
        self
    }

    /// In-place version of `with_text_antialiasing`.
    ///
    /// # Arguments
    ///
    /// * `settings` - Settings parameter (`TextAntialiasing`, passed as `TextAntialiasing`).
    pub const fn set_text_antialiasing(&mut self, settings: TextAntialiasing) {
        self.text_antialiasing = settings;
    }

    /// Starts the application in the named theme (`"flat"`, `"flora"`, etc.); see `theme` and `CallbackInfo::set_theme`.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    ///
    /// # Returns
    ///
    /// Updated `AppConfig` with `theme` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_theme(mut self, name: AzString) -> Self {
        self.set_theme(name);
        self
    }

    /// In-place version of `with_theme`.
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    pub fn set_theme(&mut self, name: AzString) {
        self.theme = name;
    }

    /// Set the theme's words and capitals in `families`, a CSS `font-family`
    /// list (see `theme_font`).
    ///
    /// # Arguments
    ///
    /// * `families` - Families string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Updated `AppConfig` with `theme font` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_theme_font(mut self, families: AzString) -> Self {
        self.set_theme_font(families);
        self
    }

    /// In-place version of `with_theme_font`.
    ///
    /// # Arguments
    ///
    /// * `families` - Families string (for example `"Hello"`).
    pub fn set_theme_font(&mut self, families: AzString) {
        self.theme_font = families;
    }

    /// Sets default TLS trust roots for all app connections unless overridden per request config (see `trust_roots`).
    ///
    /// # Arguments
    ///
    /// * `trust_roots` - Trust roots parameter (`TrustRoots`, passed as `TrustRoots`).
    ///
    /// # Returns
    ///
    /// Updated `AppConfig` with `trust roots` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_trust_roots(mut self, trust_roots: crate::tls::TrustRoots) -> Self {
        self.set_trust_roots(trust_roots);
        self
    }

    /// In-place version of `with_trust_roots`.
    ///
    /// # Arguments
    ///
    /// * `trust_roots` - Trust roots parameter (`TrustRoots`, passed as `TrustRoots`).
    pub fn set_trust_roots(&mut self, trust_roots: crate::tls::TrustRoots) {
        self.trust_roots = trust_roots;
    }

    /// Light every window of the app with `light` (see `light`).
    ///
    /// # Arguments
    ///
    /// * `light` - Light parameter (`Light`, passed as `Light`).
    ///
    /// # Returns
    ///
    /// Updated `AppConfig` with `light` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_light(mut self, light: crate::light::Light) -> Self {
        self.light = light;
        self
    }

    /// In-place version of `with_light`.
    ///
    /// # Arguments
    ///
    /// * `light` - Light parameter (`Light`, passed as `Light`).
    pub const fn set_light(&mut self, light: crate::light::Light) {
        self.light = light;
    }

    /// Sets the reverse-DNS application identifier (such as `org.example.Editor`) used for platform window classes, desktop entries, and notifications.
    ///
    /// # Arguments
    ///
    /// * `app_id` - App id string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Updated `AppConfig` with `app id` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_app_id(mut self, app_id: AzString) -> Self {
        self.set_app_id(app_id);
        self
    }

    /// In-place `with_app_id`.
    ///
    /// # Arguments
    ///
    /// * `app_id` - App id string (for example `"Hello"`).
    pub fn set_app_id(&mut self, app_id: AzString) {
        self.app_id = app_id;
    }

    /// Registers a TrueType or OpenType font face (`bytes`) under CSS `family` name across all windows (installed system copies take precedence).
    ///
    /// # Arguments
    ///
    /// * `family` - Family string (for example `"Hello"`).
    /// * `bytes` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    pub fn add_font(&mut self, family: AzString, bytes: U8Vec) {
        let empty = NamedFontVec::from_const_slice(&[]);
        let mut fonts = core::mem::replace(&mut self.bundled_fonts, empty).into_library_owned_vec();
        fonts.push(NamedFont::new(family, bytes));
        self.bundled_fonts = NamedFontVec::from_vec(fonts);
    }

    /// `add_font` for a builder chain.
    ///
    /// # Arguments
    ///
    /// * `family` - Family string (for example `"Hello"`).
    /// * `bytes` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    ///
    /// # Returns
    ///
    /// Updated `AppConfig` with `font` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_font(mut self, family: AzString, bytes: U8Vec) -> Self {
        self.add_font(family, bytes);
        self
    }

    /// `AppConfig::create` of the C API and of the `azul` crate (api.json names this function).
    ///
    /// The config of `azul_core::resources::AppConfig::create`, which reads no environment, with the
    /// default text anti-aliasing replaced by what `AZ_TEXT_AA` and the `AZ_LCD_*` variables of the
    /// process environment ask for. An app that sets it afterwards decides for itself. It runs
    /// before `App::create`, so it makes a reader of its own (`ProcessEnv::new`).
    ///
    /// # Returns
    ///
    /// A newly constructed `AppConfig` instance ready for configuration or use.
    #[must_use]
    pub fn create() -> Self {
        let log_level = AppLogLevel::Error;
        let icon_provider = crate::icon::IconProviderHandle::new();
        let bundled_fonts = NamedFontVec::from_const_slice(&[]);
        let font_loading = FontLoadingConfig::default();
        let system_style = SystemStyle::detect();
        let mut s = Self {
            log_level,
            enable_visual_panic_hook: true,
            enable_logging_on_panic: true,
            termination_behavior: AppTerminationBehavior::default(),
            // The default; the environment's choice (`AZ_TEXT_AA`, ...) is put on by the dll's
            // `AppConfig::create` (`TextAntialiasing::from_lookup`).
            text_antialiasing: TextAntialiasing::default(),
            icon_provider,
            bundled_fonts,
            font_loading,
            mock_css_environment: OptionCssMockEnvironment::None,
            system_style,
            component_libraries: ComponentLibraryVec::from_const_slice(&[]),
            routes: RouteVec::from_const_slice(&[]),
            system_animations: SystemAnimations::default(),
            // ON by default: a precision touchpad is how most Windows laptops
            // pinch, and without this they cannot pinch at all.
            synthesize_pinch_from_ctrl_wheel: true,
            // OFF (user ruling): the app enables it or asks for the system's.
            natural_scroll: NaturalScroll::Disabled,
            // OFF: publishing a media player is visible in the desktop UI.
            expose_system_media_controls: false,
            remote_control: RemoteControlConfig::default(),
            custom_e2e_op: crate::events::CustomE2eOpCallback::default(),
            e2e_commands: crate::events::E2eCommandVec::from_const_slice(&[]),
            updates: UpdateSettings::default(),
            changelog_md: azul_css::OptionString::None,
            report_problem: OptionEmailAddress::None,
            localization: LocalizationConfig::default(),
            fluent_locales: StringPairVec::from_const_slice(&[]),
            notification_handler: crate::notification::OptionNotificationCallback::None,
            // None: an app declares its global hotkeys (here, or from state).
            global_hotkeys: crate::global_hotkey::GlobalHotkeyCallbackDataVec::from_const_slice(
                &[],
            ),
            global_hotkeys_callback: crate::global_hotkey::OptionGlobalHotkeysCallback::None,
            // Today's look; `native` becomes the default by changing the
            // one constant.
            theme: AzString::from_const_str(azul_css::dynamic_selector::DEFAULT_APP_THEME),
            // Not declared: the platform's id, else the executable's.
            app_id: AzString::from_const_str(""),
            // The theme's own face.
            theme_font: AzString::from_const_str(""),
            // The public web PKI until the app hardens it.
            trust_roots: crate::tls::TrustRoots::public_roots(),
            // Follow the desktop.
            mode: crate::window::OptionDarkLightMode::None,
            light: crate::light::Light::DEFAULT,
            // React's rules.
            node_identity: crate::diff::NodeIdentityConfig::default(),
        };
        // Dogfood: register the 52 built-in HTML elements via the
        // same `add_component_library` API that users call.
        // Annotated binding coerces the fn item to the fn-pointer type that
        // `Into<RegisterComponentLibraryFn>` is implemented for (no `as` cast).
        // The builtin elements render through the XML loader, which reads
        // their CSS: without the CSS parser there are none.
        #[cfg(feature = "css_parser")]
        {
            let register_builtin: crate::xml::RegisterComponentLibraryFnType =
                crate::xml::register_builtin_components;
            s.add_component_library(AzString::from_const_str("builtin"), register_builtin);
        }
        s
    }

    /// Create config with a mock CSS environment for testing
    ///
    /// This allows you to simulate how your app would look on a different OS,
    /// with a different theme, language, or accessibility settings.
    ///
    /// # Example
    /// ```rust
    /// # use azul_core::resources::{AppConfig, CssMockEnvironment};
    /// # use azul_css::dynamic_selector::{OsCondition, OptionOsCondition};
    /// # use azul_css::system::{DarkLightMode, OptionDarkLightMode};
    /// let config = AppConfig::create()
    ///     .with_mock_environment(CssMockEnvironment {
    ///         os: OptionOsCondition::Some(OsCondition::Linux),
    ///         mode: OptionDarkLightMode::Some(DarkLightMode::Dark),
    ///         ..Default::default()
    ///     });
    /// ```
    #[must_use]
    pub fn with_mock_environment(mut self, env: CssMockEnvironment) -> Self {
        self.mock_css_environment = OptionCssMockEnvironment::Some(env);
        self
    }

    /// Install the app-level notification handler (see
    /// `AppConfig::notification_handler`), replacing any earlier one.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `CallbackType` invoked by `AppConfig::set_notification_handler` (`CallbackType` callback wrapper).
    pub fn set_notification_handler<I: Into<crate::callbacks::CoreCallback>>(
        &mut self,
        data: RefAny,
        callback: I,
    ) {
        self.notification_handler = crate::notification::OptionNotificationCallback::Some(
            crate::notification::NotificationCallback {
                refany: data,
                callback: callback.into(),
            },
        );
    }

    /// Register a single component into a named library.
    ///
    /// Calls `register_fn` immediately and adds the returned `ComponentDef`
    /// to the library named `library`. If no library with that name exists,
    /// a new one is created. If a component with the same `id.name` already
    /// exists in the library, it is replaced.
    ///
    /// # C API
    /// ```c
    /// AzAppConfig_addComponent(&config, AzString_fromConstStr("mylib"), my_register_fn);
    /// ```
    pub fn add_component<R: Into<RegisterComponentFn>>(
        &mut self,
        library: AzString,
        register_fn: R,
    ) {
        let register_fn = register_fn.into();
        // direct-cb-call: a registration function runs right here, inside this
        // call, and carries no context.
        let component = (register_fn.cb)();
        let empty_libs = ComponentLibraryVec::from_const_slice(&[]);
        let mut libs =
            core::mem::replace(&mut self.component_libraries, empty_libs).into_library_owned_vec();

        if let Some(existing_lib) = libs
            .iter_mut()
            .find(|l| l.name.as_str() == library.as_str())
        {
            let empty_comps = ComponentDefVec::from_const_slice(&[]);
            let mut comps = core::mem::replace(&mut existing_lib.components, empty_comps)
                .into_library_owned_vec();
            if let Some(ec) = comps
                .iter_mut()
                .find(|c| c.id.name.as_str() == component.id.name.as_str())
            {
                *ec = component;
            } else {
                comps.push(component);
            }
            existing_lib.components = ComponentDefVec::from_vec(comps);
        } else {
            libs.push(ComponentLibrary {
                name: library,
                version: AzString::from_const_str("1.0.0"),
                description: AzString::from_const_str(""),
                components: ComponentDefVec::from_vec(alloc::vec![component]),
                exportable: true,
                modifiable: true,
                data_models: crate::xml::ComponentDataModelVec::from_const_slice(&[]),
                enum_models: crate::xml::ComponentEnumModelVec::from_const_slice(&[]),
            });
        }

        self.component_libraries = ComponentLibraryVec::from_vec(libs);
    }

    /// Registers a named component library by invoking `register_fn` once (replacing any existing library with the same name).
    ///
    /// # Arguments
    ///
    /// * `name` - Identifier or symbolic name string (for example `"main"`).
    /// * `register_fn` - Register fn parameter (`RegisterComponentLibraryFnType`, passed as `RegisterComponentLibraryFnType`).
    pub fn add_component_library<R: Into<RegisterComponentLibraryFn>>(
        &mut self,
        name: AzString,
        register_fn: R,
    ) {
        let register_fn = register_fn.into();
        let mut library = register_fn.invoke();
        library.name = name;

        let empty_libs = ComponentLibraryVec::from_const_slice(&[]);
        let mut libs =
            core::mem::replace(&mut self.component_libraries, empty_libs).into_library_owned_vec();
        if let Some(existing) = libs
            .iter_mut()
            .find(|l| l.name.as_str() == library.name.as_str())
        {
            *existing = library;
        } else {
            libs.push(library);
        }

        self.component_libraries = ComponentLibraryVec::from_vec(libs);
    }

    /// Registers a route mapping a URL pattern to a layout callback; the first route (or `/`) is the initial route.
    /// Registering the same pattern again replaces the previous entry. Switch active routes with `CallbackInfo::switch_route`.
    ///
    /// # Arguments
    ///
    /// * `pattern` - URL or match pattern string (for example `"/settings/:id"`).
    /// * `layout_callback` - Callback of type `LayoutCallback` invoked by `AppConfig::add_route` (`LayoutCallback` callback wrapper).
    pub fn add_route<P: Into<AzString>, L: Into<LayoutCallback>>(
        &mut self,
        pattern: P,
        layout_fn: L,
    ) {
        let route = Route {
            pattern: pattern.into(),
            layout_callback: layout_fn.into(),
        };
        let empty = RouteVec::from_const_slice(&[]);
        let mut routes = core::mem::replace(&mut self.routes, empty).into_library_owned_vec();
        // Replace existing route with the same pattern
        if let Some(existing) = routes
            .iter_mut()
            .find(|r| r.pattern.as_str() == route.pattern.as_str())
        {
            *existing = route;
        } else {
            routes.push(route);
        }
        self.routes = RouteVec::from_vec(routes);
    }

    /// Find the route matching a given URL path.
    ///
    /// Returns the matched `Route` and a `RouteMatch` with extracted parameters.
    #[must_use]
    pub fn match_route_for_path(&self, path: &str) -> Option<(&Route, RouteMatch)> {
        let mut best_match: Option<(&Route, RouteMatch, usize)> = None;

        for route in self.routes.as_ref() {
            if let Some(m) = match_route(route.pattern.as_str(), path) {
                // Specificity: number of exact static segments
                let specificity = route
                    .pattern
                    .as_str()
                    .split('/')
                    .filter(|s| !s.is_empty())
                    .filter(|s| !s.starts_with(':'))
                    .count();

                if let Some((_, _, best_spec)) = best_match {
                    if specificity > best_spec {
                        best_match = Some((route, m, specificity));
                    }
                } else {
                    best_match = Some((route, m, specificity));
                }
            }
        }

        best_match.map(|(r, m, _)| (r, m))
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self::create()
    }
}

/// How glyph coverage becomes pixels (see `TextAntialiasing`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum TextAntialiasMode {
    /// What the platform's own text does: LCD subpixel on a desktop, grayscale
    /// on a phone or tablet, whose panel rotates and often has no RGB stripes.
    PlatformDefault,
    /// RGB subpixel anti-aliasing, the stripes blended in linear light.
    Lcd,
    /// RGB subpixel anti-aliasing with the blend from before the linear one,
    /// kept so that a rendering difference can be told apart from the blend.
    LcdLegacy,
    /// One coverage value per pixel: no colour fringes, and the right choice
    /// for a picture that is saved, scaled or printed.
    Grayscale,
    /// No anti-aliasing: coverage is cut at one half. For comparing a layout
    /// with another renderer's, not for showing to users.
    Aliased,
}

/// How the CPU renderer anti-aliases text: `AppConfig::text_antialiasing`.
///
/// These used to be environment variables that the rasteriser looked up when
/// it first drew text. They are read in one place now, `from_lookup`, by
/// the dll when it creates an app (`AzAppConfig_create`) from the environment it read at
/// the start, and passed down from the config to each window.
/// `AppConfig::create` itself reads no environment: it takes `default`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct TextAntialiasing {
    /// Subpixel, grayscale or aliased.
    pub mode: TextAntialiasMode,
    /// Linear LCD blend: how far the stripes of a pixel are pulled together,
    /// 0 (free, the default) to 255 (as good as grayscale).
    pub lcd_contrast: u8,
    /// Linear LCD blend: the limit on how far a stripe may differ from its
    /// neighbours, 0 for none (the default).
    pub lcd_chroma_limit: u8,
    /// Linear LCD blend: the gamma applied to coverage, 220 by default.
    pub lcd_coverage_gamma: u8,
    /// Whether LCD text over a uniform background is drawn from pre-blended
    /// glyph tiles. `false` is a diagnostic that takes the slow path always.
    pub lcd_pretile: bool,
}

impl Default for TextAntialiasing {
    /// The platform's default mode with the default blend: what an app gets
    /// when neither it nor the environment says anything.
    fn default() -> Self {
        Self {
            mode: TextAntialiasMode::PlatformDefault,
            lcd_contrast: 0,
            lcd_chroma_limit: 0,
            lcd_coverage_gamma: 220,
            lcd_pretile: true,
        }
    }
}

impl TextAntialiasing {
    /// Grayscale text with the default blend.
    #[must_use]
    pub fn grayscale() -> Self {
        Self {
            mode: TextAntialiasMode::Grayscale,
            ..Self::default()
        }
    }

    /// [`TextAntialiasing::from_lookup`] (`crate::settings`: `AZ_TEXT_AA`, `AZ_LCD_BLEND`, the
    /// `AZ_LCD_*`) with the variables looked up by `var`.
    #[must_use]
    pub fn from_vars(var: impl Fn(&str) -> Option<alloc::string::String>) -> Self {
        Self::from_lookup(&var)
    }
}

/// How the engine treats scroll direction (9b-ii-b-i-a) - see
/// `AppConfig::natural_scroll`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum NaturalScroll {
    /// Never flip a delta in the engine. The OS's own preference, if the user
    /// set one, still reaches the app in the deltas.
    #[default]
    Disabled,
    /// Flip every wheel and trackpad delta in the engine.
    Enabled,
    /// Read the platform's preference at startup and keep it readable; no
    /// engine flip, since the platform already applied it to the deltas.
    System,
}

/// Severity threshold controlling diagnostic log output in `AppConfig`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum AppLogLevel {
    /// Disable all framework log output.
    Off,
    /// Emit only fatal or recoverable error logs.
    Error,
    /// Emit warnings and errors.
    Warn,
    /// Emit high-level lifecycle messages, warnings, and errors.
    Info,
    /// Emit detailed diagnostic logs suitable for debugging.
    Debug,
    /// Emit verbose frame-by-frame trace logging.
    Trace,
}

/// Metadata (but not storage) describing an image In `WebRender`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct ImageDescriptor {
    /// Format of the image data.
    pub format: RawImageFormat,
    /// Width and height of the image data, in pixels.
    pub width: usize,
    /// Image height in physical pixels.
    pub height: usize,
    /// The number of bytes from the start of one row to the next. If non-None,
    /// `compute_stride` will return this value, otherwise it returns
    /// `width * bpp`. Different source of images have different alignment
    /// constraints for rows, so the stride isn't always equal to width * bpp.
    pub stride: OptionI32,
    /// Offset in bytes of the first pixel of this image in its backing buffer.
    /// This is used for tiling, wherein `WebRender` extracts chunks of input images
    /// in order to cache, manipulate, and render them individually. This offset
    /// tells the texture upload machinery where to find the bytes to upload for
    /// this tile. Non-tiled images generally set this to zero.
    pub offset: i32,
    /// Various bool flags related to this descriptor.
    pub flags: ImageDescriptorFlags,
}

/// Various flags that are part of an image descriptor.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct ImageDescriptorFlags {
    /// Whether this image is opaque, or has an alpha channel. Avoiding blending
    /// for opaque surfaces is an important optimization.
    pub is_opaque: bool,
    /// Whether to allow the driver to automatically generate mipmaps. If images
    /// are already downscaled appropriately, mipmap generation can be wasted
    /// work, and cause performance problems on some cards/drivers.
    ///
    /// See <https://github.com/servo/webrender/pull/2555>/
    pub allow_mipmaps: bool,
}

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IdNamespace(pub u32);

impl ::core::fmt::Display for IdNamespace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "IdNamespace({})", self.0)
    }
}

impl ::core::fmt::Debug for IdNamespace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

/// Channel order and bit-depth encoding for raw image buffers and GPU textures.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum RawImageFormat {
    /// Single 8-bit unsigned red/luminance channel (`1` byte per pixel).
    R8,
    /// Two 8-bit unsigned channels (`R`, `G`; `2` bytes per pixel).
    RG8,
    /// Three 8-bit unsigned color channels (`R`, `G`, `B`; `3` bytes per pixel).
    RGB8,
    /// Four 8-bit unsigned channels (`R`, `G`, `B`, `A`; `4` bytes per pixel).
    RGBA8,
    /// Single 16-bit unsigned channel (`2` bytes per pixel).
    R16,
    /// Two 16-bit unsigned channels (`R`, `G`; `4` bytes per pixel).
    RG16,
    /// Three 16-bit unsigned channels (`R`, `G`, `B`; `6` bytes per pixel).
    RGB16,
    /// Four 16-bit unsigned channels (`R`, `G`, `B`, `A`; `8` bytes per pixel).
    RGBA16,
    /// Three 8-bit channels in blue-green-red order (`3` bytes per pixel).
    BGR8,
    /// Four 8-bit channels in blue-green-red-alpha order (`4` bytes per pixel).
    BGRA8,
    /// Three 32-bit float HDR channels (`R`, `G`, `B`; `12` bytes per pixel).
    RGBF32,
    /// Four 32-bit float HDR channels (`R`, `G`, `B`, `A`; `16` bytes per pixel).
    RGBAF32,
    /// NV12 (4:2:0 YCbCr in two planes): a full-size 8-bit Y (luma) plane,
    /// then a plane of interleaved Cb,Cr byte pairs, one pair per 2x2 block
    /// (`ceil(w / 2) x ceil(h / 2)` pairs). Rec.601 matrix, video range
    /// (Y 16..235, Cb/Cr 16..240). The format cameras and hardware video
    /// decoders produce: the GPU converts it in its shader, the CPU
    /// rasterizer converts only the rows it paints.
    NV12Rec601Video,
    /// NV12 with the Rec.601 matrix and the full 0..255 range.
    NV12Rec601Full,
    /// NV12 with the Rec.709 (HD) matrix and video range.
    NV12Rec709Video,
    /// NV12 with the Rec.709 (HD) matrix and the full 0..255 range.
    NV12Rec709Full,
}

impl RawImageFormat {
    /// Whether this is one of the two-plane NV12 formats.
    #[must_use]
    pub const fn is_nv12(self) -> bool {
        matches!(
            self,
            Self::NV12Rec601Video | Self::NV12Rec601Full | Self::NV12Rec709Video | Self::NV12Rec709Full
        )
    }

    /// For an NV12 format: its samples use the full 0..255 range (else the
    /// video range, Y 16..235). `false` for every other format.
    #[must_use]
    pub const fn is_full_range(self) -> bool {
        matches!(self, Self::NV12Rec601Full | Self::NV12Rec709Full)
    }

    /// For an NV12 format: it uses the Rec.709 matrix (else Rec.601).
    /// `false` for every other format.
    #[must_use]
    pub const fn is_rec709(self) -> bool {
        matches!(self, Self::NV12Rec709Video | Self::NV12Rec709Full)
    }

    /// The NV12 format with this matrix and range.
    #[must_use]
    pub const fn nv12(rec709: bool, full_range: bool) -> Self {
        match (rec709, full_range) {
            (false, false) => Self::NV12Rec601Video,
            (false, true) => Self::NV12Rec601Full,
            (true, false) => Self::NV12Rec709Video,
            (true, true) => Self::NV12Rec709Full,
        }
    }
}

/// Byte layout of a tightly packed NV12 image.
///
/// The `width x height` Y plane, immediately followed by
/// `chroma_width x chroma_height` interleaved Cb,Cr pairs (two bytes each). The
/// chroma size rounds UP, so an odd last column or row still has a chroma
/// sample.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Nv12Layout {
    /// Luma width in pixels.
    pub width: usize,
    /// Luma height in pixels.
    pub height: usize,
    /// Cb,Cr pairs per chroma row: `ceil(width / 2)`.
    pub chroma_width: usize,
    /// Chroma rows: `ceil(height / 2)`.
    pub chroma_height: usize,
}

impl Nv12Layout {
    /// The layout of a `width x height` NV12 image.
    #[must_use]
    pub const fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            // `w / 2 + w % 2`, not `(w + 1) / 2`: no overflow at usize::MAX.
            chroma_width: width / 2 + width % 2,
            chroma_height: height / 2 + height % 2,
        }
    }

    /// Bytes of the Y plane (`width * height`, saturating).
    #[must_use]
    pub const fn y_len(&self) -> usize {
        self.width.saturating_mul(self.height)
    }

    /// Bytes of the Cb,Cr plane (two per pair, saturating). It starts at
    /// byte [`Self::y_len`].
    #[must_use]
    pub const fn uv_len(&self) -> usize {
        self.chroma_width
            .saturating_mul(self.chroma_height)
            .saturating_mul(2)
    }

    /// Total bytes of both planes, `None` if that overflows `usize`.
    #[must_use]
    pub fn checked_total_len(&self) -> Option<usize> {
        let y = self.width.checked_mul(self.height)?;
        let uv = self
            .chroma_width
            .checked_mul(self.chroma_height)?
            .checked_mul(2)?;
        y.checked_add(uv)
    }
}

/// Fixed-point (16.16) YCbCr -> RGB coefficients of one NV12 format: the luma
/// scale and offset of its range and the four chroma weights of its matrix.
///
/// One table for every consumer (the CPU rasterizer, the frame scaler, JPEG
/// and PDF export), so a frame converts the same everywhere.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct YuvCoefficients {
    y_mul: i32,
    y_off: i32,
    r_cr: i32,
    g_cb: i32,
    g_cr: i32,
    b_cb: i32,
}

impl YuvCoefficients {
    /// The coefficients of `format`, `None` for a format that is not NV12.
    #[must_use]
    // The names are the matrix entries, as the fields spell them (g_cb, g_cr).
    #[allow(clippy::similar_names)]
    pub const fn of(format: RawImageFormat) -> Option<Self> {
        // (Kr, Kb) = (0.299, 0.114) for Rec.601, (0.2126, 0.0722) for
        // Rec.709; video range scales luma by 255/219 and chroma by
        // 255/224. Values are round(coefficient * 65536).
        let (y_mul, y_off, r_cr, g_cb, g_cr, b_cb) = match format {
            RawImageFormat::NV12Rec601Video => (76309, 16, 104_597, 25675, 53279, 132_201),
            RawImageFormat::NV12Rec601Full => (65536, 0, 91881, 22553, 46802, 116_130),
            RawImageFormat::NV12Rec709Video => (76309, 16, 117_489, 13975, 34925, 138_438),
            RawImageFormat::NV12Rec709Full => (65536, 0, 103_206, 12276, 30679, 121_609),
            _ => return None,
        };
        Some(Self {
            y_mul,
            y_off,
            r_cr,
            g_cb,
            g_cr,
            b_cb,
        })
    }

    /// Straight RGB of one Y, Cb, Cr sample, clamped to 0..255.
    #[inline]
    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to 0..=255
    pub const fn to_rgb(&self, y: u8, cb: u8, cr: u8) -> [u8; 3] {
        let yy = (y as i32 - self.y_off) * self.y_mul + 32768;
        let u = cb as i32 - 128;
        let v = cr as i32 - 128;
        let red = (yy + self.r_cr * v) >> 16;
        let green = (yy - self.g_cb * u - self.g_cr * v) >> 16;
        let blue = (yy + self.b_cb * u) >> 16;
        [clamp_u8(red), clamp_u8(green), clamp_u8(blue)]
    }

    /// Row `row` of an NV12 image as straight RGBA8 (alpha 255) into `out`
    /// (`layout.width * 4` bytes). `bytes` must hold both planes
    /// (`layout.checked_total_len()`); a short buffer or row leaves `out`
    /// untouched past what could be read.
    pub fn row_to_rgba(&self, bytes: &[u8], layout: &Nv12Layout, row: usize, out: &mut [u8]) {
        let w = layout.width;
        let y_start = row.saturating_mul(w);
        let uv_start = layout
            .y_len()
            .saturating_add((row / 2).saturating_mul(layout.chroma_width * 2));
        let (Some(y_row), Some(uv_row)) = (
            bytes.get(y_start..y_start.saturating_add(w)),
            bytes.get(uv_start..uv_start.saturating_add(layout.chroma_width * 2)),
        ) else {
            return;
        };
        for (x, (px, &y)) in out.chunks_exact_mut(4).zip(y_row.iter()).enumerate() {
            let c = (x / 2) * 2;
            let rgb = self.to_rgb(y, uv_row[c], uv_row[c + 1]);
            px[0] = rgb[0];
            px[1] = rgb[1];
            px[2] = rgb[2];
            px[3] = 255;
        }
    }
}

#[inline]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to 0..=255
const fn clamp_u8(v: i32) -> u8 {
    if v < 0 {
        0
    } else if v > 255 {
        255
    } else {
        v as u8
    }
}

/// Straight RGB of one Y, Cb, Cr sample of NV12 `format` (black for a format
/// that is not NV12).
#[must_use]
pub fn yuv_to_rgb(format: RawImageFormat, y: u8, cb: u8, cr: u8) -> [u8; 3] {
    YuvCoefficients::of(format).map_or([0, 0, 0], |c| c.to_rgb(y, cb, cr))
}

/// A whole tightly packed NV12 image as straight RGBA8 (alpha 255).
///
/// `None` when `format` is not NV12 or `bytes` is shorter than both planes
/// (bytes past them are ignored: some decoders pad the buffer). The fallback
/// for consumers that need RGB pixels (JPEG / PDF export); the display path
/// never calls it (it converts only the rows it paints).
#[must_use]
pub fn nv12_to_rgba(
    bytes: &[u8],
    width: usize,
    height: usize,
    format: RawImageFormat,
) -> Option<Vec<u8>> {
    let coeffs = YuvCoefficients::of(format)?;
    let layout = Nv12Layout::new(width, height);
    if bytes.len() < layout.checked_total_len()? {
        return None;
    }
    let mut out = vec![0u8; width.checked_mul(height)?.checked_mul(4)?];
    if width == 0 {
        return Some(out);
    }
    for (row, dst) in out.chunks_exact_mut(width * 4).enumerate() {
        coeffs.row_to_rgba(bytes, &layout, row, dst);
    }
    Some(out)
}

/// A whole tightly packed RGBA8 or BGRA8 image (`src`, alpha ignored) as
/// tightly packed NV12 in `dst`'s matrix and range.
///
/// It is what an H.264 encoder that takes only NV12 (Vulkan Video) is handed
/// for a frame that is not NV12 already. Luma per pixel; each chroma pair from
/// the average of its 2x2 block (fewer pixels at an odd last column / row).
/// `None` when `src` is not RGBA8 / BGRA8, `dst` is not NV12, or `bytes` is
/// shorter than the image. The inverse of [`nv12_to_rgba`] (same matrices, same
/// ranges).
#[must_use]
pub fn rgba_to_nv12(
    bytes: &[u8],
    width: usize,
    height: usize,
    src: RawImageFormat,
    dst: RawImageFormat,
) -> Option<Vec<u8>> {
    // Where R and B sit in a pixel (G is always byte 1).
    let (r_at, b_at) = match src {
        RawImageFormat::RGBA8 => (0, 2),
        RawImageFormat::BGRA8 => (2, 0),
        _ => return None,
    };
    let coeffs = RgbToYuv::of(dst)?;
    let layout = Nv12Layout::new(width, height);
    let pixels = width.checked_mul(height)?;
    if bytes.len() < pixels.checked_mul(4)? {
        return None;
    }
    let mut out = vec![0u8; layout.checked_total_len()?];
    let (y_plane, uv_plane) = out.split_at_mut(layout.y_len());
    let rgb = |px: &[u8]| (i32::from(px[r_at]), i32::from(px[1]), i32::from(px[b_at]));
    for (y, px) in y_plane.iter_mut().zip(bytes.chunks_exact(4)) {
        let (r, g, b) = rgb(px);
        *y = coeffs.luma(r, g, b);
    }
    for (block, pair) in uv_plane.chunks_exact_mut(2).enumerate() {
        let (bx, by) = (block % layout.chroma_width, block / layout.chroma_width);
        let (mut r, mut g, mut b, mut n) = (0, 0, 0, 0);
        for yy in (by * 2)..(by * 2 + 2).min(height) {
            for xx in (bx * 2)..(bx * 2 + 2).min(width) {
                let at = (yy * width + xx) * 4;
                let (pr, pg, pb) = rgb(&bytes[at..at + 4]);
                r += pr;
                g += pg;
                b += pb;
                n += 1;
            }
        }
        let (cb, cr) = coeffs.chroma(r, g, b, n);
        pair[0] = cb;
        pair[1] = cr;
    }
    Some(out)
}

/// Fixed-point (16.16) RGB -> YCbCr coefficients of one NV12 format: the
/// inverse of [`YuvCoefficients`] (same matrices, same ranges). Each chroma
/// row sums to zero, so a grey stays at 128.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
struct RgbToYuv {
    y: [i32; 3],
    y_off: i32,
    cb: [i32; 3],
    cr: [i32; 3],
}

impl RgbToYuv {
    /// The coefficients of `format`, `None` for a format that is not NV12.
    const fn of(format: RawImageFormat) -> Option<Self> {
        // (Kr, Kb) = (0.299, 0.114) for Rec.601, (0.2126, 0.0722) for
        // Rec.709; video range scales luma by 219/255 and chroma by 224/255.
        // Values are round(coefficient * 65536), the middle chroma weight
        // made to close each row to zero.
        let (y, y_off, cb, cr) = match format {
            RawImageFormat::NV12Rec601Video => (
                [16829, 33039, 6416],
                16,
                [-9714, -19070, 28784],
                [28784, -24103, -4681],
            ),
            RawImageFormat::NV12Rec601Full => (
                [19595, 38470, 7471],
                0,
                [-11058, -21710, 32768],
                [32768, -27439, -5329],
            ),
            RawImageFormat::NV12Rec709Video => (
                [11966, 40254, 4064],
                16,
                [-6596, -22188, 28784],
                [28784, -26145, -2639],
            ),
            RawImageFormat::NV12Rec709Full => (
                [13933, 46871, 4732],
                0,
                [-7509, -25259, 32768],
                [32768, -29763, -3005],
            ),
            _ => return None,
        };
        Some(Self { y, y_off, cb, cr })
    }

    /// The Y sample of one straight RGB pixel (0..=255 each).
    const fn luma(&self, r: i32, g: i32, b: i32) -> u8 {
        let y = (self.y_off << 16) + self.y[0] * r + self.y[1] * g + self.y[2] * b + 32768;
        clamp_u8(y >> 16)
    }

    /// The Cb, Cr pair of `n` pixels (1, 2 or 4) whose R, G, B sum to `r`,
    /// `g`, `b`: their average's chroma.
    fn chroma(&self, r: i32, g: i32, b: i32, n: i32) -> (u8, u8) {
        // Scaled to four pixels' sum, so one shift by 18 averages and
        // rounds (n is 1, 2 or 4: a 2x2 block, clipped at an odd edge).
        let scale = 4 / n.clamp(1, 4);
        let at = |w: [i32; 3]| {
            let sum = (w[0] * r + w[1] * g + w[2] * b) * scale;
            clamp_u8((sum + (128 << 18) + (1 << 17)) >> 18)
        };
        (at(self.cb), at(self.cr))
    }
}

// Process-wide: `FontKey::unique(ns)` / `FontInstanceKey::unique(ns)` take a namespace but no window, and
// the shell derives the namespace from a font's hash, so only a counter outliving every window keeps
// the (namespace, key) pairs distinct.
static FONT_KEY: AtomicU64 = AtomicU64::new(0);
static FONT_INSTANCE_KEY: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ImageKey {
    pub namespace: IdNamespace,
    pub key: u64,
}

impl ImageKey {
    pub const DUMMY: Self = Self {
        namespace: IdNamespace(0),
        key: 0,
    };

    /// A key no image will ever derive: drawn from the never-reused
    /// `ImageRef` id counter that registered images take their keys from
    /// (`image_ref_hash_to_image_key`). For a slot whose pixels are replaced
    /// in place (a video tile's frames, the chroma plane of an NV12 image).
    #[must_use]
    pub fn unique_image_slot(render_api_namespace: IdNamespace) -> Self {
        Self {
            namespace: render_api_namespace,
            key: next_image_ref_id(),
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FontKey {
    pub namespace: IdNamespace,
    pub key: u64,
}

impl FontKey {
    pub fn unique(render_api_namespace: IdNamespace) -> Self {
        Self {
            namespace: render_api_namespace,
            key: FONT_KEY.fetch_add(1, AtomicOrdering::SeqCst),
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FontInstanceKey {
    pub namespace: IdNamespace,
    pub key: u64,
}

impl FontInstanceKey {
    pub fn unique(render_api_namespace: IdNamespace) -> Self {
        Self {
            namespace: render_api_namespace,
            key: FONT_INSTANCE_KEY.fetch_add(1, AtomicOrdering::SeqCst),
        }
    }
}

// NOTE: This type should NOT be exposed in the API!
// The only public functions are the constructors
#[derive(Debug)]
pub enum DecodedImage {
    /// Image that has a reserved key, but no data, i.e it is not yet rendered
    /// or there was an error during rendering
    NullImage {
        width: usize,
        height: usize,
        format: RawImageFormat,
        /// Sometimes images need to be tagged with extra data
        tag: Vec<u8>,
    },
    // OpenGl texture
    Gl(Texture),
    // Image backed by CPU-rendered pixels
    Raw((ImageDescriptor, ImageData)),
    // Same as `Texture`, but rendered AFTER the layout has been done
    Callback(CoreImageCallback),
    // YUVImage(...)
    // VulkanSurface(...)
    // MetalSurface(...),
    // DirectXSurface(...)
}

/// Reference-counted FFI-safe handle to a raster image, OpenGL texture, render callback, or null image placeholder.
#[derive(Debug)]
#[repr(C)]
pub struct ImageRef {
    /// Shared pointer to an opaque implementation of the decoded image
    pub data: *const DecodedImage,
    /// How many copies does this image have (if 0, the font data will be deleted on drop)
    pub copies: *const AtomicUsize,
    /// Process-unique, monotonically-assigned identity of the *decoded image*
    /// (see `ImageRefHash`). Shared by shallow clones (they are the same
    /// image), fresh for `ImageRef::deep_copy` and every `new_*` (a
    /// different image). Unlike the old `data`-pointer identity this is drawn
    /// from a never-reused counter, so freeing an image and reusing its heap
    /// address can never make a *new* image collide with a stale key - the
    /// prerequisite for image GC (see resources.rs `image_ref_get_hash`).
    pub id: u64,
    /// Whether dropping this handle destroys the owned allocation (managed internally across copies and FFI calls).
    pub run_destructor: bool,
}

/// Never-reused source of [`ImageRef::id`]. Starts at 1 so `id == 0` can flag
/// an un-initialised / raw-reconstructed handle.
///
/// Process-wide: the `ImageRef` constructors are C-API entry points with no owner to ask, and an
/// id must not repeat while any image of the process lives (it keys the renderer's image map).
static IMAGE_REF_ID_COUNTER: AtomicU64 = AtomicU64::new(1);

#[must_use]
fn next_image_ref_id() -> u64 {
    IMAGE_REF_ID_COUNTER.fetch_add(1, AtomicOrdering::SeqCst)
}

impl ImageRef {
    /// Returns the stable content/pointer hash (`ImageRefHash`) identifying this `ImageRef`.
    ///
    /// # Returns
    ///
    /// The requested hash as `ImageRefHash` (passed as `ImageRefHash`).
    #[must_use]
    pub const fn get_hash(&self) -> ImageRefHash {
        image_ref_get_hash(self)
    }
}

/// 64-bit hash key identifying an `ImageRef` in texture and font caches.
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd, Hash, Ord, Eq)]
#[repr(C)]
pub struct ImageRefHash {
    /// Raw 64-bit image hash value.
    pub inner: u64,
}

impl ImageRefHash {
    /// What a renderer key "shows" while it is only the PLACE of a node's
    /// picture to come (`RendererResources::image_key_map` of the slot key of
    /// a node that shows a null image): no image has this id - the ids count
    /// up from 1.
    pub const PLACE: Self = Self { inner: u64::MAX };
}

impl_option!(
    ImageRef,
    OptionImageRef,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl ImageRef {
    /// If *copies = 1, returns the internal image data
    #[must_use]
    pub fn into_inner(self) -> Option<DecodedImage> {
        // SAFETY: `data`/`copies` are non-null heap allocations from `Box::into_raw`
        // in `new()` (never mutated afterwards). When `copies == 1` we are the sole
        // owner, so reclaiming both Boxes and `forget`-ing `self` transfers ownership
        // without a double free / running the destructor twice.
        unsafe {
            if self.copies.as_ref().map(|m| m.load(AtomicOrdering::SeqCst)) == Some(1) {
                let data = Box::from_raw(self.data.cast_mut());
                drop(Box::from_raw(self.copies.cast_mut()));
                core::mem::forget(self); // do not run the destructor
                Some(*data)
            } else {
                None
            }
        }
    }

    #[must_use]
    pub const fn get_data(&self) -> &DecodedImage {
        // SAFETY: `data` is a non-null, live `Box` allocation owned by this handle
        // (and its shallow clones) until the last copy drops; the returned borrow is
        // tied to `&self`, so it cannot outlive the allocation.
        unsafe { &*self.data }
    }

    /// Returns the underlying `CoreImageCallback` if this is a uniquely owned callback-backed image, or `None`.
    ///
    /// # Returns
    ///
    /// `OptionCoreImageCallback::Some(CoreImageCallback)` when available, or `OptionCoreImageCallback::None` if absent.
    #[must_use]
    pub fn get_image_callback(&self) -> Option<&CoreImageCallback> {
        // SAFETY: `copies` is a non-null, live allocation for the lifetime of `&self`.
        if unsafe { self.copies.as_ref().map(|m| m.load(AtomicOrdering::SeqCst)) != Some(1) } {
            return None; // not safe: shared, so no exclusive borrow of the data
        }

        // SAFETY: `data` is a non-null, live `Box` allocation; borrow tied to `&self`.
        match unsafe { &*self.data } {
            DecodedImage::Callback(gl_texture_callback) => Some(gl_texture_callback),
            _ => None,
        }
    }

    /// Returns mutable access to the underlying `CoreImageCallback` if uniquely owned, or `None`.
    ///
    /// # Returns
    ///
    /// `OptionCoreImageCallback::Some(CoreImageCallback)` when available, or `OptionCoreImageCallback::None` if absent.
    pub fn get_image_callback_mut(&mut self) -> Option<&mut CoreImageCallback> {
        // SAFETY: `copies` is a non-null, live allocation for the lifetime of `&self`.
        if unsafe { self.copies.as_ref().map(|m| m.load(AtomicOrdering::SeqCst)) != Some(1) } {
            return None; // not safe: shared, so a &mut would alias other clones' data
        }

        // SAFETY: `copies == 1` proven above, so `&mut self` is the unique owner of
        // the `data` allocation; the exclusive borrow is tied to `&mut self`.
        match unsafe { &mut *self.data.cast_mut() } {
            DecodedImage::Callback(gl_texture_callback) => Some(gl_texture_callback),
            _ => None,
        }
    }

    /// In difference to the default shallow copy, creates a new image ref
    ///
    /// # Returns
    ///
    /// Resulting `ImageRef` value from `ImageRef::deep_copy`.
    #[must_use]
    pub fn deep_copy(&self) -> Self {
        let new_data = match self.get_data() {
            DecodedImage::NullImage {
                width,
                height,
                format,
                tag,
            } => DecodedImage::NullImage {
                width: *width,
                height: *height,
                format: *format,
                tag: tag.clone(),
            },
            // NOTE: textures cannot be deep-copied yet (since the OpenGL calls for that
            // are missing from the trait), so calling clone() on a GL texture will result in an
            // empty image
            DecodedImage::Gl(tex) => DecodedImage::NullImage {
                width: tex.size.width as usize,
                height: tex.size.height as usize,
                format: tex.format,
                tag: Vec::new(),
            },
            // WARNING: the data may still be a U8Vec<'static> - the data may still not be
            // actually cloned. The data only gets cloned on a write operation
            DecodedImage::Raw((descriptor, data)) => DecodedImage::Raw((*descriptor, data.clone())),
            DecodedImage::Callback(cb) => DecodedImage::Callback(cb.clone()),
        };

        Self::new(new_data)
    }

    /// Returns `true` if this `ImageRef` is a null placeholder image without pixel data.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub const fn is_null_image(&self) -> bool {
        matches!(self.get_data(), DecodedImage::NullImage { .. })
    }

    /// The `src` a placeholder image carries: the XML loaders make `<img
    /// src="..">` a [`DecodedImage::NullImage`] whose tag is the src's bytes
    /// (the picture is the app's to supply, through the image cache under that
    /// src). `None` for any other image, or a placeholder without a src.
    #[must_use]
    pub fn source_tag(&self) -> Option<&str> {
        match self.get_data() {
            DecodedImage::NullImage { tag, .. } if !tag.is_empty() => {
                core::str::from_utf8(tag).ok()
            }
            _ => None,
        }
    }

    /// Returns `true` if this `ImageRef` wraps an OpenGL `Texture`.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub const fn is_gl_texture(&self) -> bool {
        matches!(self.get_data(), DecodedImage::Gl(_))
    }

    /// Returns `true` if this `ImageRef` wraps CPU-side `RawImage` pixel data.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub const fn is_raw_image(&self) -> bool {
        matches!(self.get_data(), DecodedImage::Raw((_, _)))
    }

    /// Returns `true` if this `ImageRef` is backed by a `CoreRenderImageCallback`.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub const fn is_callback(&self) -> bool {
        matches!(self.get_data(), DecodedImage::Callback(_))
    }

    /// Extracts a cloned `RawImage` if this `ImageRef` stores raw CPU pixels, or `None` otherwise.
    ///
    /// # Returns
    ///
    /// `OptionRawImage::Some(RawImage)` when available, or `OptionRawImage::None` if absent.
    // OptionRawImage
    #[must_use]
    pub fn get_rawimage(&self) -> Option<RawImage> {
        match self.get_data() {
            DecodedImage::Raw((image_descriptor, image_data)) => Some(RawImage {
                pixels: match image_data {
                    ImageData::Raw(shared_data) => {
                        // Clone the SharedRawImageData (increments ref count),
                        // then try to extract or convert to U8Vec
                        let data_clone = shared_data.clone();
                        data_clone.into_inner().map_or_else(
                            || RawImageData::U8(shared_data.as_ref().to_vec().into()),
                            RawImageData::U8,
                        )
                    }
                    ImageData::External(_) => return None,
                },
                width: image_descriptor.width,
                height: image_descriptor.height,
                premultiplied_alpha: true,
                data_format: image_descriptor.format,
                tag: Vec::new().into(),
            }),
            _ => None,
        }
    }

    /// Get raw bytes from the image as a slice
    /// Returns None if this is not a Raw image or if it's an External image
    ///
    /// # Returns
    ///
    /// `OptionU8VecRef::Some(U8VecRef)` when available, or `OptionU8VecRef::None` if absent.
    #[must_use]
    pub fn get_bytes(&self) -> Option<&[u8]> {
        match self.get_data() {
            DecodedImage::Raw((_, image_data)) => match image_data {
                ImageData::Raw(shared_data) => Some(shared_data.as_ref()),
                ImageData::External(_) => None,
            },
            _ => None,
        }
    }

    /// Get a pointer to the raw bytes for debugging/profiling purposes
    /// Returns a unique pointer for this ImageRef's data
    ///
    /// # Returns
    ///
    /// The requested bytes ptr as `*const u8` (passed as `*const u8`).
    #[must_use]
    pub fn get_bytes_ptr(&self) -> *const u8 {
        match self.get_data() {
            DecodedImage::Raw((_, image_data)) => match image_data {
                ImageData::Raw(shared_data) => shared_data.as_ptr(),
                ImageData::External(_) => core::ptr::null(),
            },
            _ => core::ptr::null(),
        }
    }

    /// Returns the image's logical dimensions, or `(0, 0)` for callback-backed images.
    ///
    /// # Returns
    ///
    /// The requested size as `LogicalSize` (for example `LogicalSize::new(320.0, 240.0)`).
    #[allow(clippy::cast_precision_loss)] // image/graphics: bounded pixel/colour/dimension/unit casts
    #[must_use]
    pub const fn get_size(&self) -> LogicalSize {
        match self.get_data() {
            DecodedImage::NullImage { width, height, .. } => {
                LogicalSize::new(*width as f32, *height as f32)
            }
            DecodedImage::Gl(tex) => {
                LogicalSize::new(tex.size.width as f32, tex.size.height as f32)
            }
            DecodedImage::Raw((image_descriptor, _)) => LogicalSize::new(
                image_descriptor.width as f32,
                image_descriptor.height as f32,
            ),
            DecodedImage::Callback(_) => LogicalSize::new(0.0, 0.0),
        }
    }

    /// Creates a null placeholder `ImageRef` carrying explicit dimensions, format, and hit-test/identification `tag` without pixel storage.
    ///
    /// # Arguments
    ///
    /// * `width` - Width in pixel units (for example `800`).
    /// * `height` - Height in pixel units (for example `600`).
    /// * `format` - Format parameter (`RawImageFormat`, passed as `RawImageFormat`).
    /// * `tag` - Raw byte slice/buffer (`U8VecRef`, for example `b"\x89PNG..."`).
    ///
    /// # Returns
    ///
    /// A new `ImageRef` instance initialized via `null_image` (for example `ImageRef::null_image(...)`).
    #[must_use]
    pub fn null_image(width: usize, height: usize, format: RawImageFormat, tag: Vec<u8>) -> Self {
        Self::new(DecodedImage::NullImage {
            width,
            height,
            format,
            tag,
        })
    }

    /// Creates a procedural `ImageRef` rendered lazily via `callback` and user state `data`.
    ///
    /// # Arguments
    ///
    /// * `callback` - Callback of type `CoreRenderImageCallback` invoked by `ImageRef::callback` (`CoreRenderImageCallback` callback wrapper).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    ///
    /// # Returns
    ///
    /// A new `ImageRef` instance initialized via `callback` (for example `ImageRef::callback(...)`).
    pub fn callback<C: Into<CoreRenderImageCallback>>(callback: C, data: RefAny) -> Self {
        Self::new(DecodedImage::Callback(CoreImageCallback {
            callback: callback.into(),
            refany: data,
        }))
    }

    /// Creates an image reference from a CPU-backed buffer
    ///
    /// # Arguments
    ///
    /// * `data` - Data parameter (`RawImage`, passed as `RawImage`).
    ///
    /// # Returns
    ///
    /// `OptionImageRef::Some(ImageRef)` when available, or `OptionImageRef::None` if absent.
    #[must_use]
    pub fn new_rawimage(image_data: RawImage) -> Option<Self> {
        let (image_data, image_descriptor) = image_data.into_loaded_image_source()?;
        Some(Self::new(DecodedImage::Raw((image_descriptor, image_data))))
    }

    /// Creates an image reference from an OpenGL texture
    ///
    /// # Arguments
    ///
    /// * `texture` - Texture parameter (`Texture`, passed as `Texture`).
    ///
    /// # Returns
    ///
    /// A new `ImageRef` instance initialized via `gl_texture` (for example `ImageRef::gl_texture(...)`).
    #[must_use]
    pub fn new_gltexture(texture: Texture) -> Self {
        Self::new(DecodedImage::Gl(texture))
    }

    fn new(data: DecodedImage) -> Self {
        Self {
            data: Box::into_raw(Box::new(data)),
            copies: Box::into_raw(Box::new(AtomicUsize::new(1))),
            id: next_image_ref_id(),
            run_destructor: true,
        }
    }

    // pub fn new_vulkan(...) -> Self
}

// SAFETY: the raw pointers only ever address heap `Box`es whose contents are
// themselves `Send`/`Sync`, and all cross-thread refcount mutation goes through the
// `AtomicUsize` in `copies`, so sharing/moving a handle across threads is sound.
unsafe impl Send for ImageRef {}
unsafe impl Sync for ImageRef {}

// Identity is the never-reused `id`, NOT the `data` pointer: two shallow
// clones of one image share an `id` (equal); distinct images (incl. a
// `deep_copy`) get distinct ids; a freed image's id is never handed to a
// later image, so a reused heap address can't forge equality.
impl PartialEq for ImageRef {
    fn eq(&self, rhs: &Self) -> bool {
        self.id == rhs.id
    }
}

impl PartialOrd for ImageRef {
    fn partial_cmp(&self, other: &Self) -> Option<::core::cmp::Ordering> {
        Some(self.id.cmp(&other.id))
    }
}

impl Ord for ImageRef {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.id.cmp(&other.id)
    }
}

impl Eq for ImageRef {}

impl Hash for ImageRef {
    fn hash<H>(&self, state: &mut H)
    where
        H: Hasher,
    {
        self.id.hash(state);
    }
}

impl Clone for ImageRef {
    fn clone(&self) -> Self {
        // SAFETY: `copies` is a non-null, live `AtomicUsize` allocation shared by all
        // clones; the atomic increment balances the `fetch_sub` in `Drop`.
        unsafe {
            self.copies
                .as_ref()
                .map(|m| m.fetch_add(1, AtomicOrdering::SeqCst));
        }
        Self {
            data: self.data,     // copy the pointer
            copies: self.copies, // copy the pointer
            id: self.id,         // same image → same identity
            run_destructor: true,
        }
    }
}

impl Drop for ImageRef {
    fn drop(&mut self) {
        self.run_destructor = false;
        // SAFETY: `data`/`copies` are non-null, live `Box` allocations shared by all
        // clones. `fetch_sub` returns the pre-decrement count, so `== 1` means this is
        // the last owner; only then do we reclaim both Boxes exactly once.
        unsafe {
            let copies = (*self.copies).fetch_sub(1, AtomicOrdering::SeqCst);
            if copies == 1 {
                drop(Box::from_raw(self.data.cast_mut()));
                drop(Box::from_raw(self.copies.cast_mut()));
            }
        }
    }
}

#[must_use]
pub const fn image_ref_get_hash(ir: &ImageRef) -> ImageRefHash {
    // The identity is the never-reused `id`, not the freeable `data` pointer
    // (see the `id` field docs). This is what makes an ImageKey safe to
    // DeleteImage: once an image is dropped its id is retired forever, so a
    // future image that reuses the same heap address gets a *different* key
    // and is registered/uploaded correctly instead of aliasing the stale one.
    ImageRefHash { inner: ir.id }
}

/// Convert a stable `ImageRefHash` directly to an `ImageKey`.
///
/// `ImageKey.key` is a `u64` and `ImageRefHash.inner` is the `ImageRef` `id`
/// (a `u64` counter) stored in a `usize`; on a 32-bit host that truncates the
/// top 32 bits, which is fine — a run would need 4 billion live images for the
/// low 32 bits to collide.
#[must_use]
pub const fn image_ref_hash_to_image_key(hash: ImageRefHash, namespace: IdNamespace) -> ImageKey {
    ImageKey {
        namespace,
        key: hash.inner,
    }
}

/// Returns the hash of the FontRef (fast)
#[must_use]
pub fn font_ref_get_hash(fr: &FontRef) -> u64 {
    fr.get_hash()
}

/// Stores the resources for the application, such as fonts, images and cached
/// texts, also clipboard strings
///
/// Images and fonts can be references across window contexts (not yet tested,
/// but should work).
#[derive(Debug, Default)]
pub struct ImageCache {
    /// The `AzString` is the string used in the CSS, i.e. `url("my_image`") = "`my_image`" ->
    /// ImageId(4)
    ///
    /// NOTE: This is the only map that is modifiable by the user and that has to be manually
    /// managed all other maps are library-internal only and automatically delete their
    /// resources once they aren't needed anymore
    pub image_id_map: OrderedMap<AzString, ImageRef>,
}

impl ImageCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    // -- ImageId cache

    pub fn add_css_image_id(&mut self, css_id: AzString, image: ImageRef) {
        self.image_id_map.insert(css_id, image);
    }

    #[must_use]
    pub fn get_css_image_id(&self, css_id: &AzString) -> Option<&ImageRef> {
        self.image_id_map.get(css_id)
    }

    pub fn delete_css_image_id(&mut self, css_id: &AzString) {
        self.image_id_map.remove(css_id);
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct ResolvedImage {
    pub key: ImageKey,
    pub descriptor: ImageDescriptor,
}

/// Trait for accessing font resources
pub trait RendererResourcesTrait: fmt::Debug {
    /// Get a font family hash from a font families hash
    fn get_font_family(
        &self,
        style_font_families_hash: &StyleFontFamiliesHash,
    ) -> Option<&StyleFontFamilyHash>;

    /// Get a font key from a font family hash
    fn get_font_key(&self, style_font_family_hash: &StyleFontFamilyHash) -> Option<&FontKey>;

    /// Get a registered font and its instances from a font key
    fn get_registered_font(
        &self,
        font_key: &FontKey,
    ) -> Option<&(FontRef, OrderedMap<(Au, DpiScaleFactor), FontInstanceKey>)>;

    /// Get image information from an image hash
    fn get_image(&self, hash: &ImageRefHash) -> Option<&ResolvedImage>;

    /// Update an image descriptor for an existing image hash
    fn update_image(&mut self, image_ref_hash: &ImageRefHash, descriptor: ImageDescriptor);
}

// Implementation for the original RendererResources struct
impl RendererResourcesTrait for RendererResources {
    fn get_font_family(
        &self,
        style_font_families_hash: &StyleFontFamiliesHash,
    ) -> Option<&StyleFontFamilyHash> {
        self.font_families_map.get(style_font_families_hash)
    }

    fn get_font_key(&self, style_font_family_hash: &StyleFontFamilyHash) -> Option<&FontKey> {
        self.font_id_map.get(style_font_family_hash)
    }

    fn get_registered_font(
        &self,
        font_key: &FontKey,
    ) -> Option<&(FontRef, OrderedMap<(Au, DpiScaleFactor), FontInstanceKey>)> {
        self.currently_registered_fonts.get(font_key)
    }

    fn get_image(&self, hash: &ImageRefHash) -> Option<&ResolvedImage> {
        self.currently_registered_images.get(hash)
    }

    fn update_image(&mut self, image_ref_hash: &ImageRefHash, descriptor: ImageDescriptor) {
        if let Some(s) = self.currently_registered_images.get_mut(image_ref_hash) {
            s.descriptor = descriptor;
        }
    }
}

/// A background layer whose image is a render callback.
///
/// `builtin(leather)`, or `url(id)` naming a `RenderImageCallback`: the
/// frames the callback draws for the layer belong to it. The engine draws
/// the layer from its slot's latest frame and renders a new one only when
/// what the frame is drawn from changes.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BackgroundSlot {
    /// The DOM the layer is painted in.
    pub dom: DomId,
    /// The node whose background it is; `None` for the canvas, which paints
    /// the root's background over the whole window.
    pub node: Option<NodeId>,
    /// The callback image the layer declares: a node with two callback layers
    /// has two slots.
    pub declared: ImageRefHash,
}

/// A picture the renderer replaces in place, frame by frame, under one stable
/// image key ([`RendererResources::image_slots`]).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ImageSlot {
    /// A node's displayed image: a video tile, a canvas.
    Node(DomId, NodeId),
    /// A background layer's callback frame.
    Background(BackgroundSlot),
    /// A text shadow kept as a picture (a label's halo), by the number the
    /// keeper of the pictures gives it: the picture drawn at the label's new
    /// size replaces, under the one key, the one that stood in for it.
    TextHalo(u64),
}

/// Renderer resources that manage font, image and font instance keys.
/// `RendererResources` are local to each renderer / window, since the
/// keys are not shared across renderers
///
/// The resources are automatically managed, meaning that they each new frame
/// (signified by `start_frame_gc` and `end_frame_gc`)
#[derive(Default)]
pub struct RendererResources {
    /// All image keys currently active in the `RenderApi`
    pub currently_registered_images: OrderedMap<ImageRefHash, ResolvedImage>,
    /// Reverse lookup: `ImageKey` -> `ImageRefHash` for display list translation
    pub image_key_map: OrderedMap<ImageKey, ImageRefHash>,
    /// Image GC bookkeeping: last epoch (as `u32`) each registered image was
    /// seen referenced by a display list. An image absent for more than
    /// `IMAGE_GC_KEEP_EPOCHS` frames is `DeleteImage`d and evicted — this is
    /// what stops the unbounded texture growth of a window that swaps images
    /// every frame (video / capture / animated charts). Safe because
    /// `ImageRefHash` is now a never-reused id, not a freeable pointer.
    pub image_last_seen_epoch: OrderedMap<ImageRefHash, u32>,
    /// All font keys currently active in the `RenderApi`
    pub currently_registered_fonts:
        OrderedMap<FontKey, (FontRef, OrderedMap<(Au, DpiScaleFactor), FontInstanceKey>)>,
    /// Fonts registered on the last frame
    ///
    /// Fonts differ from images in that regard that we can't immediately
    /// delete them on a new frame, instead we have to delete them on "current frame + 1"
    /// This is because when the frame is being built, we do not know
    /// whether the font will actually be successfully loaded
    pub last_frame_registered_fonts:
        OrderedMap<FontKey, OrderedMap<(Au, DpiScaleFactor), FontInstanceKey>>,
    /// Map from the calculated families vec (`["Arial", "Helvetica"]`)
    /// to the final loaded font that could be loaded
    /// (in this case "Arial" on Windows and "Helvetica" on Mac,
    /// because the fonts are loaded in fallback-order)
    pub font_families_map: OrderedMap<StyleFontFamiliesHash, StyleFontFamilyHash>,
    /// Same as `AzString` -> `ImageId`, but for fonts, i.e. "Roboto" -> FontId(9)
    pub font_id_map: OrderedMap<StyleFontFamilyHash, FontKey>,
    /// Direct mapping from font hash (from `FontRef`) to `FontKey`
    /// TODO: This should become part of `SharedFontRegistry`
    pub font_hash_map: OrderedMap<u64, FontKey>,
    /// Font GC bookkeeping, as `image_last_seen_epoch` is for images: the
    /// last epoch each registered font (by its hash) was drawn by a display
    /// list. A font no display list drew for a few frames is deleted from the
    /// renderer ([`Self::delete_font`]) - the fonts a document brought (the
    /// pages of a PDF) go when its pages do.
    pub font_last_seen_epoch: OrderedMap<u64, u32>,
    /// The image key of every picture that is REPLACED IN PLACE: a video
    /// tile, whose frames arrive through `change_node_image`, and a
    /// background layer's callback frame - both live in the content overlay.
    /// One key per [`ImageSlot`] for as long as the slot shows frames, so a
    /// new frame is `update_image` (pixels only: no new key, no display-list
    /// or scene rebuild). Minted with [`ImageKey::unique_image_slot`], so no
    /// image ever derives the same key.
    pub image_slots: OrderedMap<ImageSlot, ImageKey>,
    /// The Cb,Cr-plane key of every registered NV12 image, by its Y-plane
    /// key: an NV12 image is TWO renderer images (an R8 luma plane and an RG8
    /// chroma plane, views into one buffer).
    pub nv12_chroma_keys: OrderedMap<ImageKey, ImageKey>,
}

impl fmt::Debug for RendererResources {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RendererResources {{
                currently_registered_images: {:#?},
                currently_registered_fonts: {:#?},
                font_families_map: {:#?},
                font_id_map: {:#?},
            }}",
            self.currently_registered_images.keys().collect::<Vec<_>>(),
            self.currently_registered_fonts.keys().collect::<Vec<_>>(),
            self.font_families_map.keys().collect::<Vec<_>>(),
            self.font_id_map.keys().collect::<Vec<_>>(),
        )
    }
}

impl RendererResources {
    /// Whether the renderer shows the image `shown` of `node` through a key
    /// that stays the node's own when `with` replaces it in place: the key of
    /// the node's slot ([`Self::image_slots`]) shows it - or `shown` is a null
    /// image and the slot's key is the place kept for the node's first picture
    /// ([`ImageRefHash::PLACE`]) - and `with` is a picture the renderer is
    /// handed under that key: pixels in memory or a GL texture (not a null
    /// image, and not a callback, which is drawn first).
    ///
    /// Then a display list that paints the node names the same key before and
    /// after the replacement: the list the renderer holds need not be sent
    /// again, the new pixels reach it as an update of the key.
    #[must_use]
    pub fn node_image_is_replaced_in_place(
        &self,
        dom: DomId,
        node: NodeId,
        shown: &ImageRef,
        with: &ImageRef,
    ) -> bool {
        if !matches!(with.get_data(), DecodedImage::Raw(_) | DecodedImage::Gl(_)) {
            return false;
        }
        self.image_slots
            .get(&ImageSlot::Node(dom, node))
            .and_then(|key| self.image_key_map.get(key))
            .is_some_and(|frame| {
                *frame == shown.get_hash()
                    || (shown.is_null_image() && *frame == ImageRefHash::PLACE)
            })
    }

    /// `key` no longer shows `frame` (its slot shows another one now). Two
    /// slots may show one frame - the render cache hands identical surfaces
    /// one image - each under its own key: the frame stays resolvable through
    /// another key that still shows it, and is forgotten only when none does
    /// (never `DeleteImage`d here: the slot keys live on).
    pub fn release_frame(&mut self, key: ImageKey, frame: ImageRefHash) {
        let other = self
            .image_key_map
            .iter()
            .find(|(k, shown)| **k != key && **shown == frame)
            .map(|(k, _)| *k);
        let Some(other) = other else {
            self.currently_registered_images.remove(&frame);
            self.image_last_seen_epoch.remove(&frame);
            return;
        };
        if let Some(resolved) = self.currently_registered_images.get_mut(&frame) {
            resolved.key = other;
        }
    }

    #[must_use]
    pub fn get_renderable_font_data(
        &self,
        font_instance_key: &FontInstanceKey,
    ) -> Option<(&FontRef, Au, DpiScaleFactor)> {
        self.currently_registered_fonts
            .iter()
            .find_map(|(font_key, (font_ref, instances))| {
                instances.iter().find_map(|((au, dpi), instance_key)| {
                    if *instance_key == *font_instance_key {
                        Some((font_ref, *au, *dpi))
                    } else {
                        None
                    }
                })
            })
    }

    #[allow(clippy::cast_possible_truncation)] // image/graphics: bounded
                                               // pixel/colour/dimension/unit casts
    pub fn get_font_instance_key_for_text(
        &self,
        font_size_px: f32,
        css_property_cache: &CssPropertyCache,
        node_data: &NodeData,
        node_id: &NodeId,
        styled_node_state: &StyledNodeState,
        dpi_scale: f32,
    ) -> Option<FontInstanceKey> {
        // Convert font size to StyleFontSize.
        //
        // `font_size_px as isize` saturates +inf / f32::MAX to isize::MAX (and
        // -inf / -f32::MAX to isize::MIN). `const_px` then multiplies by 1000
        // (FP_PRECISION_MULTIPLIER) inside `FloatValue::const_new`, which would
        // overflow. Clamp to the range that survives that multiply so an absurd
        // size misses cleanly instead of panicking.
        let font_size_isize = (font_size_px as isize).clamp(isize::MIN / 1000, isize::MAX / 1000);
        let font_size = StyleFontSize {
            inner: azul_css::props::basic::PixelValue::const_px(font_size_isize),
        };

        // Convert to application units
        let font_size_au = font_size_to_au(font_size);

        // Create DPI scale factor
        let dpi_scale_factor = DpiScaleFactor {
            inner: FloatValue::new(dpi_scale),
        };

        // Get font family
        let font_family =
            css_property_cache.get_font_id_or_default(node_data, node_id, styled_node_state);

        // Calculate hash and lookup font instance key
        let font_families_hash = StyleFontFamiliesHash::new(font_family.as_ref());

        self.get_font_instance_key(&font_families_hash, font_size_au, dpi_scale_factor)
    }

    #[must_use]
    pub fn get_font_instance_key(
        &self,
        font_families_hash: &StyleFontFamiliesHash,
        font_size_au: Au,
        dpi_scale: DpiScaleFactor,
    ) -> Option<FontInstanceKey> {
        let font_family_hash = self.get_font_family(font_families_hash)?;
        let font_key = self.get_font_key(font_family_hash)?;
        let (_, instances) = self.get_registered_font(font_key)?;
        instances.get(&(font_size_au, dpi_scale)).copied()
    }

    /// Forget the font registered for `font_hash`: evicted from every
    /// table here, and the updates that delete it from the renderer - its
    /// instances, then the font. Nothing when no font is registered for it.
    /// The caller decides it is unused (the frame's font GC).
    pub fn delete_font(&mut self, font_hash: u64) -> Vec<ResourceUpdate> {
        self.font_last_seen_epoch.remove(&font_hash);
        let Some(font_key) = self.font_hash_map.remove(&font_hash) else {
            return Vec::new();
        };
        let mut updates = Vec::new();
        if let Some((_, instances)) = self.currently_registered_fonts.remove(&font_key) {
            updates.extend(
                instances
                    .values()
                    .map(|instance| ResourceUpdate::DeleteFontInstance(*instance)),
            );
        }
        self.last_frame_registered_fonts.remove(&font_key);
        updates.push(ResourceUpdate::DeleteFont(font_key));
        self.remove_font_families_with_zero_references();
        updates
    }

    /// Delete all font family hashes that do not have a font key anymore.
    fn remove_font_families_with_zero_references(&mut self) {
        let font_family_to_delete = self
            .font_id_map
            .iter()
            .filter_map(|(font_family, font_key)| {
                if self.currently_registered_fonts.contains_key(font_key) {
                    None
                } else {
                    Some(*font_family)
                }
            })
            .collect::<Vec<_>>();

        for f in font_family_to_delete {
            self.font_id_map.remove(&f); // font key does not exist anymore
        }

        let font_families_to_delete = self
            .font_families_map
            .iter()
            .filter_map(|(font_families, font_family)| {
                if self.font_id_map.contains_key(font_family) {
                    None
                } else {
                    Some(*font_families)
                }
            })
            .collect::<Vec<_>>();

        for f in font_families_to_delete {
            self.font_families_map.remove(&f); // font family does not exist anymore
        }
    }
}

// Result returned from rerender_image_callback() - should be used as:
//
// ```rust
// txn.update_image(
//     wr_translate_image_key(key),
//     wr_translate_image_descriptor(descriptor),
//     wr_translate_image_data(data),
//     &WrImageDirtyRect::All,
// );
// ```
#[derive(Debug, Clone)]
pub struct UpdateImageResult {
    pub key_to_update: ImageKey,
    pub new_descriptor: ImageDescriptor,
    pub new_image_data: ImageData,
}

#[derive(Debug, Default)]
pub struct GlTextureCache {
    pub solved_textures:
        BTreeMap<DomId, BTreeMap<NodeId, (ImageKey, ImageDescriptor, ExternalImageId)>>,
    pub hashes: BTreeMap<(DomId, NodeId, ImageRefHash), ImageRefHash>,
}

// necessary so the display list can be built in parallel
// SAFETY: only the raw pointers inside the contained `ImageRefHash`/key maps are
// non-`Send`-inferring; every stored value is a plain POD id/descriptor with no
// interior aliasing, so moving the cache to another thread is sound.
unsafe impl Send for GlTextureCache {}

impl GlTextureCache {
    /// Initializes an empty cache
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            solved_textures: BTreeMap::new(),
            hashes: BTreeMap::new(),
        }
    }

    /// Updates a given texture
    ///
    /// This is called when a texture needs to be re-rendered (e.g., on resize or animation frame).
    /// It updates the texture in the `WebRender` external image cache and updates the internal
    /// descriptor to reflect the new size.
    ///
    /// # Arguments
    ///
    /// * `dom_id` - The DOM ID containing the texture
    /// * `node_id` - The node ID of the image element
    /// * `document_id` - The `WebRender` document ID
    /// * `epoch` - The current frame epoch
    /// * `new_texture` - The new texture to use
    /// * `insert_into_active_gl_textures_fn` - Function to insert the texture into the cache
    ///
    /// # Returns
    ///
    /// The `ExternalImageId` if successful, None if the texture wasn't found in the cache
    pub fn update_texture(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        document_id: DocumentId,
        epoch: Epoch,
        new_texture: Texture,
        insert_into_active_gl_textures_fn: &GlStoreImageFn,
    ) -> Option<ExternalImageId> {
        let new_descriptor = new_texture.get_descriptor();
        let di_map = self.solved_textures.get_mut(&dom_id)?;
        let entry = di_map.get_mut(&node_id)?;

        // Update the descriptor
        entry.1 = new_descriptor;

        // The ExternalImageId is deterministic from (dom_id, node_id), so the cache
        // entry can keep referencing the same id across re-renders.
        let external_image_id = texture_external_image_id(dom_id, node_id);
        (insert_into_active_gl_textures_fn)(document_id, epoch, new_texture, external_image_id);
        entry.2 = external_image_id;

        Some(external_image_id)
    }
}

macro_rules! unique_id {
    ($struct_name:ident, $counter_name:ident) => {
        #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Ord, PartialOrd)]
        #[repr(C)]
        pub struct $struct_name {
            pub id: usize,
        }

        impl $struct_name {
            pub fn unique() -> Self {
                Self {
                    id: $counter_name.fetch_add(1, AtomicOrdering::SeqCst),
                }
            }
        }
    };
}

// NOTE: the property key is unique across transform, color and opacity properties.
// Process-wide: the keys are made at dozens of sites of azul-layout and azul-dll with no shared
// owner in reach, and a WebRender property binding is unique per document, not per DOM.
static PROPERTY_KEY_COUNTER: AtomicUsize = AtomicUsize::new(0);
unique_id!(TransformKey, PROPERTY_KEY_COUNTER);
unique_id!(ColorKey, PROPERTY_KEY_COUNTER);
unique_id!(OpacityKey, PROPERTY_KEY_COUNTER);

/// Alpha or luminance clip mask sampled from `image` over target rectangle `rect`.
#[derive(Debug, Clone, PartialEq, PartialOrd, Eq, Ord, Hash)]
#[repr(C)]
pub struct ImageMask {
    /// Image supplying alpha mask values.
    pub image: ImageRef,
    /// Bounds in logical pixels within which the mask image is positioned.
    pub rect: LogicalRect,
    /// Whether the mask image tiles repeatedly outside `rect`.
    pub repeat: bool,
}

impl_option!(
    ImageMask,
    OptionImageMask,
    copy = false,
    [Debug, Clone, PartialEq, PartialOrd, Eq, Ord, Hash]
);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ImmediateFontId {
    Resolved((StyleFontFamilyHash, FontKey)),
    Unresolved(StyleFontFamilyVec),
}

/// Typed pixel sample vector backing a `RawImage` (`U8`, `U16`, or `F32`).
#[derive(Debug, Clone, PartialEq, PartialOrd)]
#[repr(C, u8)]
pub enum RawImageData {
    /// 8-bit unsigned integer channel samples (`0..=255`).
    // 8-bit image data
    U8(U8Vec),
    /// 16-bit unsigned integer channel samples (`0..=65535`).
    // 16-bit image data
    U16(U16Vec),
    /// 32-bit floating-point linear HDR channel samples.
    // HDR image data
    F32(F32Vec),
}

impl RawImageData {
    #[must_use]
    pub const fn get_u8_vec_ref(&self) -> Option<&U8Vec> {
        match self {
            Self::U8(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub const fn get_u16_vec_ref(&self) -> Option<&U16Vec> {
        match self {
            Self::U16(v) => Some(v),
            _ => None,
        }
    }

    #[must_use]
    pub const fn get_f32_vec_ref(&self) -> Option<&F32Vec> {
        match self {
            Self::F32(v) => Some(v),
            _ => None,
        }
    }

    fn get_u8_vec(self) -> Option<U8Vec> {
        match self {
            Self::U8(v) => Some(v),
            _ => None,
        }
    }

    fn get_u16_vec(self) -> Option<U16Vec> {
        match self {
            Self::U16(v) => Some(v),
            _ => None,
        }
    }
}

/// Uncompressed CPU image buffer storing typed pixel samples, dimensions, premultiplication flag, and pixel format.
#[derive(Debug, Clone, PartialEq, PartialOrd)]
#[repr(C)]
pub struct RawImage {
    /// Raw channel data (`U8`, `U16`, or `F32` pixel samples).
    pub pixels: RawImageData,
    /// Image width in pixels.
    pub width: usize,
    /// Image height in pixels.
    pub height: usize,
    /// Whether color channels have already been multiplied by alpha.
    pub premultiplied_alpha: bool,
    /// Channel layout and bit-depth format describing `pixels`.
    pub data_format: RawImageFormat,
    /// Optional opaque byte tag used by WebRender/renderer caches or hit-testing.
    pub tag: U8Vec,
}

/// A soft round brush for the painting API.
///
/// The same parameters drive the CPU
/// rasterizer (`RawImage::paint_dot`) and the GPU brush shader, so a stroke
/// looks identical whether it lands on a `RawImage` or a `Texture`.
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct Brush {
    /// Brush color (its alpha scales the dab opacity together with `flow`).
    pub color: ColorU,
    /// Brush radius in pixels.
    pub radius: f32,
    /// Edge hardness, `0.0` (fully feathered) .. `1.0` (hard edge). Opaque out
    /// to `hardness * radius`, then a smooth falloff to zero at the edge.
    pub hardness: f32,
    /// Per-dab opacity multiplier, `0.0`..`1.0`. Values < 1 let overlapping dabs
    /// build up smoothly (the "metaball"-like blend).
    pub flow: f32,
    /// Spacing between stamped dabs along a stroke, as a fraction of `radius`
    /// (e.g. `0.25` = a dab every quarter-radius). Smaller = smoother + slower.
    pub spacing: f32,
}

impl Brush {
    /// A sensible default brush: medium-soft, full flow, dense spacing.
    ///
    /// # Arguments
    ///
    /// * `color` - RGBA color value (for example `ColorU::rgb(52, 120, 246)`).
    /// * `radius` - Radius value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// A newly constructed `Brush` instance ready for configuration or use.
    #[must_use]
    pub const fn new(color: ColorU, radius: f32) -> Self {
        Self {
            color,
            radius,
            hardness: 0.5,
            flow: 1.0,
            spacing: 0.25,
        }
    }
}

/// Brush dab coverage: `1.0` at the dab center, smoothly `0.0` at its edge.
///
/// `t` is `distance / radius` in `[0, 1]`; `hardness` in `[0, 1]`. Single source
/// of truth for the dab profile -- the GPU brush shader computes the identical
/// `1 - smoothstep(hardness, 1, t)` so CPU and GPU strokes match.
#[inline]
#[must_use]
pub fn brush_dab_coverage(t: f32, hardness: f32) -> f32 {
    DabProfile::new(hardness).coverage(t)
}

/// The part of the dab profile that depends on the hardness alone, worked out once per brush and not at every
/// pixel: [`brush_dab_coverage`] and the CPU brush both read the profile through this one type.
#[derive(Clone, Copy)]
struct DabProfile {
    /// The hardness clamped to `0..=1`: the distance (over the radius) up to which the dab is fully opaque.
    edge0: f32,
    /// The width of the falloff, `1 - edge0`, never below `1e-4` so that a hard edge does not divide by zero.
    denom: f32,
}

impl DabProfile {
    #[inline]
    fn new(hardness: f32) -> Self {
        let edge0 = hardness.clamp(0.0, 1.0);
        let denom = (1.0 - edge0).max(1.0e-4);
        Self { edge0, denom }
    }

    /// `1 - smoothstep(hardness, 1, t)` for `t = distance / radius`.
    #[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
    #[inline]
    fn coverage(self, t: f32) -> f32 {
        let x = ((t - self.edge0) / self.denom).clamp(0.0, 1.0);
        1.0 - (x * x * (3.0 - 2.0 * x))
    }
}

impl RawImage {
    /// Converts tightly packed RGBA8 or BGRA8 pixels to NV12 (`dst` specifies color matrix and range), returning `None` on invalid inputs.
    ///
    /// # Arguments
    ///
    /// * `bytes` - Raw byte slice/buffer (`U8VecRef`, for example `b"\x89PNG..."`).
    /// * `width` - Width in physical pixels (for example `800`).
    /// * `height` - Height in physical pixels (for example `600`).
    /// * `src` - Src parameter (`RawImageFormat`, passed as `RawImageFormat`).
    /// * `dst` - Dst parameter (`RawImageFormat`, passed as `RawImageFormat`).
    ///
    /// # Returns
    ///
    /// `OptionU8Vec::Some(U8Vec)` when available, or `OptionU8Vec::None` if absent.
    #[must_use]
    pub fn rgba_to_nv12(
        bytes: &[u8],
        width: u32,
        height: u32,
        src: RawImageFormat,
        dst: RawImageFormat,
    ) -> azul_css::OptionU8Vec {
        rgba_to_nv12(bytes, width as usize, height as usize, src, dst)
            .map(U8Vec::from_vec)
            .into()
    }

    /// Returns an RGBA8 copy scaled down to fit within `max_w` x `max_h` while preserving aspect ratio, or `None` for empty or unsupported formats.
    ///
    /// # Arguments
    ///
    /// * `max_w` - Max w value as `u32` (for example `0` or `1`).
    /// * `max_h` - Max h value as `u32` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// `OptionRawImage::Some(RawImage)` when available, or `OptionRawImage::None` if absent.
    #[must_use]
    pub fn thumbnail(&self, max_w: u32, max_h: u32) -> Option<Self> {
        crate::image_scale::thumbnail(self, max_w, max_h)
    }

    /// Scales `width` x `height` down (never up) to fit within `max_w` x `max_h` while keeping aspect ratio (`0` x `0` for empty inputs).
    ///
    /// # Arguments
    ///
    /// * `width` - Width in physical pixels (for example `800`).
    /// * `height` - Height in physical pixels (for example `600`).
    /// * `max_w` - Max w value as `u32` (for example `0` or `1`).
    /// * `max_h` - Max h value as `u32` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// Resulting `PhysicalSizeU32` value from `RawImage::fit_within`.
    #[must_use]
    pub fn fit_within(width: u32, height: u32, max_w: u32, max_h: u32) -> crate::geom::PhysicalSizeU32 {
        let (w, h) = crate::image_scale::fit_within(width, height, max_w, max_h);
        crate::geom::PhysicalSizeU32::new(w, h)
    }

    /// Returns an RGBA8 copy resampled to exact `width` x `height` dimensions without preserving aspect ratio (`thumbnail` preserves aspect ratio).
    /// Returns `None` for zero sizes, empty images, or unsupported pixel formats (such as 16-bit, float, or two-channel images).
    ///
    /// # Arguments
    ///
    /// * `width` - Width in physical pixels (for example `800`).
    /// * `height` - Height in physical pixels (for example `600`).
    ///
    /// # Returns
    ///
    /// `OptionRawImage::Some(RawImage)` when available, or `OptionRawImage::None` if absent.
    #[must_use]
    pub fn resized(&self, width: u32, height: u32) -> Option<Self> {
        crate::image_scale::resized(self, width, height)
    }

    /// Creates a top-to-bottom 8-bit RGBA image (`width` x `height`) from tightly packed `pixels` (`width * height * 4` bytes).
    /// Set `premultiplied_alpha` to indicate whether color channels are already multiplied by alpha.
    ///
    /// # Arguments
    ///
    /// * `width` - Width in physical pixels (for example `800`).
    /// * `height` - Height in physical pixels (for example `600`).
    /// * `pixels` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
    /// * `premultiplied_alpha` - Boolean flag controlling `premultiplied_alpha` (`true` or `false`).
    ///
    /// # Returns
    ///
    /// A new `RawImage` instance initialized via `create_rgba8` (for example `RawImage::create_rgba8(...)`).
    #[must_use]
    pub const fn create_rgba8(
        width: u32,
        height: u32,
        pixels: U8Vec,
        premultiplied_alpha: bool,
    ) -> Self {
        Self {
            pixels: RawImageData::U8(pixels),
            width: width as usize,
            height: height as usize,
            premultiplied_alpha,
            data_format: RawImageFormat::RGBA8,
            tag: U8Vec::from_vec(Vec::new()),
        }
    }
}

impl RawImage {
    /// Composites a soft radial brush dab centered at `(cx, cy)` onto an 8-bit `RGBA8` or `BGRA8` image (other formats are left unchanged).
    ///
    /// # Arguments
    ///
    /// * `cx` - Cx value as `f32` (for example `1.0`).
    /// * `cy` - Cy value as `f32` (for example `1.0`).
    /// * `brush` - Brush parameter (`Brush`, passed as `Brush`).
    pub fn paint_dot(&mut self, cx: f32, cy: f32, brush: Brush) {
        self.paint_dot_metered(cx, cy, brush, &mut NoMeter);
    }

    /// CPU painting: stamp a stroke by spacing dabs along the segment
    /// (`x0`,`y0`)->(`x1`,`y1`). Call once per pointer move with the previous and
    /// current positions for a continuous line.
    ///
    /// # Arguments
    ///
    /// * `x0` - X0 value as `f32` (for example `1.0`).
    /// * `y0` - Y0 value as `f32` (for example `1.0`).
    /// * `x1` - X1 value as `f32` (for example `1.0`).
    /// * `y1` - Y1 value as `f32` (for example `1.0`).
    /// * `brush` - Brush parameter (`Brush`, passed as `Brush`).
    pub fn paint_stroke(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, brush: Brush) {
        self.paint_stroke_metered(x0, y0, x1, y1, brush, &mut NoMeter);
    }

    /// [`Self::paint_dot`], counting the work in `meter`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // image/graphics: bounded pixel/dimension casts
    fn paint_dot_metered<M: BrushMeter>(&mut self, cx: f32, cy: f32, brush: Brush, meter: &mut M) {
        let Some(stamp) = Stamp::new(self.width, self.height, self.data_format, brush) else {
            return;
        };
        let (w, h) = (self.width as i32, self.height as i32);
        let buf: &mut [u8] = match self.pixels {
            RawImageData::U8(ref mut v) => v.as_mut(),
            _ => return,
        };
        stamp_dab(buf, w, h, cx, cy, &stamp, meter);
    }

    /// [`Self::paint_stroke`], counting the work in `meter`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // image/graphics: bounded pixel/dimension casts
    fn paint_stroke_metered<M: BrushMeter>(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        brush: Brush,
        meter: &mut M,
    ) {
        let Some(stamp) = Stamp::new(self.width, self.height, self.data_format, brush) else {
            return;
        };
        let (w, h) = (self.width as i32, self.height as i32);
        let Some(dabs) = StrokeDabs::plan(x0, y0, x1, y1, brush.radius, brush.spacing, w, h) else {
            return;
        };
        let buf: &mut [u8] = match self.pixels {
            RawImageData::U8(ref mut v) => v.as_mut(),
            _ => return,
        };
        for i in dabs.indices() {
            let (cx, cy) = dabs.position(i);
            stamp_dab(buf, w, h, cx, cy, &stamp, meter);
        }
    }
}

/// The work a brush does, counted in the units its time follows. This is the seam the tests read
/// (`resources_brush_test.rs`): the library passes [`NoMeter`], which counts nothing and compiles away.
trait BrushMeter {
    /// A dab was stamped: its box was looked at.
    fn dab(&mut self);
    /// A row of a dab's box that the disc reaches was scanned.
    fn row(&mut self);
    /// A pixel of a scanned row was tested against the disc.
    fn pixel(&mut self);
    /// A distance was taken (a square root) because the soft edge needs it for the pixel's coverage.
    fn root(&mut self);
    /// A pixel was composited.
    fn blend(&mut self);
}

/// The meter of the library: nothing is counted.
struct NoMeter;

impl BrushMeter for NoMeter {
    #[inline]
    fn dab(&mut self) {}
    #[inline]
    fn row(&mut self) {}
    #[inline]
    fn pixel(&mut self) {}
    #[inline]
    fn root(&mut self) {}
    #[inline]
    fn blend(&mut self) {}
}

/// Everything about a brush that is the same for every dab of a stroke, worked out once per stroke.
#[derive(Clone, Copy)]
struct Stamp {
    /// The radius in pixels: positive, not NaN.
    radius: f32,
    /// A pixel is inside the disc when its squared distance from the centre (summed in `f64` from the `f32`
    /// offsets) is at most this: the square of the radius plus half an ulp, which is as far as the distance, a
    /// hypotenuse rounded to the nearest `f32`, still reads as not more than the radius.
    outer2: f64,
    /// Up to this squared distance the coverage is exactly 1 (the distance over the radius is at most the
    /// hardness), so the pixel needs no distance: a hair under the exact square of `hardness * radius`, so
    /// that rounding cannot send a pixel here that the exact test would give a coverage below 1.
    core2: f64,
    profile: DabProfile,
    /// The opacity of the brush: its `flow` times the alpha of its colour.
    flow: f32,
    /// The three colour channels in the order of the image's bytes (red first in `RGBA8`, blue first in `BGRA8`).
    color: [f32; 3],
    /// The bytes a pixel becomes under a dab that covers it fully: the colour, opaque, in the image's byte order.
    solid: [u8; 4],
}

impl Stamp {
    /// The stamp of `brush` on an image of `width` x `height` pixels in `format`; `None` when nothing would be
    /// painted whatever the dab: a radius that is not positive (or NaN), an empty image, a format other than
    /// 8-bit `RGBA8` / `BGRA8`.
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // `!(r > 0.0)` intentionally also rejects NaN (`r <= 0.0` would not)
    fn new(width: usize, height: usize, format: RawImageFormat, brush: Brush) -> Option<Self> {
        let radius = brush.radius;
        if !(radius > 0.0) || width == 0 || height == 0 {
            return None;
        }
        let bgr = match format {
            RawImageFormat::RGBA8 => false,
            RawImageFormat::BGRA8 => true,
            _ => return None,
        };
        let profile = DabProfile::new(brush.hardness);
        let flow = brush.flow.clamp(0.0, 1.0) * (f32::from(brush.color.a) / 255.0);
        let (r, g, b) = (brush.color.r, brush.color.g, brush.color.b);
        let (color, solid) = if bgr {
            ([f32::from(b), f32::from(g), f32::from(r)], [b, g, r, 255])
        } else {
            ([f32::from(r), f32::from(g), f32::from(b)], [r, g, b, 255])
        };
        let radius_wide = f64::from(radius);
        // The next `f32` above the radius (NaN for an infinite one: then nothing is outside).
        let above = f64::from(f32::from_bits(radius.to_bits().wrapping_add(1)));
        let outer = f64::midpoint(radius_wide, above);
        let core = f64::from(profile.edge0) * radius_wide;
        Some(Self {
            radius,
            outer2: outer * outer,
            core2: core * core * (1.0 - 1.0e-6),
            profile,
            flow,
            color,
            solid,
        })
    }
}

/// `x.floor() as i32` (saturating, NaN is 0) without a call into the math library.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)] // image/graphics: bounded pixel casts
#[inline]
fn floor_i32(x: f32) -> i32 {
    let t = x as i32;
    if (t as f32) > x {
        t.saturating_sub(1)
    } else {
        t
    }
}

/// `x.ceil() as i32` (saturating, NaN is 0) without a call into the math library.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)] // image/graphics: bounded pixel casts
#[inline]
fn ceil_i32(x: f32) -> i32 {
    let t = x as i32;
    if (t as f32) < x {
        t.saturating_add(1)
    } else {
        t
    }
}

/// `v.round().clamp(0.0, 255.0) as u8` (NaN is 0) without a call into the math library: the whole part, which an
/// `as` cast saturates into `0..=255` (NaN and the negatives are 0), and one more when the fraction is a half or
/// more (a value above 255 stays 255).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // image/graphics: bounded colour casts
#[inline]
fn to_byte(v: f32) -> u8 {
    let whole = v as u8;
    whole.saturating_add(u8::from(v - f32::from(whole) >= 0.5))
}

/// The pixel `px` under a dab of opacity `a` (below 1): the brush colour over it.
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
#[inline]
fn composite(px: &mut [u8; 4], color: [f32; 3], a: f32) {
    let inv = 1.0 - a;
    px[0] = to_byte(color[0] * a + f32::from(px[0]) * inv);
    px[1] = to_byte(color[1] * a + f32::from(px[1]) * inv);
    px[2] = to_byte(color[2] * a + f32::from(px[2]) * inv);
    px[3] = to_byte((a + (f32::from(px[3]) / 255.0) * inv) * 255.0);
}

/// Stamps one dab centred at (`cx`, `cy`) into `buf`, the bytes of a `w` x `h` image: every pixel whose centre
/// is within the radius gets the brush colour over it by the coverage of the soft edge.
///
/// The box of the dab is walked row by row; a row the disc does not reach is skipped whole, a pixel outside the
/// disc costs a comparison. A pixel in the hard core (coverage exactly 1) needs no distance, and only a pixel on
/// the soft edge takes one square root (the old code took a `hypotf` call for every pixel of the box).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)] // image/graphics: bounded pixel/dimension casts
#[allow(clippy::many_single_char_names)] // domain-standard coordinate names
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
fn stamp_dab<M: BrushMeter>(buf: &mut [u8], w: i32, h: i32, cx: f32, cy: f32, s: &Stamp, meter: &mut M) {
    meter.dab();
    let r = s.radius;
    let x0 = floor_i32(cx - r).max(0);
    let y0 = floor_i32(cy - r).max(0);
    let x1 = ceil_i32(cx + r).min(w);
    let y1 = ceil_i32(cy + r).min(h);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let width = w as usize;
    for y in y0..y1 {
        let dy = f64::from(y as f32 + 0.5 - cy);
        let dy2 = dy * dy;
        if dy2 > s.outer2 {
            continue;
        }
        // `width` and `height` are public and may exceed the actual buffer: trust the buffer, not the claimed
        // dimensions, so a mismatch skips the pixels instead of indexing out of bounds.
        let start = (y as usize).saturating_mul(width).saturating_mul(4);
        if start >= buf.len() {
            break;
        }
        let end = start.saturating_add(width.saturating_mul(4)).min(buf.len());
        let row = &mut buf[start..end];
        let first = x0 as usize;
        let last = (x1 as usize).min(row.len() / 4);
        if first >= last {
            continue;
        }
        meter.row();
        for (i, chunk) in row[first * 4..last * 4].chunks_exact_mut(4).enumerate() {
            let Ok(px) = <&mut [u8; 4]>::try_from(chunk) else {
                continue;
            };
            meter.pixel();
            let dx = f64::from((first + i) as f32 + 0.5 - cx);
            let d2 = dx * dx + dy2;
            if d2 > s.outer2 {
                continue;
            }
            let a = if d2 <= s.core2 {
                s.flow
            } else {
                meter.root();
                let dist = d2.sqrt() as f32;
                s.profile.coverage(dist / r) * s.flow
            };
            if a <= 0.0 {
                continue;
            }
            meter.blend();
            if a >= 1.0 {
                *px = s.solid;
            } else {
                composite(px, s.color, a);
            }
        }
    }
}

/// The dabs of one stroke segment that are stamped. A stroke puts a dab every step along the segment, `n + 1`
/// of them, the `i`-th at `i / n` of the way; only those whose box can touch the image stamp anything, so only
/// those are walked: a segment far off the image, or a very long one that crosses it, costs what the part in view
/// costs. The CPU brush ([`RawImage::paint_stroke`]) and the GPU brush ([`Texture::paint_stroke`]) walk the same
/// dabs.
#[derive(Clone, Copy)]
pub(crate) struct StrokeDabs {
    x0: f32,
    y0: f32,
    dx: f32,
    dy: f32,
    /// The end of the segment: where the one dab of a stroke shorter than a step goes.
    end: (f32, f32),
    /// The number of steps, `0` for a stroke of one dab at its end.
    n: i32,
    /// The first and the last dab (of `0..=n`) that can touch the image.
    first: i32,
    last: i32,
}

impl StrokeDabs {
    /// The dabs of the segment (`x0`,`y0`)->(`x1`,`y1`) for a brush of `radius` and `spacing` on a `w` x `h`
    /// image (or texture); `None` when there are none: a segment with an endpoint that is not finite (or whose
    /// length is not), or no dab that reaches the image.
    #[allow(clippy::cast_possible_truncation)] // image/graphics: bounded dab count
    pub(crate) fn plan(
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        spacing: f32,
        w: i32,
        h: i32,
    ) -> Option<Self> {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len = dx.hypot(dy);
        // A non-finite length (infinite / NaN endpoint) would make `n` saturate to i32::MAX: a stroke with no
        // finite dabs to stamp.
        if !len.is_finite() {
            return None;
        }
        let step = (radius * spacing.max(0.01)).max(0.5);
        let n = (len / step).floor() as i32;
        if n <= 0 {
            // One dab, at the end of the segment.
            return dab_reaches(x1, y1, radius, w, h)
                .then_some(Self { x0, y0, dx, dy, end: (x1, y1), n: 0, first: 0, last: 0 });
        }
        let (first, last) = dabs_reaching(x0, y0, dx, dy, n, radius, w, h)?;
        Some(Self { x0, y0, dx, dy, end: (x1, y1), n, first, last })
    }

    /// The indices of the dabs to stamp.
    pub(crate) const fn indices(&self) -> core::ops::RangeInclusive<i32> {
        self.first..=self.last
    }

    /// The centre of dab `i`.
    #[allow(clippy::cast_precision_loss)] // image/graphics: bounded dab count
    #[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
    pub(crate) fn position(&self, i: i32) -> (f32, f32) {
        if self.n <= 0 {
            return self.end;
        }
        let t = i as f32 / self.n as f32;
        (self.x0 + self.dx * t, self.y0 + self.dy * t)
    }
}

/// The first and the last dab of `0..=n` of a stroke from (`x0`,`y0`) by (`dx`,`dy`) whose box can touch a
/// `w` x `h` image, `None` if none can.
///
/// A dab at `cx` reaches the image only if `ceil(cx + r) > 0` and `floor(cx - r) < w` (and the same along `y`:
/// [`dab_reaches`]): the box [`stamp_dab`] scans is empty otherwise. The position of dab `i` moves in one direction with `i` (the
/// same `f32` steps the stroke takes, so the rounding is the stroke's), so each of the four conditions holds on a
/// run of dabs that begins at the first or ends at the last: found by halving, not by walking.
#[allow(clippy::cast_precision_loss)] // image/graphics: bounded dab count
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
#[allow(clippy::many_single_char_names)] // domain-standard coordinate names
fn dabs_reaching(x0: f32, y0: f32, dx: f32, dy: f32, n: i32, r: f32, w: i32, h: i32) -> Option<(i32, i32)> {
    // A stroke of a few dabs is cheaper walked than searched; the dabs that miss are turned away by their box.
    if n <= 3 {
        return Some((0, n));
    }
    let steps = n as f32;
    let at = |p0: f32, d: f32, i: i32| p0 + d * (i as f32 / steps);
    let along = |p0: f32, d: f32, size: i32| {
        let from = monotone_run(n, |i| not_before(at(p0, d, i), r))?;
        let to = monotone_run(n, |i| not_after(at(p0, d, i), r, size))?;
        intersect(from, to)
    };
    intersect(along(x0, dx, w)?, along(y0, dy, h)?)
}

/// A dab at `p` along one axis is not entirely before the image (the box [`stamp_dab`] scans does not end at or
/// before 0).
fn not_before(p: f32, r: f32) -> bool {
    ceil_i32(p + r) > 0
}

/// A dab at `p` along one axis is not entirely after the image (the box does not begin at or after `size`).
fn not_after(p: f32, r: f32, size: i32) -> bool {
    floor_i32(p - r) < size
}

/// Whether the box of a dab of radius `r` at (`cx`, `cy`) touches a `w` x `h` image: the dab stamps nothing when not.
fn dab_reaches(cx: f32, cy: f32, r: f32, w: i32, h: i32) -> bool {
    not_before(cx, r) && not_after(cx, r, w) && not_before(cy, r) && not_after(cy, r, h)
}

/// The indices of `0..=n` that `holds` for, when it holds for a run that begins at 0 or ends at `n` (a condition
/// that only ever turns from false to true, or from true to false, as `i` grows); `None` if for none.
fn monotone_run(n: i32, holds: impl Fn(i32) -> bool) -> Option<(i32, i32)> {
    match (holds(0), holds(n)) {
        (true, true) => Some((0, n)),
        (false, false) => None,
        (false, true) => {
            // False at `lo`, true at `hi`: halve to the first that holds.
            let (mut lo, mut hi) = (0, n);
            while hi - lo > 1 {
                let mid = lo + (hi - lo) / 2;
                if holds(mid) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            Some((hi, n))
        }
        (true, false) => {
            // True at `lo`, false at `hi`: halve to the last that holds.
            let (mut lo, mut hi) = (0, n);
            while hi - lo > 1 {
                let mid = lo + (hi - lo) / 2;
                if holds(mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            Some((0, lo))
        }
    }
}

/// The part two runs of indices have in common.
fn intersect(a: (i32, i32), b: (i32, i32)) -> Option<(i32, i32)> {
    let (first, last) = (a.0.max(b.0), a.1.min(b.1));
    (first <= last).then_some((first, last))
}

/// Multiplies the RGB channels of a single 4-byte BGRA/RGBA pixel by its alpha.
///
/// From webrender/wrench. These are slow. Gecko's gfx/2d/Swizzle.cpp has better
/// versions.
#[inline]
#[allow(clippy::cast_possible_truncation)] // image/graphics: bounded pixel/colour/dimension/unit
                                           // casts
fn premultiply_alpha(array: &mut [u8]) {
    if array.len() != 4 {
        return;
    }
    let a = u32::from(array[3]);
    array[0] = (((u32::from(array[0]) * a) + 128) / 255) as u8;
    array[1] = (((u32::from(array[1]) * a) + 128) / 255) as u8;
    array[2] = (((u32::from(array[2]) * a) + 128) / 255) as u8;
}

#[inline]
#[allow(clippy::cast_possible_truncation)] // image/graphics: bounded pixel/colour/dimension/unit casts
#[allow(clippy::cast_sign_loss)] // image/graphics: bounded pixel/colour casts
fn normalize_u16(i: u16) -> u8 {
    ((f32::from(i) / f32::from(core::u16::MAX)) * f32::from(core::u8::MAX)) as u8
}

const FOUR_BPP: usize = 4;
const TWO_CHANNELS: usize = 2;
const THREE_CHANNELS: usize = 3;
const FOUR_CHANNELS: usize = 4;

impl RawImage {
    /// Returns a zero-sized image
    ///
    /// # Returns
    ///
    /// A new `RawImage` instance initialized via `empty` (for example `RawImage::empty(...)`).
    #[must_use]
    pub fn null_image() -> Self {
        Self {
            pixels: RawImageData::U8(Vec::new().into()),
            width: 0,
            height: 0,
            premultiplied_alpha: true,
            data_format: RawImageFormat::BGRA8,
            tag: Vec::new().into(),
        }
    }

    /// Allocates a width * height, single-channel image with zeroed bytes
    ///
    /// # Arguments
    ///
    /// * `size` - 2D CSS layout size value (passed as `LayoutSize`).
    ///
    /// # Returns
    ///
    /// A new `RawImage` instance initialized via `allocate_clip_mask` (for example `RawImage::allocate_clip_mask(...)`).
    #[allow(clippy::cast_sign_loss)] // image/graphics: bounded pixel/colour/dimension/unit casts
    #[must_use]
    pub fn allocate_mask(size: LayoutSize) -> Self {
        Self {
            pixels: RawImageData::U8(
                vec![0; size.width.max(0) as usize * size.height.max(0) as usize].into(),
            ),
            width: size.width as usize,
            height: size.height as usize,
            premultiplied_alpha: true,
            data_format: RawImageFormat::R8,
            tag: Vec::new().into(),
        }
    }

    /// Encodes a `RawImage` as BGRA8 bytes and premultiplies it if the alpha is not premultiplied
    ///
    /// Returns None if the width * height * BPP does not match
    ///
    /// TODO: autovectorization fails spectacularly, need to manually optimize!
    #[must_use]
    pub fn into_loaded_image_source(self) -> Option<(ImageData, ImageDescriptor)> {
        let Self {
            width,
            height,
            pixels,
            data_format,
            premultiplied_alpha,
            tag,
        } = self;

        // Checked: a width*height that overflows usize is not a real image; return
        // None rather than panicking (debug) / wrapping to a bogus length (release).
        let expected_len = width.checked_mul(height)?;

        // …and neither is one whose BYTE count overflows. Every `load_*` below
        // scales this pixel count by its channel count (2, 3 or 4) to validate the
        // input buffer, and allocates a 4-byte-per-pixel BGRA output buffer, so a
        // pixel count that cannot survive `* 4` cannot describe a real image
        // either. Without this guard those multiplies wrapped in release (an empty
        // buffer then *validated* as a 2^31 x 2^31 image) and panicked in debug —
        // and because the callers are `extern "C"` widget callbacks, that panic is
        // a non-unwinding ABORT that `catch_unwind` cannot contain. One check here
        // covers all 20 multiplication sites.
        expected_len.checked_mul(FOUR_BPP)?;

        let (bytes, data_format, is_opaque): (U8Vec, RawImageFormat, bool) = match data_format {
            RawImageFormat::R8 => {
                let (bytes, is_opaque) = Self::load_r8(pixels, expected_len)?;
                (bytes, RawImageFormat::R8, is_opaque)
            }
            RawImageFormat::RG8 => {
                let (bytes, is_opaque) = Self::load_rg8(pixels, expected_len, premultiplied_alpha)?;
                (bytes, RawImageFormat::BGRA8, is_opaque)
            }
            RawImageFormat::RGB8 => {
                let (bytes, is_opaque) = Self::load_rgb8(pixels, expected_len)?;
                (bytes, RawImageFormat::BGRA8, is_opaque)
            }
            RawImageFormat::RGBA8 => {
                let (bytes, is_opaque) =
                    Self::load_rgba8(pixels, expected_len, premultiplied_alpha)?;
                (bytes, RawImageFormat::BGRA8, is_opaque)
            }
            RawImageFormat::R16 => {
                let (bytes, is_opaque) = Self::load_r16(pixels, expected_len)?;
                (bytes, RawImageFormat::BGRA8, is_opaque)
            }
            RawImageFormat::RG16 => {
                let (bytes, is_opaque) = Self::load_rg16(pixels, expected_len)?;
                (bytes, RawImageFormat::BGRA8, is_opaque)
            }
            RawImageFormat::RGB16 => {
                let (bytes, is_opaque) = Self::load_rgb16(pixels, expected_len)?;
                (bytes, RawImageFormat::BGRA8, is_opaque)
            }
            RawImageFormat::RGBA16 => {
                let (bytes, is_opaque) =
                    Self::load_rgba16(pixels, expected_len, premultiplied_alpha)?;
                (bytes, RawImageFormat::BGRA8, is_opaque)
            }
            RawImageFormat::BGR8 => {
                let (bytes, is_opaque) = Self::load_bgr8(pixels, expected_len)?;
                (bytes, RawImageFormat::BGRA8, is_opaque)
            }
            RawImageFormat::BGRA8 => {
                let (bytes, is_opaque) =
                    Self::load_bgra8(pixels, expected_len, premultiplied_alpha)?;
                (bytes, RawImageFormat::BGRA8, is_opaque)
            }
            RawImageFormat::RGBF32 => {
                let (bytes, is_opaque) = Self::load_rgbf32(pixels, expected_len)?;
                (bytes, RawImageFormat::BGRA8, is_opaque)
            }
            RawImageFormat::RGBAF32 => {
                let (bytes, is_opaque) =
                    Self::load_rgbaf32(pixels, expected_len, premultiplied_alpha)?;
                (bytes, RawImageFormat::BGRA8, is_opaque)
            }
            // Kept as it is: both planes, no conversion, no copy. YCbCr has
            // no alpha, so it is always opaque.
            RawImageFormat::NV12Rec601Video
            | RawImageFormat::NV12Rec601Full
            | RawImageFormat::NV12Rec709Video
            | RawImageFormat::NV12Rec709Full => {
                let bytes = Self::load_nv12(pixels, width, height)?;
                (bytes, data_format, true)
            }
        };

        let image_data = ImageData::Raw(SharedRawImageData::new(bytes));
        let image_descriptor = ImageDescriptor {
            format: data_format,
            width,
            height,
            offset: 0,
            stride: None.into(),
            flags: ImageDescriptorFlags {
                is_opaque,
                // A video frame is shown at (about) its own size: mipmaps
                // would be generated per frame for nothing.
                allow_mipmaps: !data_format.is_nv12(),
            },
        };

        Some((image_data, image_descriptor))
    }

    /// Keep NV12 data as-is: both planes, tightly packed
    /// ([`Nv12Layout`]). The length must be exactly the two planes.
    fn load_nv12(pixels: RawImageData, width: usize, height: usize) -> Option<U8Vec> {
        let pixels = pixels.get_u8_vec()?;
        if pixels.len() != Nv12Layout::new(width, height).checked_total_len()? {
            return None;
        }
        Some(pixels)
    }

    /// Keep R8 data as-is — `WebRender` supports R8 natively. This is important for
    /// image mask clips which need the single-channel data (white=visible,
    /// black=clipped). Stays in `R8` format; never opaque.
    fn load_r8(pixels: RawImageData, expected_len: usize) -> Option<(U8Vec, bool)> {
        let pixels = pixels.get_u8_vec()?;

        if pixels.len() != expected_len {
            return None;
        }

        Some((pixels, false))
    }

    fn load_rg8(
        pixels: RawImageData,
        expected_len: usize,
        premultiplied_alpha: bool,
    ) -> Option<(U8Vec, bool)> {
        let pixels = pixels.get_u8_vec()?;

        if pixels.len() != expected_len * TWO_CHANNELS {
            return None;
        }

        let mut is_opaque = true;
        let mut px = vec![0; expected_len * FOUR_BPP];

        // TODO: check that this function is SIMD optimized
        for (pixel_index, greyalpha) in pixels.as_ref().chunks_exact(TWO_CHANNELS).enumerate() {
            let grey = greyalpha[0];
            let alpha = greyalpha[1];

            if alpha != 255 {
                is_opaque = false;
            }

            px[pixel_index * FOUR_BPP] = grey;
            px[(pixel_index * FOUR_BPP) + 1] = grey;
            px[(pixel_index * FOUR_BPP) + 2] = grey;
            px[(pixel_index * FOUR_BPP) + 3] = alpha;

            if !premultiplied_alpha {
                premultiply_alpha(
                    &mut px[(pixel_index * FOUR_BPP)..((pixel_index * FOUR_BPP) + FOUR_BPP)],
                );
            }
        }

        Some((px.into(), is_opaque))
    }

    fn load_rgb8(pixels: RawImageData, expected_len: usize) -> Option<(U8Vec, bool)> {
        let pixels = pixels.get_u8_vec()?;

        if pixels.len() != expected_len * THREE_CHANNELS {
            return None;
        }

        let mut px = vec![0; expected_len * FOUR_BPP];

        // TODO: check that this function is SIMD optimized
        for (pixel_index, rgb) in pixels.as_ref().chunks_exact(THREE_CHANNELS).enumerate() {
            let red = rgb[0];
            let green = rgb[1];
            let blue = rgb[2];

            px[pixel_index * FOUR_BPP] = blue;
            px[(pixel_index * FOUR_BPP) + 1] = green;
            px[(pixel_index * FOUR_BPP) + 2] = red;
            px[(pixel_index * FOUR_BPP) + 3] = 0xff;
        }

        Some((px.into(), true))
    }

    fn load_rgba8(
        pixels: RawImageData,
        expected_len: usize,
        premultiplied_alpha: bool,
    ) -> Option<(U8Vec, bool)> {
        let mut pixels: Vec<u8> = pixels.get_u8_vec()?.into_library_owned_vec();

        if pixels.len() != expected_len * FOUR_CHANNELS {
            return None;
        }

        let mut is_opaque = true;

        // TODO: check that this function is SIMD optimized
        // no extra allocation necessary, but swizzling
        if premultiplied_alpha {
            for rgba in pixels.chunks_exact_mut(4) {
                let (r, gba) = rgba.split_first_mut()?;
                core::mem::swap(r, gba.get_mut(1)?);
                let a = rgba.get_mut(3)?;
                if *a != 255 {
                    is_opaque = false;
                }
            }
        } else {
            for rgba in pixels.chunks_exact_mut(4) {
                // RGBA => BGRA
                let (r, gba) = rgba.split_first_mut()?;
                core::mem::swap(r, gba.get_mut(1)?);
                let a = rgba.get_mut(3)?;
                if *a != 255 {
                    is_opaque = false;
                }
                premultiply_alpha(rgba); // <-
            }
        }

        Some((pixels.into(), is_opaque))
    }

    fn load_r16(pixels: RawImageData, expected_len: usize) -> Option<(U8Vec, bool)> {
        let pixels = pixels.get_u16_vec()?;

        if pixels.len() != expected_len {
            return None;
        }

        let mut px = vec![0; expected_len * FOUR_BPP];

        // TODO: check that this function is SIMD optimized
        for (pixel_index, grey_u16) in pixels.as_ref().iter().enumerate() {
            let grey_u8 = normalize_u16(*grey_u16);
            px[pixel_index * FOUR_BPP] = grey_u8;
            px[(pixel_index * FOUR_BPP) + 1] = grey_u8;
            px[(pixel_index * FOUR_BPP) + 2] = grey_u8;
            px[(pixel_index * FOUR_BPP) + 3] = 0xff;
        }

        Some((px.into(), true))
    }

    fn load_rg16(pixels: RawImageData, expected_len: usize) -> Option<(U8Vec, bool)> {
        let pixels = pixels.get_u16_vec()?;

        if pixels.len() != expected_len * TWO_CHANNELS {
            return None;
        }

        let mut is_opaque = true;
        let mut px = vec![0; expected_len * FOUR_BPP];

        // TODO: check that this function is SIMD optimized
        for (pixel_index, greyalpha) in pixels.as_ref().chunks_exact(TWO_CHANNELS).enumerate() {
            let grey_u8 = normalize_u16(greyalpha[0]);
            let alpha_u8 = normalize_u16(greyalpha[1]);

            if alpha_u8 != 255 {
                is_opaque = false;
            }

            px[pixel_index * FOUR_BPP] = grey_u8;
            px[(pixel_index * FOUR_BPP) + 1] = grey_u8;
            px[(pixel_index * FOUR_BPP) + 2] = grey_u8;
            px[(pixel_index * FOUR_BPP) + 3] = alpha_u8;
        }

        Some((px.into(), is_opaque))
    }

    fn load_rgb16(pixels: RawImageData, expected_len: usize) -> Option<(U8Vec, bool)> {
        let pixels = pixels.get_u16_vec()?;

        if pixels.len() != expected_len * THREE_CHANNELS {
            return None;
        }

        let mut px = vec![0; expected_len * FOUR_BPP];

        // TODO: check that this function is SIMD optimized
        for (pixel_index, rgb) in pixels.as_ref().chunks_exact(THREE_CHANNELS).enumerate() {
            let red_u8 = normalize_u16(rgb[0]);
            let green_u8 = normalize_u16(rgb[1]);
            let blue_u8 = normalize_u16(rgb[2]);

            px[pixel_index * FOUR_BPP] = blue_u8;
            px[(pixel_index * FOUR_BPP) + 1] = green_u8;
            px[(pixel_index * FOUR_BPP) + 2] = red_u8;
            px[(pixel_index * FOUR_BPP) + 3] = 0xff;
        }

        Some((px.into(), true))
    }

    fn load_rgba16(
        pixels: RawImageData,
        expected_len: usize,
        premultiplied_alpha: bool,
    ) -> Option<(U8Vec, bool)> {
        let pixels = pixels.get_u16_vec()?;

        if pixels.len() != expected_len * FOUR_CHANNELS {
            return None;
        }

        let mut is_opaque = true;
        let mut px = vec![0; expected_len * FOUR_BPP];

        // TODO: check that this function is SIMD optimized
        if premultiplied_alpha {
            for (pixel_index, rgba) in pixels.as_ref().chunks_exact(FOUR_CHANNELS).enumerate() {
                let red_u8 = normalize_u16(rgba[0]);
                let green_u8 = normalize_u16(rgba[1]);
                let blue_u8 = normalize_u16(rgba[2]);
                let alpha_u8 = normalize_u16(rgba[3]);

                if alpha_u8 != 255 {
                    is_opaque = false;
                }

                px[pixel_index * FOUR_BPP] = blue_u8;
                px[(pixel_index * FOUR_BPP) + 1] = green_u8;
                px[(pixel_index * FOUR_BPP) + 2] = red_u8;
                px[(pixel_index * FOUR_BPP) + 3] = alpha_u8;
            }
        } else {
            for (pixel_index, rgba) in pixels.as_ref().chunks_exact(FOUR_CHANNELS).enumerate() {
                let red_u8 = normalize_u16(rgba[0]);
                let green_u8 = normalize_u16(rgba[1]);
                let blue_u8 = normalize_u16(rgba[2]);
                let alpha_u8 = normalize_u16(rgba[3]);

                if alpha_u8 != 255 {
                    is_opaque = false;
                }

                px[pixel_index * FOUR_BPP] = blue_u8;
                px[(pixel_index * FOUR_BPP) + 1] = green_u8;
                px[(pixel_index * FOUR_BPP) + 2] = red_u8;
                px[(pixel_index * FOUR_BPP) + 3] = alpha_u8;
                premultiply_alpha(
                    &mut px[(pixel_index * FOUR_BPP)..((pixel_index * FOUR_BPP) + FOUR_BPP)],
                );
            }
        }

        Some((px.into(), is_opaque))
    }

    fn load_bgr8(pixels: RawImageData, expected_len: usize) -> Option<(U8Vec, bool)> {
        let pixels = pixels.get_u8_vec()?;

        if pixels.len() != expected_len * THREE_CHANNELS {
            return None;
        }

        let mut px = vec![0; expected_len * FOUR_BPP];

        // TODO: check that this function is SIMD optimized
        for (pixel_index, bgr) in pixels.as_ref().chunks_exact(THREE_CHANNELS).enumerate() {
            let blue = bgr[0];
            let green = bgr[1];
            let red = bgr[2];

            px[pixel_index * FOUR_BPP] = blue;
            px[(pixel_index * FOUR_BPP) + 1] = green;
            px[(pixel_index * FOUR_BPP) + 2] = red;
            px[(pixel_index * FOUR_BPP) + 3] = 0xff;
        }

        Some((px.into(), true))
    }

    fn load_bgra8(
        pixels: RawImageData,
        expected_len: usize,
        premultiplied_alpha: bool,
    ) -> Option<(U8Vec, bool)> {
        let mut is_opaque = true;

        let bytes: U8Vec = if premultiplied_alpha {
            // DO NOT CLONE THE IMAGE HERE!
            let pixels = pixels.get_u8_vec()?;

            if pixels.len() != expected_len * FOUR_BPP {
                return None;
            }

            is_opaque = pixels
                .as_ref()
                .chunks_exact(FOUR_CHANNELS)
                .all(|bgra| bgra[3] == 255);

            pixels
        } else {
            let mut pixels: Vec<u8> = pixels.get_u8_vec()?.into_library_owned_vec();

            if pixels.len() != expected_len * FOUR_BPP {
                return None;
            }

            for bgra in pixels.chunks_exact_mut(FOUR_CHANNELS) {
                if bgra[3] != 255 {
                    is_opaque = false;
                }
                premultiply_alpha(bgra);
            }
            pixels.into()
        };

        Some((bytes, is_opaque))
    }

    #[allow(clippy::cast_possible_truncation)] // image/graphics: bounded pixel/colour/dimension/unit casts
    #[allow(clippy::cast_sign_loss)] // image/graphics: bounded pixel/colour casts
    #[allow(clippy::needless_pass_by_value)] // owned azul value taken by value (public API /
                                             // ownership-transfer convention)
    fn load_rgbf32(pixels: RawImageData, expected_len: usize) -> Option<(U8Vec, bool)> {
        let pixels = pixels.get_f32_vec_ref()?;

        if pixels.len() != expected_len * THREE_CHANNELS {
            return None;
        }

        let mut px = vec![0; expected_len * FOUR_BPP];

        // TODO: check that this function is SIMD optimized
        for (pixel_index, rgb) in pixels.as_ref().chunks_exact(THREE_CHANNELS).enumerate() {
            let red_u8 = (rgb[0] * 255.0) as u8;
            let green_u8 = (rgb[1] * 255.0) as u8;
            let blue_u8 = (rgb[2] * 255.0) as u8;

            px[pixel_index * FOUR_BPP] = blue_u8;
            px[(pixel_index * FOUR_BPP) + 1] = green_u8;
            px[(pixel_index * FOUR_BPP) + 2] = red_u8;
            px[(pixel_index * FOUR_BPP) + 3] = 0xff;
        }

        Some((px.into(), true))
    }

    #[allow(clippy::cast_possible_truncation)] // image/graphics: bounded pixel/colour/dimension/unit casts
    #[allow(clippy::cast_sign_loss)] // image/graphics: bounded pixel/colour casts
    #[allow(clippy::needless_pass_by_value)] // owned RawImageData taken by value (image decode
                                             // entry point)
    fn load_rgbaf32(
        pixels: RawImageData,
        expected_len: usize,
        premultiplied_alpha: bool,
    ) -> Option<(U8Vec, bool)> {
        let pixels = pixels.get_f32_vec_ref()?;

        if pixels.len() != expected_len * FOUR_CHANNELS {
            return None;
        }

        let mut is_opaque = true;
        let mut px = vec![0; expected_len * FOUR_BPP];

        // TODO: check that this function is SIMD optimized
        if premultiplied_alpha {
            for (pixel_index, rgba) in pixels.as_ref().chunks_exact(FOUR_CHANNELS).enumerate() {
                let red_u8 = (rgba[0] * 255.0) as u8;
                let green_u8 = (rgba[1] * 255.0) as u8;
                let blue_u8 = (rgba[2] * 255.0) as u8;
                let alpha_u8 = (rgba[3] * 255.0) as u8;

                if alpha_u8 != 255 {
                    is_opaque = false;
                }

                px[pixel_index * FOUR_BPP] = blue_u8;
                px[(pixel_index * FOUR_BPP) + 1] = green_u8;
                px[(pixel_index * FOUR_BPP) + 2] = red_u8;
                px[(pixel_index * FOUR_BPP) + 3] = alpha_u8;
            }
        } else {
            for (pixel_index, rgba) in pixels.as_ref().chunks_exact(FOUR_CHANNELS).enumerate() {
                let red_u8 = (rgba[0] * 255.0) as u8;
                let green_u8 = (rgba[1] * 255.0) as u8;
                let blue_u8 = (rgba[2] * 255.0) as u8;
                let alpha_u8 = (rgba[3] * 255.0) as u8;

                if alpha_u8 != 255 {
                    is_opaque = false;
                }

                px[pixel_index * FOUR_BPP] = blue_u8;
                px[(pixel_index * FOUR_BPP) + 1] = green_u8;
                px[(pixel_index * FOUR_BPP) + 2] = red_u8;
                px[(pixel_index * FOUR_BPP) + 3] = alpha_u8;
                premultiply_alpha(
                    &mut px[(pixel_index * FOUR_BPP)..((pixel_index * FOUR_BPP) + FOUR_BPP)],
                );
            }
        }

        Some((px.into(), is_opaque))
    }
}

impl_option!(
    RawImage,
    OptionRawImage,
    copy = false,
    [Debug, Clone, PartialEq, PartialOrd]
);

#[must_use]
pub fn font_size_to_au(font_size: StyleFontSize) -> Au {
    Au::from_px(
        font_size
            .inner
            .to_pixels_internal(0.0, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE),
    )
}

pub type FontInstanceFlags = u32;

// Common flags
pub const FONT_INSTANCE_FLAG_SYNTHETIC_BOLD: u32 = 1 << 1;
pub const FONT_INSTANCE_FLAG_EMBEDDED_BITMAPS: u32 = 1 << 2;
pub const FONT_INSTANCE_FLAG_SUBPIXEL_BGR: u32 = 1 << 3;
pub const FONT_INSTANCE_FLAG_TRANSPOSE: u32 = 1 << 4;
pub const FONT_INSTANCE_FLAG_FLIP_X: u32 = 1 << 5;
pub const FONT_INSTANCE_FLAG_FLIP_Y: u32 = 1 << 6;
pub const FONT_INSTANCE_FLAG_SUBPIXEL_POSITION: u32 = 1 << 7;

// Windows flags
pub const FONT_INSTANCE_FLAG_FORCE_GDI: u32 = 1 << 16;

// Mac flags
pub const FONT_INSTANCE_FLAG_FONT_SMOOTHING: u32 = 1 << 16;

// FreeType flags
pub const FONT_INSTANCE_FLAG_FORCE_AUTOHINT: u32 = 1 << 16;
pub const FONT_INSTANCE_FLAG_NO_AUTOHINT: u32 = 1 << 17;
pub const FONT_INSTANCE_FLAG_VERTICAL_LAYOUT: u32 = 1 << 18;
pub const FONT_INSTANCE_FLAG_LCD_VERTICAL: u32 = 1 << 19;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub struct GlyphOptions {
    pub render_mode: FontRenderMode,
    pub flags: FontInstanceFlags,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub enum FontRenderMode {
    Mono,
    Alpha,
    Subpixel,
}

#[cfg(target_arch = "wasm32")]
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub struct FontInstancePlatformOptions {
    // empty for now
}

#[cfg(target_os = "windows")]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub struct FontInstancePlatformOptions {
    pub gamma: u16,
    pub contrast: u8,
    pub cleartype_level: u8,
}

#[cfg(target_os = "macos")]
#[derive(Default, Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub struct FontInstancePlatformOptions {
    pub unused: u32,
}

#[cfg(target_os = "linux")]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub struct FontInstancePlatformOptions {
    pub lcd_filter: FontLCDFilter,
    pub hinting: FontHinting,
}

// Every other target (mobile, the BSDs, bare metal) — empty platform-options
// struct keeps the `FontInstanceOptions { platform_options: Option<...>, .. }`
// field well-typed without inheriting Linux's freetype-specific tunables.
#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "linux",
    target_arch = "wasm32"
)))]
#[derive(Default, Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub struct FontInstancePlatformOptions {
    pub unused: u32,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub enum FontHinting {
    None,
    Mono,
    Light,
    Normal,
    LCD,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash, Default)]
pub enum FontLCDFilter {
    None,
    #[default]
    Default,
    Light,
    Legacy,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub struct FontInstanceOptions {
    pub render_mode: FontRenderMode,
    pub flags: FontInstanceFlags,
    pub bg_color: ColorU,
    /// When `bg_color.a` is != 0 and `render_mode` is `FontRenderMode::Subpixel`,
    /// the text will be rendered with `bg_color.r/g/b` as an opaque estimated
    /// background color.
    pub synthetic_italics: SyntheticItalics,
}

impl Default for FontInstanceOptions {
    fn default() -> Self {
        Self {
            render_mode: FontRenderMode::Subpixel,
            flags: 0,
            bg_color: ColorU::TRANSPARENT,
            synthetic_italics: SyntheticItalics::default(),
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Hash, Default)]
pub struct SyntheticItalics {
    pub angle: i16,
}

/// Reference-counted wrapper around raw image bytes (`U8Vec`).
/// This allows sharing image data between azul-core and webrender without cloning.
///
/// Similar to `ImageRef` but specifically for raw byte data, avoiding the overhead
/// of the full `DecodedImage` enum when we just need the bytes.
#[derive(Debug)]
#[repr(C)]
pub struct SharedRawImageData {
    /// Shared pointer to the raw image bytes
    pub data: *const U8Vec,
    /// Reference counter - when it reaches 0, the data is deallocated
    pub copies: *const AtomicUsize,
    /// Whether to run the destructor (for FFI safety)
    pub run_destructor: bool,
}

impl SharedRawImageData {
    /// Create a new `SharedRawImageData` from a `U8Vec`
    #[must_use]
    pub fn new(data: U8Vec) -> Self {
        Self {
            data: Box::into_raw(Box::new(data)),
            copies: Box::into_raw(Box::new(AtomicUsize::new(1))),
            run_destructor: true,
        }
    }

    /// Get a reference to the underlying bytes
    #[must_use]
    pub fn as_ref(&self) -> &[u8] {
        // SAFETY: `data` is a non-null, live `Box<U8Vec>` owned by this handle (and its
        // clones) until the last copy drops; the borrow is tied to `&self`.
        unsafe { (*self.data).as_ref() }
    }

    /// Alias for `as_ref()` - get the raw bytes as a slice
    #[must_use]
    pub fn get_bytes(&self) -> &[u8] {
        self.as_ref()
    }

    /// Get a pointer to the raw bytes for hashing/identification
    #[must_use]
    pub fn as_ptr(&self) -> *const u8 {
        // SAFETY: `data` is a non-null, live `Box<U8Vec>` (see `as_ref`).
        unsafe { (*self.data).as_ref().as_ptr() }
    }

    /// Get the length of the data
    #[must_use]
    pub const fn len(&self) -> usize {
        // SAFETY: `data` is a non-null, live `Box<U8Vec>` (see `as_ref`).
        unsafe { (*self.data).len() }
    }

    /// Check if the data is empty
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Try to extract the `U8Vec` if this is the only reference
    /// Returns None if there are other references
    #[must_use]
    pub fn into_inner(self) -> Option<U8Vec> {
        // SAFETY: `data`/`copies` are non-null heap allocations from `Box::into_raw` in
        // `new()`. When `copies == 1` we are the sole owner, so reclaiming both Boxes
        // and `forget`-ing `self` transfers ownership without a double free.
        unsafe {
            if self.copies.as_ref().map(|m| m.load(AtomicOrdering::SeqCst)) == Some(1) {
                let data = Box::from_raw(self.data.cast_mut());
                drop(Box::from_raw(self.copies.cast_mut()));
                core::mem::forget(self); // don't run the destructor
                Some(*data)
            } else {
                None
            }
        }
    }
}

// SAFETY: the raw pointers only address heap `Box`es of `Send`/`Sync` data, and all
// cross-thread refcount mutation goes through the `AtomicUsize` in `copies`.
unsafe impl Send for SharedRawImageData {}
unsafe impl Sync for SharedRawImageData {}

impl Clone for SharedRawImageData {
    fn clone(&self) -> Self {
        // SAFETY: `copies` is a non-null, live `AtomicUsize` shared by all clones; the
        // atomic increment balances the `fetch_sub` in `Drop`.
        unsafe {
            self.copies
                .as_ref()
                .map(|m| m.fetch_add(1, AtomicOrdering::SeqCst));
        }
        Self {
            data: self.data,
            copies: self.copies,
            run_destructor: true,
        }
    }
}

impl Drop for SharedRawImageData {
    fn drop(&mut self) {
        self.run_destructor = false;
        // SAFETY: `data`/`copies` are non-null, live `Box`es shared by all clones.
        // `fetch_sub` returns the pre-decrement count, so `== 1` means we are the last
        // owner; only then do we reclaim both Boxes exactly once.
        unsafe {
            let copies = (*self.copies).fetch_sub(1, AtomicOrdering::SeqCst);
            if copies == 1 {
                drop(Box::from_raw(self.data.cast_mut()));
                drop(Box::from_raw(self.copies.cast_mut()));
            }
        }
    }
}

impl PartialEq for SharedRawImageData {
    fn eq(&self, rhs: &Self) -> bool {
        core::ptr::eq(self.data, rhs.data)
    }
}

impl Eq for SharedRawImageData {}

impl PartialOrd for SharedRawImageData {
    fn partial_cmp(&self, other: &Self) -> Option<::core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SharedRawImageData {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        (self.data as usize).cmp(&(other.data as usize))
    }
}

impl Hash for SharedRawImageData {
    fn hash<H>(&self, state: &mut H)
    where
        H: Hasher,
    {
        (self.data as usize).hash(state);
    }
}

/// Represents the backing store of an arbitrary series of pixels for display by
/// `WebRender`. This storage can take several forms.
#[derive(Debug, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
#[repr(C, u8)]
pub enum ImageData {
    /// A simple series of bytes, provided by the embedding and owned by `WebRender`.
    /// The format is stored out-of-band, currently in `ImageDescriptor`.
    Raw(SharedRawImageData),
    /// An image owned by the embedding, and referenced by `WebRender`. This may
    /// take the form of a texture or a heap-allocated buffer.
    External(ExternalImageData),
}

/// Storage format identifier for externally-managed images.
#[derive(Debug, Copy, Clone, Eq, Hash, PartialEq, PartialOrd, Ord)]
#[repr(C, u8)]
pub enum ExternalImageType {
    /// The image is texture-backed.
    TextureHandle(ImageBufferKind),
    /// The image is heap-allocated by the embedding.
    Buffer,
}

/// An arbitrary identifier for an external image provided by the
/// application. It must be a unique identifier for each external
/// image.
#[repr(C)]
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub struct ExternalImageId {
    pub inner: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd)]
#[repr(C, u8)]
pub enum GlyphOutlineOperation {
    MoveTo(OutlineMoveTo),
    LineTo(OutlineLineTo),
    QuadraticCurveTo(OutlineQuadTo),
    CubicCurveTo(OutlineCubicTo),
    ClosePath,
}

impl_option!(
    GlyphOutlineOperation,
    OptionGlyphOutlineOperation,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd]
);

// MoveTo in em units
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd)]
#[repr(C)]
pub struct OutlineMoveTo {
    pub x: i16,
    pub y: i16,
}

// LineTo in em units
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd)]
#[repr(C)]
pub struct OutlineLineTo {
    pub x: i16,
    pub y: i16,
}

// QuadTo in em units
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd)]
#[repr(C)]
pub struct OutlineQuadTo {
    pub ctrl_1_x: i16,
    pub ctrl_1_y: i16,
    pub end_x: i16,
    pub end_y: i16,
}

// CubicTo in em units
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd)]
#[repr(C)]
pub struct OutlineCubicTo {
    pub ctrl_1_x: i16,
    pub ctrl_1_y: i16,
    pub ctrl_2_x: i16,
    pub ctrl_2_y: i16,
    pub end_x: i16,
    pub end_y: i16,
}

#[derive(Debug, Clone, PartialEq, PartialOrd)]
#[repr(C)]
pub struct GlyphOutline {
    pub operations: GlyphOutlineOperationVec,
}

azul_css::impl_vec!(
    GlyphOutlineOperation,
    GlyphOutlineOperationVec,
    GlyphOutlineOperationVecDestructor,
    GlyphOutlineOperationVecDestructorType,
    GlyphOutlineOperationVecSlice,
    OptionGlyphOutlineOperation
);
azul_css::impl_vec_clone!(
    GlyphOutlineOperation,
    GlyphOutlineOperationVec,
    GlyphOutlineOperationVecDestructor
);
azul_css::impl_vec_debug!(GlyphOutlineOperation, GlyphOutlineOperationVec);
azul_css::impl_vec_partialord!(GlyphOutlineOperation, GlyphOutlineOperationVec);
azul_css::impl_vec_partialeq!(GlyphOutlineOperation, GlyphOutlineOperationVec);

#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct OwnedGlyphBoundingBox {
    pub max_x: i16,
    pub max_y: i16,
    pub min_x: i16,
    pub min_y: i16,
}

/// Specifies the type of texture target in driver terms.
#[derive(Copy, Clone, Debug, Eq, Hash, PartialEq, PartialOrd, Ord)]
#[repr(C)]
pub enum ImageBufferKind {
    /// Standard texture. This maps to `GL_TEXTURE_2D` in OpenGL.
    Texture2D = 0,
    /// Rectangle texture. This maps to `GL_TEXTURE_RECTANGLE` in OpenGL. This
    /// is similar to a standard texture, with a few subtle differences
    /// (no mipmaps, non-power-of-two dimensions, different coordinate space)
    /// that make it useful for representing the kinds of textures we use
    /// in `WebRender`. See <https://www.khronos.org/opengl/wiki/Rectangle_Texture>
    /// for background on Rectangle textures.
    TextureRect = 1,
    /// External texture. This maps to `GL_TEXTURE_EXTERNAL_OES` in OpenGL, which
    /// is an extension. This is used for image formats that OpenGL doesn't
    /// understand, particularly YUV. See
    /// <https://www.khronos.org/registry/OpenGL/extensions/OES/OES_EGL_image_external.txt>
    TextureExternal = 2,
}

/// Descriptor for external image resources. See `ImageData`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Eq, Hash, PartialEq, PartialOrd, Ord)]
pub struct ExternalImageData {
    /// The identifier of this external image, provided by the embedding.
    pub id: ExternalImageId,
    /// For multi-plane images (i.e. YUV), indicates the plane of the
    /// original image that this struct represents. 0 for single-plane images.
    pub channel_index: u8,
    /// Storage format identifier.
    pub image_type: ExternalImageType,
}

pub type TileSize = u16;

/// The part of an image that changed since the renderer last uploaded it: the
/// whole image, or a rect in image pixels (origin + size).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd)]
pub enum ImageDirtyRect {
    All,
    Partial(LayoutRect),
}

impl ImageDirtyRect {
    /// `true` for a rect without area: nothing to upload.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        match self {
            Self::All => false,
            Self::Partial(r) => r.size.width <= 0 || r.size.height <= 0,
        }
    }

    /// The smallest region covering both: their bounding box, the whole image
    /// when either is. An empty rect adds nothing (its position must not
    /// stretch the box).
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Partial(a), Self::Partial(b)) => {
                if self.is_empty() {
                    return *other;
                }
                if other.is_empty() {
                    return *self;
                }
                let x0 = a.origin.x.min(b.origin.x);
                let y0 = a.origin.y.min(b.origin.y);
                let x1 = (a.origin.x + a.size.width).max(b.origin.x + b.size.width);
                let y1 = (a.origin.y + a.size.height).max(b.origin.y + b.size.height);
                Self::Partial(LayoutRect::new(
                    azul_css::props::basic::LayoutPoint::new(x0, y0),
                    LayoutSize::new(x1 - x0, y1 - y0),
                ))
            }
            _ => Self::All,
        }
    }

    /// This region inside a `width` x `height` image: a rect is cut to the
    /// image (empty when it lies beside it), `All` stays `All`.
    #[must_use]
    #[allow(clippy::cast_possible_wrap)] // image dimensions are far below isize::MAX
    pub fn clipped_to(&self, width: usize, height: usize) -> Self {
        match self {
            Self::All => Self::All,
            Self::Partial(r) => {
                let (w, h) = (width as isize, height as isize);
                let x0 = r.origin.x.clamp(0, w);
                let y0 = r.origin.y.clamp(0, h);
                let x1 = (r.origin.x + r.size.width).clamp(0, w);
                let y1 = (r.origin.y + r.size.height).clamp(0, h);
                if x1 <= x0 || y1 <= y0 {
                    return Self::Partial(LayoutRect::zero());
                }
                Self::Partial(LayoutRect::new(
                    azul_css::props::basic::LayoutPoint::new(x0, y0),
                    LayoutSize::new(x1 - x0, y1 - y0),
                ))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, PartialOrd)]
pub enum ResourceUpdate {
    AddFont(AddFont),
    DeleteFont(FontKey),
    AddFontInstance(AddFontInstance),
    DeleteFontInstance(FontInstanceKey),
    AddImage(AddImage),
    UpdateImage(UpdateImage),
    DeleteImage(ImageKey),
}

#[derive(Debug, Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub struct AddImage {
    pub key: ImageKey,
    pub descriptor: ImageDescriptor,
    pub data: ImageData,
    pub tiling: Option<TileSize>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd)]
pub struct UpdateImage {
    pub key: ImageKey,
    pub descriptor: ImageDescriptor,
    pub data: ImageData,
    pub dirty_rect: ImageDirtyRect,
}

/// Message to add a font to `WebRender`.
/// Contains a reference to the parsed font data.
#[derive(Clone, PartialEq, Eq, Ord, PartialOrd, Hash)]
pub struct AddFont {
    pub key: FontKey,
    pub font: FontRef,
}

impl fmt::Debug for AddFont {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "AddFont {{ key: {:?}, font: {:?} }}",
            self.key, self.font
        )
    }
}

#[derive(Debug, Clone, PartialEq, PartialOrd)]
pub struct AddFontInstance {
    pub key: FontInstanceKey,
    pub font_key: FontKey,
    pub glyph_size: (Au, DpiScaleFactor),
    pub options: Option<FontInstanceOptions>,
    pub platform_options: Option<FontInstancePlatformOptions>,
    pub variations: Vec<FontVariation>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialOrd, PartialEq)]
pub struct FontVariation {
    pub tag: u32,
    pub value: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Epoch {
    inner: u32,
}

impl fmt::Display for Epoch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.inner)
    }
}

impl Default for Epoch {
    fn default() -> Self {
        Self::new()
    }
}

impl Epoch {
    // prevent raw access to the .inner field so that
    // you can grep the codebase for .increment() to see
    // exactly where the epoch is being incremented
    #[must_use]
    pub const fn new() -> Self {
        Self { inner: 0 }
    }
    #[must_use]
    pub const fn from(i: u32) -> Self {
        Self { inner: i }
    }
    #[must_use]
    pub const fn into_u32(&self) -> u32 {
        self.inner
    }

    // We don't want the epoch to increase to u32::MAX, since
    // u32::MAX represents an invalid epoch, which could confuse webrender
    pub const fn increment(&mut self) {
        use core::u32;
        const MAX_ID: u32 = u32::MAX - 1;
        *self = match self.inner {
            MAX_ID => Self { inner: 0 },
            other => Self {
                inner: other.saturating_add(1),
            },
        };
    }
}

// App units that this font instance was registered for
#[derive(Debug, Clone, Copy, Hash, PartialEq, PartialOrd, Eq, Ord)]
pub struct Au(pub i32);

pub const AU_PER_PX: i32 = 60;
pub const MAX_AU: i32 = (1 << 30) - 1;
pub const MIN_AU: i32 = -(1 << 30) - 1;

impl Au {
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)] // image/graphics: bounded pixel/colour/dimension/unit casts
    #[must_use]
    pub fn from_px(px: f32) -> Self {
        let target_app_units = (px * AU_PER_PX as f32) as i32;
        Self(target_app_units.clamp(MIN_AU, MAX_AU))
    }
    #[allow(clippy::cast_precision_loss)] // image/graphics: bounded pixel/colour/dimension/unit casts
    #[must_use]
    pub fn into_px(&self) -> f32 {
        self.0 as f32 / AU_PER_PX as f32
    }
}

// Debug, PartialEq, Eq, PartialOrd, Ord
#[derive(Debug)]
pub enum AddFontMsg {
    // add font: font key, font bytes + font index
    Font(FontKey, StyleFontFamilyHash, FontRef),
    Instance(AddFontInstance, (Au, DpiScaleFactor)),
}

impl AddFontMsg {
    #[must_use]
    pub fn into_resource_update(&self) -> ResourceUpdate {
        use self::AddFontMsg::{Font, Instance};
        match self {
            Font(font_key, _, font_ref) => ResourceUpdate::AddFont(AddFont {
                key: *font_key,
                font: font_ref.clone(),
            }),
            Instance(fi, _) => ResourceUpdate::AddFontInstance(fi.clone()),
        }
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
pub enum DeleteFontMsg {
    Font(FontKey),
    Instance(FontInstanceKey, (Au, DpiScaleFactor)),
}

impl DeleteFontMsg {
    #[must_use]
    pub const fn into_resource_update(&self) -> ResourceUpdate {
        use self::DeleteFontMsg::{Font, Instance};
        match self {
            Font(f) => ResourceUpdate::DeleteFont(*f),
            Instance(fi, _) => ResourceUpdate::DeleteFontInstance(*fi),
        }
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone)]
pub struct AddImageMsg(pub AddImage);

impl AddImageMsg {
    #[must_use]
    pub fn into_resource_update(&self) -> ResourceUpdate {
        ResourceUpdate::AddImage(self.0.clone())
    }
}

/// Source data of a font file (bytes)
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct LoadedFontSource {
    /// Raw TrueType/OpenType/WOFF font file bytes.
    pub data: U8Vec,
    /// Face index within a font collection file (`.ttc` / `.otc`), `0` for single-face fonts.
    pub index: u32,
    /// Whether vector glyph outlines should be retained alongside bitmap rasterization metrics.
    pub load_outlines: bool,
}

// function to load the font source from a file
#[cfg(feature = "system_fonts")]
pub type LoadFontFn = fn(&StyleFontFamily, &FcFontCache) -> Option<LoadedFontSource>;

// function to parse the font given the loaded font source
pub type ParseFontFn = fn(LoadedFontSource) -> Option<FontRef>; // = Option<Box<azul_text_layout::Font>>

pub type GlStoreImageFn = fn(DocumentId, Epoch, Texture, ExternalImageId);

/// Compute the deterministic `ExternalImageId` that the OpenGL texture cache uses
/// for a texture bound to a specific DOM node.
///
/// The same `(DomId, NodeId)` always
/// maps to the same `ExternalImageId`, so cached display lists keep working across
/// frames.
#[must_use]
pub fn texture_external_image_id(dom_id: DomId, node_id: NodeId) -> ExternalImageId {
    let dom = dom_id.inner as u64;
    let node = node_id.index() as u64;
    debug_assert!(u32::try_from(dom).is_ok(), "DomId exceeds 32-bit range");
    debug_assert!(u32::try_from(node).is_ok(), "NodeId exceeds 32-bit range");
    ExternalImageId {
        inner: (dom << 32) | (node & 0xFFFF_FFFF),
    }
}

/// Compute the `ExternalImageId` for a static GL texture identified by its
/// `ImageRefHash`. Mirrors `image_ref_hash_to_image_key` so a given image hash
/// produces the same identifiers everywhere.
#[must_use]
pub const fn image_ref_hash_to_external_image_id(hash: ImageRefHash) -> ExternalImageId {
    ExternalImageId { inner: hash.inner }
}

/// Given the fonts of the current frame, returns `AddFont` and `AddFontInstance`s of
/// which fonts / instances are currently not in the `current_registered_fonts` and
/// need to be added.
///
/// Deleting fonts can only be done after the entire frame has finished drawing,
/// otherwise (if removing fonts would happen after every DOM) we'd constantly
/// add-and-remove fonts after every `VirtualViewCallback`, which would cause a lot of
/// I/O waiting.
#[cfg(feature = "system_fonts")]
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose parser/builder/dispatch (one
                                 // branch per input variant)
pub fn build_add_font_resource_updates(
    renderer_resources: &mut RendererResources,
    dpi: DpiScaleFactor,
    fc_cache: &FcFontCache,
    id_namespace: IdNamespace,
    fonts_in_dom: &OrderedMap<ImmediateFontId, FastBTreeSet<Au>>,
    font_source_load_fn: LoadFontFn,
    parse_font_fn: ParseFontFn,
) -> Vec<(StyleFontFamilyHash, AddFontMsg)> {
    let mut resource_updates = Vec::new();
    let mut font_instances_added_this_frame = FastBTreeSet::new();

    'outer: for (im_font_id, font_sizes) in fonts_in_dom {
        macro_rules! insert_font_instances {
            ($font_family_hash:expr, $font_key:expr, $font_size:expr) => {{
                let font_instance_key_exists = renderer_resources
                    .currently_registered_fonts
                    .get(&$font_key)
                    .and_then(|(_, font_instances)| font_instances.get(&($font_size, dpi)))
                    .is_some()
                    || font_instances_added_this_frame.contains(&($font_key, ($font_size, dpi)));

                if !font_instance_key_exists {
                    let font_instance_key = FontInstanceKey::unique(id_namespace);

                    // For some reason the gamma is way to low on Windows
                    #[cfg(target_os = "windows")]
                    let platform_options = FontInstancePlatformOptions {
                        gamma: 300,
                        contrast: 100,
                        cleartype_level: 100,
                    };

                    #[cfg(target_os = "linux")]
                    let platform_options = FontInstancePlatformOptions {
                        lcd_filter: FontLCDFilter::Default,
                        hinting: FontHinting::Normal,
                    };

                    #[cfg(target_os = "macos")]
                    let platform_options = FontInstancePlatformOptions::default();

                    #[cfg(target_arch = "wasm32")]
                    let platform_options = FontInstancePlatformOptions::default();

                    #[cfg(not(any(
                        target_os = "windows",
                        target_os = "macos",
                        target_os = "linux",
                        target_arch = "wasm32"
                    )))]
                    let platform_options = FontInstancePlatformOptions::default();

                    let options = FontInstanceOptions {
                        render_mode: FontRenderMode::Subpixel,
                        flags: FONT_INSTANCE_FLAG_NO_AUTOHINT,
                        ..Default::default()
                    };

                    font_instances_added_this_frame.insert(($font_key, ($font_size, dpi)));
                    resource_updates.push((
                        $font_family_hash,
                        AddFontMsg::Instance(
                            AddFontInstance {
                                key: font_instance_key,
                                font_key: $font_key,
                                glyph_size: ($font_size, dpi),
                                options: Some(options),
                                platform_options: Some(platform_options),
                                variations: alloc::vec::Vec::new(),
                            },
                            ($font_size, dpi),
                        ),
                    ));
                }
            }};
        }

        match im_font_id {
            ImmediateFontId::Resolved((font_family_hash, font_id)) => {
                // nothing to do, font is already added,
                // just insert the missing font instances
                for font_size in font_sizes {
                    insert_font_instances!(*font_family_hash, *font_id, *font_size);
                }
            }
            ImmediateFontId::Unresolved(style_font_families) => {
                // If the font is already loaded during the current frame,
                // do not attempt to load it again
                //
                // This prevents duplicated loading for fonts in different orders, i.e.
                // - vec!["Times New Roman", "serif"] and
                // - vec!["sans", "Times New Roman"]
                // ... will resolve to the same font instead of creating two fonts

                // If there is no font key, that means there's also no font instances
                let mut font_family_hash = None;
                let font_families_hash = StyleFontFamiliesHash::new(style_font_families.as_ref());

                // Find the first font that can be loaded and parsed
                'inner: for family in style_font_families.as_ref() {
                    let current_family_hash = StyleFontFamilyHash::new(family);

                    if let Some(font_id) = renderer_resources.font_id_map.get(&current_family_hash)
                    {
                        // font key already exists
                        for font_size in font_sizes {
                            insert_font_instances!(current_family_hash, *font_id, *font_size);
                        }
                        continue 'outer;
                    }

                    let font_ref = match family {
                        StyleFontFamily::Ref(r) => r.clone(), // Clone the FontRef
                        other => {
                            // Load and parse the font
                            let Some(font_data) = (font_source_load_fn)(other, fc_cache) else {
                                continue 'inner;
                            };

                            match (parse_font_fn)(font_data) {
                                Some(s) => s,
                                None => continue 'inner,
                            }
                        }
                    };

                    // font loaded properly
                    font_family_hash = Some((current_family_hash, font_ref));
                    break 'inner;
                }

                // No font could be loaded: try again next frame.
                let Some((font_family_hash, font_ref)) = font_family_hash else {
                    continue 'outer;
                };

                // Generate a new font key, store the mapping between hash and font key
                let font_key = FontKey::unique(id_namespace);
                let add_font_msg = AddFontMsg::Font(font_key, font_family_hash, font_ref);

                renderer_resources
                    .font_id_map
                    .insert(font_family_hash, font_key);
                renderer_resources
                    .font_families_map
                    .insert(font_families_hash, font_family_hash);
                resource_updates.push((font_family_hash, add_font_msg));

                // Insert font sizes for the newly generated font key
                for font_size in font_sizes {
                    insert_font_instances!(font_family_hash, font_key, *font_size);
                }
            }
        }
    }

    resource_updates
}

/// Given the images of the current frame, returns `AddImage`s of
/// which image keys are currently not in the `current_registered_images` and
/// need to be added.
///
/// Returns Vec<(`ImageRefHash`, `AddImageMsg`)> where:
/// - `ImageRefHash`: Stable hash of the `ImageRef` pointer
/// - `AddImageMsg`: Message to add the image to `WebRender`
///
/// The `ImageKey` in `AddImageMsg` is generated directly from the `ImageRefHash` using
/// `image_ref_hash_to_image_key()`, so no separate mapping table is needed.
///
/// Deleting images can only be done after the entire frame has finished drawing,
/// otherwise (if removing images would happen after every DOM) we'd constantly
/// add-and-remove images after every `VirtualViewCallback`, which would cause a lot of
/// I/O waiting.
#[allow(unused_variables)]
pub fn build_add_image_resource_updates(
    renderer_resources: &RendererResources,
    id_namespace: IdNamespace,
    epoch: Epoch,
    document_id: &DocumentId,
    images_in_dom: &FastBTreeSet<ImageRef>,
    insert_into_active_gl_textures: GlStoreImageFn,
) -> Vec<(ImageRefHash, AddImageMsg)> {
    images_in_dom
        .iter()
        .filter_map(|image_ref| {
            let image_ref_hash = image_ref_get_hash(image_ref);

            if renderer_resources
                .currently_registered_images
                .contains_key(&image_ref_hash)
            {
                return None;
            }

            // NOTE: The image_ref.clone() is a shallow clone,
            // does not actually clone the data
            match image_ref.get_data() {
                DecodedImage::Gl(texture) => {
                    let descriptor = texture.get_descriptor();
                    let key = image_ref_hash_to_image_key(image_ref_hash, id_namespace);
                    // The ExternalImageId is derived from the same stable hash that
                    // produces the ImageKey, so the GL texture cache and WebRender
                    // agree on a single identifier for this texture.
                    let external_image_id = image_ref_hash_to_external_image_id(image_ref_hash);
                    // NOTE: The texture is not really cloned here,
                    (insert_into_active_gl_textures)(
                        *document_id,
                        epoch,
                        texture.clone(),
                        external_image_id,
                    );
                    Some((
                        image_ref_hash,
                        AddImageMsg(AddImage {
                            key,
                            data: ImageData::External(ExternalImageData {
                                id: external_image_id,
                                channel_index: 0,
                                image_type: ExternalImageType::TextureHandle(
                                    ImageBufferKind::Texture2D,
                                ),
                            }),
                            descriptor,
                            tiling: None,
                        }),
                    ))
                }
                DecodedImage::Raw((descriptor, data)) => {
                    let key = image_ref_hash_to_image_key(image_ref_hash, id_namespace);
                    Some((
                        image_ref_hash,
                        AddImageMsg(AddImage {
                            key,
                            data: data.clone(), // deep-copy except in the &'static case
                            descriptor: *descriptor, /* deep-copy, but struct is not very
                                                 * large */
                            tiling: None,
                        }),
                    ))
                }
                // NullImage has nothing to upload; texture callbacks are handled after
                // layout is done.
                DecodedImage::NullImage { .. } | DecodedImage::Callback(_) => None,
            }
        })
        .collect()
}

/// Submits the `AddFont`, `AddFontInstance` and `AddImage` resources to the `RenderApi`.
///
/// Extends `currently_registered_images` and `currently_registered_fonts` by the
/// `last_frame_image_keys` and `last_frame_font_keys`, so that we don't lose track of
/// what font and image keys are currently in the API.
#[allow(clippy::needless_pass_by_value)] // owned azul value taken by value (public API /
                                         // ownership-transfer convention)
pub fn add_resources(
    renderer_resources: &mut RendererResources,
    all_resource_updates: &mut Vec<ResourceUpdate>,
    add_font_resources: Vec<(StyleFontFamilyHash, AddFontMsg)>,
    add_image_resources: Vec<(ImageRefHash, AddImageMsg)>,
) {
    all_resource_updates.extend(
        add_font_resources
            .iter()
            .map(|(_, f)| f.into_resource_update()),
    );
    all_resource_updates.extend(
        add_image_resources
            .iter()
            .map(|(_, i)| i.into_resource_update()),
    );

    for (image_ref_hash, add_image_msg) in &add_image_resources {
        renderer_resources.currently_registered_images.insert(
            *image_ref_hash,
            ResolvedImage {
                key: add_image_msg.0.key,
                descriptor: add_image_msg.0.descriptor,
            },
        );
        // Keep the reverse lookup (`ImageKey` -> `ImageRefHash`) in sync with the
        // forward map so display-list translation can resolve keys back to hashes.
        renderer_resources
            .image_key_map
            .insert(add_image_msg.0.key, *image_ref_hash);
    }

    for (_, add_font_msg) in add_font_resources {
        use self::AddFontMsg::{Font, Instance};
        match add_font_msg {
            Font(fk, font_family_hash, font_ref) => {
                renderer_resources
                    .currently_registered_fonts
                    .entry(fk)
                    .or_insert_with(|| (font_ref.clone(), OrderedMap::default()));

                // CRITICAL: Map font_hash to FontKey so we can look it up during rendering
                renderer_resources
                    .font_hash_map
                    .insert(font_ref.get_hash(), fk);
            }
            Instance(fi, size) => {
                if let Some((_, instances)) = renderer_resources
                    .currently_registered_fonts
                    .get_mut(&fi.font_key)
                {
                    instances.insert(size, fi.key);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "resources_test.rs"]
mod resources_test;

#[cfg(test)]
#[path = "resources_brush_test.rs"]
mod resources_brush_test;

/// Configuration for the debug server and remote control capabilities.
#[derive(Debug, Copy, Clone)]
#[repr(C)]
pub struct RemoteControlConfig {
    /// Port for the debug server. If None, it will try to parse `AZ_DEBUG`.
    pub debug_port: azul_css::OptionU16,
    /// Whether the debug server is allowed to remotely control the application (default: true).
    pub allow_remote_control: bool,
    /// Whether the debug server is allowed to run end-to-end tests via `AZ_E2E` (default: true).
    pub allow_e2e_tests: bool,
    /// Whether the debug server is allowed to serialize/deserialize `RefAny` state (default: true).
    pub allow_introspection: bool,
}

impl Default for RemoteControlConfig {
    fn default() -> Self {
        Self {
            debug_port: azul_css::OptionU16::None,
            allow_remote_control: true,
            allow_e2e_tests: true,
            allow_introspection: true,
        }
    }
}
