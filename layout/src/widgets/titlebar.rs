//! Titlebar widget for custom window chrome (CSD and title-only modes).
//!
//! Key type: [`Titlebar`]

use azul_core::{
    callbacks::CoreCallbackDataVec,
    dom::{
        Dom, DomVec, IdOrClass,
        IdOrClass::{Class, Id},
        IdOrClassVec,
    },
    refany::RefAny,
};
#[allow(clippy::wildcard_imports)]
// widget/render module pulls in the css property/value types it builds with
use azul_css::{
    dynamic_selector::{
        CssPropertyWithConditions, CssPropertyWithConditionsVec, DynamicSelector, PseudoStateType,
    },
    props::{
        basic::{
            color::ColorU,
            font::{StyleFontFamily, StyleFontFamilyVec},
            *,
        },
        layout::*,
        property::{CssProperty, *},
        style::*,
    },
    system::{SystemFontType, SystemStyle, TitlebarButtonSide, TitlebarButtons, TitlebarMetrics},
    *,
};
use azul_css::system::DarkLightMode;

use crate::widgets::sidebar_layout::chrome_text_cap;

// ── Compile-time defaults (used when no SystemStyle is available) ─────────

// Verified: macOS 11 Big Sur – macOS 15 Sequoia (2020–2025)
#[cfg(target_os = "macos")]
const DEFAULT_TITLEBAR_HEIGHT: f32 = 28.0;
#[cfg(target_os = "windows")]
const DEFAULT_TITLEBAR_HEIGHT: f32 = 32.0;
#[cfg(target_os = "linux")]
const DEFAULT_TITLEBAR_HEIGHT: f32 = 30.0;
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
const DEFAULT_TITLEBAR_HEIGHT: f32 = 32.0;

#[cfg(target_os = "macos")]
const DEFAULT_TITLE_FONT_SIZE: f32 = 13.0;
#[cfg(target_os = "windows")]
const DEFAULT_TITLE_FONT_SIZE: f32 = 12.0;
#[cfg(target_os = "linux")]
const DEFAULT_TITLE_FONT_SIZE: f32 = 13.0;
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
const DEFAULT_TITLE_FONT_SIZE: f32 = 13.0;

// Verified: macOS 11–15 traffic-light geometry = 78px including gaps
#[cfg(target_os = "macos")]
const DEFAULT_BUTTON_AREA_WIDTH: f32 = 78.0;
// Windows 10/11: 3 buttons x 46px = 138px
#[cfg(target_os = "windows")]
const DEFAULT_BUTTON_AREA_WIDTH: f32 = 138.0;
#[cfg(target_os = "linux")]
const DEFAULT_BUTTON_AREA_WIDTH: f32 = 100.0;
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
const DEFAULT_BUTTON_AREA_WIDTH: f32 = 100.0;

// macOS: traffic lights on the left.  All others: right.
#[cfg(target_os = "macos")]
const DEFAULT_BUTTON_SIDE_LEFT: bool = true;
#[cfg(not(target_os = "macos"))]
const DEFAULT_BUTTON_SIDE_LEFT: bool = false;

// Default title text color for light / dark fallback
static DEFAULT_TITLE_COLOR_LIGHT: ColorU = ColorU {
    r: 76,
    g: 76,
    b: 76,
    a: 255,
}; // #4c4c4c
static DEFAULT_TITLE_COLOR_DARK: ColorU = ColorU {
    r: 229,
    g: 229,
    b: 229,
    a: 255,
}; // #e5e5e5

// The line under a standard macOS titlebar, measured through AppKit on macOS
// 15.5: one device pixel (0.5pt) of #D0D0D0 in light mode, #000000 in dark.
static MACOS_SEPARATOR_LIGHT: ColorU = ColorU {
    r: 0xD0,
    g: 0xD0,
    b: 0xD0,
    a: 255,
};
static MACOS_SEPARATOR_DARK: ColorU = ColorU {
    r: 0,
    g: 0,
    b: 0,
    a: 255,
};

// Only macOS draws a line under its titlebar by default. Windows 11 (Mica)
// and KDE draw none; GNOME's is a shade the app's own chrome supplies.
#[cfg(target_os = "macos")]
const DEFAULT_SEPARATOR_COLOR: OptionColorU = OptionColorU::Some(MACOS_SEPARATOR_LIGHT);
#[cfg(not(target_os = "macos"))]
const DEFAULT_SEPARATOR_COLOR: OptionColorU = OptionColorU::None;

// 0.5pt on macOS (one device pixel on a Retina display); 1px elsewhere.
#[cfg(target_os = "macos")]
const DEFAULT_SEPARATOR_WIDTH: f32 = 0.5;
#[cfg(not(target_os = "macos"))]
const DEFAULT_SEPARATOR_WIDTH: f32 = 1.0;

// ── Titlebar ─────────────────────────────────────────────────────────────

/// Titlebar widget with optional close, minimize, and maximize buttons, drag-to-move, and double-click-to-maximize.
///
/// # Two modes
///
/// 1. **Title-only** (`Titlebar::dom`, default for `WindowDecorations::NoTitleAutoInject`): Reserves `padding_left` / `padding_right` so the title does not overlap OS-drawn native window controls.
/// 2. **Full CSD** (`Titlebar::dom_with_buttons`, used with `WindowDecorations::None` + `has_decorations`): Renders DOM control buttons with `MouseDown` handlers calling `CallbackInfo::modify_window_state()`, resolving icons via `Dom::create_icon("system:titlebar-close,...")` so desktop session icons take precedence over the default icon pack.
///
/// # Button layout
///
/// - `Left` - macOS traffic-light order (buttons before title).
/// - `Right` - Windows / Linux order (title then buttons).
///
/// # Styling
///
/// Uses `.csd-titlebar`, `.csd-title`, `.csd-buttons`, `.csd-button`, `.csd-close`, `.csd-minimize`, and `.csd-maximize`, matching `SystemStyle::create_csd_stylesheet()`.
#[derive(Debug, Clone, PartialEq, PartialOrd)]
#[repr(C)]
pub struct Titlebar {
    /// The title text to display.
    pub title: AzString,
    /// Height of the titlebar in CSS pixels.
    pub height: f32,
    /// Font size for the title text in CSS pixels.
    pub font_size: f32,
    /// Extra padding on the **left** side (px).
    pub padding_left: f32,
    /// Extra padding on the **right** side (px).
    pub padding_right: f32,
    /// Title text color (resolved from SystemStyle.colors.text or platform default).
    pub title_color: ColorU,
    /// Titlebar background fill, or `None` for caller-provided CSS styling (`from_system_style` populates this from the desktop environment's header color, such as KDE `Colors:Header`).
    pub background_color: OptionColorU,
    /// Titlebar background while the window is unfocused, emitted under `:backdrop` so inactive windows dim like native desktop decorations.
    pub background_inactive: OptionColorU,
    /// Title text colour while the window is unfocused, same mechanism.
    pub title_color_inactive: OptionColorU,
    /// Background a window-control button takes on hover.
    pub button_hover_color: OptionColorU,
    /// Hover background color specifically for the close button (typically red on Breeze and Windows, neutral on other desktops).
    pub close_hover_color: OptionColorU,
    /// Bottom hairline separator color between the titlebar and window content, or `None` for no separator (defaults to a dark-mode-aware `#D0D0D0` / `#000000` pair matching macOS).
    pub separator_color: OptionColorU,
    /// The line's colour while the window is unfocused (`:backdrop`).
    pub separator_color_inactive: OptionColorU,
    /// Bottom separator thickness in CSS pixels, included inside the bar's `height` (`box-sizing: border-box`, matching `AppKit`'s 28 pt titlebar).
    pub separator_width: f32,
    /// Widget theme pinned via `with_theme`, or `None` to follow the app theme (`AppConfig::with_theme` / `CallbackInfo::set_theme`, defaulting to `Flat`).
    ///
    /// Controls paint colors and hover states (`Flat` uses the desktop colors above; `Flora` draws custom chrome) while preserving platform metrics (height, font, padding, centering, separator width, and drag region).
    pub theme: crate::widgets::themes::OptionUiTheme,
}

impl Titlebar {
    /// Creates a titlebar using compile-time platform defaults (use `Titlebar::from_system_style` for system-matched metrics).
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `Titlebar` instance ready for configuration or use.
    #[inline]
    #[must_use]
    pub fn new(title: AzString) -> Self {
        // Equal padding on both sides keeps text-align:center at the window midpoint.
        // The button-side half prevents overlap; the opposite half balances it.
        let half = DEFAULT_BUTTON_AREA_WIDTH / 2.0;
        let (padding_left, padding_right) = (half, half);
        Self {
            title,
            height: DEFAULT_TITLEBAR_HEIGHT,
            font_size: DEFAULT_TITLE_FONT_SIZE,
            padding_left,
            padding_right,
            title_color: DEFAULT_TITLE_COLOR_LIGHT,
            // No fill: the window's own background shows through, which is
            // what a transparent native titlebar shows.
            background_color: OptionColorU::None,
            background_inactive: OptionColorU::None,
            title_color_inactive: OptionColorU::None,
            button_hover_color: OptionColorU::None,
            close_hover_color: OptionColorU::None,
            separator_color: DEFAULT_SEPARATOR_COLOR,
            separator_color_inactive: OptionColorU::None,
            separator_width: DEFAULT_SEPARATOR_WIDTH,
            theme: crate::widgets::themes::OptionUiTheme::None,
        }
    }

    /// Pin the widget theme: the bar keeps this look whatever the app theme
    /// is. Unset (`None`), it follows the app theme.
    #[inline]
    pub const fn set_theme(&mut self, theme: crate::widgets::themes::UiTheme) {
        self.theme = crate::widgets::themes::OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[inline]
    #[must_use]
    pub const fn with_theme(mut self, theme: crate::widgets::themes::UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// FFI-compatible alias for [`Titlebar::new`].
    #[inline]
    #[must_use]
    pub fn create(title: AzString) -> Self {
        Self::new(title)
    }

    /// Create a titlebar with a custom height.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    /// * `height` - Vertical size in logical pixels (for example `240.0`).
    ///
    /// # Returns
    ///
    /// A new `Titlebar` instance initialized via `with_height` (for example `Titlebar::with_height(...)`).
    #[inline]
    #[must_use]
    pub fn with_height(title: AzString, height: f32) -> Self {
        let mut tb = Self::new(title);
        tb.height = height;
        tb
    }

    /// Set the titlebar height.
    #[inline]
    pub const fn set_height(&mut self, height: f32) {
        self.height = height;
    }

    /// Set the title text.
    #[inline]
    pub fn set_title(&mut self, title: AzString) {
        self.title = title;
    }

    /// Swap this titlebar with a default instance, returning the old value.
    #[inline]
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::new(AzString::from_const_str(""));
        core::mem::swap(&mut s, self);
        s
    }

    /// Create from a live `SystemStyle` (for title-only mode, padding
    /// reserves space for OS-drawn buttons).
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    /// * `system_style` - System style parameter (`SystemStyle`, passed as `SystemStyle`).
    ///
    /// # Returns
    ///
    /// A new `Titlebar` instance initialized via `from_system_style` (for example `Titlebar::from_system_style(...)`).
    #[must_use]
    pub fn from_system_style(title: AzString, system_style: &SystemStyle) -> Self {
        let tm = &system_style.metrics.titlebar;
        let height = tm.height.as_ref().map_or(DEFAULT_TITLEBAR_HEIGHT, |pv| {
            pv.to_pixels_internal(0.0, 0.0, 0.0)
        });
        let font_size = tm
            .title_font_size
            .into_option()
            .unwrap_or(DEFAULT_TITLE_FONT_SIZE);
        let button_area = tm
            .button_area_width
            .as_ref()
            .map_or(DEFAULT_BUTTON_AREA_WIDTH, |pv| {
                pv.to_pixels_internal(0.0, 0.0, 0.0)
            });
        let safe_left = tm
            .safe_area
            .left
            .as_ref()
            .map_or(0.0, |pv| pv.to_pixels_internal(0.0, 0.0, 0.0));
        let safe_right = tm
            .safe_area
            .right
            .as_ref()
            .map_or(0.0, |pv| pv.to_pixels_internal(0.0, 0.0, 0.0));
        // Apply padding_horizontal from TitlebarMetrics
        let pad_h = tm
            .padding_horizontal
            .as_ref()
            .map_or(0.0, |pv| pv.to_pixels_internal(0.0, 0.0, 0.0));

        // Equal padding on both sides so text-align:center stays at the window midpoint.
        // button_area/2 on each side: the button-side half clears the traffic-lights/caption
        // buttons, the opposite half balances the centering offset.
        let half_btn = button_area / 2.0;
        let (padding_left, padding_right) =
            (half_btn + safe_left + pad_h, half_btn + safe_right + pad_h);

        // The TITLEBAR's own text colour first: a titlebar is not painted in
        // the window palette, and every desktop gives it its own pair
        // (KDE's `Colors:Header`). Falling straight through to the window
        // text made a client-side decoration the right shape in the wrong
        // colour, which is exactly what makes it read as foreign beside a
        // native neighbour. Window text, then the default, remain the
        // fallbacks for a platform that states no titlebar colour. The
        // default is the LIGHT one, which `build_title_style` gives its dark
        // twin: the cascade picks between them by the mode the WINDOW shows
        // (after the app's / `AZ_THEME` pin), where picking here by the
        // desktop's theme baked the desktop's mode into the bar.
        let title_color = tm
            .text_active
            .into_option()
            .or_else(|| system_style.colors.text.into_option())
            .unwrap_or(DEFAULT_TITLE_COLOR_LIGHT);

        Self {
            title,
            height,
            font_size,
            padding_left,
            padding_right,
            title_color,
            // The DESKTOP's titlebar colour, so a CSD decoration matches the
            // native windows beside it instead of the window background.
            background_color: tm.background_active,
            background_inactive: tm.background_inactive,
            title_color_inactive: tm.text_inactive,
            button_hover_color: tm.button_hover_background,
            close_hover_color: tm.close_button_hover_background,
            separator_color: tm.separator_color,
            separator_color_inactive: tm.separator_color_inactive,
            separator_width: separator_width_of(tm),
            theme: crate::widgets::themes::OptionUiTheme::None,
        }
    }

    /// Creates a full client-side-decorated titlebar from `SystemStyle` (window control buttons are rendered inside the DOM).
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    /// * `system_style` - System style parameter (`SystemStyle`, passed as `SystemStyle`).
    ///
    /// # Returns
    ///
    /// A new `Titlebar` instance initialized via `from_system_style_csd` (for example `Titlebar::from_system_style_csd(...)`).
    #[must_use]
    pub fn from_system_style_csd(title: AzString, system_style: &SystemStyle) -> Self {
        let tm = &system_style.metrics.titlebar;
        let height = tm.height.as_ref().map_or(DEFAULT_TITLEBAR_HEIGHT, |pv| {
            pv.to_pixels_internal(0.0, 0.0, 0.0)
        });
        let font_size = tm
            .title_font_size
            .into_option()
            .unwrap_or(DEFAULT_TITLE_FONT_SIZE);
        // The default follows the WINDOW's mode through its dark twin - see
        // `from_system_style`.
        let title_color = system_style
            .colors
            .text
            .into_option()
            .unwrap_or(DEFAULT_TITLE_COLOR_LIGHT);
        Self {
            title,
            height,
            font_size,
            padding_left: 0.0,
            padding_right: 0.0,
            title_color,
            // The DESKTOP's titlebar colour, so a CSD decoration matches the
            // native windows beside it instead of the window background.
            background_color: tm.background_active,
            background_inactive: tm.background_inactive,
            title_color_inactive: tm.text_inactive,
            button_hover_color: tm.button_hover_background,
            close_hover_color: tm.close_button_hover_background,
            separator_color: tm.separator_color,
            separator_color_inactive: tm.separator_color_inactive,
            separator_width: separator_width_of(tm),
            theme: crate::widgets::themes::OptionUiTheme::None,
        }
    }

    /// Set the bar's own background, or clear it with `None` (the window's
    /// background then shows through, as behind a transparent native bar).
    #[inline]
    pub const fn set_background(&mut self, color: OptionColorU) {
        self.background_color = color;
    }

    /// The bar with its own background color.
    #[inline]
    #[must_use]
    pub const fn with_background(mut self, color: ColorU) -> Self {
        self.set_background(OptionColorU::Some(color));
        self
    }

    /// The bar's background while the window is unfocused (`:backdrop`).
    #[inline]
    #[must_use]
    pub const fn with_background_inactive(mut self, color: ColorU) -> Self {
        self.background_inactive = OptionColorU::Some(color);
        self
    }

    /// Set the line under the bar: `width` CSS pixels of `color`, or no line
    /// with `None`. The bar's height includes the line.
    #[inline]
    pub const fn set_border_bottom(&mut self, width: f32, color: OptionColorU) {
        self.separator_width = width;
        self.separator_color = color;
    }

    /// The bar with a `width`px line of `color` under it.
    #[inline]
    #[must_use]
    pub const fn with_border_bottom(mut self, width: f32, color: ColorU) -> Self {
        self.set_border_bottom(width, OptionColorU::Some(color));
        self
    }

    /// The line's color while the window is unfocused (`:backdrop`).
    #[inline]
    #[must_use]
    pub const fn with_border_bottom_inactive(mut self, color: ColorU) -> Self {
        self.separator_color_inactive = OptionColorU::Some(color);
        self
    }

    /// The bar with no line under it.
    #[inline]
    #[must_use]
    pub const fn without_border_bottom(mut self) -> Self {
        self.separator_color = OptionColorU::None;
        self.separator_color_inactive = OptionColorU::None;
        self
    }

    /// Build inline CSS for the container div: the FLAT look - the
    /// platform's (or the desktop's) own background, line and dimming.
    pub(crate) fn build_container_style(&self, show_buttons: bool) -> CssPropertyWithConditionsVec {
        self.container_style_painted(
            show_buttons,
            self.flat_background(),
            self.flat_line(),
            Vec::new(),
        )
    }

    /// The flat bar's fill: the platform's titlebar colour when one was
    /// stated, and the dimmed one for when focus leaves.
    fn flat_background(&self) -> Vec<CssPropertyWithConditions> {
        let mut props = Vec::with_capacity(2);
        // The titlebar's own background, when the platform stated one. Emitted
        // as a normal declaration so an app's `.with_css("background: …")`
        // still overrides it — the widget supplies the native default, it does
        // not take the decision away.
        if let OptionColorU::Some(bg) = self.background_color {
            props.push(CssPropertyWithConditions::simple(
                CssProperty::const_background_content(StyleBackgroundContentVec::from_vec(vec![
                    StyleBackgroundContent::Color(bg),
                ])),
            ));
        }
        // …and the dimmed one for when focus leaves. `:backdrop` is the
        // pseudo-class for exactly that (`DynamicSelectorContext::window_focused`
        // drives it), so this needs no focus plumbing of its own — it is a
        // conditional declaration like `:hover`.
        if let OptionColorU::Some(bg) = self.background_inactive {
            props.push(CssPropertyWithConditions::with_single_condition(
                CssProperty::const_background_content(StyleBackgroundContentVec::from_vec(vec![
                    StyleBackgroundContent::Color(bg),
                ])),
                &[DynamicSelector::PseudoState(PseudoStateType::Backdrop)],
            ));
        }
        props
    }

    /// The flat line's colour: the platform's, with its dark twin when it is
    /// the macOS default, and the `:backdrop` colour. Empty without a line.
    fn flat_line(&self) -> Vec<CssPropertyWithConditions> {
        let mut props = Vec::with_capacity(3);
        let OptionColorU::Some(line) = self.separator_color else {
            return props;
        };
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_bottom_color(StyleBorderBottomColor { inner: line }),
        ));
        // The default (macOS light) line carries its dark twin, like the
        // default title colour: a bar built without a desktop to ask must
        // not draw a light-grey rule on a dark window.
        if line == MACOS_SEPARATOR_LIGHT {
            props.push(CssPropertyWithConditions::dark_mode(
                CssProperty::const_border_bottom_color(StyleBorderBottomColor {
                    inner: MACOS_SEPARATOR_DARK,
                }),
            ));
        }
        // Pushed after the twin: an unfocused dark window takes the
        // `:backdrop` colour, not the twin (last match wins).
        if let OptionColorU::Some(dim) = self.separator_color_inactive {
            props.push(CssPropertyWithConditions::with_single_condition(
                CssProperty::const_border_bottom_color(StyleBorderBottomColor { inner: dim }),
                &[DynamicSelector::PseudoState(PseudoStateType::Backdrop)],
            ));
        }
        props
    }

    /// The bar's inline CSS in some look: the bar's METRICS - the same in
    /// every theme - with the look's `background` and `ink` where the fill
    /// goes, and its `line` colour inside the line (drawn only when the bar
    /// has one: a `separator_color` and a positive `separator_width`).
    #[allow(clippy::cast_possible_truncation)] // bounded layout/render numeric cast
    pub(crate) fn container_style_painted(
        &self,
        show_buttons: bool,
        background: Vec<CssPropertyWithConditions>,
        line: Vec<CssPropertyWithConditions>,
        ink: Vec<CssPropertyWithConditions>,
    ) -> CssPropertyWithConditionsVec {
        let mut props = Vec::with_capacity(8);
        // The BAR centres the title's line box on its midline, in both modes.
        // That is the line AppKit centres the traffic lights on (y = 14 in a
        // 28pt bar), and the line a CSD bar centres its own controls on.
        // The title used to centre itself with `padding-top: (height -
        // font_size) / 2`, as if its line were exactly `font_size` tall. A
        // line box is about 1.2x the font size, so the title sat most of a
        // pixel low in title-only mode, and inside the CSD row (which already
        // centres its children) the padding pushed it 3.5px below the controls.
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_display(LayoutDisplay::Flex),
        ));
        if show_buttons {
            // CSD mode: buttons + title side by side, centred on the midline.
            props.push(CssPropertyWithConditions::simple(
                CssProperty::const_flex_direction(LayoutFlexDirection::Row),
            ));
            props.push(CssPropertyWithConditions::simple(
                CssProperty::const_align_items(LayoutAlignItems::Center),
            ));
        } else {
            // Title-only mode: a COLUMN. Its one title block keeps the bar's
            // full width (the cross axis stretches), so `text-align: center`
            // still lands on the window's middle, and `justify-content`
            // centres the block's line on the midline. The title claims no
            // flex share of its own.
            props.push(CssPropertyWithConditions::simple(
                CssProperty::const_flex_direction(LayoutFlexDirection::Column),
            ));
            props.push(CssPropertyWithConditions::simple(
                CssProperty::const_justify_content(LayoutJustifyContent::Center),
            ));
        }
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_height(LayoutHeight::const_px(self.height as isize)),
        ));
        // ...and keeps it: the bar is usually the first child of a column
        // body, and when the content below overflows, the default
        // `flex-shrink: 1` squeezed it under the window controls.
        props.push(CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(
            LayoutFlexShrink {
                inner: FloatValue::const_new(0),
            },
        )));
        // The look's fill (flat: the platform's titlebar colour and its
        // `:backdrop` dimming) and ink.
        props.extend(background);
        props.extend(ink);
        // The line under the bar. Border-box sizing: the bar's `height`
        // INCLUDES the line, as AppKit's 28pt band includes its separator, so
        // a line never makes the bar taller than the platform's. Whether there
        // is a line, and how wide, is the platform's; its colour is the look's.
        if self.separator_color.is_some() && self.separator_width > 0.0 {
            props.push(CssPropertyWithConditions::simple(
                CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox),
            ));
            props.push(CssPropertyWithConditions::simple(
                CssProperty::const_border_bottom_width(LayoutBorderBottomWidth {
                    inner: PixelValue::px(self.separator_width),
                }),
            ));
            props.push(CssPropertyWithConditions::simple(
                CssProperty::const_border_bottom_style(StyleBorderBottomStyle {
                    inner: BorderStyle::Solid,
                }),
            ));
            props.extend(line);
        }
        // Titlebar should show grab cursor and prevent text selection
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_cursor(StyleCursor::Grab),
        ));
        // THE WHOLE BAR moves the window, which is what a titlebar is. The
        // drag used to live on the title TEXT alone, so the strip either side
        // of it - most of the bar, and all of it once the title is short -
        // did nothing. Declared here rather than as three more callbacks
        // because the framework's `-azul-app-region` path is the one that
        // hands the gesture to the window manager (X11 `_NET_WM_MOVERESIZE`,
        // xdg_toplevel.move, WM_NCLBUTTONDOWN, performWindowDragWithEvent:),
        // and a WM-driven move is snap-aware and multi-monitor-correct where
        // a per-event position loop is not. The buttons opt out with
        // `no-drag`.
        props.push(CssPropertyWithConditions::simple(CssProperty::AppRegion(
            StyleAppRegionValue::Exact(StyleAppRegion::Drag),
        )));
        props.push(CssPropertyWithConditions::simple(CssProperty::user_select(
            StyleUserSelect::None,
        )));
        if self.padding_left > 0.0 {
            props.push(CssPropertyWithConditions::simple(
                CssProperty::const_padding_left(LayoutPaddingLeft::const_px(
                    self.padding_left as isize,
                )),
            ));
        }
        if self.padding_right > 0.0 {
            props.push(CssPropertyWithConditions::simple(
                CssProperty::const_padding_right(LayoutPaddingRight::const_px(
                    self.padding_right as isize,
                )),
            ));
        }
        CssPropertyWithConditionsVec::from_vec(props)
    }

    /// Build inline CSS for the title text node: the FLAT look - the
    /// platform's (or the desktop's) title colour and its dimming.
    pub(crate) fn build_title_style(&self, show_buttons: bool) -> CssPropertyWithConditionsVec {
        self.title_style_painted(show_buttons, self.flat_title_ink())
    }

    /// The flat title's ink: the resolved title colour, its dark twin when it
    /// is the light default, and the `:backdrop` dimming.
    fn flat_title_ink(&self) -> Vec<CssPropertyWithConditions> {
        let mut props = Vec::with_capacity(3);
        // Use resolved title color from SystemStyle (adapts to dark mode)
        // The dimmed title for an unfocused window, same `:backdrop` mechanism
        // as the container's background above. Pushed BEFORE the active colour
        // so the conditional declaration is the one that wins when it matches.
        if let OptionColorU::Some(dim) = self.title_color_inactive {
            props.push(CssPropertyWithConditions::with_single_condition(
                CssProperty::const_text_color(StyleTextColor { inner: dim }),
                &[DynamicSelector::PseudoState(PseudoStateType::Backdrop)],
            ));
        }
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_text_color(StyleTextColor {
                inner: self.title_color,
            }),
        ));
        // The default title colour is the LIGHT one (`Titlebar::new` has no
        // desktop to ask, and `from_system_style` falls back to it when the
        // desktop states no text colour): #4c4c4c, which on a dark window
        // reads 1.6:1. Give that default its dark counterpart, so the WINDOW's
        // mode picks - a restyle-only mode switch included. A colour
        // `from_system_style` read is the desktop's own and gets no twin.
        if self.title_color == DEFAULT_TITLE_COLOR_LIGHT {
            props.push(CssPropertyWithConditions::dark_mode(
                CssProperty::const_text_color(StyleTextColor {
                    inner: DEFAULT_TITLE_COLOR_DARK,
                }),
            ));
        }
        props
    }

    /// The title's inline CSS in some look: the title's METRICS - the
    /// platform's font (`system:title:bold` at the platform size), centring,
    /// clipping - the same in every theme, with the look's `ink` where the
    /// colour goes.
    #[allow(clippy::cast_possible_truncation)] // bounded layout/render numeric cast
    pub(crate) fn title_style_painted(
        &self,
        show_buttons: bool,
        ink: Vec<CssPropertyWithConditions>,
    ) -> CssPropertyWithConditionsVec {
        let font_family = StyleFontFamilyVec::from_vec(vec![StyleFontFamily::SystemType(
            SystemFontType::TitleBold,
        )]);
        let mut props = Vec::with_capacity(10);
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_font_size(StyleFontSize::const_px(self.font_size as isize)),
        ));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_font_family(font_family),
        ));
        props.extend(ink);
        // In CSD mode the title does NOT grow. Growing was what put it off
        // centre: a title that eats the space the buttons left over is
        // centred in THAT, so `text-align: center` landed it half the button
        // block to one side of the window's middle. The bar centres it
        // instead, by giving the two blocks beside it the same share
        // (`flex_fill_style`) — so the title's box is the bar's middle
        // whichever side the buttons are on. It still shrinks (min-width: 0)
        // so a long title ellipsises rather than pushing them off the edge.
        if show_buttons {
            props.push(CssPropertyWithConditions::simple(
                CssProperty::const_min_width(LayoutMinWidth::const_px(0)),
            ));
        }
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_text_align(StyleTextAlign::Center),
        ));
        props.push(CssPropertyWithConditions::simple(CssProperty::WhiteSpace(
            StyleWhiteSpaceValue::Exact(StyleWhiteSpace::Nowrap),
        )));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_overflow_x(LayoutOverflow::Hidden),
        ));
        // The title hears drags itself (its callbacks move the window where the system does not), and a box that does is
        // a control: it says that it is part of the bar.
        props.push(CssPropertyWithConditions::simple(CssProperty::AppRegion(
            StyleAppRegionValue::Exact(StyleAppRegion::Drag),
        )));
        // No vertical padding: the bar centres the title's line box (see
        // `build_container_style`), whatever the font's line height is.
        CssPropertyWithConditionsVec::from_vec(props)
    }

    /// Builds a title-only draggable titlebar DOM leaving native OS window buttons intact.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `Titlebar::dom`.
    #[inline]
    #[must_use]
    pub fn dom(self) -> Dom {
        crate::widgets::ua_layout::defaults_below_the_apps_css(self.dom_with_defaults())
    }

    /// [`Self::dom`] before the layout defaults of its root move below the app's css.
    fn dom_with_defaults(self) -> Dom {
        self.dom_inner(
            false,
            &TitlebarButtons::default(),
            TitlebarButtonSide::Right,
        )
    }

    /// Builds a full client-side-decorated titlebar DOM with interactive close, minimize, and maximize buttons.
    ///
    /// # Arguments
    ///
    /// * `buttons` - Buttons parameter (`TitlebarButtons`, passed as `TitlebarButtons`).
    /// * `button_side` - Button side parameter (`TitlebarButtonSide`, passed as `TitlebarButtonSide`).
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `Titlebar::dom_with_buttons`.
    #[must_use]
    pub fn dom_with_buttons(
        self,
        buttons: &TitlebarButtons,
        button_side: TitlebarButtonSide,
    ) -> Dom {
        self.dom_inner(true, buttons, button_side)
    }

    /// The window CONTROLS alone, with no title beside them.
    ///
    /// `WindowDecorations::NoTitle` promises "no title text, controls still
    /// visible": the app draws its own title and the frame keeps close,
    /// minimise and maximise. macOS can do that natively (traffic lights over
    /// a title-less bar) and Windows keeps its caption; X11's Motif hints and
    /// Wayland's xdg-decoration cannot ask for half a frame, so the window
    /// comes up with NO WAY TO CLOSE IT. This is that half, in software: the
    /// buttons and the drag region, and nothing that takes a title's width.
    #[must_use]
    pub fn dom_controls_only(
        self,
        buttons: &TitlebarButtons,
        button_side: TitlebarButtonSide,
    ) -> Dom {
        self.dom_controls_only_in(buttons, button_side, None)
    }

    /// [`Self::dom_controls_only`] whose glyphs are drawn in `ink` at rest: the text color of the page they stand on, when that
    /// page has one of its own (a video call is dark in a light system). `None`: the window's text color.
    #[must_use]
    pub fn dom_controls_only_in(
        mut self,
        buttons: &TitlebarButtons,
        button_side: TitlebarButtonSide,
        ink: Option<ColorU>,
    ) -> Dom {
        // An overlay the size of its buttons, on top of the app's own chrome:
        // no line under it.
        self.separator_color = OptionColorU::None;
        let mut look = TitlebarLook::of(&self, true);
        if let Some(ink) = ink {
            for style in [&mut look.button, &mut look.close, &mut look.maximize_glyph] {
                *style = rest_in_ink(style, ink);
            }
        }
        // `None`: this overlay is sized to its buttons, not to a bar, so the
        // button block claims no share of anything.
        let button_container = button_container_painted(buttons, &look, None);
        // The overlay has no plate of its own: the controls stand on the app's strip under them (the theme's band is the fill of a
        // whole bar, and as a small block at the corner it read as a second, dark title bar). Their ink is the window's text.
        let container: Vec<CssPropertyWithConditions> = look
            .container
            .as_ref()
            .iter()
            .filter(|p| !matches!(p.property.get_type(), CssPropertyType::BackgroundContent | CssPropertyType::TextColor))
            .cloned()
            .collect();
        let mut container_classes = vec![
            Class("csd-titlebar".into()),
            Class("csd-controls-only".into()),
            Class("__azul-native-titlebar".into()),
        ];
        if let Some(marker) = look.marker {
            container_classes.push(Class(marker.into()));
        }
        let _ = button_side;
        let mut overlay = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(container_classes))
            .with_css_props(CssPropertyWithConditionsVec::from_vec(container));
        // the ink is a declaration of the node itself (the controls under it inherit it), where the theme's own are
        match ink {
            Some(ink) => overlay
                .root
                .set_css(&format!("color: rgba({}, {}, {}, {});", ink.r, ink.g, ink.b, f32::from(ink.a) / 255.0)),
            None => overlay.root.set_css("color: system:text;"),
        }
        overlay.with_css(&chrome_text_cap()).with_child(button_container)
    }

    /// Inner builder for both modes.
    #[allow(clippy::trivially_copy_pass_by_ref)] // <=8B Copy param kept by-ref intentionally (hot
                                                 // pixel/coord path or to avoid churning call sites
                                                 // for a perf-neutral change)
    fn dom_inner(
        self,
        show_buttons: bool,
        buttons: &TitlebarButtons,
        button_side: TitlebarButtonSide,
    ) -> Dom {
        use azul_core::{
            callbacks::{CoreCallback, CoreCallbackData},
            dom::{EventFilter, HoverEventFilter},
        };

        // Build styles BEFORE moving self.title. The look is the pinned
        // theme's, or - unpinned - both themes' in their `@theme` blocks.
        let look = TitlebarLook::of(&self, show_buttons);
        let title_style = look.title.clone();
        let container_style = look.container.clone();

        // ── Title node with drag callbacks ──
        let title_classes = IdOrClassVec::from_vec(vec![Class("csd-title".into())]);
        // The three callbacks share one drag state (`RefAny` clones share the value): the
        // fractional pixels the manual move loop has not applied yet travel in it.
        let drag = RefAny::new(callbacks::TitlebarDrag::default());

        let title_node = Dom::create_div()
            .with_ids_and_classes(title_classes)
            .with_css_props(title_style)
            .with_child(crate::widgets::widget_p_with_text(self.title)) // moves self.title
            .with_callbacks(vec![
                CoreCallbackData {
                    event: EventFilter::Hover(HoverEventFilter::DragStart),
                    callback: CoreCallback {
                        cb: callbacks::titlebar_drag_start as usize,
                        ctx: azul_core::refany::OptionRefAny::None,
                    },
                    refany: drag.clone(),
                },
                CoreCallbackData {
                    event: EventFilter::Hover(HoverEventFilter::Drag),
                    callback: CoreCallback {
                        cb: callbacks::titlebar_drag as usize,
                        ctx: azul_core::refany::OptionRefAny::None,
                    },
                    refany: drag.clone(),
                },
                CoreCallbackData {
                    event: EventFilter::Hover(HoverEventFilter::DoubleClick),
                    callback: CoreCallback {
                        cb: callbacks::titlebar_double_click as usize,
                        ctx: azul_core::refany::OptionRefAny::None,
                    },
                    refany: drag,
                },
            ].into());

        // ── Button container (CSD mode only) ──
        let button_container = if show_buttons {
            Some(button_container_painted(buttons, &look, Some(button_side)))
        } else {
            None
        };

        // ── Root ──
        let mut container_classes = vec![
            Class("csd-titlebar".into()),
            Class("__azul-native-titlebar".into()),
        ];
        if let Some(marker) = look.marker {
            container_classes.push(Class(marker.into()));
        }
        let mut root = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(container_classes))
            .with_css_props(container_style)
            .with_css(&chrome_text_cap());
        if !look.container_css.is_empty() {
            root.root.set_css(look.container_css);
        }

        // Three blocks, not two. The buttons take one end; an EMPTY block of
        // the same flex claims the other; the title sits between them. Both
        // outer blocks grow from a zero basis, so they always come out the
        // same width and the title's box is the bar's middle — which is where
        // a titlebar's title goes, on either side's convention.
        //
        // The two-child version centred the title in what the buttons left
        // over, i.e. half the button block to the left of centre on
        // Windows/Linux and half of it to the right on macOS.
        //
        //   Left  (macOS):   [buttons] [title] [spacer]
        //   Right (Win/Lin): [spacer]  [title] [buttons]
        //
        // The spacer exists ONLY to balance the button block, so title-only
        // mode - which has no buttons, and is a column around the one title -
        // keeps its single child.
        match button_side {
            TitlebarButtonSide::Left => {
                if let Some(btn) = button_container {
                    root = root.with_child(btn);
                }
                root = root.with_child(title_node);
                if show_buttons {
                    root = root.with_child(title_spacer());
                }
            }
            TitlebarButtonSide::Right => {
                if show_buttons {
                    root = root.with_child(title_spacer());
                }
                root = root.with_child(title_node);
                if let Some(btn) = button_container {
                    root = root.with_child(btn);
                }
            }
        }

        root
    }
}

// ── Tabs in the titlebar ─────────────────────────────────────────────────

/// How far below the window's top edge a tab strip that IS the title bar
/// holds its tabs: the grab strip above them.
const DEFAULT_TABS_TOP: f32 = 8.0;

/// Where the first button of a title-bar row of buttons stands when the
/// window controls sit before it: macOS's traffic lights are 12px discs at
/// x 8, 28 and 48, so the last one ends at 60, and the first button keeps
/// 14px from it.
pub const BUTTON_ROW_LEAD: f32 = 74.0;

// Whether a `NoTitle` window's controls sit OVER the app's content, so a tab
// strip along the top has to leave them room: macOS draws its traffic lights
// over the content view, and Linux overlays the software controls at the
// frame's corner (`CsdInjection::ControlsOnly`). Windows keeps its caption
// ABOVE the client area.
#[cfg(any(target_os = "macos", target_os = "linux"))]
const DEFAULT_CONTROLS_OVER_CONTENT: bool = true;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
const DEFAULT_CONTROLS_OVER_CONTENT: bool = false;

/// Layout offsets for placing a tab strip inside the window's titlebar area (`WindowDecorations::NoTitle`).
///
/// - Reserves space inside the painted strip for OS window controls (macOS traffic lights or Linux overlay buttons) while background paint extends to the window edges.
/// - Empty space around the tabs (`-azul-app-region: drag`) drags the window, and double-clicking maximizes (or zooms on macOS).
/// - Use `TabsInTitlebar::platform` for platform defaults or `TabsInTitlebar::create` for custom offsets.
#[derive(Debug, Copy, Clone, PartialEq, PartialOrd)]
#[repr(C)]
pub struct TabsInTitlebar {
    /// Space above the tabs, in CSS pixels: the grab strip along the
    /// window's top edge.
    pub top: f32,
    /// Space before the first tab, in CSS pixels: clears the window controls
    /// on the left (macOS's traffic lights).
    pub left: f32,
    /// Space after the last tab, in CSS pixels: clears the window controls on
    /// the right where the window draws them over the strip (Linux).
    pub right: f32,
}

azul_css::impl_option!(
    TabsInTitlebar,
    OptionTabsInTitlebar,
    [Debug, Copy, Clone, PartialEq, PartialOrd]
);

impl Default for TabsInTitlebar {
    fn default() -> Self {
        Self::platform()
    }
}

impl TabsInTitlebar {
    /// A tab strip `top` px below the window's top edge, `left` px in from
    /// its left edge and `right` px from its right edge.
    ///
    /// # Arguments
    ///
    /// * `top` - Top value as `f32` (for example `1.0`).
    /// * `left` - Left value as `f32` (for example `1.0`).
    /// * `right` - Right value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// A newly constructed `TabsInTitlebar` instance ready for configuration or use.
    #[inline]
    #[must_use]
    pub const fn create(top: f32, left: f32, right: f32) -> Self {
        Self { top, left, right }
    }

    /// Returns compile-time default titlebar tab-strip insets when no `SystemStyle` is available (use `from_system_style` when possible).
    ///
    /// # Returns
    ///
    /// A new `TabsInTitlebar` instance initialized via `platform` (for example `TabsInTitlebar::platform(...)`).
    #[must_use]
    pub const fn platform() -> Self {
        let controls = if DEFAULT_CONTROLS_OVER_CONTENT {
            DEFAULT_BUTTON_AREA_WIDTH
        } else {
            0.0
        };
        let (left, right) = if DEFAULT_BUTTON_SIDE_LEFT {
            (controls, 0.0)
        } else {
            (0.0, controls)
        };
        Self {
            top: DEFAULT_TABS_TOP,
            left,
            right,
        }
    }

    /// Returns titlebar insets for a 28px pill-tab row placed directly in the window titlebar.
    ///
    /// # Returns
    ///
    /// A new `TabsInTitlebar` instance initialized via `button_row` (for example `TabsInTitlebar::button_row(...)`).
    #[must_use]
    pub const fn button_row() -> Self {
        let platform = Self::platform();
        let left = if DEFAULT_CONTROLS_OVER_CONTENT && DEFAULT_BUTTON_SIDE_LEFT {
            BUTTON_ROW_LEAD
        } else {
            0.0
        };
        Self {
            top: 0.0,
            left,
            right: platform.right,
        }
    }

    /// Computes titlebar tab-strip insets from `SystemStyle` window controls (`TitlebarMetrics`) and display safe areas.
    ///
    /// # Arguments
    ///
    /// * `system_style` - System style parameter (`SystemStyle`, passed as `SystemStyle`).
    ///
    /// # Returns
    ///
    /// A new `TabsInTitlebar` instance initialized via `from_system_style` (for example `TabsInTitlebar::from_system_style(...)`).
    #[must_use]
    pub fn from_system_style(system_style: &SystemStyle) -> Self {
        let tm = &system_style.metrics.titlebar;
        let px = |v: Option<&PixelValue>| v.map_or(0.0, |pv| pv.to_pixels_internal(0.0, 0.0, 0.0));
        let controls = if DEFAULT_CONTROLS_OVER_CONTENT {
            tm.button_area_width
                .as_ref()
                .map_or(DEFAULT_BUTTON_AREA_WIDTH, |pv| {
                    pv.to_pixels_internal(0.0, 0.0, 0.0)
                })
                + px(tm.padding_horizontal.as_ref())
        } else {
            0.0
        };
        let (safe_left, safe_right) = (
            px(tm.safe_area.left.as_ref()),
            px(tm.safe_area.right.as_ref()),
        );
        let (left, right) = match tm.button_side {
            TitlebarButtonSide::Left => (controls + safe_left, safe_right),
            TitlebarButtonSide::Right => (safe_left, controls + safe_right),
        };
        Self {
            top: DEFAULT_TABS_TOP,
            left,
            right,
        }
    }

    /// Computes `MacWindowOptions::traffic_light_position` centered vertically on a tab row of `row_height` (unused outside macOS).
    #[must_use]
    pub fn traffic_light_position(&self, row_height: f32) -> azul_core::geom::LogicalPosition {
        const BUTTON_WIDTH: f32 = 14.0;
        const BUTTON_HEIGHT: f32 = 16.0;
        const PITCH: f32 = 20.0;
        let lights_width = 2.0 * PITCH + BUTTON_WIDTH;
        azul_core::geom::LogicalPosition::new(
            ((self.left - lights_width) / 2.0).max(0.0),
            (self.top + (row_height - BUTTON_HEIGHT) / 2.0).max(0.0),
        )
    }

    /// `strip` - a tab strip's declarations - as the window's title bar.
    ///
    /// The three offsets are ADDED to the strip's own padding, so its tabs
    /// keep their place inside it, and a strip that sizes its border box
    /// (`box-sizing: border-box` with a px height) grows by [`Self::top`] -
    /// the space above the tabs is new, it is not taken from them. The whole
    /// strip is a window-drag region; a tab inside it declares
    /// [`Self::control`] to stay a tab. Conditioned declarations (a viewport
    /// range, a state) are left as they are.
    #[must_use]
    pub(crate) fn strip_style(
        &self,
        strip: &CssPropertyWithConditionsVec,
    ) -> CssPropertyWithConditionsVec {
        use azul_css::css::CssPropertyValue;

        let mut v: Vec<CssPropertyWithConditions> = strip.as_ref().to_vec();
        let border_box = v.iter().any(|p| {
            p.apply_if.as_ref().is_empty()
                && matches!(
                    p.property,
                    CssProperty::BoxSizing(CssPropertyValue::Exact(LayoutBoxSizing::BorderBox))
                )
        });
        let (mut top, mut left, mut right) = (false, false, false);
        for p in v.iter_mut().filter(|p| p.apply_if.as_ref().is_empty()) {
            match &mut p.property {
                CssProperty::PaddingTop(CssPropertyValue::Exact(pad)) => {
                    top |= grow_px(&mut pad.inner, self.top);
                }
                CssProperty::PaddingLeft(CssPropertyValue::Exact(pad)) => {
                    left |= grow_px(&mut pad.inner, self.left);
                }
                CssProperty::PaddingRight(CssPropertyValue::Exact(pad)) => {
                    right |= grow_px(&mut pad.inner, self.right);
                }
                CssProperty::Height(CssPropertyValue::Exact(LayoutHeight::Px(h))) if border_box => {
                    grow_px(h, self.top);
                }
                CssProperty::MinHeight(CssPropertyValue::Exact(h)) if border_box => {
                    grow_px(&mut h.inner, self.top);
                }
                _ => {}
            }
        }
        // A strip without a padding of its own on a side (or with one in a
        // unit an offset cannot be added to) takes the offset as its padding.
        if !top {
            v.push(CssPropertyWithConditions::simple(CssProperty::const_padding_top(
                LayoutPaddingTop::px(self.top),
            )));
        }
        if !left {
            v.push(CssPropertyWithConditions::simple(CssProperty::const_padding_left(
                LayoutPaddingLeft::px(self.left),
            )));
        }
        if !right {
            v.push(CssPropertyWithConditions::simple(
                CssProperty::const_padding_right(LayoutPaddingRight::px(self.right)),
            ));
        }
        v.push(CssPropertyWithConditions::simple(CssProperty::AppRegion(
            StyleAppRegionValue::Exact(StyleAppRegion::Drag),
        )));
        CssPropertyWithConditionsVec::from_vec(v)
    }

    /// What a control inside a [`Self::strip_style`] strip declares - a tab,
    /// the application button - so that pressing it presses IT and dragging
    /// it does not move the window: `-azul-app-region: no-drag`, which stops
    /// the framework's walk up to the strip.
    #[must_use]
    pub(crate) const fn control() -> CssPropertyWithConditions {
        CssPropertyWithConditions::simple(CssProperty::AppRegion(StyleAppRegionValue::Exact(
            StyleAppRegion::NoDrag,
        )))
    }
}

/// `px` grown by `by`, if it is in px; `false` (and `px` as it was) for any
/// other unit.
fn grow_px(px: &mut PixelValue, by: f32) -> bool {
    if px.metric != SizeMetric::Px {
        return false;
    }
    *px = PixelValue::px(px.number.get() + by);
    true
}

/// The separator thickness a platform states, or the compile-time default.
fn separator_width_of(tm: &TitlebarMetrics) -> f32 {
    tm.separator_width
        .as_ref()
        .map_or(DEFAULT_SEPARATOR_WIDTH, |pv| {
            pv.to_pixels_internal(0.0, 0.0, 0.0)
        })
}

/// `flex-grow: 1; flex-basis: 0; min-width: 0` — the claim that makes two
/// blocks share what is left of a flex row EQUALLY.
///
/// The zero basis is the load-bearing part: without it the block holding the
/// buttons starts out as wide as they are and ends up that much wider than
/// its opposite number, which is the off-centre title all over again.
fn flex_fill_style() -> CssPropertyWithConditionsVec {
    CssPropertyWithConditionsVec::from_vec(vec![
        CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(
            1,
        ))),
        CssPropertyWithConditions::simple(CssProperty::FlexBasis(LayoutFlexBasisValue::Exact(
            LayoutFlexBasis::Exact(PixelValue::const_px(0)),
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(
            0,
        ))),
    ])
}

/// The empty block opposite the window controls.
///
/// It draws nothing and hits nothing; it exists so the title has the same
/// amount of bar on both sides of it.
fn title_spacer() -> Dom {
    Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_vec(vec![Class(
            "csd-title-spacer".into(),
        )]))
        .with_css_props(flex_fill_style())
}

/// The size a window-control glyph is drawn at - freedesktop's nominal for a
/// control icon (`actions/16`), which is the directory the system icon pack
/// loads from.
pub(crate) const CONTROL_GLYPH_PX: isize = 16;

/// The built-in glyphs of the window controls (Material Icons names): a dash on the middle line, an outlined square, two
/// overlapping squares. One family, one stroke weight, one size: Material's `maximize` is a bar along the top of its box and
/// its `minimize` a short bar along the foot, so the two read as two different dashes; `restore` is a clock.
pub(crate) const BUILTIN_MINIMIZE: &str = "remove";
/// See [`BUILTIN_MINIMIZE`].
pub(crate) const BUILTIN_MAXIMIZE: &str = "crop_square";
/// See [`BUILTIN_MINIMIZE`].
pub(crate) const BUILTIN_RESTORE: &str = "filter_none";

/// The width of one window control drawn by a theme with built-in glyphs: the platform's control area shared by the three
/// controls, so that the controls take exactly the room the window keeps free for them (a strip's inset,
/// [`TabsInTitlebar`]); a theme changes the paint, never the platform's metrics.
pub(crate) const CONTROL_CELL_PX: f32 = DEFAULT_BUTTON_AREA_WIDTH / 3.0;

/// The private dataset of the maximize control's icon view.
///
/// PRIVATE on purpose. The window frame is a window fact, not a widget input:
/// putting it in `TitlebarButtons` (an FFI type in the system style) or in a
/// `Titlebar` field would have made every caller responsible for passing it in
/// and keeping it current. Here the view reads the live frame from its
/// callback info instead, and this dataset only carries what the WIDGET knows:
/// which two icons to choose between, and how the glyph is styled.
#[derive(Debug, Clone)]
struct MaximizeIconDataset {
    /// Spec chain drawn when the window is not maximized.
    maximize: AzString,
    /// Spec chain drawn when it is.
    restore: AzString,
    /// The style the icon node used to get from the surrounding sheet. A
    /// view's child DOM is its own document, so a rule in the outer stylesheet
    /// cannot reach the glyph any more - it travels here instead.
    icon_style: CssPropertyWithConditionsVec,
}

/// The maximize/restore control's icon, as a `VirtualView`.
///
/// The glyph has to change when the window is maximized, and the tree it lives
/// in has already been built by the time any callback runs - so the icon lives
/// in a view whose callback re-renders in place, exactly like the progress
/// bar's. What the callback returns is a plain `<icon>` node, which the engine
/// resolves on its way into the view's child DOM like any other user DOM.
///
/// The frame comes from `VirtualViewCallbackInfo::window_frame`, i.e. the LIVE
/// window state, not from anything seeded here. That is what makes it right
/// after a window-manager maximize (super+up, an edge snap, a tiling rule),
/// none of which reaches this button's click callback.
pub(crate) fn maximize_icon_view(
    maximize: AzString,
    restore: AzString,
    icon_style: CssPropertyWithConditionsVec,
) -> Dom {
    let dataset = RefAny::new(MaximizeIconDataset {
        maximize,
        restore,
        icon_style,
    });
    Dom::create_virtual_view(
        dataset.clone(),
        azul_core::callbacks::VirtualViewCallback::create(render_maximize_icon),
    )
    .with_dataset(azul_core::refany::OptionRefAny::Some(dataset))
    .with_css_props(CssPropertyWithConditionsVec::from_vec(vec![
        // THE GLYPH'S BOX, and the click stays on the button around it.
        //
        // The behaviour belongs with the rendering, and it was written that
        // way first - the view carried the callback and was to fill the
        // button, so one place produced both. Two REPLACED-ELEMENT SIZING BUGS
        // make that unsafe, and both were measured rather than guessed:
        //
        //   * as a flex item, a replaced element takes its INTRINSIC main-axis size whatever the
        //     CSS says. `width: 34px`, `flex-basis: 0` and `flex-grow: 1` were each tried; the
        //     view laid out 12px wide.
        //   * a PERCENTAGE on a replaced element falls back to intrinsic too: `width: 100%` in a
        //     34x28 button also gave 12x16.
        //
        // With an explicit pixel size it takes the size but is PLACED from the
        // intrinsic one - measured at (1215,22)+32x26 inside a button at
        // (1204,16)+34x28, i.e. overhanging it. A view that cannot be made to
        // cover the control cannot carry the control's click without shrinking
        // the target, so the click stays where the whole control is: on the
        // button. Both bugs hit `<img>` in a flex row exactly as hard and are
        // worth fixing on their own; when they are, this moves.
        //
        // 16px is freedesktop's nominal for a control icon (`actions/16`, the
        // directory the system pack loads from) and what `.csd-button`'s
        // font-size asks of the Material fallback - the box the icon node this
        // replaces already had.
        CssPropertyWithConditions::simple(CssProperty::Display(LayoutDisplayValue::Exact(
            LayoutDisplay::InlineBlock,
        ))),
        CssPropertyWithConditions::simple(CssProperty::Width(LayoutWidthValue::Exact(
            LayoutWidth::Px(PixelValue::const_px(CONTROL_GLYPH_PX)),
        ))),
        CssPropertyWithConditions::simple(CssProperty::Height(LayoutHeightValue::Exact(
            LayoutHeight::Px(PixelValue::const_px(CONTROL_GLYPH_PX)),
        ))),
        // A VirtualView defaults to `overflow: auto` because it exists to
        // virtualize SCROLLABLE content. A glyph is not that, and an icon that
        // grows a scrollbar is absurd.
        CssPropertyWithConditions::simple(CssProperty::OverflowX(LayoutOverflowValue::Exact(
            LayoutOverflow::Hidden,
        ))),
        CssPropertyWithConditions::simple(CssProperty::OverflowY(LayoutOverflowValue::Exact(
            LayoutOverflow::Hidden,
        ))),
    ]))
}

/// [`maximize_icon_view`]'s callback: draw whichever of the two icons the
/// window's CURRENT frame calls for.
extern "C" fn render_maximize_icon(
    mut data: RefAny,
    info: azul_core::callbacks::VirtualViewCallbackInfo,
) -> azul_core::callbacks::VirtualViewReturn {
    use azul_core::{
        callbacks::VirtualViewReturn,
        geom::{LogicalPosition, LogicalRect},
        window::WindowFrame,
    };

    let Some(state) = data.downcast_ref::<MaximizeIconDataset>() else {
        // Foreign payload: draw nothing rather than lie about bounds.
        return VirtualViewReturn::default();
    };
    // Only Maximized reads as "restore". Fullscreen deliberately does not: the
    // button toggles Maximized <-> Normal, so from fullscreen the next click
    // maximizes, and the glyph should say so.
    let maximized = info.window_frame == WindowFrame::Maximized;
    let spec = if maximized {
        state.restore.clone()
    } else {
        state.maximize.clone()
    };
    let icon = Dom::create_icon(spec).with_css_props(state.icon_style.clone());
    // The control's interior: the glyph, centred, under the control's own
    // click callback. Centring is stated here because the button's
    // `text-align: center` lives in the OUTER stylesheet, which cannot reach a
    // view's child DOM - it is a document of its own.
    // The glyph, centred in the view. Centring is stated here because the
    // button's `text-align: center` lives in the OUTER stylesheet, which
    // cannot reach a view's child DOM - it is a document of its own.
    //
    // It also announces what the control DOES, and that depends on the frame -
    // the same fact the glyph depends on, so the view is the only place that
    // can keep the two in step. The button carries the click; this carries the
    // name a screen reader reads, which used to be the raw icon-spec string.
    let interior = Dom::create_div()
        .with_css(
            "display: flex; align-items: center; justify-content: center; width: 100%; height: \
             100%;",
        )
        .with_accessibility_assign(window_control(if maximized {
            "azul-csd-restore"
        } else {
            "azul-csd-maximize"
        }))
        .with_child(icon);

    let rect = LogicalRect::new(LogicalPosition::zero(), info.bounds.get_logical_size());
    // A control does not scroll: all three rects are the button's box.
    VirtualViewReturn::with_dom(interior, rect, rect)
}

/// What a window control tells assistive technology: a push button named by the engine's own word for `key`
/// ([`crate::engine_words`]: English or German by the window's language, an app's own message of the same id first).
fn window_control(key: &str) -> azul_core::a11y::AccessibilityInfo {
    azul_core::a11y::AccessibilityInfo {
        accessibility_name: Some(AzString::tr(key)).into(),
        role: azul_core::a11y::AccessibilityRole::PushButton,
        ..azul_core::a11y::AccessibilityInfo::default()
    }
}

/// What a theme gives a titlebar: the bar, the title, a window control and
/// the close control (which hovers in its own colour), and the marker class
/// the bar carries (`None` for flat). The metrics inside `container` and
/// `title` are the platform's in every look; the nodes, their classes, the
/// drag, double-click and window-control callbacks are the widget's.
#[derive(Debug, Clone)]
pub(crate) struct TitlebarLook {
    /// The bar.
    pub(crate) container: CssPropertyWithConditionsVec,
    /// The bar's custom properties, as css (a material's tint), after its style; empty for most looks.
    pub(crate) container_css: &'static str,
    /// The title block.
    pub(crate) title: CssPropertyWithConditionsVec,
    /// The minimize and maximize controls.
    pub(crate) button: CssPropertyWithConditionsVec,
    /// The close control.
    pub(crate) close: CssPropertyWithConditionsVec,
    /// The theme marker class on the bar, if the look has one.
    pub(crate) marker: Option<&'static str>,
    /// Whether the controls draw the engine's own glyphs (`minimize`, `maximize`, `restore`, `close`) at
    /// [`CONTROL_GLYPH_PX`] and no desktop theme's, so that the three stand at one size and one stroke weight.
    pub(crate) builtin_glyphs: bool,
    /// The style of the maximize control's glyph, which lives in a view of its own and so takes nothing from the
    /// control around it.
    pub(crate) maximize_glyph: CssPropertyWithConditionsVec,
}

impl TitlebarLook {
    /// `bar`'s look in its pinned theme, or - unpinned - the look of the
    /// theme the DOM is built for. `show_buttons` is the CSD row (vs
    /// title-only).
    pub(crate) fn of(bar: &Titlebar, show_buttons: bool) -> Self {
        use crate::widgets::themes::{flat, flora, UiTheme};
        match crate::widgets::themes::theme_blocks::live_theme(bar.theme) {
            UiTheme::Flat => flat::titlebar_look(bar, show_buttons),
            UiTheme::Flora => flora::titlebar_look(bar, show_buttons),
        }
    }
}

/// `style` with `ink` for the color it has at rest: under the pointer it keeps its own.
fn rest_in_ink(style: &CssPropertyWithConditionsVec, ink: ColorU) -> CssPropertyWithConditionsVec {
    use azul_css::dynamic_selector::DynamicSelector;

    let of_a_state = |p: &CssPropertyWithConditions| {
        p.apply_if.as_ref().iter().any(|c| matches!(c, DynamicSelector::PseudoState(_)))
    };
    let mut out = vec![CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor { inner: ink }))];
    out.extend(
        style
            .as_ref()
            .iter()
            .filter(|p| p.property.get_type() != CssPropertyType::TextColor || of_a_state(p))
            .cloned(),
    );
    CssPropertyWithConditionsVec::from_vec(out)
}

/// The flat look's hover background for a window control, as an inline
/// `:hover` declaration: the desktop's colour when it stated one. Emitted
/// per button rather than as one class rule because CLOSE has its own colour
/// on Breeze and Windows alike (red), and the others do not.
pub(crate) fn flat_control_hover(c: OptionColorU) -> CssPropertyWithConditionsVec {
    match c {
        // Built by the theme module, which pairs the compositor's colour
        // with a dark twin. The twin is not redundant: azul's dark mode is
        // its own CSS condition rather than a reflection of the desktop's,
        // so a decoration colour reported for a light desktop is not
        // automatically right when the app renders dark.
        OptionColorU::Some(c) => CssPropertyWithConditionsVec::from_vec(
            crate::widgets::themes::flat::hover_bg_pair(c).to_vec(),
        ),
        // Nothing stated: declare nothing, so an app's own `.csd-button`
        // styling keeps full control.
        OptionColorU::None => CssPropertyWithConditionsVec::from_vec(Vec::new()),
    }
}

/// Build the `.csd-buttons` container with close/min/max button DOM nodes,
/// in the FLAT look (`hover` / `close_hover`: the desktop's hover colours) -
/// the tests' way in to the controls; the bar builds them from its look
/// ([`button_container_painted`]).
#[cfg(test)]
#[allow(clippy::trivially_copy_pass_by_ref)] // <=8B Copy param kept by-ref intentionally (hot
                                             // pixel/coord path or to avoid churning call sites for
                                             // a perf-neutral change)
fn build_button_container(
    buttons: &TitlebarButtons,
    hover: OptionColorU,
    close_hover: OptionColorU,
    fills_its_side: Option<TitlebarButtonSide>,
) -> Dom {
    let look = TitlebarLook {
        container: CssPropertyWithConditionsVec::from_vec(Vec::new()),
        container_css: "",
        title: CssPropertyWithConditionsVec::from_vec(Vec::new()),
        button: flat_control_hover(hover),
        close: flat_control_hover(close_hover),
        marker: None,
        builtin_glyphs: false,
        maximize_glyph: CssPropertyWithConditionsVec::from_const_slice(&[]),
    };
    button_container_painted(buttons, &look, fills_its_side)
}

/// A control's structure in every look: its glyph centred in it, as the platform's `.csd-button` rule has it. A look adds its paint
/// and its size.
fn control_style(paint: &CssPropertyWithConditionsVec) -> CssPropertyWithConditionsVec {
    let mut v = vec![
        CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
        CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
        CssPropertyWithConditions::simple(CssProperty::const_justify_content(LayoutJustifyContent::Center)),
    ];
    v.extend(paint.as_ref().iter().cloned());
    CssPropertyWithConditionsVec::from_vec(v)
}

/// The `.csd-buttons` container with the close/min/max button DOM nodes,
/// each control styled with `look`'s `button` (`close` for close).
#[allow(clippy::trivially_copy_pass_by_ref)] // <=8B Copy param kept by-ref intentionally (hot
                                             // pixel/coord path or to avoid churning call sites for
                                             // a perf-neutral change)
fn button_container_painted(
    buttons: &TitlebarButtons,
    look: &TitlebarLook,
    fills_its_side: Option<TitlebarButtonSide>,
) -> Dom {
    use azul_core::{
        callbacks::{CoreCallback, CoreCallbackData},
        dom::{EventFilter, HoverEventFilter},
    };

    let mut children = Vec::new();

    if buttons.has_minimize {
        let classes = IdOrClassVec::from_vec(vec![
            Id("csd-button-minimize".into()),
            Class("csd-button".into()),
            Class("csd-minimize".into()),
        ]);
        children.push(
            Dom::create_div()
                .with_ids_and_classes(classes)
                .with_css_props(control_style(&look.button))
                .with_child(Dom::create_icon(if look.builtin_glyphs {
                    BUILTIN_MINIMIZE
                } else {
                    "system:window-minimize,minimize"
                }))
                .with_accessibility_assign(window_control("azul-csd-minimize"))
                .with_callbacks(
                    vec![CoreCallbackData {
                        event: EventFilter::Hover(HoverEventFilter::MouseDown),
                        callback: CoreCallback {
                            cb: callbacks::csd_minimize as usize,
                            ctx: azul_core::refany::OptionRefAny::None,
                        },
                        refany: RefAny::new(()),
                    }]
                    .into(),
                ),
        );
    }

    if buttons.has_maximize {
        let classes = IdOrClassVec::from_vec(vec![
            Id("csd-button-maximize".into()),
            Class("csd-button".into()),
            Class("csd-maximize".into()),
        ]);
        children.push(
            Dom::create_div()
                .with_ids_and_classes(classes)
                .with_css_props(control_style(&look.button))
                .with_child(if look.builtin_glyphs {
                    maximize_icon_view(
                        AzString::from_const_str(BUILTIN_MAXIMIZE),
                        AzString::from_const_str(BUILTIN_RESTORE),
                        look.maximize_glyph.clone(),
                    )
                } else {
                    maximize_icon_view(
                        AzString::from_const_str("system:window-maximize,maximize"),
                        AzString::from_const_str("system:window-restore,restore"),
                        CssPropertyWithConditionsVec::from_const_slice(&[]),
                    )
                })
                .with_accessibility_assign(window_control("azul-csd-maximize-restore"))
                .with_callbacks(
                    vec![CoreCallbackData {
                        event: EventFilter::Hover(HoverEventFilter::MouseDown),
                        callback: CoreCallback {
                            cb: callbacks::csd_maximize as usize,
                            ctx: azul_core::refany::OptionRefAny::None,
                        },
                        refany: RefAny::new(()),
                    }]
                    .into(),
                ),
        );
    }

    if buttons.has_close {
        let classes = IdOrClassVec::from_vec(vec![
            Id("csd-button-close".into()),
            Class("csd-button".into()),
            Class("csd-close".into()),
        ]);
        children.push(
            Dom::create_div()
                .with_ids_and_classes(classes)
                .with_css_props(control_style(&look.close))
                .with_child(Dom::create_icon(if look.builtin_glyphs {
                    "close"
                } else {
                    "system:titlebar-close,system:window-close,close"
                }))
                .with_accessibility_assign(window_control("azul-csd-close"))
                .with_callbacks(
                    vec![CoreCallbackData {
                        event: EventFilter::Hover(HoverEventFilter::MouseDown),
                        callback: CoreCallback {
                            cb: callbacks::csd_close as usize,
                            ctx: azul_core::refany::OptionRefAny::None,
                        },
                        refany: RefAny::new(()),
                    }]
                    .into(),
                ),
        );
    }

    let classes = IdOrClassVec::from_vec(vec![Class("csd-buttons".into())]);

    // In a BAR, the button block is one of the two ends the title is centred
    // between: it claims the same share as the empty block opposite it and
    // pins its buttons to the window's edge. It also opts OUT of the drag
    // region the bar declares, or pressing close would start moving the
    // window instead - which is exactly what `-azul-app-region: no-drag`
    // is for.
    let mut props = Vec::new();
    if let Some(side) = fills_its_side {
        props.extend(flex_fill_style().into_library_owned_vec());
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_justify_content(match side {
                TitlebarButtonSide::Left => LayoutJustifyContent::FlexStart,
                TitlebarButtonSide::Right => LayoutJustifyContent::FlexEnd,
            }),
        ));
    }
    props.push(CssPropertyWithConditions::simple(CssProperty::AppRegion(
        StyleAppRegionValue::Exact(StyleAppRegion::NoDrag),
    )));

    Dom::create_div()
        .with_ids_and_classes(classes)
        .with_css_props(CssPropertyWithConditionsVec::from_vec(props))
        .with_children(DomVec::from_vec(children))
}

impl From<Titlebar> for Dom {
    fn from(t: Titlebar) -> Self {
        t.dom()
    }
}

impl Default for Titlebar {
    fn default() -> Self {
        Self::new(AzString::from_const_str(""))
    }
}

/// TEST HELPER: run a window-control icon view's callback under `frame` and
/// report the icon spec it drew.
///
/// Lives here rather than in a test module because BOTH bars that carry window
/// controls assert against it - this widget and the quick-access band - and the
/// dataset the view reads is private to this module.
#[cfg(test)]
pub(crate) fn glyph_drawn_by_view(
    view: &Dom,
    frame: azul_core::window::WindowFrame,
) -> Option<String> {
    use azul_core::{
        callbacks::{HidpiAdjustedBounds, VirtualViewCallbackInfo, VirtualViewCallbackReason},
        dom::{NodeType, OptionDom},
        geom::{LogicalPosition, LogicalRect, LogicalSize},
        resources::{DpiScaleFactor, ImageCache},
        window::DarkLightMode,
    };
    use rust_fontconfig::FcFontCache;

    let node = view.root.get_virtual_view_node_ref()?;
    let fonts = FcFontCache::default();
    let images = ImageCache::default();
    let size = LogicalSize::new(32.0, 24.0);
    let info = VirtualViewCallbackInfo::new(
        VirtualViewCallbackReason::InitialRender,
        &fonts,
        &images,
        DarkLightMode::Light,
        frame,
        HidpiAdjustedBounds {
            logical_size: size,
            hidpi_factor: DpiScaleFactor::new(1.0),
        },
        LogicalRect::new(LogicalPosition::zero(), size),
        LogicalRect::new(LogicalPosition::zero(), size),
        LogicalPosition::zero(),
    );
    let OptionDom::Some(dom) = node.callback.invoke(node.refany.clone(), info).dom else {
        return None;
    };
    // The view renders the control's INTERIOR - the glyph under the control's
    // click callback - so the icon is one level in.
    fn first_icon(node: &Dom) -> Option<String> {
        if let NodeType::Icon(name) = node.root.get_node_type() {
            return Some(name.as_str().to_string());
        }
        node.children.as_ref().iter().find_map(first_icon)
    }
    first_icon(&dom)
}

// ── Titlebar callbacks ───────────────────────────────────────────────────

/// All titlebar callbacks: drag, double-click, close, minimize, maximize.
///
/// Every callback is a plain `extern "C"` function that uses
/// `CallbackInfo::modify_window_state()`.  No special hooks needed.
pub mod callbacks {
    use azul_core::{callbacks::Update, refany::RefAny};

    use crate::callbacks::CallbackInfo;

    /// MWA-C-csd: what the title node's drag callbacks share: the fractional-residual carry
    /// for the manual drag loop - rounding alone still loses up to half a pixel per event in a
    /// consistent direction, so very slow trackpad drags crawled. It travels as the callbacks'
    /// own data, so each titlebar carries its own and a callback given other data (a test's
    /// `()`) just rounds.
    #[derive(Debug, Clone, Copy, Default)]
    pub(crate) struct TitlebarDrag {
        residual_x: f32,
        residual_y: f32,
    }

    /// `DragStart` - on Wayland, initiate compositor-managed move immediately.
    /// On other platforms, just acknowledge (movement happens in `titlebar_drag`).
    #[must_use]
    pub extern "C" fn titlebar_drag_start(mut data: RefAny, mut info: CallbackInfo) -> Update {
        // On Wayland, window position is Uninitialized (compositor hides it).
        // We must use xdg_toplevel_move via begin_interactive_move().
        // MWA-B9 (D2): macOS ALSO takes the native path — the backend maps
        // begin_interactive_move to performWindowDragWithEvent:, which is
        // OS-smooth / snap-aware / multi-monitor-correct; the manual
        // per-event position loop below remains for X11/Windows and as the
        // programmatic fallback.
        let ws = info.get_current_window_state().clone();
        let native_move = matches!(
            ws.position,
            azul_core::window::WindowPosition::Uninitialized
        ) || cfg!(target_os = "macos");
        if native_move {
            info.begin_interactive_move();
        } else {
            // MWA-C-csd: reset the fractional-residual accumulator for the
            // manual move loop (see titlebar_drag).
            if let Some(mut drag) = data.downcast_mut::<TitlebarDrag>() {
                *drag = TitlebarDrag::default();
            }
            // MWA-C-csd: dragging a maximized window restores it first —
            // the native paths get this from the OS drag loop, but the
            // manual loop moved the still-maximized frame around.
            if ws.flags.frame == azul_core::window::WindowFrame::Maximized {
                let mut s = ws;
                s.flags.frame = azul_core::window::WindowFrame::Normal;
                info.modify_window_state(s);
            }
        }
        Update::DoNothing
    }

    /// Drag - apply incremental screen-space delta to the CURRENT window position.
    ///
    /// Uses `get_drag_delta_screen_incremental()` (frame-to-frame delta) instead of
    /// `get_drag_delta_screen()` (total delta since drag start). Combined with
    /// the current window position from the OS, this approach is robust against
    /// external position changes during the drag (DPI change, OS clamping,
    /// compositor resize).
    ///
    /// On Wayland: this is a no-op because the compositor manages the move
    /// (initiated by `begin_interactive_move()` in `titlebar_drag_start`).
    #[allow(clippy::cast_possible_truncation)] // bounded layout/render numeric cast
    #[must_use]
    pub extern "C" fn titlebar_drag(mut data: RefAny, mut info: CallbackInfo) -> Update {
        use azul_core::{geom::PhysicalPositionI32, window::WindowPosition};

        let delta = info.get_drag_delta_screen_incremental();
        let current_pos = info.get_current_window_state().position;

        if let (azul_core::geom::OptionDragDelta::Some(d), WindowPosition::Initialized(pos)) =
            (delta, current_pos)
        {
            // MWA-C-csd: full fractional-residual carry (upgrades MWA-B9's
            // round-only fix). Each event applies the integer part of
            // delta + residual and carries the remainder, so arbitrarily
            // slow drags advance losslessly.
            let mut carry = data.downcast_mut::<TitlebarDrag>();
            let (residual_x, residual_y) = carry
                .as_deref()
                .map_or((0.0, 0.0), |drag| (drag.residual_x, drag.residual_y));
            let total_x = d.dx + residual_x;
            let total_y = d.dy + residual_y;
            let apply_x = total_x.round();
            let apply_y = total_y.round();
            if let Some(drag) = carry.as_deref_mut() {
                drag.residual_x = total_x - apply_x;
                drag.residual_y = total_y - apply_y;
            }
            let new_pos = WindowPosition::Initialized(PhysicalPositionI32::new(
                pos.x + apply_x as i32,
                pos.y + apply_y as i32,
            ));
            let mut ws = info.get_current_window_state().clone();
            ws.position = new_pos;
            info.modify_window_state(ws);
        }
        // On Wayland: current_pos is Uninitialized, so the if-let doesn't match → no-op.
        Update::DoNothing
    }

    #[must_use]
    /// `DoubleClick` - toggle Maximized ↔ Normal.
    pub extern "C" fn titlebar_double_click(_data: RefAny, mut info: CallbackInfo) -> Update {
        use azul_core::window::WindowFrame;
        let mut s = info.get_current_window_state().clone();
        s.flags.frame = if s.flags.frame == WindowFrame::Maximized {
            WindowFrame::Normal
        } else {
            WindowFrame::Maximized
        };
        info.modify_window_state(s);
        Update::DoNothing
    }

    /// Close button - `close_requested = true`.
    pub(crate) extern "C" fn csd_close(_data: RefAny, mut info: CallbackInfo) -> Update {
        let mut s = info.get_current_window_state().clone();
        s.flags.close_requested = true;
        info.modify_window_state(s);
        Update::DoNothing
    }

    /// Minimize button - `frame = Minimized`.
    pub(crate) extern "C" fn csd_minimize(_data: RefAny, mut info: CallbackInfo) -> Update {
        use azul_core::window::WindowFrame;
        let mut s = info.get_current_window_state().clone();
        s.flags.frame = WindowFrame::Minimized;
        info.modify_window_state(s);
        Update::DoNothing
    }

    /// Maximize button - toggle Maximized ↔ Normal.
    pub(crate) extern "C" fn csd_maximize(_data: RefAny, mut info: CallbackInfo) -> Update {
        use azul_core::window::WindowFrame;
        let mut s = info.get_current_window_state().clone();
        s.flags.frame = if s.flags.frame == WindowFrame::Maximized {
            WindowFrame::Normal
        } else {
            WindowFrame::Maximized
        };
        info.modify_window_state(s);
        // Nothing else to do: the frame change itself re-invokes every view
        // before the next pass scans for them (see
        // `LayoutWindow::last_laid_out_frame`), so the glyph flips in the same
        // pass the window resizes in - and by the SAME path a window-manager
        // maximize takes, which never reaches this callback at all.
        Update::DoNothing
    }
}

#[cfg(test)]
#[allow(
    clippy::float_cmp,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    clippy::unreadable_literal
)]
mod autotest_generated {
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    use azul_core::{
        callbacks::Update,
        dom::{DomId, DomNodeId, EventFilter, HoverEventFilter, NodeId, NodeType},
        geom::{OptionLogicalPosition, PhysicalPositionI32},
        gl::OptionGlContextPtr,
        hit_test::ScrollPosition,
        refany::OptionRefAny,
        resources::RendererResources,
        styled_dom::NodeHierarchyItemId,
        window::{MonitorVec, RawWindowHandle, WindowFrame, WindowPosition},
    };
    use azul_css::{
        props::basic::{length::SizeMetric, pixel::PixelValue},
        system::SafeAreaInsets,
    };
    use rust_fontconfig::FcFontCache;

    use super::*;
    #[cfg(feature = "icu")]
    use crate::icu::IcuLocalizerHandle;
    use crate::{
        callbacks::{CallbackChange, CallbackInfo, CallbackInfoRefData, ExternalSystemCallbacks},
        window::LayoutWindow,
        window_state::FullWindowState,
    };

    // ==================================================================
    // Helpers
    // ==================================================================

    /// Titles a caller can realistically hand to a titlebar. The widget never
    /// parses, trims or normalises its title, so every one of these has to reach
    /// the DOM byte-for-byte — `AzString` is length-based, so an embedded NUL
    /// must not truncate, and a ZWJ emoji cluster must not be split.
    const ADVERSARIAL_TITLES: [&str; 10] = [
        "",
        " ",
        "My Window",
        "a\0b",
        "\0",
        "e\u{0301}\u{0301}\u{0301}",
        "\u{1F469}\u{200D}\u{1F469}\u{200D}\u{1F467}",
        "\u{202E}gnirts desrever\u{202C}",
        "\u{FFFD}\u{FEFF}\t\n",
        "\u{200B}",
    ];

    /// Every `f32` the numeric surface (`height` / `font_size`) has to survive
    /// *without* tipping the fixed-point encoding over — see
    /// `heights_outside_the_encodable_range_are_not_saturated` for the ones that do.
    const TAME_FLOATS: [f32; 14] = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        0.5,
        -0.5,
        30.0,
        1000.0,
        -1000.0,
        0.999,
        f32::EPSILON,
        f32::MIN_POSITIVE,
        -f32::MIN_POSITIVE,
        f32::NAN,
    ];

    /// The magnitudes that overflow `PixelValue`'s `value * 1000` encoding on
    /// every pointer width: `as isize` saturates them to `isize::MIN`/`MAX`.
    const UNENCODABLE_FLOATS: [f32; 4] = [f32::INFINITY, f32::NEG_INFINITY, f32::MAX, f32::MIN];

    /// Every `TitlebarButtonSide`.
    const BOTH_SIDES: [TitlebarButtonSide; 2] =
        [TitlebarButtonSide::Left, TitlebarButtonSide::Right];

    /// Every `WindowFrame` a titlebar callback can be invoked against.
    const ALL_FRAMES: [WindowFrame; 4] = [
        WindowFrame::Normal,
        WindowFrame::Minimized,
        WindowFrame::Maximized,
        WindowFrame::Fullscreen,
    ];

    fn tb(title: &str) -> Titlebar {
        Titlebar::new(AzString::from(title))
    }

    /// The declared properties of a style vec, in declaration order.
    fn properties(v: &CssPropertyWithConditionsVec) -> Vec<CssProperty> {
        v.as_ref().iter().map(|p| p.property.clone()).collect()
    }

    /// Every declaration must be unconditional: a titlebar built with a
    /// `@media`/`:hover` guard would silently not apply.
    fn all_unconditional(v: &CssPropertyWithConditionsVec) -> bool {
        v.as_ref().iter().all(|p| p.apply_if.as_ref().is_empty())
    }

    /// The `f32` of a `PixelValue`, asserting it is an absolute `px` length. An
    /// `em`/`%` height would resolve against the parent font/box instead of the
    /// fixed chrome geometry the titlebar is supposed to reserve.
    fn px(pv: &PixelValue) -> f32 {
        assert_eq!(
            pv.metric,
            SizeMetric::Px,
            "titlebar geometry must be absolute px, got {:?}",
            pv.metric
        );
        pv.number.get()
    }

    fn height_px(v: &CssPropertyWithConditionsVec) -> Option<f32> {
        v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::Height(h) => match h.get_property() {
                Some(LayoutHeight::Px(pv)) => Some(px(pv)),
                _ => None,
            },
            _ => None,
        })
    }

    fn padding_left_px(v: &CssPropertyWithConditionsVec) -> Option<f32> {
        v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::PaddingLeft(x) => x.get_property().map(|x| px(&x.inner)),
            _ => None,
        })
    }

    fn padding_right_px(v: &CssPropertyWithConditionsVec) -> Option<f32> {
        v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::PaddingRight(x) => x.get_property().map(|x| px(&x.inner)),
            _ => None,
        })
    }

    fn padding_top_px(v: &CssPropertyWithConditionsVec) -> Option<f32> {
        v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::PaddingTop(x) => x.get_property().map(|x| px(&x.inner)),
            _ => None,
        })
    }

    fn font_size_px(v: &CssPropertyWithConditionsVec) -> Option<f32> {
        v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::FontSize(f) => f.get_property().map(|f| px(&f.inner)),
            _ => None,
        })
    }

    fn text_color(v: &CssPropertyWithConditionsVec) -> Option<ColorU> {
        v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::TextColor(c) => c.get_property().map(|c| c.inner),
            _ => None,
        })
    }

    /// The exact container declarations the widget documents, for a given mode.
    fn expected_container(t: &Titlebar, show_buttons: bool) -> Vec<CssProperty> {
        let mut v = Vec::new();
        // The bar centres the title on its midline in both modes: a row
        // beside the controls, a column around the lone title.
        v.push(CssProperty::const_display(LayoutDisplay::Flex));
        if show_buttons {
            v.push(CssProperty::const_flex_direction(LayoutFlexDirection::Row));
            v.push(CssProperty::const_align_items(LayoutAlignItems::Center));
        } else {
            v.push(CssProperty::const_flex_direction(LayoutFlexDirection::Column));
            v.push(CssProperty::const_justify_content(
                LayoutJustifyContent::Center,
            ));
        }
        v.push(CssProperty::const_height(LayoutHeight::const_px(
            t.height as isize,
        )));
        // ...which overflowing content below never squeezes.
        v.push(CssProperty::const_flex_shrink(LayoutFlexShrink {
            inner: FloatValue::const_new(0),
        }));
        // The line under the bar (macOS's by default), inside the bar's height.
        if let (OptionColorU::Some(line), true) = (t.separator_color, t.separator_width > 0.0) {
            v.push(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox));
            v.push(CssProperty::const_border_bottom_width(
                LayoutBorderBottomWidth {
                    inner: PixelValue::px(t.separator_width),
                },
            ));
            v.push(CssProperty::const_border_bottom_style(
                StyleBorderBottomStyle {
                    inner: BorderStyle::Solid,
                },
            ));
            v.push(CssProperty::const_border_bottom_color(
                StyleBorderBottomColor { inner: line },
            ));
            // ...and the default line's dark twin (its condition is not part
            // of `properties`).
            if line == MACOS_SEPARATOR_LIGHT {
                v.push(CssProperty::const_border_bottom_color(
                    StyleBorderBottomColor {
                        inner: MACOS_SEPARATOR_DARK,
                    },
                ));
            }
        }
        v.push(CssProperty::const_cursor(StyleCursor::Grab));
        // The whole bar is the drag region, in both modes.
        v.push(CssProperty::AppRegion(
            azul_css::props::property::StyleAppRegionValue::Exact(
                azul_css::props::style::transform::StyleAppRegion::Drag,
            ),
        ));
        v.push(CssProperty::user_select(StyleUserSelect::None));
        if t.padding_left > 0.0 {
            v.push(CssProperty::const_padding_left(
                LayoutPaddingLeft::const_px(t.padding_left as isize),
            ));
        }
        if t.padding_right > 0.0 {
            v.push(CssProperty::const_padding_right(
                LayoutPaddingRight::const_px(t.padding_right as isize),
            ));
        }
        v
    }

    /// The exact title declarations the widget documents, for a given mode.
    fn expected_title(t: &Titlebar, show_buttons: bool) -> Vec<CssProperty> {
        let font_family = StyleFontFamilyVec::from_vec(vec![StyleFontFamily::SystemType(
            SystemFontType::TitleBold,
        )]);
        let mut v = vec![
            CssProperty::const_font_size(StyleFontSize::const_px(t.font_size as isize)),
            CssProperty::const_font_family(font_family),
            CssProperty::const_text_color(StyleTextColor {
                inner: t.title_color,
            }),
        ];
        // The default light title colour carries its dark twin (the twin's
        // condition is not part of `properties`).
        if t.title_color == DEFAULT_TITLE_COLOR_LIGHT {
            v.push(CssProperty::const_text_color(StyleTextColor {
                inner: DEFAULT_TITLE_COLOR_DARK,
            }));
        }
        if show_buttons {
            // The title no longer grows: `[spacer][title][buttons]` with both
            // ends `flex-grow: 1; flex-basis: 0` centres it on the BAR instead
            // of on what the buttons left over. `min-width: 0` still lets a
            // long title ellipsise.
            v.push(CssProperty::const_min_width(LayoutMinWidth::const_px(0)));
        }
        v.push(CssProperty::const_text_align(StyleTextAlign::Center));
        v.push(CssProperty::WhiteSpace(StyleWhiteSpaceValue::Exact(
            StyleWhiteSpace::Nowrap,
        )));
        v.push(CssProperty::const_overflow_x(LayoutOverflow::Hidden));
        // It has callbacks for a drag, and is part of the bar all the same.
        v.push(CssProperty::AppRegion(
            azul_css::props::property::StyleAppRegionValue::Exact(
                azul_css::props::style::transform::StyleAppRegion::Drag,
            ),
        ));
        // No padding-top: the BAR centres the title vertically.
        v
    }

    /// True if `node` carries the CSS class `name`.
    fn has_class(node: &Dom, name: &str) -> bool {
        node.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .any(|c| matches!(c, Class(s) if s.as_str() == name))
    }

    /// Every id declared on `node`, in order.
    fn ids(node: &Dom) -> Vec<String> {
        node.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .filter_map(|c| match c {
                Id(s) => Some(s.as_str().to_string()),
                Class(_) => None,
            })
            .collect()
    }

    /// Every class declared on `node`, in order.
    fn classes(node: &Dom) -> Vec<String> {
        node.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .filter_map(|c| match c {
                Class(s) => Some(s.as_str().to_string()),
                Id(_) => None,
            })
            .collect()
    }

    /// The text of a text node, looking through the `<p>` block wrapper the
    /// label convention mandates (`p > text`).
    fn text_of(node: &Dom) -> Option<&str> {
        match node.root.get_node_type() {
            NodeType::Text(s) => Some(s.as_ref().as_str()),
            NodeType::P => match node.children.as_ref() {
                [only] => match only.root.get_node_type() {
                    NodeType::Text(s) => Some(s.as_ref().as_str()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        }
    }

    /// The icon name of a `NodeType::Icon` node.
    fn icon_of(node: &Dom) -> Option<&str> {
        match node.root.get_node_type() {
            NodeType::Icon(s) => Some(s.as_ref().as_str()),
            _ => None,
        }
    }

    /// A node's *inline* style properties, in declaration order.
    fn inline_props(node: &Dom) -> Vec<CssProperty> {
        node.root
            .style
            .iter_inline_properties()
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// `(event, callback fn address)` for every callback on `node`, in order.
    fn callbacks_of(node: &Dom) -> Vec<(EventFilter, usize)> {
        node.root
            .get_callbacks()
            .as_ref()
            .iter()
            .map(|c| (c.event, c.callback.cb))
            .collect()
    }

    /// The recursive descendant count. `Dom::estimated_total_children` is a
    /// *cached* value that, if too small, makes `convert_dom_into_compact_dom`
    /// under-allocate its arenas and panic on out-of-bounds writes — so it has to
    /// match this exactly for every button combination.
    fn count_descendants(dom: &Dom) -> usize {
        dom.children
            .as_ref()
            .iter()
            .map(|c| 1 + count_descendants(c))
            .sum()
    }

    /// A pre-order, structural fingerprint of a DOM: node type, ids/classes,
    /// `(event, fn address)` per callback and inline declarations. Used instead of
    /// `Dom: PartialEq` because the drag callbacks carry freshly allocated
    /// `RefAny`s, which compare by pointer and so are never equal across builds.
    fn fingerprint(dom: &Dom) -> Vec<String> {
        fn walk(d: &Dom, depth: usize, out: &mut Vec<String>) {
            out.push(format!(
                "{depth}|{:?}|{:?}|{:?}|{:?}|{:?}",
                d.root.get_node_type(),
                ids(d),
                classes(d),
                callbacks_of(d),
                inline_props(d),
            ));
            for c in d.children.as_ref() {
                walk(c, depth + 1, out);
            }
        }
        let mut out = Vec::new();
        walk(dom, 0, &mut out);
        out
    }

    /// The title node of a rendered titlebar (the `.csd-title` div).
    fn title_node(dom: &Dom) -> &Dom {
        dom.children
            .as_ref()
            .iter()
            .find(|c| has_class(c, "csd-title"))
            .expect("every titlebar must render a .csd-title node")
    }

    /// The `.csd-buttons` node of a rendered titlebar, if there is one.
    fn buttons_node(dom: &Dom) -> Option<&Dom> {
        dom.children
            .as_ref()
            .iter()
            .find(|c| has_class(c, "csd-buttons"))
    }

    fn all_button_combinations() -> Vec<TitlebarButtons> {
        let mut out = Vec::new();
        for &close in &[false, true] {
            for &min in &[false, true] {
                for &max in &[false, true] {
                    for &full in &[false, true] {
                        out.push(TitlebarButtons {
                            has_close: close,
                            has_minimize: min,
                            has_maximize: max,
                            has_fullscreen: full,
                        });
                    }
                }
            }
        }
        out
    }

    /// A `SystemStyle` whose titlebar metrics are all "not detected" — the state
    /// `SystemStyle::default()` ships and the one the fallbacks exist for.
    fn blank_system_style() -> SystemStyle {
        SystemStyle::default()
    }

    /// Runs `f` against a `CallbackInfo` backed by `state`, returning `f`'s result
    /// plus every recorded `CallbackChange`. No layout result is inserted: none of
    /// the titlebar callbacks walk the DOM.
    fn with_callback_info<R>(
        state: FullWindowState,
        f: impl FnOnce(CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        let layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");

        let renderer_resources = RendererResources::default();
        let previous_window_state: Option<FullWindowState> = None;
        let current_window_state = state;
        let gl_context = OptionGlContextPtr::None;
        let scroll_states: BTreeMap<DomId, BTreeMap<NodeHierarchyItemId, ScrollPosition>> =
            BTreeMap::new();
        let window_handle = RawWindowHandle::Unsupported;
        let system_callbacks = ExternalSystemCallbacks::rust_internal();

        let ref_data = CallbackInfoRefData {
            layout_window: &layout_window,
            renderer_resources: &renderer_resources,
            previous_window_state: &previous_window_state,
            current_window_state: &current_window_state,
            gl_context: &gl_context,
            current_scroll_manager: &scroll_states,
            current_window_handle: &window_handle,
            system_callbacks: &system_callbacks,
            system_style: Arc::new(SystemStyle::default()),
            monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
            #[cfg(feature = "icu")]
            icu_localizer: IcuLocalizerHandle::default(),
            ctx: core::cell::RefCell::new(OptionRefAny::None),
        };

        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));

        let info = CallbackInfo::new(
            &ref_data,
            &changes,
            DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(0))),
            },
            OptionLogicalPosition::None,
            OptionLogicalPosition::None,
        );

        let out = f(info);
        let recorded = core::mem::take(&mut *changes.lock().expect("change log poisoned"));
        (out, recorded)
    }

    /// The window states pushed through `modify_window_state`, in order.
    fn state_writes(changes: &[CallbackChange]) -> Vec<FullWindowState> {
        changes
            .iter()
            .filter_map(|c| match c {
                CallbackChange::ModifyWindowState { state } => Some(state.clone()),
                _ => None,
            })
            .collect()
    }

    fn interactive_moves(changes: &[CallbackChange]) -> usize {
        changes
            .iter()
            .filter(|c| matches!(c, CallbackChange::BeginInteractiveMove))
            .count()
    }

    fn state_with(frame: WindowFrame, position: WindowPosition) -> FullWindowState {
        let mut s = FullWindowState::default();
        s.flags.frame = frame;
        s.position = position;
        s
    }

    // ==================================================================
    // Titlebar::new / Titlebar::create / Default
    // ==================================================================

    #[test]
    fn new_uses_the_compile_time_platform_defaults() {
        let t = tb("hello");

        assert_eq!(t.title.as_str(), "hello");
        assert_eq!(t.height, DEFAULT_TITLEBAR_HEIGHT);
        assert_eq!(t.font_size, DEFAULT_TITLE_FONT_SIZE);
        assert_eq!(t.title_color, DEFAULT_TITLE_COLOR_LIGHT);
        assert_eq!(t.padding_left, DEFAULT_BUTTON_AREA_WIDTH / 2.0);
        assert_eq!(t.padding_right, DEFAULT_BUTTON_AREA_WIDTH / 2.0);
        // No fill; the platform's line (macOS: #D0D0D0 at 0.5px, else none).
        assert_eq!(t.background_color, OptionColorU::None);
        assert_eq!(t.separator_color, DEFAULT_SEPARATOR_COLOR);
        assert_eq!(t.separator_color_inactive, OptionColorU::None);
        assert_eq!(t.separator_width, DEFAULT_SEPARATOR_WIDTH);
    }

    /// The background and the line under the bar are the app's to choose:
    /// the builders reach the container's declarations, and a bar without a
    /// line declares no border at all.
    #[test]
    fn the_builders_set_the_background_and_the_line_under_the_bar() {
        let fill = ColorU {
            r: 0x12,
            g: 0x34,
            b: 0x56,
            a: 255,
        };
        let line = ColorU {
            r: 0x65,
            g: 0x43,
            b: 0x21,
            a: 255,
        };
        let dim = ColorU {
            r: 0x11,
            g: 0x11,
            b: 0x11,
            a: 255,
        };
        let t = tb("x")
            .with_background(fill)
            .with_border_bottom(2.0, line)
            .with_border_bottom_inactive(dim);
        assert_eq!(t.background_color, OptionColorU::Some(fill));
        assert_eq!(t.separator_color, OptionColorU::Some(line));
        assert_eq!(t.separator_color_inactive, OptionColorU::Some(dim));
        assert_eq!(t.separator_width, 2.0);

        for show_buttons in [false, true] {
            let style = t.build_container_style(show_buttons);
            let props = properties(&style);
            assert!(props.contains(&CssProperty::const_box_sizing(
                LayoutBoxSizing::BorderBox
            )));
            assert!(props.contains(&CssProperty::const_border_bottom_width(
                LayoutBorderBottomWidth {
                    inner: PixelValue::px(2.0),
                }
            )));
            assert!(props.contains(&CssProperty::const_border_bottom_color(
                StyleBorderBottomColor { inner: line }
            )));
            // A colour the app chose gets no dark twin; the unfocused one
            // rides `:backdrop`.
            assert!(!props.contains(&CssProperty::const_border_bottom_color(
                StyleBorderBottomColor {
                    inner: MACOS_SEPARATOR_DARK
                }
            )));
            assert!(style.as_ref().iter().any(|p| {
                p.property
                    == CssProperty::const_border_bottom_color(StyleBorderBottomColor {
                        inner: dim,
                    })
                    && p.apply_if.as_ref().iter().any(|c| {
                        matches!(c, DynamicSelector::PseudoState(PseudoStateType::Backdrop))
                    })
            }));
        }

        let bare = tb("x").without_border_bottom();
        assert_eq!(bare.separator_color, OptionColorU::None);
        for show_buttons in [false, true] {
            let style = bare.build_container_style(show_buttons);
            assert!(
                !properties(&style).iter().any(|p| matches!(
                    p,
                    CssProperty::BorderBottomColor(_)
                        | CssProperty::BorderBottomWidth(_)
                        | CssProperty::BoxSizing(_)
                )),
                "a bar without a line declared a border"
            );
            assert!(
                all_unconditional(&style),
                "a bar without a line has nothing conditional to declare"
            );
        }

        // A zero-width line is no line.
        let mut zero = tb("x").with_border_bottom(0.0, line);
        assert!(!properties(&zero.build_container_style(true))
            .iter()
            .any(|p| matches!(p, CssProperty::BorderBottomColor(_))));
        zero.set_border_bottom(1.0, OptionColorU::None);
        assert!(!properties(&zero.build_container_style(true))
            .iter()
            .any(|p| matches!(p, CssProperty::BorderBottomColor(_))));

        // Clearing the background again.
        let mut cleared = tb("x").with_background(fill);
        cleared.set_background(OptionColorU::None);
        assert!(!properties(&cleared.build_container_style(true))
            .iter()
            .any(|p| matches!(p, CssProperty::BackgroundContent(_))));
    }

    #[test]
    fn new_pads_both_sides_equally_so_centering_lands_at_the_window_midpoint() {
        // The doc comment is explicit: the button-side half clears the OS buttons,
        // the opposite half balances `text-align: center`. Asymmetric padding would
        // push the title off the window midpoint.
        let t = tb("x");
        assert_eq!(
            t.padding_left, t.padding_right,
            "title-only padding must stay symmetric",
        );
        assert!(
            t.padding_left >= 0.0,
            "negative reserved space is meaningless"
        );
        assert!(t.height > 0.0 && t.height.is_finite());
        assert!(t.font_size > 0.0 && t.font_size.is_finite());
        assert!(
            t.font_size < t.height,
            "the default font must fit inside the default titlebar height",
        );
    }

    #[test]
    fn new_stores_pathological_titles_byte_for_byte() {
        for title in ADVERSARIAL_TITLES {
            let t = tb(title);
            assert_eq!(
                t.title.as_str(),
                title,
                "the title was mangled or normalised"
            );
            assert_eq!(
                t.title.as_str().len(),
                title.len(),
                "the title was truncated (an embedded NUL must not terminate it)",
            );
        }
    }

    #[test]
    fn new_accepts_a_title_far_longer_than_any_real_window_caption() {
        let huge = "a".repeat(1_000_000);
        let t = Titlebar::new(AzString::from(huge.clone()));
        assert_eq!(t.title.as_str().len(), 1_000_000);
        // ... and it survives the trip into the DOM without being re-encoded.
        let dom = t.dom();
        assert_eq!(
            text_of(&title_node(&dom).children.as_ref()[0]),
            Some(huge.as_str())
        );
    }

    #[test]
    fn create_is_indistinguishable_from_new() {
        for title in ADVERSARIAL_TITLES {
            assert_eq!(
                Titlebar::create(AzString::from(title)),
                Titlebar::new(AzString::from(title)),
                "the FFI alias drifted away from Titlebar::new",
            );
        }
    }

    #[test]
    fn default_is_new_with_an_empty_title() {
        let d = Titlebar::default();
        assert_eq!(d, tb(""));
        assert_eq!(d.title.as_str(), "");
    }

    // ==================================================================
    // Titlebar::with_height / Titlebar::set_height
    // ==================================================================

    #[test]
    fn with_height_stores_every_float_bit_exactly_and_touches_nothing_else() {
        let base = tb("t");
        for h in TAME_FLOATS.into_iter().chain(UNENCODABLE_FLOATS) {
            let t = Titlebar::with_height(AzString::from("t"), h);

            // to_bits, not `==`: NaN != NaN, and -0.0 == 0.0 would hide a sign flip.
            assert_eq!(
                t.height.to_bits(),
                h.to_bits(),
                "with_height({h}) did not store the value verbatim",
            );
            assert_eq!(t.title.as_str(), "t");
            assert_eq!(
                t.font_size, base.font_size,
                "with_height({h}) moved the font size"
            );
            assert_eq!(
                t.padding_left, base.padding_left,
                "with_height({h}) moved the padding"
            );
            assert_eq!(
                t.padding_right, base.padding_right,
                "with_height({h}) moved the padding"
            );
            assert_eq!(
                t.title_color, base.title_color,
                "with_height({h}) moved the colour"
            );
        }
    }

    #[test]
    fn set_height_is_a_bit_exact_last_write_wins_store() {
        let mut t = tb("t");
        let base = tb("t");

        for h in TAME_FLOATS.into_iter().chain(UNENCODABLE_FLOATS) {
            t.set_height(h);
            assert_eq!(
                t.height.to_bits(),
                h.to_bits(),
                "set_height({h}) was not verbatim"
            );
            assert_eq!(t.font_size, base.font_size);
            assert_eq!(t.padding_left, base.padding_left);
            assert_eq!(t.padding_right, base.padding_right);
            assert_eq!(t.title.as_str(), "t", "set_height({h}) disturbed the title");
        }

        // The last write is the one that survives; nothing accumulates.
        t.set_height(7.5);
        t.set_height(9.25);
        assert_eq!(t.height, 9.25);
    }

    #[test]
    fn set_height_zero_and_negative_are_stored_not_clamped() {
        // The setter is documented as a plain store — it is `build_container_style`
        // that has to survive the result, not the setter.
        let mut t = tb("t");

        t.set_height(0.0);
        assert_eq!(t.height.to_bits(), 0_f32.to_bits(), "0.0 must stay +0.0");

        t.set_height(-0.0);
        assert_eq!(
            t.height.to_bits(),
            (-0.0_f32).to_bits(),
            "-0.0 must not be normalised"
        );

        t.set_height(-42.0);
        assert_eq!(
            t.height, -42.0,
            "a negative height must not be clamped by the setter"
        );
    }

    // ==================================================================
    // Titlebar::set_title
    // ==================================================================

    #[test]
    fn set_title_replaces_the_title_and_leaves_the_geometry_alone() {
        let mut t = Titlebar::with_height(AzString::from("first"), 44.0);
        for title in ADVERSARIAL_TITLES {
            t.set_title(AzString::from(title));
            assert_eq!(t.title.as_str(), title);
            assert_eq!(t.title.as_str().len(), title.len());
            assert_eq!(t.height, 44.0, "set_title moved the height");
            assert_eq!(
                t.padding_left,
                tb("").padding_left,
                "set_title moved the padding"
            );
        }
    }

    // ==================================================================
    // Titlebar::swap_with_default
    // ==================================================================

    #[test]
    fn swap_with_default_hands_back_the_old_value_and_leaves_a_default() {
        let mut t = Titlebar::with_height(AzString::from("payload"), 99.5);
        t.title_color = ColorU {
            r: 1,
            g: 2,
            b: 3,
            a: 4,
        };

        let taken = t.swap_with_default();

        assert_eq!(
            taken.title.as_str(),
            "payload",
            "the title did not travel out"
        );
        assert_eq!(taken.height, 99.5, "the height did not travel out");
        assert_eq!(
            taken.title_color,
            ColorU {
                r: 1,
                g: 2,
                b: 3,
                a: 4
            }
        );

        assert_eq!(
            t,
            Titlebar::default(),
            "what was left behind is not a default titlebar"
        );
        assert_eq!(t.title.as_str(), "");
    }

    #[test]
    fn swap_with_default_moves_a_nan_height_out_without_losing_its_bits() {
        // `Titlebar` derives PartialEq, so a NaN height makes the struct
        // self-unequal — the swap still has to move the exact bit pattern.
        let mut t = tb("x");
        t.set_height(f32::NAN);

        let taken = t.swap_with_default();

        assert!(taken.height.is_nan(), "the NaN height did not travel out");
        assert_eq!(
            t.height, DEFAULT_TITLEBAR_HEIGHT,
            "the leftover kept the NaN"
        );
        assert_eq!(t, Titlebar::default());
    }

    #[test]
    fn repeated_swap_with_default_never_accumulates_state() {
        let mut t = Titlebar::with_height(AzString::from("x"), 1.0);
        let _first = t.swap_with_default();

        for i in 0..8 {
            let taken = t.swap_with_default();
            assert_eq!(
                taken,
                Titlebar::default(),
                "swap #{i} handed back a non-default"
            );
            assert_eq!(
                t,
                Titlebar::default(),
                "swap #{i} left a non-default behind"
            );
        }

        // The drained titlebar still renders a well-formed DOM.
        let dom = t.dom();
        assert_eq!(dom.children.as_ref().len(), 1);
        assert_eq!(text_of(&title_node(&dom).children.as_ref()[0]), Some(""));
    }

    // ==================================================================
    // Titlebar::from_system_style
    // ==================================================================

    #[test]
    fn from_system_style_falls_back_to_the_compile_time_defaults_when_nothing_is_detected() {
        let ss = blank_system_style();
        let t = Titlebar::from_system_style(AzString::from("sys"), &ss);

        assert_eq!(t.title.as_str(), "sys");
        assert_eq!(
            t.height, DEFAULT_TITLEBAR_HEIGHT,
            "an undetected height must fall back"
        );
        // `TitlebarMetrics::default()` *does* carry a font size (13.0), so the
        // compile-time default is only reachable when it is explicitly None.
        assert_eq!(t.font_size, 13.0);
        assert_eq!(t.padding_left, DEFAULT_BUTTON_AREA_WIDTH / 2.0);
        assert_eq!(t.padding_right, DEFAULT_BUTTON_AREA_WIDTH / 2.0);
        assert_eq!(t.title_color, DEFAULT_TITLE_COLOR_LIGHT);
    }

    #[test]
    fn from_system_style_with_no_font_size_falls_back_to_the_platform_constant() {
        let mut ss = blank_system_style();
        ss.metrics.titlebar.title_font_size = OptionF32::None;
        let t = Titlebar::from_system_style(AzString::from("x"), &ss);
        assert_eq!(t.font_size, DEFAULT_TITLE_FONT_SIZE);
    }

    #[test]
    fn from_system_style_adds_the_safe_area_and_padding_to_each_side_separately() {
        let mut ss = blank_system_style();
        ss.metrics.titlebar.button_area_width = OptionPixelValue::Some(PixelValue::px(100.0));
        ss.metrics.titlebar.padding_horizontal = OptionPixelValue::Some(PixelValue::px(5.0));
        ss.metrics.titlebar.safe_area = SafeAreaInsets {
            top: OptionPixelValue::None,
            bottom: OptionPixelValue::None,
            left: OptionPixelValue::Some(PixelValue::px(10.0)),
            right: OptionPixelValue::Some(PixelValue::px(20.0)),
            // No keyboard inset at this site: a titlebar/desktop
            // surface never has an on-screen keyboard over it.
            keyboard: OptionPixelValue::None,
        };

        let t = Titlebar::from_system_style(AzString::from("x"), &ss);

        assert_eq!(t.padding_left, 50.0 + 10.0 + 5.0);
        assert_eq!(t.padding_right, 50.0 + 20.0 + 5.0);
        // A notch on one side is exactly the documented case where the padding is
        // deliberately *not* symmetric.
        assert_ne!(t.padding_left, t.padding_right);
    }

    #[test]
    fn from_system_style_reads_the_height_and_font_size_it_was_given() {
        let mut ss = blank_system_style();
        ss.metrics.titlebar.height = OptionPixelValue::Some(PixelValue::px(41.0));
        ss.metrics.titlebar.title_font_size = OptionF32::Some(17.5);

        let t = Titlebar::from_system_style(AzString::from("x"), &ss);

        assert_eq!(t.height, 41.0);
        assert_eq!(t.font_size, 17.5);
    }

    #[test]
    fn from_system_style_converts_absolute_units_but_collapses_relative_ones_to_zero() {
        // `to_pixels_internal(0.0, 0.0, 0.0)` is called with *zero* resolution
        // bases, so anything relative (em/rem/%/vw) silently resolves to 0px —
        // a titlebar height declared in `em` collapses the whole chrome.
        let cases: [(PixelValue, f32); 6] = [
            (PixelValue::px(30.0), 30.0),
            (PixelValue::pt(30.0), 30.0 * (96.0 / 72.0)),
            (PixelValue::em(2.0), 0.0),
            (PixelValue::rem(2.0), 0.0),
            (PixelValue::percent(50.0), 0.0),
            (PixelValue::const_from_metric(SizeMetric::Vh, 50), 0.0),
        ];

        for (pv, expected) in cases {
            let mut ss = blank_system_style();
            ss.metrics.titlebar.height = OptionPixelValue::Some(pv);
            let t = Titlebar::from_system_style(AzString::from("x"), &ss);
            assert!(
                (t.height - expected).abs() < 0.01,
                "{pv:?} resolved to {} px, expected {expected} px",
                t.height,
            );
        }
    }

    #[test]
    fn from_system_style_saturates_a_non_finite_metric_instead_of_propagating_it() {
        // `PixelValue::px(inf)` encodes as `f32_to_isize(inf * 1000) == isize::MAX`,
        // so what comes back out is huge but *finite*: an infinity reaching the
        // layout solver would poison every downstream size computation.
        for bogus in [
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MIN,
            f32::NAN,
        ] {
            let mut ss = blank_system_style();
            ss.metrics.titlebar.height = OptionPixelValue::Some(PixelValue::px(bogus));
            ss.metrics.titlebar.button_area_width = OptionPixelValue::Some(PixelValue::px(bogus));

            let t = Titlebar::from_system_style(AzString::from("x"), &ss);

            assert!(
                t.height.is_finite(),
                "{bogus} produced a non-finite height {}",
                t.height
            );
            assert!(
                t.padding_left.is_finite() && t.padding_right.is_finite(),
                "{bogus} produced non-finite padding",
            );
        }

        // NaN specifically collapses to zero rather than staying NaN.
        let mut ss = blank_system_style();
        ss.metrics.titlebar.height = OptionPixelValue::Some(PixelValue::px(f32::NAN));
        assert_eq!(
            Titlebar::from_system_style(AzString::from("x"), &ss).height,
            0.0
        );
    }

    #[test]
    fn from_system_style_prefers_the_detected_text_colour_over_both_theme_fallbacks() {
        let detected = ColorU {
            r: 9,
            g: 8,
            b: 7,
            a: 6,
        };
        for theme in [DarkLightMode::Light, DarkLightMode::Dark] {
            let mut ss = blank_system_style();
            ss.mode = theme;
            ss.colors.text = OptionColorU::Some(detected);
            assert_eq!(
                Titlebar::from_system_style(AzString::from("x"), &ss).title_color,
                detected,
                "{theme:?}: the detected system text colour must win",
            );
        }
    }

    /// The title colour a window in `mode` paints: the last declaration of
    /// the title style whose conditions hold there, as the cascade picks it.
    fn title_colour_in(
        t: &Titlebar,
        mode: azul_css::system::DarkLightMode,
    ) -> Option<ColorU> {
        let ctx = azul_css::dynamic_selector::DynamicSelectorContext {
            mode,
            ..azul_css::dynamic_selector::DynamicSelectorContext::default()
        };
        t.build_title_style(true)
            .as_ref()
            .iter()
            .filter(|p| p.matches(&ctx))
            .filter_map(|p| match &p.property {
                CssProperty::TextColor(c) => c.get_property().map(|c| c.inner),
                _ => None,
            })
            .next_back()
    }

    /// With no text colour detected, the title falls back to the default of
    /// the mode the WINDOW shows - the cascade's mode, after the app's /
    /// `AZ_THEME` pin - not of the desktop's: the fallback was picked by the
    /// desktop's theme and baked in, so a light-pinned window on a dark
    /// desktop drew a near-white title on its light titlebar (and a dark pin
    /// on a light desktop a dark grey one on its dark titlebar).
    #[test]
    fn the_fallback_title_colour_follows_the_windows_mode_not_the_desktops() {
        use azul_css::dynamic_selector::ThemeCondition;

        for desktop in [DarkLightMode::Light, DarkLightMode::Dark] {
            let mut ss = blank_system_style();
            ss.mode = desktop;
            ss.colors.text = OptionColorU::None;
            for bar in [
                Titlebar::from_system_style(AzString::from("x"), &ss),
                Titlebar::from_system_style_csd(AzString::from("x"), &ss),
            ] {
                assert_eq!(
                    title_colour_in(&bar, azul_css::system::DarkLightMode::Light),
                    Some(DEFAULT_TITLE_COLOR_LIGHT),
                    "{desktop:?} desktop, light window",
                );
                assert_eq!(
                    title_colour_in(&bar, azul_css::system::DarkLightMode::Dark),
                    Some(DEFAULT_TITLE_COLOR_DARK),
                    "{desktop:?} desktop, dark window",
                );
            }
        }

        // The two fallbacks must actually differ, or dark mode renders unreadably.
        assert_ne!(DEFAULT_TITLE_COLOR_LIGHT, DEFAULT_TITLE_COLOR_DARK);
    }

    #[test]
    fn from_system_style_carries_pathological_titles_through_untouched() {
        let ss = blank_system_style();
        for title in ADVERSARIAL_TITLES {
            let t = Titlebar::from_system_style(AzString::from(title), &ss);
            assert_eq!(t.title.as_str(), title);
            let csd = Titlebar::from_system_style_csd(AzString::from(title), &ss);
            assert_eq!(csd.title.as_str(), title);
        }
    }

    // ==================================================================
    // Titlebar::from_system_style_csd
    // ==================================================================

    #[test]
    fn from_system_style_csd_zeroes_the_padding_and_keeps_everything_else() {
        let mut ss = blank_system_style();
        ss.metrics.titlebar.height = OptionPixelValue::Some(PixelValue::px(41.0));
        ss.metrics.titlebar.title_font_size = OptionF32::Some(17.5);
        ss.mode = DarkLightMode::Dark;

        let title_only = Titlebar::from_system_style(AzString::from("x"), &ss);
        let csd = Titlebar::from_system_style_csd(AzString::from("x"), &ss);

        assert_eq!(csd.height, title_only.height);
        assert_eq!(csd.font_size, title_only.font_size);
        assert_eq!(csd.title_color, title_only.title_color);
        // Not the dark default on a dark desktop: the light one, whose dark
        // twin lets the WINDOW's mode pick (see
        // `the_fallback_title_colour_follows_the_windows_mode_not_the_desktops`).
        assert_eq!(csd.title_color, DEFAULT_TITLE_COLOR_LIGHT);

        // The buttons are DOM children in CSD mode, so no space is reserved.
        assert_eq!(csd.padding_left.to_bits(), 0_f32.to_bits());
        assert_eq!(csd.padding_right.to_bits(), 0_f32.to_bits());
    }

    #[test]
    fn from_system_style_csd_ignores_the_button_area_and_safe_area_entirely() {
        let mut ss = blank_system_style();
        ss.metrics.titlebar.button_area_width = OptionPixelValue::Some(PixelValue::px(500.0));
        ss.metrics.titlebar.padding_horizontal = OptionPixelValue::Some(PixelValue::px(77.0));
        ss.metrics.titlebar.safe_area = SafeAreaInsets {
            top: OptionPixelValue::Some(PixelValue::px(1.0)),
            bottom: OptionPixelValue::Some(PixelValue::px(2.0)),
            left: OptionPixelValue::Some(PixelValue::px(3.0)),
            right: OptionPixelValue::Some(PixelValue::px(4.0)),
            // No keyboard inset at this site: a titlebar/desktop
            // surface never has an on-screen keyboard over it.
            keyboard: OptionPixelValue::None,
        };

        let csd = Titlebar::from_system_style_csd(AzString::from("x"), &ss);
        assert_eq!(csd.padding_left, 0.0);
        assert_eq!(csd.padding_right, 0.0);
    }

    // ==================================================================
    // Titlebar::build_container_style
    // ==================================================================

    #[test]
    fn build_container_style_emits_the_documented_declarations_in_both_modes() {
        let t = tb("x");
        for show_buttons in [false, true] {
            let style = t.build_container_style(show_buttons);
            assert_eq!(
                properties(&style),
                expected_container(&t, show_buttons),
                "container declarations drifted (show_buttons = {show_buttons})",
            );
            // Unconditional, except the dark twin of the default separator
            // (macOS), which is gated on the dark theme alone.
            assert!(
                style.as_ref().iter().all(|p| p.apply_if.as_ref().is_empty()
                    || (p.is_dark_twin() && p.pseudo_state_conditions().is_empty())),
                "a container declaration became conditional"
            );
        }
    }

    /// The bar centres its title on the midline in BOTH modes: a column around
    /// the lone title (whose block keeps the bar's width, so `text-align`
    /// still lands on the window's middle), a row beside the controls.
    #[test]
    fn build_container_style_centres_the_title_on_the_midline_in_both_modes() {
        let t = tb("x");

        let column = properties(&t.build_container_style(false));
        let row = properties(&t.build_container_style(true));

        for props in [&column, &row] {
            assert!(props.contains(&CssProperty::const_display(LayoutDisplay::Flex)));
        }
        assert!(column.contains(&CssProperty::const_flex_direction(
            LayoutFlexDirection::Column
        )));
        assert!(column.contains(&CssProperty::const_justify_content(
            LayoutJustifyContent::Center
        )));
        assert!(row.contains(&CssProperty::const_flex_direction(
            LayoutFlexDirection::Row
        )));
        assert!(row.contains(&CssProperty::const_align_items(
            LayoutAlignItems::Center
        )));
        // Everything else is identical.
        let (column, row) = (t.build_container_style(false), t.build_container_style(true));
        assert_eq!(height_px(&column), height_px(&row));
        assert_eq!(padding_left_px(&column), padding_left_px(&row));
        assert_eq!(padding_right_px(&column), padding_right_px(&row));
    }

    /// A CSD titlebar paints the DESKTOP's titlebar colour, not the window
    /// background — that is the whole point of carrying it in `SystemStyle`.
    /// Emitted only when the platform stated one, so an app that styles its
    /// own titlebar is unaffected and the historical `.with_css()` path still
    /// wins (a later declaration overrides an earlier one).
    ///
    /// NEGATIVE CONTROL: drop the `background_color` arm from
    /// `build_container_style` and the first assertion fails.
    #[test]
    fn build_container_style_paints_the_platform_titlebar_background() {
        use azul_css::props::basic::color::{ColorU, OptionColorU};

        let mut t = tb("x");
        t.background_color = OptionColorU::Some(ColorU::new_rgb(0x31, 0x36, 0x3b));
        let styled = t.build_container_style(true);
        assert!(
            styled.as_ref().iter().any(|p| matches!(
                p.property,
                azul_css::props::property::CssProperty::BackgroundContent(_)
            )),
            "a stated titlebar colour must reach the container's declarations"
        );

        let mut plain = tb("x");
        plain.background_color = OptionColorU::None;
        assert!(
            !plain
                .build_container_style(true)
                .as_ref()
                .iter()
                .any(|p| matches!(
                    p.property,
                    azul_css::props::property::CssProperty::BackgroundContent(_)
                )),
            "an unstated colour must declare NOTHING, so the caller keeps control"
        );
    }

    /// An unfocused window dims its titlebar on every desktop. `:backdrop` is
    /// the pseudo-class for exactly that state, so the dimmed colours ride the
    /// normal conditional-declaration path — no focus plumbing of their own.
    ///
    /// NEGATIVE CONTROL: drop the `background_inactive` arm and the first
    /// assertion fails; a decoration then stays "active"-coloured forever.
    #[test]
    fn build_container_style_dims_the_titlebar_when_the_window_is_unfocused() {
        use azul_css::{
            dynamic_selector::{DynamicSelector, PseudoStateType},
            props::basic::color::{ColorU, OptionColorU},
        };

        let mut t = tb("x");
        t.background_inactive = OptionColorU::Some(ColorU::new_rgb(0x2a, 0x2e, 0x32));
        let styled = t.build_container_style(true);
        assert!(
            styled.as_ref().iter().any(|p| {
                p.apply_if
                    .as_ref()
                    .iter()
                    .any(|c| matches!(c, DynamicSelector::PseudoState(PseudoStateType::Backdrop)))
            }),
            "the unfocused colour must be declared under :backdrop"
        );

        let mut plain = tb("x");
        plain.background_inactive = OptionColorU::None;
        assert!(
            !plain.build_container_style(true).as_ref().iter().any(|p| {
                p.apply_if
                    .as_ref()
                    .iter()
                    .any(|c| matches!(c, DynamicSelector::PseudoState(PseudoStateType::Backdrop)))
            }),
            "an unstated colour must declare NOTHING"
        );
    }

    /// CLOSE hovers in its OWN colour — red on Breeze and Windows alike —
    /// while the other controls take the neutral hover. One shared rule could
    /// not express that, which is why the hover style is per button.
    #[test]
    fn the_close_button_hovers_in_its_own_colour() {
        use azul_css::props::basic::color::{ColorU, OptionColorU};

        let neutral = ColorU::new_rgb(0x3d, 0xae, 0xe9);
        let red = ColorU::new_rgb(0xda, 0x44, 0x53);
        let dom = build_button_container(
            &TitlebarButtons::default(),
            OptionColorU::Some(neutral),
            OptionColorU::Some(red),
            None,
        );
        let kids = dom.children.as_ref();
        assert_eq!(kids.len(), 3, "minimize + maximize + close");

        // Inline declarations live in `NodeData::style`; compare what each
        // button actually carries.
        let style_of = |node: &Dom| alloc::format!("{:?}", node.root.style);
        let (min_style, close_style) = (style_of(&kids[0]), style_of(&kids[2]));
        let hex = |c: ColorU| alloc::format!("r: {}, g: {}, b: {}", c.r, c.g, c.b);

        assert!(
            min_style.contains(&hex(neutral)),
            "minimize takes the neutral hover: {min_style}"
        );
        assert!(
            close_style.contains(&hex(red)),
            "close takes its OWN hover colour: {close_style}"
        );
        assert!(
            !close_style.contains(&hex(neutral)),
            "close must not also take the neutral hover"
        );

        // Nothing stated: nothing declared, so an app's own `.csd-button`
        // styling keeps full control.
        let bare = build_button_container(
            &TitlebarButtons::default(),
            OptionColorU::None,
            OptionColorU::None,
            None,
        );
        assert!(
            !style_of(&bare.children.as_ref()[2]).contains(&hex(red)),
            "an unstated hover must declare nothing"
        );
    }

    #[test]
    fn build_container_style_always_declares_the_grab_cursor_and_disables_selection() {
        // Without these a drag selects the title text instead of moving the window.
        for show_buttons in [false, true] {
            let style = tb("x").build_container_style(show_buttons);
            let props = properties(&style);
            assert!(props.contains(&CssProperty::const_cursor(StyleCursor::Grab)));
            assert!(props.contains(&CssProperty::user_select(StyleUserSelect::None)));
        }
    }

    #[test]
    fn build_container_style_keeps_the_bar_from_shrinking_under_overflowing_content() {
        // A titlebar is the platform's height whatever the content below it
        // does. In a column body whose content overflows (AzCalendar's week
        // grid), a flex item's default `flex-shrink: 1` squeezed the 28px bar
        // to 15px, under the traffic lights.
        for show_buttons in [false, true] {
            let style = tb("x").build_container_style(show_buttons);
            assert!(
                properties(&style).contains(&CssProperty::const_flex_shrink(LayoutFlexShrink {
                    inner: FloatValue::const_new(0),
                })),
                "show_buttons {show_buttons}: the bar must declare flex-shrink: 0"
            );
        }
    }

    #[test]
    fn build_container_style_truncates_the_height_toward_zero() {
        // `height as isize` truncates; a 30.9px titlebar is encoded as 30px.
        for (h, expected) in [
            (30.0_f32, 30.0_f32),
            (30.9, 30.0),
            (-30.9, -30.0),
            (0.0, 0.0),
            (-0.0, 0.0),
            (0.5, 0.0),
            (-0.5, 0.0),
            (0.999, 0.0),
        ] {
            let mut t = tb("x");
            t.set_height(h);
            assert_eq!(
                height_px(&t.build_container_style(false)),
                Some(expected),
                "height {h} encoded wrongly",
            );
        }
    }

    #[test]
    fn build_container_style_encodes_a_nan_height_as_zero_pixels() {
        // `NaN as isize` saturates to 0, so the encoding is defined rather than
        // propagating NaN into the layout solver.
        let mut t = tb("x");
        t.set_height(f32::NAN);
        assert_eq!(height_px(&t.build_container_style(false)), Some(0.0));
        assert_eq!(height_px(&t.build_container_style(true)), Some(0.0));
    }

    #[test]
    fn build_container_style_omits_padding_that_is_not_strictly_positive() {
        for pad in [0.0_f32, -0.0, -1.0, -1e30, f32::NAN, f32::NEG_INFINITY] {
            let mut t = tb("x");
            t.padding_left = pad;
            t.padding_right = pad;
            let style = t.build_container_style(false);
            assert_eq!(
                padding_left_px(&style),
                None,
                "padding-left {pad} must not be declared at all",
            );
            assert_eq!(
                padding_right_px(&style),
                None,
                "padding-right {pad} was declared"
            );
        }
    }

    #[test]
    fn build_container_style_emits_sub_pixel_padding_as_a_zero_px_declaration() {
        // The `> 0.0` gate lets 0.4px through, and `as isize` then truncates it to
        // 0px: the declaration exists but reserves nothing.
        let mut t = tb("x");
        t.padding_left = 0.4;
        t.padding_right = 0.6;
        let style = t.build_container_style(false);
        assert_eq!(padding_left_px(&style), Some(0.0));
        assert_eq!(padding_right_px(&style), Some(0.0));
    }

    #[test]
    fn build_container_style_keeps_the_two_paddings_independent() {
        let mut t = tb("x");
        t.padding_left = 12.0;
        t.padding_right = 0.0;
        let style = t.build_container_style(true);
        assert_eq!(padding_left_px(&style), Some(12.0));
        assert_eq!(padding_right_px(&style), None);
    }

    // ==================================================================
    // Titlebar::build_title_style
    // ==================================================================

    #[test]
    fn build_title_style_emits_the_documented_declarations_in_both_modes() {
        let t = tb("x");
        for show_buttons in [false, true] {
            let style = t.build_title_style(show_buttons);
            assert_eq!(
                properties(&style),
                expected_title(&t, show_buttons),
                "title declarations drifted (show_buttons = {show_buttons})",
            );
            // Unconditional, except the dark twin of the default title
            // colour, which is gated on the dark theme alone.
            assert!(
                style.as_ref().iter().all(|p| p.apply_if.as_ref().is_empty()
                    || (p.is_dark_twin() && p.pseudo_state_conditions().is_empty())),
                "a title declaration became conditional"
            );
        }
    }

    #[test]
    fn build_title_style_only_grows_the_title_in_csd_mode() {
        // The title does NOT grow: `[spacer][title][buttons]` with both ends
        // growing from a zero basis centres it on the BAR, at any window width
        // and with the controls on either side. Growing the title instead
        // centred it in what the buttons left over. `min-width: 0` is still
        // what lets a long title shrink below its text width and ellipsise.
        let t = tb("x");
        let flex = properties(&t.build_title_style(true));
        assert!(
            !flex.iter().any(|p| matches!(p, CssProperty::FlexGrow(_))),
            "the title grows again, so it is centred on the leftover space",
        );
        assert!(flex.contains(&CssProperty::const_min_width(LayoutMinWidth::const_px(0))));

        let block = properties(&t.build_title_style(false));
        assert!(
            !block
                .iter()
                .any(|p| matches!(p, CssProperty::FlexGrow(_) | CssProperty::MinWidth(_))),
            "title-only mode leaked flex-grow / min-width",
        );
    }

    #[test]
    fn build_title_style_always_centres_clips_and_never_wraps() {
        for show_buttons in [false, true] {
            let props = properties(&tb("x").build_title_style(show_buttons));
            assert!(props.contains(&CssProperty::const_text_align(StyleTextAlign::Center)));
            assert!(
                props.contains(&CssProperty::WhiteSpace(StyleWhiteSpaceValue::Exact(
                    StyleWhiteSpace::Nowrap
                )))
            );
            assert!(props.contains(&CssProperty::const_overflow_x(LayoutOverflow::Hidden)));
        }
    }

    #[test]
    fn build_title_style_forwards_the_resolved_title_colour_verbatim() {
        for c in [
            ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
            ColorU {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
            ColorU {
                r: 1,
                g: 2,
                b: 3,
                a: 4,
            },
            DEFAULT_TITLE_COLOR_DARK,
        ] {
            let mut t = tb("x");
            t.title_color = c;
            assert_eq!(text_color(&t.build_title_style(false)), Some(c));
            assert_eq!(text_color(&t.build_title_style(true)), Some(c));
        }
    }

    /// The title declares NO vertical padding, at any height or font size and
    /// in either mode: the bar centres its line box. A padding sized from the
    /// font size pushed the line box below the midline (a line is taller
    /// than its font size), and doubled up with the CSD row's own centring.
    #[test]
    fn build_title_style_leaves_the_vertical_centring_to_the_bar() {
        for (h, fs) in [
            (28.0_f32, 13.0_f32),
            (30.0, 13.0),
            (32.0, 12.0),
            (40.0, 20.0),
            (14.0, 13.0),
            (13.0, 13.0),
            (0.0, 13.0),
            (-100.0, 13.0),
            (f32::NEG_INFINITY, 13.0),
            (f32::NAN, 13.0),
            (13.0, f32::NAN),
        ] {
            for show_buttons in [false, true] {
                let mut t = tb("x");
                t.set_height(h);
                t.font_size = fs;
                assert_eq!(
                    padding_top_px(&t.build_title_style(show_buttons)),
                    None,
                    "h={h} fs={fs} (show_buttons = {show_buttons}) declared a vertical padding",
                );
            }
        }
    }

    #[test]
    fn build_title_style_encodes_a_nan_font_size_as_zero_pixels() {
        let mut t = tb("x");
        t.font_size = f32::NAN;
        assert_eq!(font_size_px(&t.build_title_style(false)), Some(0.0));
    }

    #[test]
    fn build_title_style_truncates_the_font_size_toward_zero() {
        for (fs, expected) in [
            (13.0_f32, 13.0_f32),
            (13.9, 13.0),
            (0.5, 0.0),
            (-13.9, -13.0),
        ] {
            let mut t = tb("x");
            t.font_size = fs;
            assert_eq!(font_size_px(&t.build_title_style(false)), Some(expected));
        }
    }

    // ==================================================================
    // The fixed-point encoding boundary
    // ==================================================================

    #[cfg(panic = "unwind")]
    #[test]
    fn heights_outside_the_encodable_range_are_not_saturated() {
        use std::{
            hint::black_box,
            panic::{catch_unwind, AssertUnwindSafe},
        };

        // LATENT BUG, pinned: `PixelValue::const_px` multiplies by 1000 with a
        // plain `*`, so any height/font-size whose `as isize` truncation exceeds
        // `isize::MAX / 1000` either panics (overflow checks on: a debug build
        // dies) or wraps to a garbage length (checks off) — it never saturates.
        // Asserted against a probe of the *current* profile so the test is
        // profile-independent; adding saturation flips it loudly.
        let profile_traps_overflow = catch_unwind(AssertUnwindSafe(|| {
            let big = black_box(isize::MAX);
            let _ = black_box(big * black_box(1000_isize));
        }))
        .is_err();

        for bogus in UNENCODABLE_FLOATS {
            let mut t = tb("x");
            t.set_height(bogus);
            let panicked =
                catch_unwind(AssertUnwindSafe(|| drop(t.build_container_style(false)))).is_err();
            assert_eq!(
                panicked, profile_traps_overflow,
                "height {bogus}: the fixed-point encoding no longer behaves like a raw multiply",
            );

            let mut f = tb("x");
            f.font_size = bogus;
            let panicked =
                catch_unwind(AssertUnwindSafe(|| drop(f.build_title_style(false)))).is_err();
            assert_eq!(
                panicked, profile_traps_overflow,
                "font size {bogus}: the fixed-point encoding no longer behaves like a raw multiply",
            );
        }
    }

    /// The title no longer turns the bar's HEIGHT into a length (it used to,
    /// through `padding-top`), so no height - however unencodable - can
    /// break the title's style. The container's `height` still encodes it:
    /// see `heights_outside_the_encodable_range_are_not_saturated`.
    #[test]
    fn the_title_style_does_not_depend_on_the_bar_height() {
        let reference = properties(&tb("x").build_title_style(false));
        for h in [f32::INFINITY, f32::MAX, f32::NEG_INFINITY, f32::MIN, 0.0, 28.0] {
            let mut t = tb("x");
            t.set_height(h);
            assert_eq!(
                properties(&t.build_title_style(false)),
                reference,
                "height {h} changed the title's declarations"
            );
        }
    }

    // ==================================================================
    // Titlebar::dom (title-only)
    // ==================================================================

    #[test]
    fn dom_builds_the_documented_title_only_tree() {
        let dom = tb("caption").dom();

        assert_eq!(
            classes(&dom),
            vec!["csd-titlebar", "__azul-native-titlebar"]
        );
        assert!(ids(&dom).is_empty(), "the container must not claim an id");
        assert_eq!(
            dom.children.as_ref().len(),
            1,
            "title-only mode has exactly one child"
        );

        let title = title_node(&dom);
        assert_eq!(classes(title), vec!["csd-title"]);
        assert_eq!(title.children.as_ref().len(), 1);
        assert_eq!(text_of(&title.children.as_ref()[0]), Some("caption"));
        assert!(
            buttons_node(&dom).is_none(),
            "title-only mode must render no buttons"
        );
    }

    #[test]
    fn dom_puts_the_container_and_title_styles_on_the_right_nodes() {
        let t = tb("caption");
        // Pinned to flat: the expected lists are the flat look's, which an
        // unpinned bar carries inside its `@theme(flat)` block.
        let dom = t
            .clone()
            .with_theme(crate::widgets::themes::UiTheme::Flat)
            .dom();

        assert_eq!(inline_props(&dom), expected_container(&t, false));
        assert_eq!(inline_props(title_node(&dom)), expected_title(&t, false));
        // The text node itself carries no styling of its own.
        assert!(inline_props(&title_node(&dom).children.as_ref()[0]).is_empty());
    }

    #[test]
    fn dom_registers_exactly_the_three_drag_callbacks_on_the_title_node() {
        let dom = tb("x").dom();

        assert!(
            callbacks_of(&dom).is_empty(),
            "the container must carry no callbacks — the title node owns the drag",
        );
        assert_eq!(
            callbacks_of(title_node(&dom)),
            vec![
                (
                    EventFilter::Hover(HoverEventFilter::DragStart),
                    callbacks::titlebar_drag_start as usize,
                ),
                (
                    EventFilter::Hover(HoverEventFilter::Drag),
                    callbacks::titlebar_drag as usize
                ),
                (
                    EventFilter::Hover(HoverEventFilter::DoubleClick),
                    callbacks::titlebar_double_click as usize,
                ),
            ],
        );
    }

    #[test]
    fn dom_carries_pathological_titles_into_the_text_node_as_the_input_rule_reads_them() {
        for title in ADVERSARIAL_TITLES {
            let dom = tb(title).dom();
            let text = &title_node(&dom).children.as_ref()[0];
            // A text node holds its text as the input rule reads it (a NUL is U+FFFD);
            // nothing else of the title may change.
            assert_eq!(
                text_of(text),
                Some(&*azul_css::input_chars::normalize_input_text(title)),
                "the title was mangled on the way in"
            );
            // Even an empty title still gets a text node, so the drag target exists.
            assert_eq!(title_node(&dom).children.as_ref().len(), 1);
        }
    }

    #[test]
    fn dom_keeps_the_cached_child_count_in_sync() {
        // A too-small `estimated_total_children` makes `convert_dom_into_compact_dom`
        // under-allocate and panic on an out-of-bounds write.
        let dom = tb("x").dom();
        assert_eq!(dom.estimated_total_children, count_descendants(&dom));
        assert_eq!(
            dom.estimated_total_children, 3,
            "title div + label <p> + text node"
        );
    }

    #[test]
    fn the_dom_conversion_is_exactly_dom() {
        for title in ADVERSARIAL_TITLES {
            let via_from: Dom = tb(title).into();
            assert_eq!(
                fingerprint(&via_from),
                fingerprint(&tb(title).dom()),
                "From<Titlebar> for Dom drifted away from Titlebar::dom",
            );
        }
    }

    // ==================================================================
    // Titlebar::dom_with_buttons / build_button_container
    // ==================================================================

    #[test]
    fn dom_with_buttons_orders_the_children_by_button_side() {
        let buttons = TitlebarButtons::default();

        // Three blocks: the controls on their side, the title in the middle,
        // and the block that balances the controls on the other side.
        let left = tb("x").dom_with_buttons(&buttons, TitlebarButtonSide::Left);
        let left_kids = left.children.as_ref();
        assert_eq!(left_kids.len(), 3);
        assert!(
            has_class(&left_kids[0], "csd-buttons"),
            "macOS puts the buttons first"
        );
        assert!(has_class(&left_kids[1], "csd-title"));
        assert!(has_class(&left_kids[2], "csd-title-spacer"));

        let right = tb("x").dom_with_buttons(&buttons, TitlebarButtonSide::Right);
        let right_kids = right.children.as_ref();
        assert_eq!(right_kids.len(), 3);
        assert!(
            has_class(&right_kids[0], "csd-title-spacer"),
            "Windows/Linux balance the controls on the leading side"
        );
        assert!(has_class(&right_kids[1], "csd-title"));
        assert!(has_class(&right_kids[2], "csd-buttons"));
    }

    #[test]
    fn dom_with_buttons_emits_one_node_per_enabled_button_in_minimize_maximize_close_order() {
        for buttons in all_button_combinations() {
            for side in BOTH_SIDES {
                let dom = tb("x").dom_with_buttons(&buttons, side);
                let container = buttons_node(&dom).expect("the CSD button container is mandatory");

                let mut expected: Vec<&str> = Vec::new();
                if buttons.has_minimize {
                    expected.push("csd-button-minimize");
                }
                if buttons.has_maximize {
                    expected.push("csd-button-maximize");
                }
                if buttons.has_close {
                    expected.push("csd-button-close");
                }

                let actual: Vec<String> =
                    container.children.as_ref().iter().flat_map(ids).collect();
                assert_eq!(
                    actual, expected,
                    "{buttons:?} on {side:?} produced the wrong buttons"
                );
            }
        }
    }

    #[test]
    fn has_fullscreen_is_never_rendered() {
        // The flag exists in `TitlebarButtons` but the widget has no fullscreen
        // button; toggling it must not change a single node.
        for &(close, min, max) in &[
            (true, true, true),
            (false, false, false),
            (true, false, true),
        ] {
            let off = TitlebarButtons {
                has_close: close,
                has_minimize: min,
                has_maximize: max,
                has_fullscreen: false,
            };
            let on = TitlebarButtons {
                has_fullscreen: true,
                ..off
            };
            assert_eq!(
                fingerprint(&build_button_container(
                    &off,
                    OptionColorU::None,
                    OptionColorU::None,
                    None
                )),
                fingerprint(&build_button_container(
                    &on,
                    OptionColorU::None,
                    OptionColorU::None,
                    None
                )),
                "has_fullscreen changed the rendered buttons",
            );
        }
    }

    #[test]
    fn all_buttons_disabled_still_emits_an_empty_button_container() {
        let none = TitlebarButtons {
            has_close: false,
            has_minimize: false,
            has_maximize: false,
            has_fullscreen: false,
        };
        let container = build_button_container(&none, OptionColorU::None, OptionColorU::None, None);

        assert_eq!(classes(&container), vec!["csd-buttons"]);
        assert!(container.children.as_ref().is_empty());
        assert_eq!(container.estimated_total_children, 0);

        // ... and the full DOM still has all three blocks in the documented
        // order. An empty control block still balances the spacer, so a
        // titlebar with no controls at all keeps its title on the midpoint.
        let dom = tb("x").dom_with_buttons(&none, TitlebarButtonSide::Right);
        assert_eq!(dom.children.as_ref().len(), 3);
        assert!(buttons_node(&dom).is_some());
    }

    #[test]
    fn every_button_carries_one_mousedown_callback_and_the_matching_icon() {
        // The icon SPEC is a fallback chain (`system:<freedesktop>,<material>`):
        // the desktop's own control icon where the session registered one, the
        // engine's glyph everywhere else. Asserted as a chain rather than as a
        // literal so the platform half can grow, while still pinning that each
        // button carries ITS icon and ends in the portable fallback.
        let expected: [(&str, &str, &str, usize); 3] = [
            (
                "csd-button-minimize",
                "system:window-minimize",
                "minimize",
                callbacks::csd_minimize as usize,
            ),
            (
                "csd-button-maximize",
                "system:window-maximize",
                "maximize",
                callbacks::csd_maximize as usize,
            ),
            (
                // The close button asks for the TITLEBAR glyph first: a
                // theme's `window-close` is the red circled X of the "close
                // document" ACTION, and a titlebar built from it reads as
                // permanently alarmed. The action icon stays in the chain
                // behind it, as the fallback for a session that provides no
                // titlebar glyph.
                "csd-button-close",
                "system:titlebar-close,system:window-close",
                "close",
                callbacks::csd_close as usize,
            ),
        ];

        let container = build_button_container(
            &TitlebarButtons::default(),
            OptionColorU::None,
            OptionColorU::None,
            None,
        );
        let kids = container.children.as_ref();
        assert_eq!(kids.len(), 3);

        for (node, (id, native, fallback, cb)) in kids.iter().zip(expected) {
            assert_eq!(ids(node), vec![id]);
            assert_eq!(
                callbacks_of(node),
                vec![(EventFilter::Hover(HoverEventFilter::MouseDown), cb)],
                "{id} must carry exactly one MouseDown callback",
            );
            assert_eq!(node.children.as_ref().len(), 1);
            let child = &node.children.as_ref()[0];
            if id == "csd-button-maximize" {
                // This control's glyph depends on the live window frame, so it
                // is a VIEW rather than a fixed icon node. The spec pair it
                // chooses between is asserted by
                // `the_maximize_control_draws_restore_only_when_maximized`.
                assert!(
                    matches!(child.root.get_node_type(), NodeType::VirtualView),
                    "the maximize control's glyph has to be a view it can re-render",
                );
                continue;
            }
            let spec = icon_of(child).unwrap_or_else(|| panic!("{id} rendered no icon at all"));
            assert_eq!(
                spec,
                alloc::format!("{native},{fallback}"),
                "{id} rendered the wrong icon",
            );
        }
    }

    #[test]
    fn under_flora_the_three_controls_are_the_builtin_glyphs_and_fill_the_platforms_control_area() {
        use azul_core::window::WindowFrame;
        use azul_css::props::{
            layout::{LayoutHeight, LayoutWidth},
            property::CssProperty,
        };
        use crate::widgets::themes::UiTheme;

        let dom = tb("x")
            .with_theme(UiTheme::Flora)
            .dom_with_buttons(&TitlebarButtons::default(), TitlebarButtonSide::Right);
        let kids = buttons_node(&dom).expect("the controls").children.as_ref();
        assert_eq!(kids.len(), 3);
        let px = |node: &Dom, pick: fn(&CssProperty) -> Option<f32>| {
            node.root.style.iter_inline_properties().filter_map(|(p, _)| pick(p)).last()
        };
        for (node, id, glyph) in [
            (&kids[0], "csd-button-minimize", super::BUILTIN_MINIMIZE),
            (&kids[2], "csd-button-close", "close"),
        ] {
            assert_eq!(ids(node), vec![id]);
            assert_eq!(icon_of(&node.children.as_ref()[0]), Some(glyph), "{id}: the built-in glyph alone");
        }
        for node in kids {
            let width = px(node, |p| match p {
                CssProperty::Width(v) => match v.get_property() {
                    Some(LayoutWidth::Px(w)) => Some(w.number.get()),
                    _ => None,
                },
                _ => None,
            });
            let height = px(node, |p| match p {
                CssProperty::Height(v) => match v.get_property() {
                    Some(LayoutHeight::Px(h)) => Some(h.number.get()),
                    _ => None,
                },
                _ => None,
            });
            // a CSS length keeps three decimals: 33.333 for a third of 100
            assert!(width.is_some_and(|w| (w - super::CONTROL_CELL_PX).abs() < 0.001), "every control is a third of the control area: {width:?}");
            assert_eq!(height, Some(32.0), "every control is as tall as the bar");
        }
        assert_eq!(
            super::glyph_drawn_by_view(&kids[1].children.as_ref()[0], WindowFrame::Normal).as_deref(),
            Some(super::BUILTIN_MAXIMIZE)
        );
        assert_eq!(
            super::glyph_drawn_by_view(&kids[1].children.as_ref()[0], WindowFrame::Maximized).as_deref(),
            Some(super::BUILTIN_RESTORE)
        );
    }

    /// Runs the titlebar's maximize view under `frame` and returns the spec.
    fn maximize_glyph_under(frame: azul_core::window::WindowFrame) -> String {
        let container = build_button_container(
            &TitlebarButtons::default(),
            OptionColorU::None,
            OptionColorU::None,
            None,
        );
        let button = container
            .children
            .as_ref()
            .iter()
            .find(|n| ids(n) == vec!["csd-button-maximize".to_string()])
            .expect("the maximize button");
        super::glyph_drawn_by_view(&button.children.as_ref()[0], frame)
            .expect("the maximize control's glyph is a view that draws an icon")
    }

    #[test]
    fn the_maximize_control_draws_restore_only_when_maximized() {
        use azul_core::window::WindowFrame;

        // The bug this closes: the button kept offering "maximize" while the
        // window already was maximized, because the glyph was baked into the
        // tree at build time and the frame changes without a rebuild.
        assert_eq!(
            maximize_glyph_under(WindowFrame::Normal),
            "system:window-maximize,maximize"
        );
        assert_eq!(
            maximize_glyph_under(WindowFrame::Maximized),
            "system:window-restore,restore"
        );
        // Minimized is not maximized, and fullscreen deliberately is not
        // either: the button toggles Maximized <-> Normal, so from fullscreen
        // the next click maximizes and the glyph should say so.
        assert_eq!(
            maximize_glyph_under(WindowFrame::Minimized),
            "system:window-maximize,maximize"
        );
        assert_eq!(
            maximize_glyph_under(WindowFrame::Fullscreen),
            "system:window-maximize,maximize"
        );
    }

    #[test]
    fn every_button_carries_the_shared_and_the_specific_class() {
        let container = build_button_container(
            &TitlebarButtons::default(),
            OptionColorU::None,
            OptionColorU::None,
            None,
        );
        for (node, specific) in
            container
                .children
                .as_ref()
                .iter()
                .zip(["csd-minimize", "csd-maximize", "csd-close"])
        {
            assert_eq!(
                classes(node),
                vec!["csd-button".to_string(), specific.to_string()],
                "the stylesheet hooks documented on Titlebar are missing",
            );
        }
    }

    #[test]
    fn dom_with_buttons_keeps_the_cached_child_count_in_sync_for_every_combination() {
        for buttons in all_button_combinations() {
            for side in BOTH_SIDES {
                let dom = tb("x").dom_with_buttons(&buttons, side);
                assert_eq!(
                    dom.estimated_total_children,
                    count_descendants(&dom),
                    "{buttons:?} on {side:?} desynced the cached child count",
                );

                let enabled = usize::from(buttons.has_close)
                    + usize::from(buttons.has_minimize)
                    + usize::from(buttons.has_maximize);
                // spacer + title + label <p> + text + button container
                // + 3 nodes per enabled button (button, icon, its glyph slot),
                // except MAXIMIZE, whose glyph is a single VirtualView node:
                // its child DOM is a document of its own and contributes
                // nothing to this tree.
                assert_eq!(
                    dom.estimated_total_children,
                    5 + 3 * enabled - usize::from(buttons.has_maximize)
                );
            }
        }
    }

    #[test]
    fn dom_with_buttons_uses_the_csd_container_and_title_styles() {
        let t = tb("x");
        // Pinned to flat: the expected lists are the flat look's.
        let dom = t
            .clone()
            .with_theme(crate::widgets::themes::UiTheme::Flat)
            .dom_with_buttons(&TitlebarButtons::default(), TitlebarButtonSide::Right);

        assert_eq!(inline_props(&dom), expected_container(&t, true));
        assert_eq!(inline_props(title_node(&dom)), expected_title(&t, true));
        // The button container is one of the two END BLOCKS that centre the
        // title: it grows from a zero basis exactly as the spacer opposite it
        // does, which is what makes the two sides equal without anyone having
        // to know how wide the controls are. Its LOOK is still entirely the
        // stylesheet's.
        let btns = inline_props(buttons_node(&dom).unwrap());
        assert!(btns.contains(&CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))));
        assert!(btns.contains(&CssProperty::const_min_width(LayoutMinWidth::const_px(0))));
    }

    #[test]
    fn the_button_side_changes_only_the_child_order() {
        let buttons = TitlebarButtons::default();
        let left = tb("x").dom_with_buttons(&buttons, TitlebarButtonSide::Left);
        let right = tb("x").dom_with_buttons(&buttons, TitlebarButtonSide::Right);

        assert_eq!(inline_props(&left), inline_props(&right));
        assert_eq!(classes(&left), classes(&right));
        assert_eq!(
            fingerprint(title_node(&left)),
            fingerprint(title_node(&right)),
            "the title node must not depend on the button side",
        );
        // The end blocks DO depend on the side now - each pins its buttons to
        // the window edge it sits on - so the law is narrowed to what the side
        // must not change: which buttons there are, and in what order.
        assert_eq!(
            classes(buttons_node(&left).unwrap()),
            classes(buttons_node(&right).unwrap()),
        );
        assert_eq!(
            buttons_node(&left).unwrap().children.as_ref().len(),
            buttons_node(&right).unwrap().children.as_ref().len(),
            "the button container must hold the same buttons on either side",
        );
    }

    #[test]
    fn dom_with_buttons_carries_pathological_titles_as_the_input_rule_reads_them() {
        for title in ADVERSARIAL_TITLES {
            let dom =
                tb(title).dom_with_buttons(&TitlebarButtons::default(), TitlebarButtonSide::Left);
            let text = &title_node(&dom).children.as_ref()[0];
            assert_eq!(
                text_of(text),
                Some(&*azul_css::input_chars::normalize_input_text(title))
            );
        }
    }

    // ==================================================================
    // callbacks::titlebar_drag_start
    // ==================================================================

    #[test]
    fn drag_start_with_an_unknown_position_hands_the_move_to_the_compositor() {
        // Wayland hides the window position, so the *only* way to move is
        // `xdg_toplevel_move` — the manual loop would be a silent no-op there.
        let (update, changes) = with_callback_info(
            state_with(WindowFrame::Normal, WindowPosition::Uninitialized),
            |info| callbacks::titlebar_drag_start(RefAny::new(()), info),
        );

        assert_eq!(update, Update::DoNothing);
        assert_eq!(
            interactive_moves(&changes),
            1,
            "the compositor move was not requested"
        );
        assert!(
            state_writes(&changes).is_empty(),
            "the native path must not write state"
        );
    }

    #[test]
    fn drag_start_with_a_known_position_takes_the_platform_appropriate_path() {
        // macOS is documented to take the native path even with a known position
        // (performWindowDragWithEvent: is snap- and multi-monitor-aware); X11 and
        // Windows fall through to the manual per-event loop. `cfg!` rather than
        // `#[cfg]` so both branches keep type-checking on every target.
        let (update, changes) = with_callback_info(
            state_with(
                WindowFrame::Normal,
                WindowPosition::Initialized(PhysicalPositionI32::new(100, 200)),
            ),
            |info| callbacks::titlebar_drag_start(RefAny::new(()), info),
        );

        assert_eq!(update, Update::DoNothing);
        if cfg!(target_os = "macos") {
            assert_eq!(interactive_moves(&changes), 1);
        } else {
            assert_eq!(
                interactive_moves(&changes),
                0,
                "the manual path must not ask the OS"
            );
            assert!(
                changes.is_empty(),
                "a normal-frame manual drag start must record nothing at all",
            );
        }
    }

    #[test]
    fn drag_start_restores_a_maximized_window_before_the_manual_move() {
        // Dragging a maximized window has to un-maximize first, otherwise the
        // manual loop slides the still-maximized frame around the screen.
        let before = state_with(
            WindowFrame::Maximized,
            WindowPosition::Initialized(PhysicalPositionI32::new(0, 0)),
        );
        let (update, changes) = with_callback_info(before.clone(), |info| {
            callbacks::titlebar_drag_start(RefAny::new(()), info)
        });

        assert_eq!(update, Update::DoNothing);
        if cfg!(target_os = "macos") {
            assert_eq!(interactive_moves(&changes), 1);
            assert!(state_writes(&changes).is_empty());
        } else {
            let writes = state_writes(&changes);
            assert_eq!(writes.len(), 1, "the un-maximize write is missing");
            assert_eq!(writes[0].flags.frame, WindowFrame::Normal);

            // Nothing else may be touched on the way through.
            let mut expected = before;
            expected.flags.frame = WindowFrame::Normal;
            assert_eq!(
                writes[0], expected,
                "drag start changed more than the frame"
            );
        }
    }

    #[test]
    fn drag_start_leaves_a_fullscreen_or_minimized_frame_alone() {
        for frame in [
            WindowFrame::Fullscreen,
            WindowFrame::Minimized,
            WindowFrame::Normal,
        ] {
            let (_, changes) = with_callback_info(
                state_with(
                    frame,
                    WindowPosition::Initialized(PhysicalPositionI32::new(1, 1)),
                ),
                |info| callbacks::titlebar_drag_start(RefAny::new(()), info),
            );
            if !cfg!(target_os = "macos") {
                assert!(
                    state_writes(&changes).is_empty(),
                    "{frame:?} must not be rewritten — only Maximized is restored",
                );
            }
        }
    }

    // ==================================================================
    // callbacks::titlebar_drag
    // ==================================================================

    #[test]
    fn drag_without_an_active_gesture_is_a_no_op() {
        // No drag is in flight, so `get_drag_delta_screen_incremental()` is None and
        // the if-let must not match — a callback that moved the window anyway would
        // teleport it on the first stray Drag event.
        for position in [
            WindowPosition::Uninitialized,
            WindowPosition::Initialized(PhysicalPositionI32::new(-5, 7)),
        ] {
            let (update, changes) =
                with_callback_info(state_with(WindowFrame::Normal, position), |info| {
                    callbacks::titlebar_drag(RefAny::new(()), info)
                });
            assert_eq!(update, Update::DoNothing);
            assert!(
                changes.is_empty(),
                "{position:?}: a no-delta drag recorded a change"
            );
        }
    }

    #[test]
    fn drag_is_idempotent_when_repeated_without_a_gesture() {
        for _ in 0..4 {
            let (update, changes) = with_callback_info(
                state_with(
                    WindowFrame::Maximized,
                    WindowPosition::Initialized(PhysicalPositionI32::new(i32::MAX, i32::MIN)),
                ),
                |info| callbacks::titlebar_drag(RefAny::new(()), info),
            );
            assert_eq!(update, Update::DoNothing);
            // Extreme coordinates must not tempt the callback into arithmetic it
            // was never asked to do.
            assert!(changes.is_empty());
        }
    }

    // ==================================================================
    // callbacks::titlebar_double_click / csd_maximize
    // ==================================================================

    #[test]
    fn double_click_toggles_maximized_and_normalises_every_other_frame() {
        for frame in ALL_FRAMES {
            let before = state_with(frame, WindowPosition::Uninitialized);
            let (update, changes) = with_callback_info(before.clone(), |info| {
                callbacks::titlebar_double_click(RefAny::new(()), info)
            });

            assert_eq!(update, Update::DoNothing);
            let writes = state_writes(&changes);
            assert_eq!(
                writes.len(),
                1,
                "{frame:?}: exactly one state write expected"
            );

            let expected_frame = if frame == WindowFrame::Maximized {
                WindowFrame::Normal
            } else {
                WindowFrame::Maximized
            };
            assert_eq!(
                writes[0].flags.frame, expected_frame,
                "{frame:?} toggled wrongly"
            );

            let mut expected = before;
            expected.flags.frame = expected_frame;
            assert_eq!(
                writes[0], expected,
                "{frame:?}: more than the frame changed"
            );
        }
    }

    #[test]
    fn double_clicking_twice_returns_to_the_original_frame() {
        let (_, changes) = with_callback_info(
            state_with(WindowFrame::Normal, WindowPosition::Uninitialized),
            |info| callbacks::titlebar_double_click(RefAny::new(()), info),
        );
        let once = state_writes(&changes).remove(0);
        assert_eq!(once.flags.frame, WindowFrame::Maximized);

        let (_, changes) = with_callback_info(once, |info| {
            callbacks::titlebar_double_click(RefAny::new(()), info)
        });
        assert_eq!(state_writes(&changes)[0].flags.frame, WindowFrame::Normal);
    }

    #[test]
    fn the_maximize_button_agrees_with_the_double_click_for_every_frame() {
        for frame in ALL_FRAMES {
            let before = state_with(frame, WindowPosition::Uninitialized);
            let (_, via_button) = with_callback_info(before.clone(), |info| {
                callbacks::csd_maximize(RefAny::new(()), info)
            });
            let (_, via_double) = with_callback_info(before, |info| {
                callbacks::titlebar_double_click(RefAny::new(()), info)
            });
            assert_eq!(
                state_writes(&via_button),
                state_writes(&via_double),
                "{frame:?}: the maximize button and the double-click diverged",
            );
        }
    }

    // ==================================================================
    // callbacks::csd_close / csd_minimize
    // ==================================================================

    #[test]
    fn close_sets_close_requested_and_nothing_else() {
        for frame in ALL_FRAMES {
            let before = state_with(frame, WindowPosition::Uninitialized);
            assert!(
                !before.flags.close_requested,
                "fixture must start un-closed"
            );

            let (update, changes) = with_callback_info(before.clone(), |info| {
                callbacks::csd_close(RefAny::new(()), info)
            });

            assert_eq!(update, Update::DoNothing);
            let writes = state_writes(&changes);
            assert_eq!(writes.len(), 1);
            assert!(writes[0].flags.close_requested);
            assert_eq!(
                writes[0].flags.frame, frame,
                "close must not move the frame"
            );

            let mut expected = before;
            expected.flags.close_requested = true;
            assert_eq!(
                writes[0], expected,
                "close changed more than close_requested"
            );
        }
    }

    #[test]
    fn close_is_idempotent_on_an_already_closing_window() {
        let mut before = state_with(WindowFrame::Normal, WindowPosition::Uninitialized);
        before.flags.close_requested = true;

        let (_, changes) = with_callback_info(before.clone(), |info| {
            callbacks::csd_close(RefAny::new(()), info)
        });

        assert_eq!(
            state_writes(&changes),
            vec![before],
            "a second close must be a re-assert"
        );
    }

    #[test]
    fn minimize_always_minimizes_regardless_of_the_current_frame() {
        for frame in ALL_FRAMES {
            let before = state_with(frame, WindowPosition::Uninitialized);
            let (update, changes) = with_callback_info(before.clone(), |info| {
                callbacks::csd_minimize(RefAny::new(()), info)
            });

            assert_eq!(update, Update::DoNothing);
            let writes = state_writes(&changes);
            assert_eq!(writes.len(), 1);
            assert_eq!(
                writes[0].flags.frame,
                WindowFrame::Minimized,
                "{frame:?} was not minimized"
            );

            let mut expected = before;
            expected.flags.frame = WindowFrame::Minimized;
            assert_eq!(
                writes[0], expected,
                "{frame:?}: minimize changed more than the frame"
            );
        }
    }

    #[test]
    fn minimize_never_requests_a_close() {
        let (_, changes) = with_callback_info(
            state_with(WindowFrame::Normal, WindowPosition::Uninitialized),
            |info| callbacks::csd_minimize(RefAny::new(()), info),
        );
        assert!(!state_writes(&changes)[0].flags.close_requested);
        assert_eq!(interactive_moves(&changes), 0);
    }
}

/// Make any `Dom` behave as a window-drag region — azul's answer to Electron's
/// `-webkit-app-region: drag`.
///
/// Dragging anywhere inside the returned node moves the WINDOW, and
/// double-clicking it toggles maximize/restore, exactly as a native title bar
/// does. That is what lets an application turn decorations off and draw its own
/// title bar without losing either behaviour:
///
/// ```ignore
/// window.window_state.flags.decorations = WindowDecorations::None;
/// // ...then, in layout():
/// let bar = Dom::create_div()
///     .with_css("height: 38px; background: #1f1f28;")
///     .with_child(Dom::create_span_with_text("My Document"));
/// window_drag_region(bar)
/// ```
///
/// The node says `-azul-app-region: drag`, so the system moves the window and
/// answers the double click ([`crate::window_top`]). It has the three callbacks
/// of the built-in `Titlebar` as well: they move the window where the desktop
/// has no move of its own for a program, and in the headless runner.
///
/// INTERACTIVE CHILDREN STILL WORK. A button inside the region keeps its own
/// callbacks; this attaches to the node you pass, and a child that handles the
/// event first is unaffected — the same way a title bar's close button is not
/// swallowed by the bar behind it.
#[must_use]
pub fn window_drag_region(dom: Dom) -> Dom {
    use azul_core::{
        callbacks::CoreCallbackData,
        dom::{EventFilter, HoverEventFilter},
        refany::{OptionRefAny, RefAny},
    };

    dom.with_css("-azul-app-region: drag;").with_callbacks(
        alloc::vec![
            CoreCallbackData {
                event: EventFilter::Hover(HoverEventFilter::DragStart),
                callback: azul_core::callbacks::CoreCallback {
                    cb: callbacks::titlebar_drag_start as usize,
                    ctx: OptionRefAny::None,
                },
                refany: RefAny::new(()),
            },
            CoreCallbackData {
                event: EventFilter::Hover(HoverEventFilter::Drag),
                callback: azul_core::callbacks::CoreCallback {
                    cb: callbacks::titlebar_drag as usize,
                    ctx: OptionRefAny::None,
                },
                refany: RefAny::new(()),
            },
            CoreCallbackData {
                event: EventFilter::Hover(HoverEventFilter::DoubleClick),
                callback: azul_core::callbacks::CoreCallback {
                    cb: callbacks::titlebar_double_click as usize,
                    ctx: OptionRefAny::None,
                },
                refany: RefAny::new(()),
            },
        ]
        .into(),
    )
}

/// F11 toggles fullscreen; Escape leaves it. Call from a key-up callback.
///
/// Returns `true` when it consumed the key, so a caller can fall through to its
/// own handling otherwise:
///
/// ```ignore
/// extern "C" fn on_key(_: RefAny, mut info: CallbackInfo) -> Update {
///     if handle_fullscreen_keys(&mut info) { return Update::DoNothing; }
///     // ... the app's own shortcuts
/// }
/// ```
///
/// Why this exists next to `window_drag_region`: an application that turns
/// decorations off to draw its own title bar also loses the window manager's
/// fullscreen affordance, and F11 is what users reach for. Escape only leaves
/// fullscreen — it never minimizes or closes, because a stray Escape in a text
/// field must not throw the window away.
#[must_use]
pub fn handle_fullscreen_keys(info: &mut crate::callbacks::CallbackInfo) -> bool {
    use azul_core::window::{VirtualKeyCode, WindowFrame};

    let ws = info.get_current_window_state();
    let Some(key) = ws.keyboard_state.current_virtual_keycode.into_option() else {
        return false;
    };

    let is_fullscreen = ws.flags.frame == WindowFrame::Fullscreen;
    let next = match key {
        VirtualKeyCode::F11 => {
            if is_fullscreen {
                // Restore to MAXIMIZED rather than Normal: a window that was
                // maximized before going fullscreen should come back maximized,
                // and one that was not is only a click away from either.
                WindowFrame::Maximized
            } else {
                WindowFrame::Fullscreen
            }
        }
        VirtualKeyCode::Escape if is_fullscreen => WindowFrame::Maximized,
        _ => return false,
    };

    let mut s = ws.clone();
    s.flags.frame = next;
    info.modify_window_state(s);
    true
}

#[cfg(test)]
#[path = "titlebar_names_test.rs"]
mod titlebar_names_test;

#[cfg(test)]
#[path = "titlebar_text_scale_test.rs"]
mod titlebar_text_scale_test;

#[cfg(test)]
#[path = "titlebar_controls_overlay_test.rs"]
mod titlebar_controls_overlay_test;

#[cfg(test)]
mod drag_region_tests {
    use azul_core::dom::{Dom, EventFilter, HoverEventFilter};

    use super::*;

    /// The region must carry all THREE behaviours a native title bar has.
    /// Missing any one is a bar that looks right and behaves wrong: no drag, a
    /// drag that starts and never moves, or no double-click-to-maximize.
    #[test]
    fn a_drag_region_carries_drag_start_drag_and_double_click() {
        let dom = window_drag_region(Dom::create_div());
        let events: Vec<EventFilter> = dom
            .root
            .callbacks
            .as_ref()
            .iter()
            .map(|c| c.event)
            .collect();

        for want in [
            HoverEventFilter::DragStart,
            HoverEventFilter::Drag,
            HoverEventFilter::DoubleClick,
        ] {
            assert!(
                events.contains(&EventFilter::Hover(want)),
                "a window-drag region must handle {want:?}; it has {events:?}"
            );
        }
    }

    /// It must not disturb what the caller already put on the node — an app
    /// bar has its own buttons and its own styling.
    #[test]
    fn a_drag_region_keeps_the_callers_children_and_classes() {
        let inner = Dom::create_span_with_text("My Document");
        let dom = window_drag_region(
            Dom::create_div()
                .with_ids_and_classes(
                    vec![azul_core::dom::IdOrClass::Class("app-bar".into())].into(),
                )
                .with_child(inner),
        );
        assert_eq!(dom.children.as_ref().len(), 1, "the child must survive");
        assert!(
            dom.root.get_ids_and_classes().iter().any(
                |c| matches!(c, azul_core::dom::IdOrClass::Class(s) if s.as_str() == "app-bar")
            ),
            "the caller's class must survive"
        );
    }
}

#[cfg(test)]
mod tabs_in_titlebar_tests {
    use azul_css::css::CssPropertyValue;

    use super::*;

    fn part(props: Vec<CssProperty>) -> CssPropertyWithConditionsVec {
        CssPropertyWithConditionsVec::from_vec(
            props
                .into_iter()
                .map(CssPropertyWithConditions::simple)
                .collect(),
        )
    }

    /// The LAST unconditioned declaration of `ty` - the one that wins.
    fn last(v: &CssPropertyWithConditionsVec, ty: CssPropertyType) -> Option<CssProperty> {
        v.as_ref()
            .iter()
            .rev()
            .find(|p| p.apply_if.as_ref().is_empty() && p.property.get_type() == ty)
            .map(|p| p.property.clone())
    }

    fn app_region(v: &CssPropertyWithConditionsVec) -> Option<StyleAppRegion> {
        match last(v, CssPropertyType::AppRegion)? {
            CssProperty::AppRegion(CssPropertyValue::Exact(r)) => Some(r),
            _ => None,
        }
    }

    #[test]
    fn a_strip_in_the_titlebar_grows_by_the_space_above_its_tabs_and_takes_the_offsets_as_padding()
    {
        let chrome = TabsInTitlebar::create(8.0, 78.0, 0.0);
        let strip = part(vec![
            CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox),
            CssProperty::const_height(LayoutHeight::const_px(26)),
        ]);
        let s = chrome.strip_style(&strip);
        assert_eq!(
            last(&s, CssPropertyType::Height),
            Some(CssProperty::const_height(LayoutHeight::px(34.0))),
            "a border-box strip grows by the space above its tabs: the tabs keep their 26px"
        );
        assert_eq!(
            last(&s, CssPropertyType::PaddingTop),
            Some(CssProperty::const_padding_top(LayoutPaddingTop::px(8.0)))
        );
        assert_eq!(
            last(&s, CssPropertyType::PaddingLeft),
            Some(CssProperty::const_padding_left(LayoutPaddingLeft::px(78.0))),
            "the first tab starts past the traffic lights"
        );
    }

    #[test]
    fn a_strip_in_the_titlebar_adds_the_offsets_to_the_padding_it_already_has() {
        let chrome = TabsInTitlebar::create(8.0, 78.0, 100.0);
        let strip = part(vec![
            CssProperty::const_padding_top(LayoutPaddingTop::const_px(4)),
            CssProperty::const_padding_left(LayoutPaddingLeft::const_px(6)),
            CssProperty::const_padding_right(LayoutPaddingRight::const_px(2)),
            CssProperty::const_height(LayoutHeight::const_px(32)),
        ]);
        let s = chrome.strip_style(&strip);
        assert_eq!(
            last(&s, CssPropertyType::PaddingTop),
            Some(CssProperty::const_padding_top(LayoutPaddingTop::px(12.0)))
        );
        assert_eq!(
            last(&s, CssPropertyType::PaddingLeft),
            Some(CssProperty::const_padding_left(LayoutPaddingLeft::px(84.0)))
        );
        assert_eq!(
            last(&s, CssPropertyType::PaddingRight),
            Some(CssProperty::const_padding_right(LayoutPaddingRight::px(102.0)))
        );
        assert_eq!(
            last(&s, CssPropertyType::Height),
            Some(CssProperty::const_height(LayoutHeight::const_px(32))),
            "a content-box strip grows by its padding alone"
        );
    }

    #[test]
    fn the_strip_moves_the_window_and_a_control_in_it_does_not() {
        let s = TabsInTitlebar::platform().strip_style(&part(Vec::new()));
        assert_eq!(app_region(&s), Some(StyleAppRegion::Drag));
        let control = CssPropertyWithConditionsVec::from_vec(vec![TabsInTitlebar::control()]);
        assert_eq!(app_region(&control), Some(StyleAppRegion::NoDrag));
    }

    #[test]
    fn the_platform_offsets_clear_the_window_controls_on_their_side() {
        let t = TabsInTitlebar::platform();
        assert_eq!(t.top, DEFAULT_TABS_TOP);
        if cfg!(target_os = "macos") {
            assert_eq!(t.left, DEFAULT_BUTTON_AREA_WIDTH, "the traffic lights' width");
            assert_eq!(t.right, 0.0);
        }
        if cfg!(target_os = "windows") {
            assert_eq!((t.left, t.right), (0.0, 0.0), "the caption is above the content");
        }
        if cfg!(target_os = "linux") {
            assert_eq!((t.left, t.right), (0.0, DEFAULT_BUTTON_AREA_WIDTH));
        }
    }

    /// The traffic lights of a window with its tabs in the titlebar sit on
    /// the tab row: a 36px row 8px below the top has its middle at 26, so the
    /// 16pt-high buttons start at 18; the three of them (54pt) are centred in
    /// the 78pt before the first tab.
    #[test]
    fn the_traffic_lights_sit_centred_on_the_tab_row() {
        let p = TabsInTitlebar::create(8.0, 78.0, 0.0).traffic_light_position(36.0);
        assert_eq!((p.x, p.y), (12.0, 18.0));
        // A row no taller than the buttons starts them at its top.
        let p = TabsInTitlebar::create(0.0, 40.0, 0.0).traffic_light_position(10.0);
        assert_eq!((p.x, p.y), (0.0, 0.0), "never outside the window");
    }
}

#[cfg(test)]
mod titlebar_centring_tests {
    //! A TITLEBAR CENTRES ITS TITLE ON THE BAR.
    //!
    //! Reported from a live X11/XFCE run: "the title is off-centre - it is
    //! centred in the space left over after the window controls, not in the
    //! whole bar". That is exactly what a two-child flex row does. The title
    //! grew into whatever the button block left, and `text-align: center`
    //! then centred the text in THAT box - half a button block to the left of
    //! the window's middle on Windows/Linux, half of it to the right on
    //! macOS.
    //!
    //! The bar centres it instead: the buttons take one end, an empty block
    //! with the SAME flex claim takes the other, and the title sits between
    //! two equal shares. Which is why these tests read the claims rather than
    //! any pixel count - the claim is what makes the two ends equal at every
    //! window width, for any set of controls, on either side.

    use alloc::{string::String, vec::Vec};

    use azul_core::dom::{Dom, IdOrClass};
    use azul_css::{
        css::CssPropertyValue,
        props::{
            property::{CssProperty, CssPropertyType},
            style::transform::StyleAppRegion,
        },
        system::{TitlebarButtonSide, TitlebarButtons},
    };

    use super::Titlebar;

    const BOTH_SIDES: [TitlebarButtonSide; 2] =
        [TitlebarButtonSide::Left, TitlebarButtonSide::Right];

    fn bar(side: TitlebarButtonSide) -> Dom {
        Titlebar::new("Azul Widget Showcase".into())
            .dom_with_buttons(&TitlebarButtons::default(), side)
    }

    fn has_class(node: &Dom, name: &str) -> bool {
        node.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .any(|c| matches!(c, IdOrClass::Class(s) if s.as_str() == name))
    }

    fn classes(node: &Dom) -> Vec<String> {
        node.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .filter_map(|c| match c {
                IdOrClass::Class(s) => Some(String::from(s.as_str())),
                IdOrClass::Id(_) => None,
            })
            .collect()
    }

    fn inline_props(node: &Dom) -> Vec<CssProperty> {
        node.root
            .style
            .iter_inline_properties()
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// What a node claims of the row's free space.
    fn flex_claim(node: &Dom) -> Vec<CssProperty> {
        inline_props(node)
            .into_iter()
            .filter(|p| {
                matches!(
                    p.get_type(),
                    CssPropertyType::FlexGrow | CssPropertyType::FlexBasis
                )
            })
            .collect()
    }

    fn region(node: &Dom) -> Option<StyleAppRegion> {
        inline_props(node).into_iter().find_map(|p| match p {
            CssProperty::AppRegion(CssPropertyValue::Exact(r)) => Some(r),
            _ => None,
        })
    }

    #[test]
    fn the_title_sits_between_two_equal_shares_of_the_bar() {
        for side in BOTH_SIDES {
            let dom = bar(side);
            let kids = dom.children.as_ref();

            assert_eq!(
                kids.len(),
                3,
                "{side:?}: a bar is [end] [title] [end]; this one has {} children",
                kids.len()
            );
            assert!(
                has_class(&kids[1], "csd-title"),
                "{side:?}: the title is the MIDDLE block, between the two ends; got {:?}",
                classes(&kids[1])
            );

            let (leading, trailing) = (flex_claim(&kids[0]), flex_claim(&kids[2]));
            assert!(
                !leading.is_empty(),
                "{side:?}: the ends must claim a share, or they cannot be equal"
            );
            assert_eq!(
                leading, trailing,
                "{side:?}: the two ends claim different shares, so the title's box \
                 is not the bar's middle"
            );

            // ...and the title must not claim one of its own, or it eats the
            // asymmetry straight back.
            assert!(
                flex_claim(&kids[1]).is_empty(),
                "{side:?}: the title grows again, so it is centred in the leftovers \
                 rather than on the bar"
            );
        }
    }

    /// ...and the whole bar drags the window, not just the title text.
    ///
    /// The drag used to be three callbacks on the `.csd-title` node alone, so
    /// the strip either side of the text - most of the bar, and all of it
    /// once the title is short - moved nothing. `-azul-app-region` is the
    /// framework's own path for this, and the one that hands the gesture to
    /// the WINDOW MANAGER (measured on X11: `_NET_WM_MOVERESIZE` moves the
    /// window; the per-event position loop is the fallback for a WM that
    /// cannot take it).
    #[test]
    fn the_whole_bar_drags_the_window_and_the_buttons_do_not() {
        for side in BOTH_SIDES {
            let dom = bar(side);
            assert_eq!(
                region(&dom),
                Some(StyleAppRegion::Drag),
                "{side:?}: the BAR is what drags the window"
            );
            let buttons = dom
                .children
                .as_ref()
                .iter()
                .find(|c| has_class(c, "csd-buttons"))
                .expect("a full CSD titlebar renders its controls");
            assert_eq!(
                region(buttons),
                Some(StyleAppRegion::NoDrag),
                "{side:?}: pressing close must not start moving the window"
            );
        }
    }
}

/// The titlebar's two looks (W5b). Flat is the native bar. Flora is flora's
/// window chrome: the leather of the tab strip, closed by a `--fl-bd5` line
/// where the bar has one, the title in the chrome's ink at 13 px and weight
/// 400 (stepping back when the window loses focus), window controls of the
/// engine's own glyphs that wash under the pointer and a close control that
/// turns red. A theme changes the paint, never the platform's metrics: the
/// 28pt band, the centred title, the padding, the line's width, the drag
/// region.
#[cfg(test)]
mod theme_tests {
    use alloc::{string::String, vec::Vec};

    use azul_core::dom::Dom;
    use azul_css::{
        dynamic_selector::PseudoStateType,
        props::{basic::color::ColorU, property::CssPropertyType},
        system::{defaults, TitlebarButtonSide, TitlebarButtons},
    };

    use super::*;
    use crate::widgets::themes::{flora, system_palette, theme_checks as tc, OptionUiTheme, UiTheme};

    const FLORA: &str = "__azul-theme-flora";

    const ALL: TitlebarButtons = TitlebarButtons {
        has_close: true,
        has_minimize: true,
        has_maximize: true,
        has_fullscreen: false,
    };

    /// The bar's metrics: the platform's in every look.
    const BAR_METRICS: [CssPropertyType; 13] = [
        CssPropertyType::Display,
        CssPropertyType::FlexDirection,
        CssPropertyType::AlignItems,
        CssPropertyType::JustifyContent,
        CssPropertyType::Height,
        CssPropertyType::BoxSizing,
        CssPropertyType::BorderBottomWidth,
        CssPropertyType::BorderBottomStyle,
        CssPropertyType::Cursor,
        CssPropertyType::AppRegion,
        CssPropertyType::UserSelect,
        CssPropertyType::PaddingLeft,
        CssPropertyType::PaddingRight,
    ];

    /// The title's metrics: the platform's centring and fit (its size and face are the chrome's in flora).
    const TITLE_METRICS: [CssPropertyType; 5] = [
        CssPropertyType::AppRegion,
        CssPropertyType::MinWidth,
        CssPropertyType::TextAlign,
        CssPropertyType::WhiteSpace,
        CssPropertyType::OverflowX,
    ];

    /// Every shape a bar is built in, for one bar: title-only, the CSD row
    /// with its controls on either side, and the controls alone.
    fn shapes(bar: &Titlebar, theme: UiTheme) -> Vec<(String, Dom)> {
        let bar = bar.clone().with_theme(theme);
        let mut out = vec![(String::from("title-only"), bar.clone().dom())];
        for side in [TitlebarButtonSide::Left, TitlebarButtonSide::Right] {
            out.push((
                alloc::format!("csd {side:?}"),
                bar.clone().dom_with_buttons(&ALL, side),
            ));
            out.push((
                alloc::format!("controls-only {side:?}"),
                bar.clone().dom_controls_only(&ALL, side),
            ));
        }
        out
    }

    /// The bars the platform builds: the macOS native bar, a CSD bar the
    /// desktop coloured, and one with no desktop to ask.
    fn bars() -> Vec<(&'static str, Titlebar)> {
        vec![
            (
                "macos",
                Titlebar::from_system_style("Title".into(), &defaults::macos_modern_light()),
            ),
            (
                "gnome csd",
                Titlebar::from_system_style_csd("Title".into(), &defaults::gnome_adwaita_light()),
            ),
            (
                "windows",
                Titlebar::from_system_style("Title".into(), &defaults::windows_11_light()),
            ),
            ("new", Titlebar::new("Title".into())),
            (
                "new with a line",
                Titlebar::new("Title".into()).with_border_bottom(1.0, ColorU::rgb(200, 0, 0)),
            ),
        ]
    }

    fn title_of(dom: &Dom) -> Option<&Dom> {
        tc::find(dom, "csd-title")
    }

    fn control<'a>(dom: &'a Dom, id: &str) -> &'a Dom {
        tc::nodes(dom)
            .into_iter()
            .map(|(_, n)| n)
            .find(|n| {
                n.root
                    .get_ids_and_classes()
                    .as_ref()
                    .iter()
                    .any(|c| matches!(c, IdOrClass::Id(s) if s.as_str() == id))
            })
            .unwrap_or_else(|| panic!("no #{id}"))
    }

    fn hover_fill(node: &Dom, dark: bool) -> Option<ColorU> {
        tc::resolve(
            node,
            CssPropertyType::BackgroundContent,
            dark,
            Some(PseudoStateType::Hover),
        )
        .as_ref()
        .and_then(tc::bg_color)
    }

    #[test]
    fn a_titlebar_without_a_theme_follows_the_app_theme_and_set_theme_pins_it() {
        for (name, bar) in bars() {
            assert_eq!(bar.theme, OptionUiTheme::None, "{name}: a fresh bar follows the app");
        }
        let bar = Titlebar::new("Title".into());
        let mut set = bar.clone();
        set.set_theme(UiTheme::Flora);
        assert_eq!(set, bar.with_theme(UiTheme::Flora), "set_theme and with_theme agree");
        assert_eq!(set.theme, OptionUiTheme::Some(UiTheme::Flora));
    }

    #[test]
    fn a_flora_titlebar_keeps_every_platform_metric() {
        for (name, bar) in bars() {
            let flat = shapes(&bar, UiTheme::Flat);
            let flora = shapes(&bar, UiTheme::Flora);
            for ((shape, a), (_, b)) in flat.iter().zip(flora.iter()) {
                assert_eq!(
                    tc::nodes(a).len(),
                    tc::nodes(b).len(),
                    "{name} {shape}: the same nodes"
                );
                for dark in [false, true] {
                    for ty in BAR_METRICS {
                        assert_eq!(
                            tc::resolve(a, ty, dark, None),
                            tc::resolve(b, ty, dark, None),
                            "{name} {shape} dark={dark}: flora moved the bar's {ty:?}"
                        );
                    }
                    if let (Some(ta), Some(tb)) = (title_of(a), title_of(b)) {
                        for ty in TITLE_METRICS {
                            assert_eq!(
                                tc::resolve(ta, ty, dark, None),
                                tc::resolve(tb, ty, dark, None),
                                "{name} {shape} dark={dark}: flora moved the title's {ty:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_flora_titlebar_is_flora_window_chrome() {
        for (name, bar) in bars() {
            for (shape, dom) in shapes(&bar, UiTheme::Flora) {
                assert!(tc::has_class(&dom, FLORA), "{name} {shape}: flora's marker");
                assert!(tc::has_class(&dom, "csd-titlebar"), "{name} {shape}: still the bar");
                for (dark, base, ink, line) in [
                    (false, crate::widgets::tabs::LEATHER_BASE.0, system_palette::TEXT, flora::LIGHT_BD5),
                    (true, crate::widgets::tabs::LEATHER_BASE.1, flora::LIGHT_ON_ACC, flora::DARK_BD5),
                ] {
                    if shape.starts_with("controls-only") {
                        // the controls laid over the corner of an app's own strip have no band of their own and take the window's ink
                        // (titlebar_controls_overlay_test)
                        assert_eq!(
                            tc::background(&dom, dark),
                            None,
                            "{name} {shape} dark={dark}: no band under the controls"
                        );
                        continue;
                    }
                    assert_eq!(
                        tc::background(&dom, dark).map(|p| tc::bg_layers(&p)),
                        Some(vec![
                            azul_css::props::style::StyleBackgroundContent::Color(base),
                            azul_css::props::style::StyleBackgroundContent::Image(AzString::from_const_str(
                                "azul-builtin:leather"
                            )),
                        ]),
                        "{name} {shape} dark={dark}: the strip's leather"
                    );
                    assert_eq!(
                        tc::text_color(&dom, dark),
                        Some(ink),
                        "{name} {shape} dark={dark}: the controls' glyphs are the chrome's ink"
                    );
                    let has_line = tc::resolve(&dom, CssPropertyType::BorderBottomWidth, dark, None)
                        .is_some();
                    if has_line {
                        assert_eq!(
                            tc::resolve(&dom, CssPropertyType::BorderBottomColor, dark, None)
                                .as_ref()
                                .and_then(tc::border_color),
                            Some(line),
                            "{name} {shape} dark={dark}: the line is --fl-bd5"
                        );
                    }
                    if let Some(title) = title_of(&dom) {
                        assert_eq!(
                            tc::text_color(title, dark),
                            Some(ink),
                            "{name} {shape} dark={dark}: the title"
                        );
                        assert_eq!(
                            tc::resolve(
                                title,
                                CssPropertyType::TextColor,
                                dark,
                                Some(PseudoStateType::Backdrop),
                            ),
                            Some(CssProperty::const_text_color(StyleTextColor {
                                inner: system_palette::SECONDARY_TEXT,
                            })),
                            "{name} {shape} dark={dark}: an unfocused window's title steps back"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_flora_title_is_13_px_weight_400_in_the_chrome_face_on_the_leather() {
        use azul_css::props::basic::font::StyleFontWeight;
        for (name, bar) in bars() {
            let dom = bar.with_theme(UiTheme::Flora).dom();
            let title = title_of(&dom).expect("a title");
            for dark in [false, true] {
                assert_eq!(
                    tc::resolve(title, CssPropertyType::FontSize, dark, None),
                    Some(CssProperty::const_font_size(StyleFontSize::const_px(13))),
                    "{name} dark={dark}: 13 px"
                );
                assert_eq!(
                    tc::resolve(title, CssPropertyType::FontWeight, dark, None),
                    Some(CssProperty::font_weight(StyleFontWeight::NORMAL)),
                    "{name} dark={dark}: weight 400"
                );
            }
        }
    }

    #[test]
    fn flora_window_controls_wash_under_the_pointer_and_close_turns_red() {
        let bar = Titlebar::from_system_style_csd("Title".into(), &defaults::gnome_adwaita_light())
            .with_theme(UiTheme::Flora);
        for dom in [
            bar.clone().dom_with_buttons(&ALL, TitlebarButtonSide::Right),
            bar.clone().dom_controls_only(&ALL, TitlebarButtonSide::Right),
        ] {
            for dark in [false, true] {
                for id in ["csd-button-minimize", "csd-button-maximize"] {
                    assert_eq!(
                        hover_fill(control(&dom, id), dark),
                        Some(flora::CHROME_HOVER),
                        "dark={dark}: #{id} washes in the chrome's ink"
                    );
                }
                let close = control(&dom, "csd-button-close");
                assert_eq!(
                    hover_fill(close, dark),
                    Some(ColorU::rgb(0xC4, 0x2B, 0x1C)),
                    "dark={dark}: close turns red, as the platforms draw it"
                );
                assert_eq!(
                    tc::resolve(
                        close,
                        CssPropertyType::TextColor,
                        dark,
                        Some(PseudoStateType::Hover),
                    ),
                    Some(CssProperty::const_text_color(StyleTextColor {
                        inner: ColorU::WHITE,
                    })),
                    "dark={dark}: its glyph white"
                );
            }
            tc::assert_theme_invariants("flora titlebar", &dom);
        }
    }

    #[test]
    fn both_looks_build_the_same_bar_and_accessibility_tree() {
        for (name, bar) in bars() {
            for ((shape, a), (_, b)) in shapes(&bar, UiTheme::Flat)
                .iter()
                .zip(shapes(&bar, UiTheme::Flora).iter())
            {
                assert_eq!(tc::a11y_outline(a), tc::a11y_outline(b), "{name} {shape}");
                for ((path, x), (_, y)) in tc::nodes(a).iter().zip(tc::nodes(b).iter()) {
                    assert_eq!(
                        x.root.get_callbacks().as_ref().len(),
                        y.root.get_callbacks().as_ref().len(),
                        "{name} {shape} {path}: the same drag and control callbacks"
                    );
                }
            }
        }
    }

    /// R5: the bar's STRUCTURE (display, flex, box-sizing, cursor,
    /// user-select, white-space, overflow) is its base - declared once,
    /// outside every `@theme(<name>)` block, so it holds under flat, flora
    /// and any theme to come. What a theme owns is its paint.
    #[test]
    fn a_titlebar_declares_its_structure_once_for_every_theme() {
        use crate::widgets::themes::{
            theme_blocks::checks::{under, BOTH},
            theme_checks::assert_structure_is_shared,
        };
        for t in BOTH {
            for (name, bar) in bars() {
                // Every shape, built unpinned for the app theme `t`.
                let built = under(t, || {
                    let mut out = vec![(String::from("title-only"), bar.clone().dom())];
                    for side in [TitlebarButtonSide::Left, TitlebarButtonSide::Right] {
                        out.push((
                            alloc::format!("csd {side:?}"),
                            bar.clone().dom_with_buttons(&ALL, side),
                        ));
                        out.push((
                            alloc::format!("controls-only {side:?}"),
                            bar.clone().dom_controls_only(&ALL, side),
                        ));
                    }
                    out
                });
                for (shape, dom) in &built {
                    assert_structure_is_shared(
                        &alloc::format!("{name} titlebar, {shape}, built for {}", t.name()),
                        dom,
                        &[],
                    );
                }
            }
        }
    }
}
