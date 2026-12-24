//! Native Windows system style discovery via `LoadLibraryA` / `GetProcAddress` and direct
//! registry/locale Win32 calls (`RegGetValueW`, `GetUserDefaultLocaleName`, no child processes).
//!
//! Queries `User32.dll` for system metrics, colors, and input timing, then frees loaded handles.

#![allow(non_snake_case)]

use alloc::string::String;
use core::ffi::c_void;

use azul_css::{
    accessibility_raw::RawWindows,
    corety::AzString,
    dynamic_selector::{BoolCondition, OsVersion},
    props::basic::color::{ColorU, OptionColorU},
    system::{
        defaults, windows_accent, InputMetrics, Platform, SubpixelType, TextRenderingHints, DarkLightMode,
    },
};

// kernel32 functions (always linked on Windows)

extern "system" {
    fn LoadLibraryA(name: *const u8) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
}

// Win32 constants

const SM_CXDOUBLECLK: i32 = 36;
const SM_CYDOUBLECLK: i32 = 37;
const SM_CXDRAG: i32 = 68;
const SM_CXVSCROLL: i32 = 2;

const SPI_GETFONTSMOOTHING: u32 = 0x004A;
const SPI_GETFONTSMOOTHINGTYPE: u32 = 0x200A;
const SPI_GETWHEELSCROLLLINES: u32 = 0x0068;
const SPI_GETMOUSEHOVERTIME: u32 = 0x0066;
const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
const SPI_GETHIGHCONTRAST: u32 = 0x0042;
const SPI_GETSCREENREADER: u32 = 0x0046;
const SPI_GETMESSAGEDURATION: u32 = 0x2016;
/// `HCF_HIGHCONTRASTON`: a high contrast (contrast) theme is in force.
const HCF_HIGHCONTRASTON: u32 = 0x0000_0001;
const SPI_GETKEYBOARDCUES: u32 = 0x100A;
const SPI_GETBEEP: u32 = 0x0001;
const SPI_GETCARETWIDTH: u32 = 0x2006;

const FE_FONTSMOOTHINGSTANDARD: u32 = 1;
const FE_FONTSMOOTHINGCLEARTYPE: u32 = 2;

// Function pointer types

type FnGetSystemMetrics = unsafe extern "system" fn(i32) -> i32;
type FnGetDoubleClickTime = unsafe extern "system" fn() -> u32;
type FnGetCaretBlinkTime = unsafe extern "system" fn() -> u32;
type FnSystemParametersInfoW = unsafe extern "system" fn(u32, u32, *mut c_void, u32) -> i32;
type FnGetSysColor = unsafe extern "system" fn(i32) -> u32;

// Library wrapper

struct User32 {
    GetSystemMetrics: FnGetSystemMetrics,
    GetDoubleClickTime: FnGetDoubleClickTime,
    GetCaretBlinkTime: FnGetCaretBlinkTime,
    SystemParametersInfoW: FnSystemParametersInfoW,
    GetSysColor: FnGetSysColor,
    _handle: *mut c_void,
}

impl User32 {
    fn load() -> Option<Self> {
        unsafe {
            let h = LoadLibraryA(b"User32.dll\0".as_ptr());
            if h.is_null() {
                return None;
            }

            macro_rules! sym {
                ($name:ident, $ty:ty) => {{
                    let p = GetProcAddress(h, concat!(stringify!($name), "\0").as_ptr());
                    if p.is_null() {
                        FreeLibrary(h);
                        return None;
                    }
                    core::mem::transmute::<_, $ty>(p)
                }};
            }

            Some(User32 {
                GetSystemMetrics: sym!(GetSystemMetrics, FnGetSystemMetrics),
                GetDoubleClickTime: sym!(GetDoubleClickTime, FnGetDoubleClickTime),
                GetCaretBlinkTime: sym!(GetCaretBlinkTime, FnGetCaretBlinkTime),
                SystemParametersInfoW: sym!(SystemParametersInfoW, FnSystemParametersInfoW),
                GetSysColor: sym!(GetSysColor, FnGetSysColor),
                _handle: h,
            })
        }
    }
}

impl Drop for User32 {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self._handle);
        }
    }
}

// Helpers

fn color_from_sys(u32: &FnGetSysColor, index: i32) -> ColorU {
    let c = unsafe { u32(index) };
    // GetSysColor returns 0x00BBGGRR
    let r = (c & 0xFF) as u8;
    let g = ((c >> 8) & 0xFF) as u8;
    let b = ((c >> 16) & 0xFF) as u8;
    ColorU::new_rgb(r, g, b)
}

// Public entry point

/// Discover Windows system style via LoadLibrary.
///
/// Falls back to `defaults::windows_11_light()` if any DLL fails to load.
pub(crate) fn discover(known_languages: &[azul_css::system::SystemLanguage]) -> azul_css::system::SystemStyle {
    discover_timed(
        known_languages,
        &crate::desktop::startup_timeline::StartupTimeline::disabled(),
    )
}

/// [`discover`] for the start of the app: each step of it is a mark of the startup timeline (`AZ_STARTUP=1`).
pub(crate) fn discover_timed(
    known_languages: &[azul_css::system::SystemLanguage],
    startup: &crate::desktop::startup_timeline::StartupTimeline,
) -> azul_css::system::SystemStyle {
    let u32_lib = match User32::load() {
        Some(l) => l,
        None => return defaults::windows_11_light(),
    };
    startup.mark("style:user32_loaded");

    let mut style = defaults::windows_11_light();
    // What Windows says of the user's accessibility settings (the registry and
    // `SystemParametersInfo`), filled below and turned into the typed preferences at the end.
    let mut raw = RawWindows::default();

    unsafe {
        // Input metrics
        style.input = InputMetrics {
            double_click_time_ms: (u32_lib.GetDoubleClickTime)(),
            double_click_distance_px: (u32_lib.GetSystemMetrics)(SM_CXDOUBLECLK) as f32,
            drag_threshold_px: (u32_lib.GetSystemMetrics)(SM_CXDRAG) as f32,
            caret_blink_rate_ms: (u32_lib.GetCaretBlinkTime)(),
            caret_width_px: {
                let mut w: u32 = 1;
                (u32_lib.SystemParametersInfoW)(
                    SPI_GETCARETWIDTH,
                    0,
                    &mut w as *mut u32 as *mut c_void,
                    0,
                );
                w as f32
            },
            wheel_scroll_lines: {
                let mut lines: u32 = 3;
                (u32_lib.SystemParametersInfoW)(
                    SPI_GETWHEELSCROLLLINES,
                    0,
                    &mut lines as *mut u32 as *mut c_void,
                    0,
                );
                lines
            },
            hover_time_ms: {
                let mut hover: u32 = 400;
                (u32_lib.SystemParametersInfoW)(
                    SPI_GETMOUSEHOVERTIME,
                    0,
                    &mut hover as *mut u32 as *mut c_void,
                    0,
                );
                hover
            },
        };

        // System colors (classic GetSysColor: COLOR_WINDOW=5, WINDOWTEXT=8, HIGHLIGHT=13,
        // HIGHLIGHTTEXT=14, BTNFACE=15, BTNTEXT=18, GRAYTEXT=17)
        style.colors.window_background =
            OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 5));
        style.colors.text = OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 8));
        style.colors.selection_background =
            OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 13));
        style.colors.selection_text = OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 14));
        style.colors.button_face = OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 15));
        style.colors.button_text = OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 18));
        style.colors.disabled_text = OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 17));
        // Remaining semantic slots (kept under high contrast; otherwise replaced by `adopt_theme_palette`):
        // COLOR_WINDOW=5, HIGHLIGHT=13, HIGHLIGHTTEXT=14, BTNSHADOW=16, GRAYTEXT=17, HOTLIGHT=26.
        style.colors.control_background =
            OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 5));
        style.colors.placeholder_text =
            OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 17));
        style.colors.text_selection_background =
            OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 13));
        // A selection in a window without the keyboard: BTNFACE under BTNTEXT.
        style.colors.text_selection_background_inactive =
            OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 15));
        style.colors.selection_text_inactive =
            OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 18));
        style.colors.accent_text = OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 14));
        style.colors.separator = OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 16));
        style.colors.link = OptionColorU::Some(color_from_sys(&u32_lib.GetSysColor, 26));

        // Text rendering hints
        {
            let mut smoothing: i32 = 0;
            (u32_lib.SystemParametersInfoW)(
                SPI_GETFONTSMOOTHING,
                0,
                &mut smoothing as *mut i32 as *mut c_void,
                0,
            );
            let mut smooth_type: u32 = 0;
            (u32_lib.SystemParametersInfoW)(
                SPI_GETFONTSMOOTHINGTYPE,
                0,
                &mut smooth_type as *mut u32 as *mut c_void,
                0,
            );
            style.text_rendering = TextRenderingHints {
                font_smoothing_enabled: smoothing != 0,
                subpixel_type: if smooth_type == FE_FONTSMOOTHINGCLEARTYPE {
                    SubpixelType::Rgb // ClearType defaults to horizontal RGB
                } else {
                    SubpixelType::None
                },
                font_smoothing_gamma: 1000,
                increased_contrast: false,
            };
        }

        // `DwmGetColorizationColor` reports window-frame colorization, not UI accent;
        // `discover_windows_cli_extras` reads the UI accent from the registry.

        // Fallback dark-mode heuristic from `GetSysColor` luminance (< 128);
        // `discover_windows_cli_extras` checks `AppsUseLightTheme` directly.
        if let Some(ref bg) = style.colors.window_background.as_option() {
            let luma = (bg.r as u16 + bg.g as u16 + bg.b as u16) / 3;
            if luma < 128 {
                style.mode = DarkLightMode::Dark;
            }
        }

        // Animation metrics
        {
            // What `SystemParametersInfo` says of the user's accessibility settings; an option
            // whose call failed is one nobody answered, and the style keeps its default.
            read_spi_preferences(&u32_lib, &mut raw);
            let anim = raw.client_area_animation.unwrap_or(true);
            let kb_cues = raw.keyboard_cues.unwrap_or(false);
            style.animation = azul_css::system::AnimationMetrics {
                animations_enabled: anim,
                animation_duration_factor: 1.0,
                focus_indicator_behavior: if kb_cues {
                    azul_css::system::FocusBehavior::AlwaysVisible
                } else {
                    azul_css::system::FocusBehavior::KeyboardOnly
                },
            };
        }

        // Audio metrics
        {
            let mut beep: i32 = 1;
            (u32_lib.SystemParametersInfoW)(
                SPI_GETBEEP,
                0,
                &mut beep as *mut i32 as *mut c_void,
                0,
            );
            style.audio = azul_css::system::AudioMetrics {
                event_sounds_enabled: beep != 0,
                input_feedback_sounds_enabled: false,
            };
        }
    }

    style.platform = Platform::Windows;
    startup.mark("style:metrics_and_colors_read");

    // Registry and locale, read natively
    discover_windows_cli_extras(&mut style);
    startup.mark("style:theme_and_accent_read");
    style.os_version = detect_windows_version();
    startup.mark("style:version_read");
    style.language = reported_language(known_languages).unwrap_or_else(|| {
        azul_css::system::SystemLanguage::resolve(detect_language_windows().as_str(), known_languages)
    });
    startup.mark("style:language_read");

    // The registry half of the settings (the text size slider, the transparency effects, the pointer
    // size, the colour filters, mono audio) and the fallbacks of the two `SystemParametersInfo`
    // answers that did not come.
    read_windows_registry_preferences(&mut raw);
    let high_contrast = raw.high_contrast == Some(true);
    style.set_preferences(raw.into_preferences());
    if raw.dynamic_scrollbars == Some(false) {
        style.scrollbar_preferences.visibility = azul_css::system::ScrollbarVisibility::Always;
    }

    // GetSysColor stays light in dark mode; use the palette of the discovered theme (not under high contrast).
    if !high_contrast {
        let theme = style.mode;
        // Selected text is the pair of the user's scheme in both modes (HIGHLIGHT under HIGHLIGHTTEXT).
        let (selection, selected) = (style.colors.text_selection_background, style.colors.selection_text);
        azul_css::system::adopt_theme_palette(
            &mut style,
            theme,
            defaults::windows_11_light,
            defaults::windows_11_dark,
        );
        style.colors.text_selection_background = selection;
        style.colors.selection_text = selected;
    }

    // Load user stylesheets (`%USERPROFILE%\.azul\css\<theme>\` and legacy `%APPDATA%\azul\styles\<exe>.css`).

    discover_windows_riced_style(&mut style);

    // `AZ_MODE=light|dark` overrides discovered mode and theme palette at the system-style level.
    azul_css::system::apply_env_mode_pin(
        &mut style,
        defaults::windows_11_light,
        defaults::windows_11_dark,
    );

    style
}

// Native registry and locale queries (`RegGetValueW` and `GetUserDefaultLocaleName`),
// formatted for `style_discovery::reg_value_text` and `azul_css::system::windows_accent`.

type FnRegGetValueW =
    unsafe extern "system" fn(isize, *const u16, *const u16, u32, *mut u32, *mut c_void, *mut u32) -> i32;
type FnGetUserDefaultLocaleName = unsafe extern "system" fn(*mut u16, i32) -> i32;
type FnGetUserPreferredUiLanguages = unsafe extern "system" fn(u32, *mut u32, *mut u16, *mut u32) -> i32;

/// `HKEY_CURRENT_USER` and `HKEY_LOCAL_MACHINE`: predefined handles, sign-extended like the header's casts.
const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
const HKEY_LOCAL_MACHINE: isize = 0x8000_0002_u32 as i32 as isize;
/// `RRF_RT_ANY`: whatever type the value has (a `REG_EXPAND_SZ` comes back expanded, as `REG_SZ`).
const RRF_RT_ANY: u32 = 0x0000_ffff;
/// The longest value read: the discovery reads numbers, short strings and a 32-byte palette.
const REG_READ_MAX: usize = 1024;
/// `LOCALE_NAME_MAX_LENGTH`.
const LOCALE_NAME_MAX_LENGTH: usize = 85;
/// `MUI_LANGUAGE_NAME`: the languages of `GetUserPreferredUILanguages` as names (`de-DE`), not as ids.
const MUI_LANGUAGE_NAME: u32 = 0x8;
/// The most UTF-16 units of the user's list of languages that are read: a handful of languages of five to ten
/// letters each; a list that is longer than this is a broken answer.
const UI_LANGUAGES_MAX: usize = 1024;

/// A library of the system loaded for one read (like [`User32`]), with one function out of it.
fn load_symbol(library: &[u8], symbol: &[u8]) -> Option<(*mut c_void, *mut c_void)> {
    // SAFETY: both names are NUL-terminated byte strings; the handle is freed by the caller.
    unsafe {
        let handle = LoadLibraryA(library.as_ptr());
        if handle.is_null() {
            return None;
        }
        let address = GetProcAddress(handle, symbol.as_ptr());
        if address.is_null() {
            FreeLibrary(handle);
            return None;
        }
        Some((handle, address))
    }
}

/// One registry value of `hive` + `subkey`: its type and its bytes.
fn registry_value(hive: isize, subkey: &str, name: &str) -> Option<(u32, Vec<u8>)> {
    let (handle, address) = load_symbol(b"advapi32.dll\0", b"RegGetValueW\0")?;
    // SAFETY: `address` is RegGetValueW of the loaded advapi32 (the signature is Microsoft's), the
    // strings are NUL-terminated UTF-16, the buffer has the size passed with it.
    let read = unsafe {
        let reg_get_value: FnRegGetValueW = core::mem::transmute(address);
        let wide = |text: &str| text.encode_utf16().chain(core::iter::once(0)).collect::<Vec<u16>>();
        let (subkey, name) = (wide(subkey), wide(name));
        let mut buffer = [0_u8; REG_READ_MAX];
        let mut size = REG_READ_MAX as u32;
        let mut value_type = 0_u32;
        let status = reg_get_value(
            hive,
            subkey.as_ptr(),
            name.as_ptr(),
            RRF_RT_ANY,
            &mut value_type,
            buffer.as_mut_ptr().cast::<c_void>(),
            &mut size,
        );
        (status == 0).then(|| (value_type, buffer[..(size as usize).min(REG_READ_MAX)].to_vec()))
    };
    // SAFETY: the handle came from LoadLibraryA above; nothing uses the function after this.
    unsafe {
        FreeLibrary(handle);
    }
    read
}

/// What `reg query <key> /v <name>` (or `reg query <key>`, for the values named) printed, from the registry API:
/// `Err(())` when none of the values exists, as `reg` failed then.
fn native_reg_query(key: &str, names: &[&str]) -> Result<String, ()> {
    let (root, subkey) = key.split_once('\\').ok_or(())?;
    let hive = match root {
        "HKCU" | "HKEY_CURRENT_USER" => HKEY_CURRENT_USER,
        "HKLM" | "HKEY_LOCAL_MACHINE" => HKEY_LOCAL_MACHINE,
        _ => return Err(()),
    };
    let text: String = names
        .iter()
        .filter_map(|name| {
            let (value_type, bytes) = registry_value(hive, subkey, name)?;
            crate::desktop::shell2::common::style_discovery::reg_value_text(name, value_type, &bytes)
        })
        .collect();
    if text.is_empty() {
        Err(())
    } else {
        Ok(text)
    }
}

/// The user's locale name (`de-DE`): what `(Get-Culture).Name` of PowerShell answers.
fn user_locale_name() -> Option<String> {
    let (handle, address) = load_symbol(b"kernel32.dll\0", b"GetUserDefaultLocaleName\0")?;
    // SAFETY: `address` is GetUserDefaultLocaleName (the signature is Microsoft's); the buffer has the
    // length passed with it.
    let name = unsafe {
        let get_name: FnGetUserDefaultLocaleName = core::mem::transmute(address);
        let mut buffer = [0_u16; LOCALE_NAME_MAX_LENGTH];
        let length = get_name(buffer.as_mut_ptr(), LOCALE_NAME_MAX_LENGTH as i32);
        // The count includes the terminating NUL.
        (length > 1).then(|| String::from_utf16_lossy(&buffer[..(length as usize - 1).min(LOCALE_NAME_MAX_LENGTH)]))
    };
    // SAFETY: the handle came from LoadLibraryA above.
    unsafe {
        FreeLibrary(handle);
    }
    name
}

/// The first of the user's preferred UI languages (`GetUserPreferredUILanguages`: the list of Settings > Time &
/// language > Language in the person's order), as a name: `de-DE`. The language the display and the apps'
/// resources are in, which is not the regional format (`user_locale_name`): a person may read English and have
/// German dates.
fn preferred_ui_language() -> Option<String> {
    let (handle, address) = load_symbol(b"kernel32.dll\0", b"GetUserPreferredUILanguages\0")?;
    // SAFETY: `address` is GetUserPreferredUILanguages (the signature is Microsoft's): the first call
    // asks for the size of the list in UTF-16 units (a null buffer), the second fills a buffer of that
    // size, which is a list of NUL-terminated names ended by one more NUL.
    let first = unsafe {
        let get_languages: FnGetUserPreferredUiLanguages = core::mem::transmute(address);
        let mut count = 0_u32;
        let mut length = 0_u32;
        let sized =
            get_languages(MUI_LANGUAGE_NAME, &mut count, core::ptr::null_mut(), &mut length) != 0;
        if sized && length > 1 && length as usize <= UI_LANGUAGES_MAX {
            let mut buffer = vec![0_u16; length as usize];
            if get_languages(MUI_LANGUAGE_NAME, &mut count, buffer.as_mut_ptr(), &mut length) != 0 {
                let end = buffer.iter().position(|unit| *unit == 0).unwrap_or(0);
                (end > 0).then(|| String::from_utf16_lossy(&buffer[..end]))
            } else {
                None
            }
        } else {
            None
        }
    };
    // SAFETY: the handle came from LoadLibraryA above.
    unsafe {
        FreeLibrary(handle);
    }
    first
}

/// The tag of the language Windows reports now: the first preferred UI language, else the name of the user's
/// regional format locale. Two cheap system calls, no process, no registry: what the once-a-second read and the
/// discovery of the style both ask, so that they agree.
pub(crate) fn read_language_tag() -> Option<String> {
    preferred_ui_language()
        .or_else(user_locale_name)
        .filter(|tag| !tag.is_empty())
}

/// The language Windows reports, as `known` resolves it (the right-to-left-ness of the app's languages).
pub(crate) fn reported_language(
    known: &[azul_css::system::SystemLanguage],
) -> Option<azul_css::system::SystemLanguage> {
    azul_css::system::SystemLanguage::from_platform_tag(&read_language_tag()?, known)
}

/// Enhances `style` with registry-based dark-mode and accent-color settings.
fn discover_windows_cli_extras(style: &mut azul_css::system::SystemStyle) {
    // Dark mode detection via registry
    if let Ok(output) = native_reg_query(
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        &["AppsUseLightTheme"],
    ) {
        if output.contains("0x0") {
            style.mode = DarkLightMode::Dark;
        } else if output.contains("0x1") {
            style.mode = DarkLightMode::Light;
        }
    }

    // UI accent color (`Explorer\Accent\AccentColorMenu` / `AccentPalette`, falling back to `DWM\AccentColor`).
    // Selection colors keep their own `GetSysColor` values.
    let accent = native_reg_query(
        windows_accent::EXPLORER_ACCENT_KEY,
        &["AccentColorMenu", "AccentPalette"],
    )
    .ok()
    .and_then(|output| windows_accent::accent_from_reg_query(&output))
    .or_else(|| {
        native_reg_query(windows_accent::DWM_KEY, &["AccentColor"])
            .ok()
            .and_then(|output| windows_accent::accent_from_reg_query(&output))
    });
    if let Some(accent) = accent {
        windows_accent::apply_accent(style, accent);
    }
}

/// One `REG_DWORD` of the current user's hive, `None` when the key or the value is not there.
fn registry_dword(subkey: &str, name: &str) -> Option<u32> {
    let (value_type, bytes) = registry_value(HKEY_CURRENT_USER, subkey, name)?;
    // 4 is REG_DWORD
    if value_type != 4 {
        return None;
    }
    Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
}

/// What `SystemParametersInfo` says of the user's accessibility settings: the client-area animation
/// switch, the keyboard cues, the high-contrast scheme, the screen-reader flag and how long a
/// notification stays. A call that fails leaves its option `None`: nobody answered.
fn read_spi_preferences(user32: &User32, raw: &mut RawWindows) {
    /// The `HIGHCONTRASTW` the system fills (`cbSize`, `dwFlags`, the name of the scheme, which is
    /// not asked for: a null pointer).
    #[repr(C)]
    struct HighContrastW {
        cb_size: u32,
        flags: u32,
        default_scheme: *mut u16,
    }
    let ask = |action: u32, size: u32, out: *mut c_void| -> bool {
        // SAFETY: `out` points to a live value of the type `action` fills, `size` is what the
        // action takes in `uiParam`.
        unsafe { (user32.SystemParametersInfoW)(action, size, out, 0) != 0 }
    };
    let mut anim: i32 = 0;
    if ask(SPI_GETCLIENTAREAANIMATION, 0, (&mut anim as *mut i32).cast()) {
        raw.client_area_animation = Some(anim != 0);
    }
    let mut kb_cues: i32 = 0;
    if ask(SPI_GETKEYBOARDCUES, 0, (&mut kb_cues as *mut i32).cast()) {
        raw.keyboard_cues = Some(kb_cues != 0);
    }
    let mut contrast = HighContrastW {
        cb_size: core::mem::size_of::<HighContrastW>() as u32,
        flags: 0,
        default_scheme: core::ptr::null_mut(),
    };
    if ask(
        SPI_GETHIGHCONTRAST,
        contrast.cb_size,
        (&mut contrast as *mut HighContrastW).cast(),
    ) {
        raw.high_contrast = Some(contrast.flags & HCF_HIGHCONTRASTON != 0);
    }
    // A screen reader that told the system (Narrator, NVDA and JAWS set it).
    let mut reader: i32 = 0;
    if ask(SPI_GETSCREENREADER, 0, (&mut reader as *mut i32).cast()) {
        raw.screen_reader = Some(reader != 0);
    }
    // "Show notifications for": the seconds a notification stays.
    let mut seconds: u32 = 0;
    if ask(SPI_GETMESSAGEDURATION, 0, (&mut seconds as *mut u32).cast()) {
        raw.message_duration_s = Some(seconds);
    }
}

/// The user's accessibility settings alone, as the typed preferences: the `SystemParametersInfo`
/// answers and the registry values, nothing else of the style (no theme, no fonts, no colours).
/// What the window's once-a-second poll asks; the system broadcasts none of the text size, the
/// transparency switch or the pointer size reliably, and this is a dozen registry reads.
pub(crate) fn read_preferences() -> Option<azul_css::accessibility::AccessibilityPreferences> {
    let user32 = User32::load()?;
    let mut raw = RawWindows::default();
    read_spi_preferences(&user32, &mut raw);
    read_windows_registry_preferences(&mut raw);
    Some(raw.into_preferences())
}

/// The settings Windows keeps in the registry, for the preferences: the "Text size" slider of
/// Settings > Accessibility (`TextScaleFactor`, a percentage that is absent while the slider is at its
/// default), "Transparency effects", the pointer size, the colour filters, mono audio. The two
/// `SystemParametersInfo` answers (high contrast, screen reader) are asked first by the caller; a
/// high contrast it could not ask is read from the registry value the system keeps.
fn read_windows_registry_preferences(raw: &mut RawWindows) {
    raw.text_scale_percent = registry_dword(r"SOFTWARE\Microsoft\Accessibility", "TextScaleFactor");
    raw.transparency_effects = registry_dword(
        r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        "EnableTransparency",
    )
    .map(|value| value != 0);
    raw.cursor_base_size = registry_dword(r"Control Panel\Cursors", "CursorBaseSize");
    raw.color_filter_active =
        registry_dword(r"Software\Microsoft\ColorFiltering", "Active").map(|value| value != 0);
    raw.color_filter_type = registry_dword(r"Software\Microsoft\ColorFiltering", "FilterType");
    raw.mono_audio = registry_dword(
        r"Software\Microsoft\Multimedia\Audio",
        "AccessibilityMonoMixState",
    )
    .map(|value| value != 0);
    // Narrator does not set the screen reader flag: its own running state does
    raw.narrator_running =
        registry_dword(r"Software\Microsoft\Narrator\NoRoam", "RunningState").map(|value| value != 0);
    raw.magnifier_running =
        registry_dword(r"Software\Microsoft\ScreenMagnifier", "RunningState").map(|value| value != 0);
    // "Always show scroll bars" (Visual effects): 0 turns the overlay bars off
    raw.dynamic_scrollbars =
        registry_dword(r"Control Panel\Accessibility", "DynamicScrollbars").map(|value| value != 0);
    if raw.high_contrast.is_none() {
        raw.high_contrast = Some(detect_windows_high_contrast() == BoolCondition::True);
    }
}

/// Detect the Windows version by reading `CurrentBuildNumber` from the
/// registry.  Returns a best-effort `OsVersion`; defaults to `WIN_10` when
/// the build number cannot be determined.
fn detect_windows_version() -> OsVersion {
    let build_str = match native_reg_query(
        r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion",
        &["CurrentBuildNumber"],
    ) {
        Ok(s) => s,
        Err(_) => return OsVersion::WIN_10,
    };

    // Parse the numeric build number from the reg output
    let build: u32 = build_str
        .split_whitespace()
        .rev()
        .find_map(|tok| tok.parse::<u32>().ok())
        .unwrap_or(0);

    match build {
        22631..=u32::MAX => OsVersion::WIN_11_24H2,
        22621..=22630 => OsVersion::WIN_11_23H2,
        22500..=22620 => OsVersion::WIN_11_22H2,
        22000..=22499 => OsVersion::WIN_11_21H2,
        19045 => OsVersion::WIN_10_22H2,
        19044 => OsVersion::WIN_10_21H2,
        19043 => OsVersion::WIN_10_21H1,
        19042 => OsVersion::WIN_10_20H2,
        19041 => OsVersion::WIN_10_2004,
        18363 => OsVersion::WIN_10_1909,
        18362 => OsVersion::WIN_10_1903,
        17763 => OsVersion::WIN_10_1809,
        17134 => OsVersion::WIN_10_1803,
        16299 => OsVersion::WIN_10_1709,
        15063 => OsVersion::WIN_10_1703,
        14393 => OsVersion::WIN_10_1607,
        10586 => OsVersion::WIN_10_1511,
        10240 => OsVersion::WIN_10_1507,
        9600 => OsVersion::WIN_8_1,
        9200 => OsVersion::WIN_8,
        7601 => OsVersion::WIN_7,
        6002 => OsVersion::WIN_VISTA,
        2600 => OsVersion::WIN_XP,
        _ => OsVersion::WIN_10,
    }
}

/// Check the `HighContrast` Flags registry value (bit 0 = HCF_HIGHCONTRASTON).
fn detect_windows_high_contrast() -> BoolCondition {
    if let Ok(output) = native_reg_query(r"HKCU\Control Panel\Accessibility\HighContrast", &["Flags"]) {
        // Flags is a REG_SZ decimal string.  Bit 0 set = high contrast on.
        if let Some(val) = output
            .split_whitespace()
            .rev()
            .find_map(|tok| tok.parse::<u32>().ok())
        {
            if val & 1 != 0 {
                return BoolCondition::True;
            }
        }
    }
    BoolCondition::False
}

/// Detects the Windows display language via `GetUserPreferredUILanguages` and then `GetUserDefaultLocaleName`
/// (`read_language_tag`), falling back to registry `LocaleName`.
fn detect_language_windows() -> AzString {
    if let Some(lang) = read_language_tag() {
        return AzString::from(lang);
    }

    // Fallback: registry
    if let Ok(output) = native_reg_query(r"HKCU\Control Panel\International", &["LocaleName"]) {
        // Last whitespace-delimited token is the locale string
        if let Some(locale) = output.split_whitespace().last() {
            if !locale.is_empty() {
                return AzString::from(locale.to_string());
            }
        }
    }

    AzString::from_const_str("en-US")
}

/// Applies style overrides from Windows customization tools (Windows Terminal `settings.json` and pywal `colors.json`).
fn discover_windows_riced_style(style: &mut azul_css::system::SystemStyle) {
    use std::{env, path::PathBuf};

    // Windows Terminal color scheme
    if let Ok(localappdata) = env::var("LOCALAPPDATA") {
        let mut wt_path = PathBuf::from(&localappdata);
        wt_path.push("Packages");
        // Microsoft.WindowsTerminal_8wekyb3d8bbwe is the default store path
        wt_path.push("Microsoft.WindowsTerminal_8wekyb3d8bbwe");
        wt_path.push("LocalState");
        wt_path.push("settings.json");

        if let Ok(text) = std::fs::read_to_string(&wt_path) {
            parse_windows_terminal_colors(&text, style);
        }
    }

    // pywal colors (native Windows or WSL)
    if let Ok(home) = env::var("USERPROFILE") {
        let mut pywal_path = PathBuf::from(&home);
        pywal_path.push(".cache");
        pywal_path.push("wal");
        pywal_path.push("colors.json");

        if let Ok(text) = std::fs::read_to_string(&pywal_path) {
            parse_pywal_colors(&text, style);
        }
    }
}

/// Minimal JSON-free parser for Windows Terminal settings.json.
/// Looks for `"background"` and `"foreground"` keys in scheme blocks.
fn parse_windows_terminal_colors(text: &str, style: &mut azul_css::system::SystemStyle) {
    // Very simple: find "background": "#rrggbb" and "foreground": "#rrggbb"
    if let Some(bg) = extract_json_color(text, "background") {
        style.colors.window_background = OptionColorU::Some(bg);
    }
    if let Some(fg) = extract_json_color(text, "foreground") {
        style.colors.text = OptionColorU::Some(fg);
    }
}

/// Minimal JSON-free parser for pywal colors.json.
/// Looks for `"background"` and `"foreground"` keys.
fn parse_pywal_colors(text: &str, style: &mut azul_css::system::SystemStyle) {
    if let Some(bg) = extract_json_color(text, "background") {
        style.colors.window_background = OptionColorU::Some(bg);
    }
    if let Some(fg) = extract_json_color(text, "foreground") {
        style.colors.text = OptionColorU::Some(fg);
    }
}

/// Extracts a `"key": "#rrggbb"` color value from a JSON-like string without a full JSON parser.
fn extract_json_color(text: &str, key: &str) -> Option<ColorU> {
    let needle = format!("\"{}\"", key);
    let idx = text.find(&needle)?;
    let after_key = &text[idx + needle.len()..];
    // Skip past the colon and whitespace to find the '#'
    let hash_idx = after_key.find('#')?;
    let hex_start = hash_idx + 1;
    if after_key.len() < hex_start + 6 {
        return None;
    }
    let hex = &after_key[hex_start..hex_start + 6];
    let val = u32::from_str_radix(hex, 16).ok()?;
    let r = ((val >> 16) & 0xFF) as u8;
    let g = ((val >> 8) & 0xFF) as u8;
    let b = (val & 0xFF) as u8;
    Some(ColorU::new_rgb(r, g, b))
}
