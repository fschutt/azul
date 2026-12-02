//! Native macOS system style discovery via dlopen + Objective-C runtime.
//!
//! This module loads `libobjc.A.dylib` and `AppKit.framework` at runtime,
//! queries semantic NSColor values, NSFont, NSEvent, NSScroller, and
//! NSWorkspace accessibility APIs, then immediately unloads the libraries.
//!
//! No external crates are required -- all calls go through raw `dlopen`/`dlsym`.

use core::ffi::c_void;

use azul_css::{
    corety::AzString,
    dynamic_selector::{BoolCondition, OsVersion},
    props::basic::color::{ColorU, OptionColorU},
    system::{
        defaults, AccessibilitySettings, InputMetrics, Platform, ScrollbarPreferences,
        ScrollbarTrackClick, ScrollbarVisibility, SystemStyle, TextRenderingHints, DarkLightMode,
    },
};

// ── Raw dlopen / dlsym (provided by libSystem, always available) ─────────

#[allow(clashing_extern_declarations)]
extern "C" {
    fn dlopen(filename: *const u8, flag: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const u8) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> i32;
}
const RTLD_LAZY: i32 = 1;

// ── Objective-C runtime helpers ──────────────────────────────────────────

type Id = *mut c_void;
type Sel = *mut c_void;
type Class = *mut c_void;

/// Runtime-loaded Objective-C runtime and AppKit handles; closed on `Drop`.
struct ObjcLib {
    get_class: unsafe extern "C" fn(*const u8) -> Class,
    sel_reg: unsafe extern "C" fn(*const u8) -> Sel,
    /// Raw `objc_msgSend` symbol, transmuted to the target signature at each call site.
    msg_send: *mut c_void,
    /// Entry point for struct returns larger than 16 bytes (`objc_msgSend_stret` on x86_64, which
    /// uses a hidden sret pointer; identical to `objc_msgSend` on arm64).
    msg_send_stret: *mut c_void,
    _h_objc: *mut c_void,
    _h_appkit: *mut c_void,
}

impl ObjcLib {
    /// Load libobjc + AppKit.  Returns `None` if either library cannot be loaded.
    fn load() -> Option<Self> {
        // Miri can't call `dlopen`; report unavailable.
        #[cfg(miri)]
        return None;
        #[cfg(not(miri))]
        unsafe {
            let h_objc = dlopen(b"/usr/lib/libobjc.A.dylib\0".as_ptr(), RTLD_LAZY);
            if h_objc.is_null() {
                return None;
            }

            let h_appkit = dlopen(
                b"/System/Library/Frameworks/AppKit.framework/AppKit\0".as_ptr(),
                RTLD_LAZY,
            );
            if h_appkit.is_null() {
                dlclose(h_objc);
                return None;
            }

            let gc = dlsym(h_objc, b"objc_getClass\0".as_ptr());
            let sr = dlsym(h_objc, b"sel_registerName\0".as_ptr());
            let ms = dlsym(h_objc, b"objc_msgSend\0".as_ptr());
            #[cfg(target_arch = "x86_64")]
            let ms_stret = dlsym(h_objc, b"objc_msgSend_stret\0".as_ptr());
            #[cfg(not(target_arch = "x86_64"))]
            let ms_stret = ms;

            if gc.is_null() || sr.is_null() || ms.is_null() {
                dlclose(h_appkit);
                dlclose(h_objc);
                return None;
            }

            Some(ObjcLib {
                get_class: core::mem::transmute(gc),
                sel_reg: core::mem::transmute(sr),
                msg_send: ms,
                msg_send_stret: ms_stret,
                _h_objc: h_objc,
                _h_appkit: h_appkit,
            })
        }
    }

    // ── convenience wrappers ─────────────────────────────────────────

    /// Look up an Objective-C class by its null-terminated name.
    #[inline]
    unsafe fn cls(&self, name: &[u8]) -> Class { unsafe {
        (self.get_class)(name.as_ptr())
    }}
    /// Register (or look up) an Objective-C selector by its null-terminated name.
    #[inline]
    unsafe fn sel(&self, name: &[u8]) -> Sel { unsafe {
        (self.sel_reg)(name.as_ptr())
    }}

    /// `[target sel]` -> `Id`
    #[inline]
    unsafe fn send_id(&self, target: Id, sel: Sel) -> Id { unsafe {
        let f: unsafe extern "C" fn(Id, Sel) -> Id = core::mem::transmute(self.msg_send);
        f(target, sel)
    }}

    /// `[target sel]` -> `f64`
    #[inline]
    unsafe fn send_f64(&self, target: Id, sel: Sel) -> f64 { unsafe {
        // `f64` returns in `xmm0`/`d0` on x86-64/arm64 via plain `objc_msgSend` (`objc_msgSend_fpret`
        // is only needed for x87 `long double`); only >16-byte structs need `msg_send_stret`.
        let f: unsafe extern "C" fn(Id, Sel) -> f64 = core::mem::transmute(self.msg_send);
        f(target, sel)
    }}

    /// `[target sel]` -> `i64`
    #[inline]
    unsafe fn send_i64(&self, target: Id, sel: Sel) -> i64 { unsafe {
        let f: unsafe extern "C" fn(Id, Sel) -> i64 = core::mem::transmute(self.msg_send);
        f(target, sel)
    }}

    /// `[target sel]` -> `bool` (`BOOL` is `i8` on arm64 / `int` on x86_64)
    #[inline]
    unsafe fn send_bool(&self, target: Id, sel: Sel) -> bool { unsafe {
        let f: unsafe extern "C" fn(Id, Sel) -> i8 = core::mem::transmute(self.msg_send);
        f(target, sel) != 0
    }}

    /// `[target sel:arg]` -> `Id`
    #[inline]
    unsafe fn send_id_id(&self, target: Id, sel: Sel, arg: Id) -> Id { unsafe {
        let f: unsafe extern "C" fn(Id, Sel, Id) -> Id = core::mem::transmute(self.msg_send);
        f(target, sel, arg)
    }}

    /// `[target respondsToSelector:sel]` (queries class methods when passed a `Class`) to guard
    /// selectors added in newer AppKit releases against Objective-C exceptions.
    #[inline]
    unsafe fn responds_to(&self, target: Id, sel: Sel) -> bool { unsafe {
        let f: unsafe extern "C" fn(Id, Sel, Sel) -> i8 = core::mem::transmute(self.msg_send);
        f(target, self.sel(b"respondsToSelector:\0"), sel) != 0
    }}

    /// `[color getRed:&r green:&g blue:&b alpha:&a]` (returns void, 4 out-pointers)
    #[inline]
    unsafe fn send_get_rgba(
        &self,
        color: Id,
        sel: Sel,
        r: &mut f64,
        g: &mut f64,
        b: &mut f64,
        a: &mut f64,
    ) { unsafe {
        let f: unsafe extern "C" fn(Id, Sel, *mut f64, *mut f64, *mut f64, *mut f64) =
            core::mem::transmute(self.msg_send);
        f(
            color,
            sel,
            r as *mut f64,
            g as *mut f64,
            b as *mut f64,
            a as *mut f64,
        );
    }}
}

impl Drop for ObjcLib {
    fn drop(&mut self) {
        unsafe {
            dlclose(self._h_appkit);
            dlclose(self._h_objc);
        }
    }
}

// Color extraction.

/// Convert an NSColor object to an sRGB `ColorU`, or `None` on failure
/// (e.g. pattern colours that cannot be converted).
fn extract_color(lib: &ObjcLib, color_obj: Id) -> Option<ColorU> {
    unsafe {
        if color_obj.is_null() {
            return None;
        }

        // [NSColorSpace sRGBColorSpace]
        let cs_class = lib.cls(b"NSColorSpace\0");
        let srgb_sel = lib.sel(b"sRGBColorSpace\0");
        let srgb = lib.send_id(cs_class, srgb_sel);
        if srgb.is_null() {
            return None;
        }

        // [color colorUsingColorSpace:srgb]
        let convert_sel = lib.sel(b"colorUsingColorSpace:\0");
        let converted = lib.send_id_id(color_obj, convert_sel, srgb);
        if converted.is_null() {
            return None;
        }

        let mut r: f64 = 0.0;
        let mut g: f64 = 0.0;
        let mut b: f64 = 0.0;
        let mut a: f64 = 0.0;

        let rgba_sel = lib.sel(b"getRed:green:blue:alpha:\0");
        lib.send_get_rgba(converted, rgba_sel, &mut r, &mut g, &mut b, &mut a);

        Some(ColorU::new(
            (r.clamp(0.0, 1.0) * 255.0) as u8,
            (g.clamp(0.0, 1.0) * 255.0) as u8,
            (b.clamp(0.0, 1.0) * 255.0) as u8,
            (a.clamp(0.0, 1.0) * 255.0) as u8,
        ))
    }
}

/// Helper: read a UTF-8 string from an NSString and return it as an owned `String`.
fn nsstring_to_string(lib: &ObjcLib, nsstr: Id) -> Option<String> {
    unsafe {
        if nsstr.is_null() {
            return None;
        }
        let utf8_sel = lib.sel(b"UTF8String\0");
        let cstr: *const u8 = core::mem::transmute(lib.send_id(nsstr, utf8_sel));
        if cstr.is_null() {
            return None;
        }
        let s = core::ffi::CStr::from_ptr(cstr as *const core::ffi::c_char);
        s.to_str().ok().map(|s| String::from(s))
    }
}

// ── Public entry point ───────────────────────────────────────────────────

/// Discover the macOS system style by loading AppKit via dlopen.
///
/// Falls back to the hardcoded `defaults::macos_modern_light()` if the
/// Objective-C runtime cannot be loaded or if any query panics.
pub(crate) fn discover(known_languages: &[azul_css::system::SystemLanguage]) -> SystemStyle {
    discover_timed(
        known_languages,
        &crate::desktop::startup_timeline::StartupTimeline::disabled(),
    )
}

/// [`discover`] for the start of the app: each step of it is a mark of the startup timeline
/// (`AZ_STARTUP=1`).
pub(crate) fn discover_timed(
    known_languages: &[azul_css::system::SystemLanguage],
    startup: &crate::desktop::startup_timeline::StartupTimeline,
) -> SystemStyle {
    let lib = match ObjcLib::load() {
        Some(l) => l,
        None => return defaults::macos_modern_light(),
    };
    startup.mark("style:objc_and_appkit_loaded");

    // Start with a sensible base (light or dark will be overridden below).
    let mut style = defaults::macos_modern_light();
    // NSWorkspace answered the accessibility flags (reduce motion, increase contrast): a False is an answer.
    let mut native_accessibility = false;
    // The application's effective appearance answered light or dark.
    let mut native_appearance = false;

    unsafe {
        // ── 1. Theme detection ───────────────────────────────────────
        let nsapp_cls = lib.cls(b"NSApplication\0");
        let shared_sel = lib.sel(b"sharedApplication\0");
        let app = lib.send_id(nsapp_cls, shared_sel);

        let mut effective_appearance: Id = core::ptr::null_mut();
        if !app.is_null() {
            let appearance = lib.send_id(app, lib.sel(b"effectiveAppearance\0"));
            if !appearance.is_null() {
                effective_appearance = appearance;
                if let Some(name) =
                    nsstring_to_string(&lib, lib.send_id(appearance, lib.sel(b"name\0")))
                {
                    native_appearance = true;
                    if name.contains("Dark") {
                        style = defaults::macos_modern_dark();
                    }
                }
            }
        }

        // Resolve semantic NSColors against the app's `effectiveAppearance` (without setting
        // `NSAppearance.currentAppearance`, dynamic colors resolve to the default Light palette).
        let ns_appearance_cls = lib.cls(b"NSAppearance\0");
        let previous_appearance = lib.send_id(ns_appearance_cls, lib.sel(b"currentAppearance\0"));
        if !effective_appearance.is_null() {
            let _ = lib.send_id_id(
                ns_appearance_cls,
                lib.sel(b"setCurrentAppearance:\0"),
                effective_appearance,
            );
        }

        let nsc = lib.cls(b"NSColor\0");
        startup.mark("style:appearance_read");

        macro_rules! q {
            ($field:ident, $sel:expr) => {
                if let Some(c) = extract_color(&lib, lib.send_id(nsc, lib.sel($sel))) {
                    style.colors.$field = OptionColorU::Some(c);
                }
            };
        }

        q!(text, b"labelColor\0");
        q!(secondary_text, b"secondaryLabelColor\0");
        q!(tertiary_text, b"tertiaryLabelColor\0");
        q!(background, b"textBackgroundColor\0");
        q!(accent, b"controlAccentColor\0");
        q!(button_face, b"controlColor\0");
        q!(button_text, b"controlTextColor\0");
        q!(disabled_text, b"disabledControlTextColor\0");
        q!(window_background, b"windowBackgroundColor\0");
        q!(selection_background, b"selectedContentBackgroundColor\0");
        q!(selection_text, b"selectedTextColor\0");
        q!(
            selection_background_inactive,
            b"unemphasizedSelectedContentBackgroundColor\0"
        );
        q!(link, b"linkColor\0");
        q!(separator, b"separatorColor\0");
        q!(grid, b"gridColor\0");

        // Guard selectors introduced in macOS 10.14+; unsupported slots keep theme defaults.
        macro_rules! q_if_known {
            ($field:ident, $sel:expr) => {{
                let sel = lib.sel($sel);
                if lib.responds_to(nsc, sel) {
                    if let Some(c) = extract_color(&lib, lib.send_id(nsc, sel)) {
                        style.colors.$field = OptionColorU::Some(c);
                    }
                }
            }};
        }

        q_if_known!(accent_text, b"alternateSelectedControlTextColor\0");
        q_if_known!(under_page_background, b"underPageBackgroundColor\0");
        q_if_known!(selection_text_inactive, b"unemphasizedSelectedTextColor\0");
        q_if_known!(find_highlight, b"findHighlightColor\0");
        q_if_known!(control_background, b"controlBackgroundColor\0");
        q_if_known!(placeholder_text, b"placeholderTextColor\0");
        q_if_known!(text_selection_background, b"selectedTextBackgroundColor\0");
        // Semantic status colors (`system:danger`, `system:warning`, `system:success`); foreground
        // text colors keep theme defaults.
        q_if_known!(danger, b"systemRedColor\0");
        q_if_known!(warning, b"systemOrangeColor\0");
        q_if_known!(success, b"systemGreenColor\0");
        // Sidebars use vibrancy materials on macOS, so `sidebar_background` / `sidebar_selection` stay unset.

        // Put back whatever was current, so this probe cannot leak an
        // appearance into unrelated AppKit drawing on this thread.
        if !effective_appearance.is_null() {
            let _ = lib.send_id_id(
                ns_appearance_cls,
                lib.sel(b"setCurrentAppearance:\0"),
                previous_appearance,
            );
        }

        // Focus ring color lives in FocusVisuals, not SystemColors.
        if let Some(c) = extract_color(
            &lib,
            lib.send_id(nsc, lib.sel(b"keyboardFocusIndicatorColor\0")),
        ) {
            style.focus_visuals.focus_ring_color = OptionColorU::Some(c);
        }

        startup.mark("style:colors_read");
        // ── 3. Fonts from NSFont ─────────────────────────────────────
        let nsfont = lib.cls(b"NSFont\0");

        // [NSFont systemFontOfSize:0] → returns default size
        {
            let sys_sel = lib.sel(b"systemFontOfSize:\0");
            let f: unsafe extern "C" fn(Id, Sel, f64) -> Id = core::mem::transmute(lib.msg_send);
            let font = f(nsfont, sys_sel, 0.0);
            if !font.is_null() {
                if let Some(name) =
                    nsstring_to_string(&lib, lib.send_id(font, lib.sel(b"familyName\0")))
                {
                    style.fonts.ui_font = azul_css::corety::OptionString::Some(name.into());
                }
                let size = lib.send_f64(font, lib.sel(b"pointSize\0"));
                if size > 0.0 {
                    style.fonts.ui_font_size = azul_css::corety::OptionF32::Some(size as f32);
                }
            }
        }

        // [NSFont monospacedSystemFontOfSize:0 weight:NSFontWeightRegular(0.0)]
        {
            let mono_sel = lib.sel(b"monospacedSystemFontOfSize:weight:\0");
            let f: unsafe extern "C" fn(Id, Sel, f64, f64) -> Id =
                core::mem::transmute(lib.msg_send);
            let font = f(nsfont, mono_sel, 0.0, 0.0); // weight 0.0 = Regular
            if !font.is_null() {
                if let Some(name) =
                    nsstring_to_string(&lib, lib.send_id(font, lib.sel(b"familyName\0")))
                {
                    style.fonts.monospace_font = azul_css::corety::OptionString::Some(name.into());
                }
                let size = lib.send_f64(font, lib.sel(b"pointSize\0"));
                if size > 0.0 {
                    style.fonts.monospace_font_size =
                        azul_css::corety::OptionF32::Some(size as f32);
                }
            }
        }

        startup.mark("style:fonts_read");
        // ── 4. Input metrics from NSEvent ────────────────────────────
        let nsevent = lib.cls(b"NSEvent\0");
        let dci = lib.send_f64(nsevent, lib.sel(b"doubleClickInterval\0"));
        if dci > 0.0 {
            style.input.double_click_time_ms = (dci * 1000.0) as u32;
        }

        // ── 5. Scrollbar preferences from NSScroller ─────────────────
        let nsscroller = lib.cls(b"NSScroller\0");
        let scroller_style = lib.send_i64(nsscroller, lib.sel(b"preferredScrollerStyle\0"));
        style.scrollbar_preferences = ScrollbarPreferences {
            visibility: match scroller_style {
                0 => ScrollbarVisibility::Always,        // NSScrollerStyleLegacy
                1 => ScrollbarVisibility::WhenScrolling, // NSScrollerStyleOverlay
                _ => ScrollbarVisibility::Automatic,
            },
            track_click: ScrollbarTrackClick::PageUpDown,
        };

        // ── 6. Accessibility from NSWorkspace ────────────────────────
        let nsworkspace = lib.cls(b"NSWorkspace\0");
        let ws = lib.send_id(nsworkspace, lib.sel(b"sharedWorkspace\0"));
        if !ws.is_null() {
            native_accessibility = true;
            let reduce_motion =
                lib.send_bool(ws, lib.sel(b"accessibilityDisplayShouldReduceMotion\0"));
            let increase_contrast =
                lib.send_bool(ws, lib.sel(b"accessibilityDisplayShouldIncreaseContrast\0"));
            let reduce_transparency = lib.send_bool(
                ws,
                lib.sel(b"accessibilityDisplayShouldReduceTransparency\0"),
            );

            if reduce_motion {
                style.prefers_reduced_motion = BoolCondition::True;
            }
            if increase_contrast {
                style.prefers_high_contrast = BoolCondition::True;
            }

            style.accessibility = AccessibilitySettings {
                prefers_reduced_motion: reduce_motion,
                prefers_high_contrast: increase_contrast,
                prefers_reduced_transparency: reduce_transparency,
                text_scale_factor: 1.0,
                ..Default::default()
            };

            style.text_rendering.increased_contrast = increase_contrast;

            // ── 6b. Animation metrics from accessibility ─────────────
            style.animation.animations_enabled = !reduce_motion;
        }

        startup.mark("style:input_scrollbar_accessibility_read");
        // ── 7. OS version from NSProcessInfo ─────────────────────────
        let nspi = lib.cls(b"NSProcessInfo\0");
        let pi = lib.send_id(nspi, lib.sel(b"processInfo\0"));
        if !pi.is_null() {
            // `NSOperatingSystemVersion` is 24 bytes (3 x NSInteger, >16 bytes), requiring
            // `msg_send_stret` (`objc_msgSend_stret` on x86-64, `objc_msgSend` on arm64).
            #[repr(C)]
            struct NSOperatingSystemVersion {
                major: i64,
                minor: i64,
                patch: i64,
            }
            let osv_sel = lib.sel(b"operatingSystemVersion\0");
            let f: unsafe extern "C" fn(Id, Sel) -> NSOperatingSystemVersion =
                core::mem::transmute(lib.msg_send_stret);
            let v = f(pi, osv_sel);
            style.os_version = match v.major {
                // Apple changed version numbering: macOS 15 (Sequoia) → macOS 26 (Tahoe) in 2025
                26 => OsVersion::MACOS_TAHOE,
                15 => OsVersion::MACOS_SEQUOIA,
                14 => OsVersion::MACOS_SONOMA,
                13 => OsVersion::MACOS_VENTURA,
                12 => OsVersion::MACOS_MONTEREY,
                11 => OsVersion::MACOS_BIG_SUR,
                _ => OsVersion::MACOS_SONOMA,
            };
        }

        // ── 8. System language from NSLocale ─────────────────────────
        let nslocale = lib.cls(b"NSLocale\0");
        let cur_locale = lib.send_id(nslocale, lib.sel(b"currentLocale\0"));
        if !cur_locale.is_null() {
            if let Some(ident) = nsstring_to_string(
                &lib,
                lib.send_id(cur_locale, lib.sel(b"localeIdentifier\0")),
            ) {
                // "en_US" → "en-US", RTL-ness from the app's known languages
                style.language =
                    azul_css::system::SystemLanguage::resolve(&ident, known_languages);
            }
        }
    }

    startup.mark("style:version_and_locale_read");
    style.platform = Platform::MacOs;

    // macOS HIG: fixed visual hints
    style.visual_hints = azul_css::system::VisualHints {
        show_button_images: false, // macOS HIG: standard push buttons don't show icons
        show_menu_images: true,    // menus can show icons
        toolbar_style: azul_css::system::ToolbarStyle::IconsOnly, // default toolbar style
        show_tooltips: true,
        flash_on_alert: true,
    };

    // ── CLI-based fallback discovery ────────────────────────────────────
    discover_macos_cli_extras(&mut style, known_languages, native_appearance);

    startup.mark("style:cli_extras");
    // OS version: if native detection did not set it, try sw_vers
    if style.os_version == OsVersion::MACOS_SONOMA {
        // Native detection defaults unknown versions to `MACOS_SONOMA`; refine via CLI if needed.
        let cli_version = detect_macos_version();
        if cli_version != OsVersion::MACOS_SONOMA {
            style.os_version = cli_version;
        }
    }

    // Only shell out to `defaults read` if `NSWorkspace` failed to answer accessibility flags.
    use crate::desktop::shell2::common::style_discovery::cli_fallback_wanted;
    if cli_fallback_wanted(native_accessibility, style.prefers_reduced_motion) {
        style.prefers_reduced_motion = detect_macos_reduced_motion();
    }
    if cli_fallback_wanted(native_accessibility, style.prefers_high_contrast) {
        style.prefers_high_contrast = detect_macos_high_contrast();
    }

    // User stylesheets (`~/.azul/css/<theme>/` and legacy Application Support paths) are loaded
    // separately by `azul_css::rice`.

    // Apply `AZ_MODE=light|dark` last so system colors and backgrounds reflect the override.
    azul_css::system::apply_env_mode_pin(
        &mut style,
        defaults::macos_modern_light,
        defaults::macos_modern_dark,
    );

    style
}

// ── CLI fallback helpers ────────────────────────────────────────────────────

/// Spawn a subprocess and return its stdout as a trimmed `String`.
/// Returns `Err(())` if the process fails, times out, or returns non-zero.
fn run_command_with_timeout(
    program: &str,
    args: &[&str],
    timeout: core::time::Duration,
) -> Result<String, ()> {
    use std::process::{Command, Stdio};

    let mut child = Command::new(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| ())?;

    // Simple polling-based timeout
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return Err(());
                }
                let output = child.wait_with_output().map_err(|_| ())?;
                let s = String::from_utf8(output.stdout).map_err(|_| ())?;
                return Ok(s.trim().to_string());
            }
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    return Err(());
                }
                std::thread::sleep(core::time::Duration::from_millis(5));
            }
            Err(_) => return Err(()),
        }
    }
}

/// Fill in SystemStyle fields from `defaults read` CLI commands.
///
/// Only overwrites fields that have not already been set by native discovery.
fn discover_macos_cli_extras(
    style: &mut SystemStyle,
    known_languages: &[azul_css::system::SystemLanguage],
    native_appearance: bool,
) {
    let timeout = core::time::Duration::from_millis(500);

    // Dark mode fallback when `NSApplication.effectiveAppearance` could not be read.
    if !native_appearance && style.mode == DarkLightMode::Light {
        if let Ok(val) =
            run_command_with_timeout("defaults", &["read", "-g", "AppleInterfaceStyle"], timeout)
        {
            if val.eq_ignore_ascii_case("Dark") {
                *style = defaults::macos_modern_dark();
                style.platform = Platform::MacOs;
            }
        }
    }

    // ── Accent color ────────────────────────────────────────────────────
    if style.colors.accent == OptionColorU::None {
        if let Ok(val) =
            run_command_with_timeout("defaults", &["read", "-g", "AppleAccentColor"], timeout)
        {
            if let Ok(code) = val.parse::<i32>() {
                let (r, g, b) = match code {
                    -1 => (142, 142, 147), // Graphite
                    0 => (255, 59, 48),    // Red
                    1 => (255, 149, 0),    // Orange
                    2 => (255, 204, 0),    // Yellow
                    3 => (40, 205, 65),    // Green
                    4 => (0, 122, 255),    // Blue
                    5 => (175, 82, 222),   // Purple
                    6 => (255, 45, 85),    // Pink
                    _ => (0, 122, 255),    // Default to Blue
                };
                style.colors.accent = OptionColorU::Some(ColorU::new(r, g, b, 255));
            }
        }
    }

    // ── Selection / highlight color ─────────────────────────────────────
    if style.colors.selection_background == OptionColorU::None {
        if let Ok(val) =
            run_command_with_timeout("defaults", &["read", "-g", "AppleHighlightColor"], timeout)
        {
            // Format: "R G B" as floats 0.0-1.0, e.g. "0.698 0.843 1.000"
            let parts: Vec<&str> = val.split_whitespace().collect();
            if parts.len() >= 3 {
                if let (Ok(r), Ok(g), Ok(b)) = (
                    parts[0].parse::<f64>(),
                    parts[1].parse::<f64>(),
                    parts[2].parse::<f64>(),
                ) {
                    style.colors.selection_background = OptionColorU::Some(ColorU::new(
                        (r.clamp(0.0, 1.0) * 255.0) as u8,
                        (g.clamp(0.0, 1.0) * 255.0) as u8,
                        (b.clamp(0.0, 1.0) * 255.0) as u8,
                        255,
                    ));
                }
            }
        }
    }

    // ── Locale / language ───────────────────────────────────────────────
    if style.language.id.as_str().is_empty() {
        style.language = azul_css::system::SystemLanguage::resolve(
            detect_language_macos().as_str(),
            known_languages,
        );
    }
}

/// Detects the macOS version via `sw_vers -productVersion`, falling back to `MACOS_SONOMA`.
fn detect_macos_version() -> OsVersion {
    let timeout = core::time::Duration::from_millis(500);
    let version_str = match run_command_with_timeout("sw_vers", &["-productVersion"], timeout) {
        Ok(s) => s,
        Err(()) => return OsVersion::MACOS_SONOMA,
    };

    // Parse "Major.Minor.Patch" or "Major.Minor"
    let parts: Vec<&str> = version_str.split('.').collect();
    let major: u32 = match parts.first().and_then(|s| s.parse().ok()) {
        Some(v) => v,
        None => return OsVersion::MACOS_SONOMA,
    };
    let minor: u32 = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);

    match major {
        26 => OsVersion::MACOS_TAHOE,
        15 => OsVersion::MACOS_SEQUOIA,
        14 => OsVersion::MACOS_SONOMA,
        13 => OsVersion::MACOS_VENTURA,
        12 => OsVersion::MACOS_MONTEREY,
        11 => OsVersion::MACOS_BIG_SUR,
        10 => match minor {
            15 => OsVersion::MACOS_CATALINA,
            14 => OsVersion::MACOS_MOJAVE,
            13 => OsVersion::MACOS_HIGH_SIERRA,
            12 => OsVersion::MACOS_SIERRA,
            11 => OsVersion::MACOS_EL_CAPITAN,
            10 => OsVersion::MACOS_YOSEMITE,
            9 => OsVersion::MACOS_MAVERICKS,
            _ => OsVersion::MACOS_SONOMA,
        },
        _ => OsVersion::MACOS_SONOMA,
    }
}

/// Detect whether the user has enabled "Reduce motion" via the CLI.
fn detect_macos_reduced_motion() -> BoolCondition {
    let timeout = core::time::Duration::from_millis(500);
    match run_command_with_timeout(
        "defaults",
        &["read", "com.apple.universalaccess", "reduceMotion"],
        timeout,
    ) {
        Ok(val) if val.trim() == "1" => BoolCondition::True,
        _ => BoolCondition::False,
    }
}

/// Detect whether the user has enabled "Increase contrast" via the CLI.
fn detect_macos_high_contrast() -> BoolCondition {
    let timeout = core::time::Duration::from_millis(500);
    match run_command_with_timeout(
        "defaults",
        &["read", "com.apple.universalaccess", "increaseContrast"],
        timeout,
    ) {
        Ok(val) if val.trim() == "1" => BoolCondition::True,
        _ => BoolCondition::False,
    }
}

/// Detect the system language from `defaults read -g AppleLocale`,
/// falling back to `AppleLanguages` array.  Returns a BCP 47 string
/// (e.g. "de-DE"), or an empty string on failure.
fn detect_language_macos() -> AzString {
    let timeout = core::time::Duration::from_millis(500);

    // Try AppleLocale first: returns e.g. "de_DE"
    if let Ok(val) = run_command_with_timeout("defaults", &["read", "-g", "AppleLocale"], timeout) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            let bcp47 = trimmed.replace('_', "-");
            return AzString::from(bcp47);
        }
    }

    // Fallback: AppleLanguages array, e.g. '(\n    "en-US",\n    "de-DE"\n)'
    if let Ok(val) =
        run_command_with_timeout("defaults", &["read", "-g", "AppleLanguages"], timeout)
    {
        // Extract the first quoted language tag
        for line in val.lines() {
            let trimmed = line
                .trim()
                .trim_matches(|c: char| c == '"' || c == ',' || c == '(' || c == ')');
            let trimmed = trimmed.trim();
            if !trimmed.is_empty() && trimmed.contains('-') {
                return AzString::from(String::from(trimmed));
            }
        }
    }

    AzString::from(String::new())
}

// Runtime light/dark switching.

/// Queries `NSApp.effectiveAppearance` on the main thread (AppKit must stay on the loop thread;
/// reading it is a fast in-process `objc_msgSend` without IPC or subprocesses).
pub(crate) fn probe_effective_appearance() -> Option<DarkLightMode> {
    // Cache `ObjcLib` per thread so periodic polls do not repeatedly `dlopen`/`dlclose` AppKit
    // (AppKit is main-thread-only, avoiding `Sync` requirements on raw handles).
    std::thread_local! {
        static LIB: Option<ObjcLib> = ObjcLib::load();
    }

    LIB.with(|lib| {
        let lib = lib.as_ref()?;
        probe_with(lib)
    })
}

/// The appearance read itself, split out so the cached handle can be borrowed.
#[allow(clippy::unnecessary_wraps)]
fn probe_with(lib: &ObjcLib) -> Option<DarkLightMode> {
    unsafe {
        let app = lib.send_id(lib.cls(b"NSApplication\0"), lib.sel(b"sharedApplication\0"));
        if app.is_null() {
            return None;
        }
        let appearance = lib.send_id(app, lib.sel(b"effectiveAppearance\0"));
        if appearance.is_null() {
            return None;
        }
        let name = nsstring_to_string(lib, lib.send_id(appearance, lib.sel(b"name\0")))?;
        Some(if name.contains("Dark") {
            DarkLightMode::Dark
        } else {
            DarkLightMode::Light
        })
    }
}

/// Backstop poll interval for system style properties that do not trigger
/// `viewDidChangeEffectiveAppearance` (such as accent/highlight colors, fonts, and accessibility flags).
const APPEARANCE_POLL_INTERVAL: core::time::Duration = core::time::Duration::from_secs(2);

std::thread_local! {
    /// Timestamp of the last main-thread appearance probe, shared across windows on this thread.
    static LAST_APPEARANCE_POLL: core::cell::Cell<Option<std::time::Instant>> =
        const { core::cell::Cell::new(None) };
}

/// Polls system appearance (throttled to `APPEARANCE_POLL_INTERVAL`) and returns a re-discovered
/// `SystemStyle` if the desktop theme changed, letting the caller apply `adopt_system_style`.
pub(crate) fn adopt_observed_theme(
    common: &mut crate::desktop::shell2::common::event::CommonWindowState,
) -> Option<alloc::sync::Arc<SystemStyle>> {
    let now = std::time::Instant::now();
    let due = LAST_APPEARANCE_POLL.with(|c| match c.get() {
        Some(last) if now.duration_since(last) < APPEARANCE_POLL_INTERVAL => false,
        _ => {
            c.set(Some(now));
            true
        }
    });
    if !due {
        return None;
    }

    adopt_probed_theme(common)
}

/// Immediately handles `viewDidChangeEffectiveAppearance` without poll throttling, advancing
/// `LAST_APPEARANCE_POLL` so the next backstop poll waits a full interval.
pub(crate) fn adopt_announced_theme(
    common: &mut crate::desktop::shell2::common::event::CommonWindowState,
) -> Option<alloc::sync::Arc<SystemStyle>> {
    LAST_APPEARANCE_POLL.with(|c| c.set(Some(std::time::Instant::now())));
    adopt_probed_theme(common)
}

/// The probe-and-adopt body both entry points share.
fn adopt_probed_theme(
    common: &mut crate::desktop::shell2::common::event::CommonWindowState,
) -> Option<alloc::sync::Arc<SystemStyle>> {
    use azul_core::window::DarkLightMode;

    let theme = probe_effective_appearance()?;
    let theme = match theme {
        DarkLightMode::Dark => DarkLightMode::Dark,
        DarkLightMode::Light => DarkLightMode::Light,
    };
    // Track desktop appearance separately from pinned window themes so switching back to
    // system-following mode restores the current desktop theme immediately.
    if common.desktop_theme() == theme {
        return None;
    }
    let window_theme = common.adopt_desktop_theme(theme);

    // The diff pipeline compares against previous_window_state to decide that a
    // ThemeChanged event fired; without this snapshot the event is never
    // determined and no callback runs.
    common.snapshot_window_state_baseline("macos.adopt_observed_theme");

    if let Some(window_theme) = window_theme {
        common.update_unsynced_state(|ws| ws.mode = window_theme);
    }

    // Re-discover the full `SystemStyle` (matching Windows `WM_THEMECHANGED`) so dynamic colors
    // and metrics update, preserving the resolved startup language for RTL detection.
    let held_language = common.system_style.language.clone();
    Some(rediscovered_style_for(
        theme,
        core::slice::from_ref(&held_language),
    ))
}

/// Caches the re-discovered `SystemStyle` per theme switch so multiple windows on the same
/// switch do not repeat AppKit queries while still refreshing if the user switches back.
fn rediscovered_style_for(theme: azul_core::window::DarkLightMode, known_languages: &[azul_css::system::SystemLanguage]) -> alloc::sync::Arc<SystemStyle> {
    use std::sync::Mutex;

    static CACHE: Mutex<
        Option<(
            azul_core::window::DarkLightMode,
            alloc::sync::Arc<SystemStyle>,
        )>,
    > = Mutex::new(None);

    let mut guard = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((cached_theme, style)) = guard.as_ref() {
        if *cached_theme == theme {
            return alloc::sync::Arc::clone(style);
        }
    }
    let style = alloc::sync::Arc::new(discover(known_languages));
    *guard = Some((theme, alloc::sync::Arc::clone(&style)));
    style
}

#[cfg(test)]
mod semantic_colour_tests {
    /// Verifies macOS populates semantic `danger`, `warning`, and `success` colors from AppKit.
    #[test]
    fn the_mac_names_its_danger_warning_and_success_colours() {
        let style = super::discover(&[]);
        assert!(style.colors.danger.is_some(), "systemRedColor");
        assert!(style.colors.warning.is_some(), "systemOrangeColor");
        assert!(style.colors.success.is_some(), "systemGreenColor");
    }
}

