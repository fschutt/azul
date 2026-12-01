//! Microsoft Office-style title band with a Quick Access Toolbar
//! (the Office-2013-era look look by default).
//!
//! Models the top chrome band of an Office document window:
//!
//! ```text
//! QuickAccessBar ─ leading slot            (app logo, any user Dom)
//!                ─ quick-access actions    QuickAccessAction (save / undo / redo)
//!                ─ customize arrow         ("▾" menu glyph, optional)
//!                ─ window title            (centered, "Document1 - AzWriter")
//!                ─ trailing actions        QuickAccessAction (help, ribbon options)
//!                ─ window buttons          minimize / maximize / close
//! ```
//!
//! Buttons are not re-implemented: every action and window button expands
//! to the existing [`super::button::Button`] widget with title-band part
//! styles injected through `Button`'s public style fields (the same
//! composition rule the ribbon uses). Icons resolve through the registered
//! icon provider (Material Icons by default): "save", "undo", "redo",
//! "help_outline", "minimize", "crop_square", "close".
//!
//! This widget draws WINDOW CHROME AS DOM - pair it with borderless window
//! decorations, or use [`super::titlebar::Titlebar`] when the OS should
//! draw its native caption instead. Window-button clicks are forwarded to
//! application callbacks; the band never calls `modify_window_state`
//! itself, so it stays inert in mockups and screenshot harnesses.
//!
//! All visual parts are exposed on [`QuickAccessStyle`] (defaults =
//! the Office-2013-era look look, [`QuickAccessStyle::office_2013`]); replace any field to
//! re-theme without touching widget code. There is no behavior struct: the
//! band has no self-driven chrome interactions.

use azul_core::{
    dom::{Dom, DomVec, IdOrClass, IdOrClass::Class, IdOrClassVec, OptionDom},
    refany::RefAny,
};
#[allow(clippy::wildcard_imports)]
// widget/render module pulls in the css property/value types it builds with
use azul_css::{
    dynamic_selector::{
        CssPropertyWithConditions as Cond, CssPropertyWithConditionsVec,
        OptionCssPropertyWithConditionsVec,
    },
    props::{
        basic::{
            color::ColorU,
            font::{StyleFontFamily, StyleFontFamilyVec},
            *,
        },
        layout::*,
        property::CssProperty as P,
        style::*,
    },
    *,
};
use azul_css::{
    impl_option, impl_vec, impl_vec_clone, impl_vec_debug, impl_vec_mut, system::SystemStyle,
};

use super::{
    button::{Button, OptionButtonOnClick},
    themes::{flat, style_kit, system_palette, OptionUiTheme, UiTheme},
    titlebar,
};

// -- Font --

const SYSTEM_UI_STR: AzString = AzString::from_const_str("system:ui");
static SYSTEM_UI_FAMILIES: &[StyleFontFamily] = &[StyleFontFamily::System(SYSTEM_UI_STR)];
const SYSTEM_UI_FAMILY: StyleFontFamilyVec =
    StyleFontFamilyVec::from_const_slice(SYSTEM_UI_FAMILIES);

// -- the Office-2013-era look palette (seeds QuickAccessTheme::office_2013) --

static WHITE: ColorU = ColorU {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};
static TRANSPARENT: ColorU = ColorU {
    r: 0,
    g: 0,
    b: 0,
    a: 0,
};
/// Title text gray (#5D5D5D).
static W13_TITLE_TEXT: ColorU = ColorU {
    r: 93,
    g: 93,
    b: 93,
    a: 255,
};
/// Action glyph gray (#6A6A6A).
static W13_ICON_GRAY: ColorU = ColorU {
    r: 106,
    g: 106,
    b: 106,
    a: 255,
};
/// Hover fill on band controls (#E5E5E5).
static W13_HOVER_BG: ColorU = ColorU {
    r: 229,
    g: 229,
    b: 229,
    a: 255,
};
/// Pressed fill (#CCCCCC).
static W13_PRESSED_BG: ColorU = ColorU {
    r: 204,
    g: 204,
    b: 204,
    a: 255,
};
/// Close button hover fill (#E81123, the Windows caption red).
static W13_CLOSE_HOVER: ColorU = ColorU {
    r: 232,
    g: 17,
    b: 35,
    a: 255,
};

// -- Metrics (the Office-2013-era look, logical px) --

/// Band height.
const BAR_HEIGHT: isize = 28;
/// Quick-access glyph size.
const QAT_ICON_PX: isize = 15;
/// Window-button glyph size.
const WIN_ICON_PX: isize = 14;
/// Width of one quick-access button.
const QAT_BUTTON_W: isize = 26;
/// Width of one window button (office-2013: wide flat caption buttons).
const WIN_BUTTON_W: isize = 34;
/// Title text size.
const TITLE_PX: isize = 12;

// -- Theme --

/// Color palette from which a full `QuickAccessStyle` is derived via
/// `QuickAccessStyle::from_theme`. All fields are plain colors, so themes
/// are trivially constructible over FFI. Preset:
/// `QuickAccessTheme::office_2013` (the default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct QuickAccessTheme {
    /// Band fill (office-2013: white).
    pub bg: ColorU,
    /// Title text color.
    pub text: ColorU,
    /// Action and window-button glyph color.
    pub icon: ColorU,
    /// Hover fill on band controls.
    pub hover_bg: ColorU,
    /// Pressed fill on band controls.
    pub pressed_bg: ColorU,
    /// Close button hover fill (caption red).
    pub close_hover_bg: ColorU,
    /// Close button glyph color while hovered.
    pub close_hover_icon: ColorU,
}

impl QuickAccessTheme {
    /// The the Office-2013-era look palette: white band, gray glyphs, red close hover.
    #[must_use]
    pub const fn office_2013() -> Self {
        Self {
            bg: WHITE,
            text: W13_TITLE_TEXT,
            icon: W13_ICON_GRAY,
            hover_bg: W13_HOVER_BG,
            pressed_bg: W13_PRESSED_BG,
            close_hover_bg: W13_CLOSE_HOVER,
            close_hover_icon: WHITE,
        }
    }

    /// Builds a `QuickAccessTheme` palette from `SystemStyle`, checking titlebar colors first and falling back to Office 2013 values.
    ///
    /// # Arguments
    ///
    /// * `style` - Style parameter (`SystemStyle`, passed as `SystemStyle`).
    ///
    /// # Returns
    ///
    /// A new `QuickAccessTheme` instance initialized via `from_system` (for example `QuickAccessTheme::from_system(...)`).
    #[must_use]
    pub fn from_system(style: SystemStyle) -> Self {
        let d = Self::office_2013();
        let c = &style.colors;
        let tb = &style.metrics.titlebar;
        let secondary = c.secondary_text.into_option();
        let title_text = tb
            .text_active
            .into_option()
            .or_else(|| c.text.into_option());
        Self {
            bg: tb
                .background_active
                .into_option()
                .or_else(|| c.window_background.into_option())
                .unwrap_or(d.bg),
            text: title_text.unwrap_or(d.text),
            icon: secondary.or(title_text).unwrap_or(d.icon),
            hover_bg: tb
                .button_hover_background
                .into_option()
                .or_else(|| c.selection_background_inactive.into_option())
                .unwrap_or(d.hover_bg),
            pressed_bg: c.selection_background.into_option().unwrap_or(d.pressed_bg),
            // The close button keeps its own colour on every platform (Breeze
            // and Windows both go red), which is why it is a separate metric
            // and never falls back to the ordinary hover fill.
            close_hover_bg: tb
                .close_button_hover_background
                .into_option()
                .unwrap_or(d.close_hover_bg),
            close_hover_icon: c.accent_text.into_option().unwrap_or(d.close_hover_icon),
        }
    }
}

impl Default for QuickAccessTheme {
    fn default() -> Self {
        Self::office_2013()
    }
}

// -- Theme -> property-list builders --

fn bg_vec(c: ColorU) -> StyleBackgroundContentVec {
    StyleBackgroundContentVec::from_vec(vec![StyleBackgroundContent::Color(c)])
}

fn cond_bg(c: ColorU) -> Cond {
    Cond::simple(P::const_background_content(bg_vec(c)))
}

const fn cond_text_color(c: ColorU) -> Cond {
    Cond::simple(P::const_text_color(StyleTextColor { inner: c }))
}

const fn cond_border_box() -> Cond {
    Cond::simple(P::const_box_sizing(LayoutBoxSizing::BorderBox))
}

fn push_row_center(v: &mut Vec<Cond>) {
    v.push(Cond::simple(P::const_display(LayoutDisplay::Flex)));
    v.push(Cond::simple(P::const_flex_direction(
        LayoutFlexDirection::Row,
    )));
    v.push(Cond::simple(P::const_align_items(LayoutAlignItems::Center)));
    v.push(Cond::simple(P::const_flex_grow(LayoutFlexGrow::const_new(
        0,
    ))));
    v.push(Cond::simple(P::const_flex_shrink(LayoutFlexShrink {
        inner: FloatValue::const_new(0),
    })));
}

/// Flat, hover-highlighted button chassis shared by every band control.
/// The explicit TRANSPARENT border overrides the [`Button`] widget's
/// default frame (the classic office-suite band controls are frameless until hovered).
fn push_flat_button(v: &mut Vec<Cond>, t: &QuickAccessTheme) {
    v.push(cond_border_box());
    v.push(Cond::simple(P::const_cursor(StyleCursor::Default)));
    v.push(Cond::simple(P::user_select(StyleUserSelect::None)));
    v.push(cond_bg(TRANSPARENT));
    push_box_border(v, TRANSPARENT);
    // Hover and pressed, light AND dark, built by the theme module so the pair
    // cannot be split: the dark half needs a palette this file cannot see, and
    // a rule written here could only ever name the light colour — which is how
    // every band control kept its light grey highlight on a dark surface.
    //
    // The band is PAGE-NEUTRAL — white in the Office look, the desktop's
    // titlebar colour from `from_system` — so the dark twins are the theme's
    // own hover and pressed faces, `DARK_HT` / `DARK_PT`, exactly what
    // `flat::button_states` gives the neutral button. See
    // `themes::flat::hover_bg_both` for the rule.
    v.extend(flat::hover_bg_both(t.hover_bg, flat::DARK_HT));
    v.extend(flat::active_bg_both(t.pressed_bg, flat::DARK_PT));
}

/// 1px solid border on all four sides in the given color.
fn push_box_border(v: &mut Vec<Cond>, c: ColorU) {
    v.push(Cond::simple(P::const_border_top_width(
        LayoutBorderTopWidth::const_px(1),
    )));
    v.push(Cond::simple(P::const_border_left_width(
        LayoutBorderLeftWidth::const_px(1),
    )));
    v.push(Cond::simple(P::const_border_right_width(
        LayoutBorderRightWidth::const_px(1),
    )));
    v.push(Cond::simple(P::const_border_bottom_width(
        LayoutBorderBottomWidth::const_px(1),
    )));
    v.push(Cond::simple(P::const_border_top_style(
        StyleBorderTopStyle {
            inner: BorderStyle::Solid,
        },
    )));
    v.push(Cond::simple(P::const_border_left_style(
        StyleBorderLeftStyle {
            inner: BorderStyle::Solid,
        },
    )));
    v.push(Cond::simple(P::const_border_right_style(
        StyleBorderRightStyle {
            inner: BorderStyle::Solid,
        },
    )));
    v.push(Cond::simple(P::const_border_bottom_style(
        StyleBorderBottomStyle {
            inner: BorderStyle::Solid,
        },
    )));
    v.push(Cond::simple(P::const_border_top_color(
        StyleBorderTopColor { inner: c },
    )));
    v.push(Cond::simple(P::const_border_left_color(
        StyleBorderLeftColor { inner: c },
    )));
    v.push(Cond::simple(P::const_border_right_color(
        StyleBorderRightColor { inner: c },
    )));
    v.push(Cond::simple(P::const_border_bottom_color(
        StyleBorderBottomColor { inner: c },
    )));
}

/// Whether `t` is the stock Office palette: a LIGHT band that has no dark
/// counterpart of its own, so its dark twins come from the desktop's palette.
/// A palette from [`QuickAccessTheme::from_system`] already is the desktop's
/// own titlebar colours for its theme, and gets none.
fn is_stock_light_palette(t: &QuickAccessTheme) -> bool {
    *t == QuickAccessTheme::office_2013()
}

fn theme_bar(t: &QuickAccessTheme) -> CssPropertyWithConditionsVec {
    let mut v = Vec::new();
    push_row_center(&mut v);
    v.push(cond_border_box());
    v.push(Cond::simple(P::const_height(LayoutHeight::const_px(
        BAR_HEIGHT,
    ))));
    v.push(Cond::simple(P::const_font_family(SYSTEM_UI_FAMILY)));
    v.push(Cond::simple(P::const_font_size(StyleFontSize::const_px(
        TITLE_PX,
    ))));
    v.push(cond_bg(t.bg));
    if is_stock_light_palette(t) {
        // The white band is a light island on a dark window: it is window
        // chrome, so it takes the desktop's window background.
        v.push(system_palette::DARK_WINDOW_BACKGROUND);
    }
    v.push(Cond::simple(P::const_padding_left(
        LayoutPaddingLeft::const_px(8),
    )));
    CssPropertyWithConditionsVec::from_vec(v)
}

/// `color: c`, plus the stock palette's dark twin `dark`.
fn cond_text_color_themed(v: &mut Vec<Cond>, t: &QuickAccessTheme, c: ColorU, dark: Cond) {
    v.push(cond_text_color(c));
    if is_stock_light_palette(t) {
        v.push(dark);
    }
}

fn theme_leading(_t: &QuickAccessTheme) -> CssPropertyWithConditionsVec {
    let mut v = Vec::new();
    push_row_center(&mut v);
    v.push(Cond::simple(P::const_margin_right(
        LayoutMarginRight::const_px(4),
    )));
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_action_button(t: &QuickAccessTheme) -> CssPropertyWithConditionsVec {
    let mut v = Vec::new();
    push_row_center(&mut v);
    push_flat_button(&mut v, t);
    v.push(Cond::simple(P::const_justify_content(
        LayoutJustifyContent::Center,
    )));
    v.push(Cond::simple(P::const_width(LayoutWidth::const_px(
        QAT_BUTTON_W,
    ))));
    v.push(Cond::simple(P::const_height(LayoutHeight::const_px(
        BAR_HEIGHT - 4,
    ))));
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_action_icon(t: &QuickAccessTheme) -> CssPropertyWithConditionsVec {
    let mut v = vec![Cond::simple(P::const_font_size(StyleFontSize::const_px(
        QAT_ICON_PX,
    )))];
    cond_text_color_themed(&mut v, t, t.icon, system_palette::DARK_SECONDARY_TEXT);
    CssPropertyWithConditionsVec::from_vec(v)
}

/// The small "customize quick access toolbar" chevron after the actions.
fn theme_menu_arrow(t: &QuickAccessTheme) -> CssPropertyWithConditionsVec {
    let mut v = vec![Cond::simple(P::const_font_size(StyleFontSize::const_px(12)))];
    cond_text_color_themed(&mut v, t, t.icon, system_palette::DARK_SECONDARY_TEXT);
    v.push(Cond::simple(P::const_margin_left(LayoutMarginLeft::const_px(1))));
    v.push(Cond::simple(P::const_margin_right(LayoutMarginRight::const_px(4))));
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_title(t: &QuickAccessTheme) -> CssPropertyWithConditionsVec {
    let mut v = vec![
        Cond::simple(P::const_flex_grow(LayoutFlexGrow::const_new(1))),
        Cond::simple(P::const_text_align(StyleTextAlign::Center)),
        Cond::simple(P::const_font_size(StyleFontSize::const_px(TITLE_PX))),
    ];
    cond_text_color_themed(&mut v, t, t.text, system_palette::DARK_TEXT);
    v.push(Cond::simple(P::user_select(StyleUserSelect::None)));
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_window_button(t: &QuickAccessTheme) -> CssPropertyWithConditionsVec {
    let mut v = Vec::new();
    push_row_center(&mut v);
    push_flat_button(&mut v, t);
    v.push(Cond::simple(P::const_justify_content(
        LayoutJustifyContent::Center,
    )));
    v.push(Cond::simple(P::const_width(LayoutWidth::const_px(
        WIN_BUTTON_W,
    ))));
    v.push(Cond::simple(P::const_height(LayoutHeight::const_px(
        BAR_HEIGHT,
    ))));
    CssPropertyWithConditionsVec::from_vec(v)
}

fn theme_window_icon(t: &QuickAccessTheme) -> CssPropertyWithConditionsVec {
    let mut v = vec![Cond::simple(P::const_font_size(StyleFontSize::const_px(
        WIN_ICON_PX,
    )))];
    cond_text_color_themed(&mut v, t, t.icon, system_palette::DARK_SECONDARY_TEXT);
    CssPropertyWithConditionsVec::from_vec(v)
}

/// APPENDED to the close button: the caption-red hover.
fn theme_close_button(t: &QuickAccessTheme) -> CssPropertyWithConditionsVec {
    // ROUND, because that is what the desktop draws. A close button's red is a
    // hover FILL behind a neutral glyph, and every current desktop draws that
    // fill as a circle - a full-height red rectangle in the corner of the
    // titlebar is the one detail that gives a hand-drawn titlebar away.
    // Half the bar height makes the fill as round as the button allows.
    let radius = PixelValue::px(BAR_HEIGHT as f32 / 2.0);
    let mut v: Vec<Cond> = Vec::new();
    // Hover, light AND dark, built by the theme module so the pair cannot be
    // split. The dark twin is the SAME colour, on purpose: the caption red is
    // the desktop's own colour for this one button and it stays red on a dark
    // desktop (Breeze and Windows alike), which is why it is a separate palette
    // field and never the ordinary hover fill. It is the one control on the
    // band whose hover is not page-neutral — see `themes::flat::hover_bg_both`
    // for the rule.
    v.extend(flat::hover_bg_both(t.close_hover_bg, t.close_hover_bg));
    // The round shape has no colour; its twin repeats the radius so that every
    // state rule on the band has a dark half.
    v.extend(flat::hover_radius_pair(radius));
    CssPropertyWithConditionsVec::from_vec(v)
}

// -- Style --

/// All part styles of the title band. Every part defaults to the the Office-2013-era look
/// look; replace any field for finer control (the same override API as
/// `super::ribbon::RibbonStyle`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct QuickAccessStyle {
    /// The palette this style bundle was derived from. Kept for consumers
    /// deriving matching custom parts.
    pub theme: QuickAccessTheme,
    /// The band itself (horizontal row).
    ///
    /// `None` means "no opinion": the part is derived from `theme` at
    /// render time. `Some` is an override the caller chose, and `Some(empty)` is
    /// a real answer - "no properties at all" - which the pre-filled field could
    /// not express.
    pub bar_style: OptionCssPropertyWithConditionsVec,
    /// Wrapper around the leading slot.
    ///
    /// `None` means "no opinion": the part is derived from `theme` at
    /// render time. `Some` is an override the caller chose, and `Some(empty)` is
    /// a real answer - "no properties at all" - which the pre-filled field could
    /// not express.
    pub leading_style: OptionCssPropertyWithConditionsVec,
    /// Container style injected into one quick-access `Button`.
    ///
    /// `None` means "no opinion": the part is derived from `theme` at
    /// render time. `Some` is an override the caller chose, and `Some(empty)` is
    /// a real answer - "no properties at all" - which the pre-filled field could
    /// not express.
    pub action_button_style: OptionCssPropertyWithConditionsVec,
    /// Icon style injected into the quick-access `Button`s.
    ///
    /// `None` means "no opinion": the part is derived from `theme` at
    /// render time. `Some` is an override the caller chose, and `Some(empty)` is
    /// a real answer - "no properties at all" - which the pre-filled field could
    /// not express.
    pub action_icon_style: OptionCssPropertyWithConditionsVec,
    /// The customize chevron after the quick-access actions.
    ///
    /// `None` means "no opinion": the part is derived from `theme` at
    /// render time. `Some` is an override the caller chose, and `Some(empty)` is
    /// a real answer - "no properties at all" - which the pre-filled field could
    /// not express.
    pub menu_arrow_style: OptionCssPropertyWithConditionsVec,
    /// The centered window title.
    ///
    /// `None` means "no opinion": the part is derived from `theme` at
    /// render time. `Some` is an override the caller chose, and `Some(empty)` is
    /// a real answer - "no properties at all" - which the pre-filled field could
    /// not express.
    pub title_style: OptionCssPropertyWithConditionsVec,
    /// Container style injected into the window `Button`s.
    ///
    /// `None` means "no opinion": the part is derived from `theme` at
    /// render time. `Some` is an override the caller chose, and `Some(empty)` is
    /// a real answer - "no properties at all" - which the pre-filled field could
    /// not express.
    pub window_button_style: OptionCssPropertyWithConditionsVec,
    /// Icon style injected into the window `Button`s.
    ///
    /// `None` means "no opinion": the part is derived from `theme` at
    /// render time. `Some` is an override the caller chose, and `Some(empty)` is
    /// a real answer - "no properties at all" - which the pre-filled field could
    /// not express.
    pub window_icon_style: OptionCssPropertyWithConditionsVec,
    /// APPENDED to the close `Button` (caption-red hover).
    ///
    /// `None` means "no opinion": the part is derived from `theme` at
    /// render time. `Some` is an override the caller chose, and `Some(empty)` is
    /// a real answer - "no properties at all" - which the pre-filled field could
    /// not express.
    pub close_button_style: OptionCssPropertyWithConditionsVec,
}

impl QuickAccessStyle {
    /// The the Office-2013-era look look (white band, gray glyphs) - the default.
    #[must_use]
    pub const fn office_2013() -> Self {
        Self::from_theme(QuickAccessTheme::office_2013())
    }

    /// Every part style, derived from the OS theme - see
    /// `QuickAccessTheme::from_system`. Takes the style by value (FFI
    /// constructor convention).
    ///
    /// # Arguments
    ///
    /// * `style` - Style parameter (`SystemStyle`, passed as `SystemStyle`).
    ///
    /// # Returns
    ///
    /// A new `QuickAccessStyle` instance initialized via `from_system` (for example `QuickAccessStyle::from_system(...)`).
    #[must_use]
    pub fn from_system(style: SystemStyle) -> Self {
        Self::from_theme(QuickAccessTheme::from_system(style))
    }

    /// Derives every part style from the given palette. Pair with `QuickAccessTheme.from_system` to take the desktop's neutrals and then re-assert an app's own brand colors.
    ///
    /// # Arguments
    ///
    /// * `theme` - Theme parameter (`QuickAccessTheme`, passed as `QuickAccessTheme`).
    ///
    /// # Returns
    ///
    /// A new `QuickAccessStyle` instance initialized via `from_theme` (for example `QuickAccessStyle::from_theme(...)`).
    #[must_use]
    pub const fn from_theme(theme: QuickAccessTheme) -> Self {
        Self {
            theme,
            bar_style: OptionCssPropertyWithConditionsVec::None,
            leading_style: OptionCssPropertyWithConditionsVec::None,
            action_button_style: OptionCssPropertyWithConditionsVec::None,
            action_icon_style: OptionCssPropertyWithConditionsVec::None,
            menu_arrow_style: OptionCssPropertyWithConditionsVec::None,
            title_style: OptionCssPropertyWithConditionsVec::None,
            window_button_style: OptionCssPropertyWithConditionsVec::None,
            window_icon_style: OptionCssPropertyWithConditionsVec::None,
            close_button_style: OptionCssPropertyWithConditionsVec::None,
        }
    }

    /// The `bar_style` this bundle renders with: the caller's override if there is
    /// one, else derived from `theme`.
    #[must_use]
    pub fn resolved_bar_style(&self) -> CssPropertyWithConditionsVec {
        self.bar_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_bar(&self.theme))
    }

    /// The `leading_style` this bundle renders with: the caller's override if there is
    /// one, else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_leading_style(&self) -> CssPropertyWithConditionsVec {
        self.leading_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_leading(&self.theme))
    }

    /// The `action_button_style` this bundle renders with: the caller's override if there is
    /// one, else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_action_button_style(&self) -> CssPropertyWithConditionsVec {
        self.action_button_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_action_button(&self.theme))
    }

    /// The `action_icon_style` this bundle renders with: the caller's override if there is
    /// one, else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_action_icon_style(&self) -> CssPropertyWithConditionsVec {
        self.action_icon_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_action_icon(&self.theme))
    }

    /// The `menu_arrow_style` this bundle renders with: the caller's override if there is
    /// one, else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_menu_arrow_style(&self) -> CssPropertyWithConditionsVec {
        self.menu_arrow_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_menu_arrow(&self.theme))
    }

    /// The `title_style` this bundle renders with: the caller's override if there is
    /// one, else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_title_style(&self) -> CssPropertyWithConditionsVec {
        self.title_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_title(&self.theme))
    }

    /// The `window_button_style` this bundle renders with: the caller's override if there is
    /// one, else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_window_button_style(&self) -> CssPropertyWithConditionsVec {
        self.window_button_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_window_button(&self.theme))
    }

    /// The `window_icon_style` this bundle renders with: the caller's override if there is
    /// one, else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_window_icon_style(&self) -> CssPropertyWithConditionsVec {
        self.window_icon_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_window_icon(&self.theme))
    }

    /// The `close_button_style` this bundle renders with: the caller's override if there is
    /// one, else derived from [`Self::theme`].
    #[must_use]
    pub fn resolved_close_button_style(&self) -> CssPropertyWithConditionsVec {
        self.close_button_style
            .clone()
            .into_option()
            .unwrap_or_else(|| theme_close_button(&self.theme))
    }
}

impl Default for QuickAccessStyle {
    fn default() -> Self {
        Self::office_2013()
    }
}

// -- Data model --

/// One icon action on the band (quick-access or trailing).
#[derive(Debug, Clone)]
#[repr(C)]
pub struct QuickAccessAction {
    /// Icon name, resolved through the registered icon provider.
    pub icon: AzString,
    /// Optional click handler; without one the action is inert.
    pub on_click: OptionButtonOnClick,
}

impl QuickAccessAction {
    /// Creates an inert action with the given icon name.
    ///
    /// # Arguments
    ///
    /// * `icon` - Icon string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `QuickAccessAction` instance ready for configuration or use.
    #[must_use]
    pub fn new(icon: AzString) -> Self {
        Self {
            icon,
            on_click: None.into(),
        }
    }

    /// Sets the click callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_click` - Callback of type `ButtonOnClickCallback` invoked by `QuickAccessAction::set_on_click` (`ButtonOnClickCallback` callback wrapper).
    pub fn set_on_click<C: Into<super::button::ButtonOnClickCallback>>(
        &mut self,
        data: RefAny,
        on_click: C,
    ) {
        self.on_click = Some(super::button::ButtonOnClick {
            refany: data,
            callback: on_click.into(),
        })
        .into();
    }

    /// Builder method: sets the click callback and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_click` - Callback of type `ButtonOnClickCallback` invoked by `QuickAccessAction::with_on_click` (`ButtonOnClickCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `QuickAccessAction` with `on click` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_click<C: Into<super::button::ButtonOnClickCallback>>(
        mut self,
        data: RefAny,
        on_click: C,
    ) -> Self {
        self.set_on_click(data, on_click);
        self
    }
}

impl_option!(
    QuickAccessAction,
    OptionQuickAccessAction,
    copy = false,
    [Debug, Clone]
);
impl_vec!(
    QuickAccessAction,
    QuickAccessActionVec,
    QuickAccessActionVecDestructor,
    QuickAccessActionVecDestructorType,
    QuickAccessActionVecSlice,
    OptionQuickAccessAction
);
impl_vec_clone!(
    QuickAccessAction,
    QuickAccessActionVec,
    QuickAccessActionVecDestructor
);
impl_vec_debug!(QuickAccessAction, QuickAccessActionVec);
impl_vec_mut!(QuickAccessAction, QuickAccessActionVec);

/// Top-level title band: leading slot, quick-access actions, customize
/// arrow, centered title, trailing actions and the window buttons.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct QuickAccessBar {
    /// All part styles (defaults to the the Office-2013-era look look).
    pub style: QuickAccessStyle,

    /// Optional leading content (office-2013: the app logo square).
    pub leading: OptionDom,

    /// Optional minimize handler.
    pub on_minimize: OptionButtonOnClick,

    /// Optional maximize/restore handler.
    pub on_maximize: OptionButtonOnClick,

    /// Optional close handler.
    pub on_close: OptionButtonOnClick,

    /// The centered window title ("Document1 - `AzWriter`").
    pub title: AzString,

    /// Quick-access actions (office-2013: save / undo / redo).
    pub actions: QuickAccessActionVec,

    /// Actions between the title and the window buttons (office-2013: help,
    /// ribbon display options).
    pub trailing_actions: QuickAccessActionVec,

    /// Renders the "customize quick access toolbar" chevron.
    pub show_menu_arrow: bool,

    /// Renders the minimize window button.
    pub show_minimize: bool,

    /// Renders the maximize/restore window button.
    pub show_maximize: bool,

    /// Renders the close window button.
    pub show_close: bool,

    /// Safe-area inset above the band, in logical px.
    ///
    /// On a phone the status bar (or a notch) occupies the top of the window,
    /// and a band drawn at y=0 renders UNDER the clock. Padding alone cannot
    /// fix that: the band root carries a FIXED `height: BAR_HEIGHT`, so
    /// `padding-top` squashes 28px of content into what is left rather than
    /// moving it down. That was measured - a padding-only attempt left first
    /// content on the same pixel row.
    ///
    /// So the inset ADDS to the band height and pads by the same amount: the
    /// content box stays exactly `BAR_HEIGHT` tall and the band grows upward
    /// into the status bar, which is also what makes the band's own background
    /// colour fill the notch area instead of leaving a gap.
    ///
    /// Feed it from `CallbackInfo::get_safe_area_insets().top`, via
    /// `PixelValue::to_pixels_absolute()`. `0.0` (the default) is exactly the
    /// old behaviour, so desktop callers need change nothing.
    pub top_inset: f32,

    /// The widget theme, or `None` to follow the app theme
    /// (`AppConfig::with_theme`). Flat is the Office look `style`
    /// describes; flora lays flora's recessed band and paper keys on the same
    /// metrics. A part the caller set in `style` wins in either theme.
    pub theme: OptionUiTheme,
}

// -- CSS classes --

static CLS_QAB: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-quick-access",
))];
static CLS_LEADING: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-quick-access-leading",
))];
static CLS_TITLE: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-quick-access-title",
))];

// -- Constructors / builders --

impl QuickAccessBar {
    /// Creates a band with the given title, no actions and all three
    /// window buttons, in the the Office-2013-era look style.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `QuickAccessBar` instance ready for configuration or use.
    #[must_use]
    pub fn new(title: AzString) -> Self {
        Self {
            leading: None.into(),
            actions: QuickAccessActionVec::from_vec(Vec::new()),
            show_menu_arrow: false,
            title,
            trailing_actions: QuickAccessActionVec::from_vec(Vec::new()),
            show_minimize: true,
            show_maximize: true,
            show_close: true,
            on_minimize: None.into(),
            on_maximize: None.into(),
            on_close: None.into(),
            style: QuickAccessStyle::office_2013(),
            top_inset: 0.0,
            theme: OptionUiTheme::None,
        }
    }

    /// Pick the widget theme: the band and its buttons keep this look
    /// whatever the app theme is. Unset (`None`), the band follows the app
    /// theme (`AppConfig::with_theme`, flat by default).
    pub const fn set_theme(&mut self, theme: UiTheme) {
        self.theme = OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[must_use]
    pub const fn with_theme(mut self, theme: UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Sets the safe-area inset above the band - see `top_inset`.
    #[must_use]
    pub const fn with_top_inset(mut self, top_inset: f32) -> Self {
        self.top_inset = top_inset;
        self
    }

    /// The the Office-2013-era look band: save / undo / redo quick-access actions (inert
    /// until callbacks are set), the customize chevron, and help before the
    /// window buttons.
    ///
    /// # Arguments
    ///
    /// * `title` - Human-readable title string (for example `"Preferences"`).
    ///
    /// # Returns
    ///
    /// A new `QuickAccessBar` instance initialized via `office_2013` (for example `QuickAccessBar::office_2013(...)`).
    #[must_use]
    pub fn office_2013(title: AzString) -> Self {
        let mut band = Self::new(title);
        band.actions = QuickAccessActionVec::from_vec(vec![
            QuickAccessAction::new(AzString::from_const_str("save")),
            QuickAccessAction::new(AzString::from_const_str("undo")),
            QuickAccessAction::new(AzString::from_const_str("redo")),
        ]);
        band.show_menu_arrow = true;
        band.trailing_actions = QuickAccessActionVec::from_vec(vec![QuickAccessAction::new(
            AzString::from_const_str("help_outline"),
        )]);
        band
    }

    /// Builder method: sets the leading content.
    #[must_use]
    pub fn with_leading(mut self, leading: Dom) -> Self {
        self.leading = Some(leading).into();
        self
    }

    /// Builder method: replaces the quick-access actions.
    #[must_use]
    pub fn with_actions(mut self, actions: QuickAccessActionVec) -> Self {
        self.actions = actions;
        self
    }

    /// Builder method: replaces the trailing actions.
    #[must_use]
    pub fn with_trailing_actions(mut self, trailing_actions: QuickAccessActionVec) -> Self {
        self.trailing_actions = trailing_actions;
        self
    }

    /// Builder method: replaces the style bundle.
    #[must_use]
    pub fn with_style(mut self, style: QuickAccessStyle) -> Self {
        self.style = style;
        self
    }

    /// Renders the band in its theme: a pinned theme is that look; no theme
    /// follows the app theme (both looks in one tree, each inside its
    /// `@theme(<name>)` block, in the structure of the theme the DOM is built
    /// for).
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `QuickAccessBar::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        match self.theme.into_option() {
            Some(theme) => self.build_in(theme),
            None => crate::widgets::themes::theme_blocks::follow_app_theme(
                self,
                Self::flat_look,
                Self::flora_look,
            ),
        }
    }

    /// The band in the flat look (a `follow_app_theme` builder).
    fn flat_look(self) -> Dom {
        self.build_in(UiTheme::Flat)
    }

    /// The band in the flora look (a `follow_app_theme` builder).
    fn flora_look(self) -> Dom {
        self.build_in(UiTheme::Flora)
    }

    /// The band in exactly `theme`'s look: flat is the palette's own parts;
    /// flora fills every part the caller left `None` with flora's paint on
    /// the same geometry (`themes::flora::quick_access_style`). Its buttons
    /// are built in that look too, and the root carries the theme marker.
    fn build_in(mut self, theme: UiTheme) -> Dom {
        if theme == UiTheme::Flora {
            self.style = crate::widgets::themes::flora::quick_access_style(self.style);
        }
        let Self {
            leading,
            actions,
            show_menu_arrow,
            title,
            trailing_actions,
            show_minimize,
            show_maximize,
            show_close,
            on_minimize,
            on_maximize,
            on_close,
            style,
            top_inset,
            // The look to build is `theme`: the field is the caller's pin,
            // already resolved by `dom`.
            theme: _,
        } = self;

        // Every part resolved up front: the resolvers borrow `&style`, and
        // `bar_style` is moved out of it at the end of this function.
        let part_bar = style.resolved_bar_style();
        let part_leading = style.resolved_leading_style();
        let part_action_button = style.resolved_action_button_style();
        let part_menu_arrow = style.resolved_menu_arrow_style();
        let part_title = style.resolved_title_style();
        let part_window_button = style.resolved_window_button_style();
        let part_close_button = style.resolved_close_button_style();

        let mut children: Vec<Dom> = Vec::with_capacity(actions.len() + 8);

        if let Some(lead) = leading.into_option() {
            children.push(
                Dom::create_div()
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(CLS_LEADING))
                    .with_css_props(part_leading)
                    .with_children(DomVec::from_vec(vec![lead])),
            );
        }

        for action in actions.into_library_owned_vec() {
            children.push(action_button(action, &part_action_button, &style, theme));
        }

        if show_menu_arrow {
            children.push(
                Dom::create_icon(AzString::from_const_str("arrow_drop_down"))
                    .with_css_props(part_menu_arrow),
            );
        }

        children.push(
            crate::widgets::widget_p_with_text(title)
                .with_ids_and_classes(IdOrClassVec::from_const_slice(CLS_TITLE))
                .with_css_props(part_title),
        );

        for action in trailing_actions.into_library_owned_vec() {
            children.push(action_button(action, &part_window_button, &style, theme));
        }

        // The window controls come from the DESKTOP's icon theme first
        // (`system:` = the pack the shell fills from the user's icon theme -
        // Breeze, Adwaita, whatever is installed), with the bundled Material
        // glyph as the fallback for a desktop that provides none. A bar that
        // draws its own titlebar and then paints Material chevrons next to
        // the session's real windows is the one detail that gives client-side
        // decoration away; the same chain the CSD titlebar widget uses
        // (`super::titlebar`) keeps them identical.
        // A control with no app callback still has to WORK. These three do one
        // window-state thing each, identically in every app, and a bar that
        // draws them and then does nothing when they are clicked is worse than
        // one that draws none - which is what this band was: `on_minimize` and
        // friends default to `None`, so AzWriter's window buttons were
        // decorative. The default is the titlebar widget's own callback, so
        // the two bars behave identically as well as looking identical.
        if show_minimize {
            children.push(window_button(
                AzString::from_const_str("system:window-minimize,minimize"),
                OptionDom::None,
                part_window_button.clone(),
                &style,
                or_default(on_minimize, titlebar::callbacks::csd_minimize),
                theme,
            ));
        }
        if show_maximize {
            children.push(window_button(
                AzString::from_const_str("system:window-maximize,crop_square"),
                // The glyph depends on the LIVE window frame, so it is a view
                // that re-renders in place rather than a fixed picture - see
                // `titlebar::maximize_icon_view`. The `icon` above stays as the
                // accessible name; the click stays on the BUTTON, which is the
                // only box that covers the whole control (the view cannot be
                // made to - see the sizing note in `maximize_icon_view`).
                OptionDom::Some(titlebar::maximize_icon_view(
                    AzString::from_const_str("system:window-maximize,crop_square"),
                    AzString::from_const_str("system:window-restore,filter_none"),
                    style.resolved_window_icon_style(),
                )),
                part_window_button.clone(),
                &style,
                or_default(on_maximize, titlebar::callbacks::csd_maximize),
                theme,
            ));
        }
        if show_close {
            children.push(window_button(
                AzString::from_const_str("system:titlebar-close,system:window-close,close"),
                OptionDom::None,
                merged_style(&part_window_button, &part_close_button),
                &style,
                or_default(on_close, titlebar::callbacks::csd_close),
                theme,
            ));
        }

        // The safe-area inset is applied HERE, not in `theme_bar`, because it
        // is a property of the WINDOW (which notch, which orientation) and not
        // of the theme - two bands with the same look can need different
        // insets, and `QuickAccessStyle` is shared and cached.
        //
        // Appending overrides the height `theme_bar` already pushed: later
        // declarations win, which is the same mechanism `merged_style` relies
        // on to let the close button restyle the window button above it.
        let bar_style = if top_inset > 0.0 {
            let mut props = part_bar.as_ref().to_vec();
            props.push(Cond::simple(P::const_height(LayoutHeight::px(
                BAR_HEIGHT as f32 + top_inset,
            ))));
            props.push(Cond::simple(P::const_padding_top(LayoutPaddingTop {
                inner: PixelValue::px(top_inset),
            })));
            CssPropertyWithConditionsVec::from_vec(props)
        } else {
            part_bar
        };

        Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(vec![
                CLS_QAB[0].clone(),
                style_kit::marker(theme),
            ]))
            .with_css_props(bar_style)
            .with_children(DomVec::from_vec(children))
    }
}

impl Default for QuickAccessBar {
    fn default() -> Self {
        Self::new(AzString::from_const_str(""))
    }
}

impl From<QuickAccessBar> for Dom {
    fn from(q: QuickAccessBar) -> Self {
        q.dom()
    }
}

// -- DOM builders --

fn merged_style(
    base: &CssPropertyWithConditionsVec,
    extra: &CssPropertyWithConditionsVec,
) -> CssPropertyWithConditionsVec {
    crate::widgets::themes::theme_blocks::stack_parts(base, extra)
}

/// Expands one action to the existing [`Button`] widget with the given
/// container style injected, built in the band's theme: the button is part
/// of the band's look.
fn action_button(
    action: QuickAccessAction,
    container: &CssPropertyWithConditionsVec,
    style: &QuickAccessStyle,
    theme: UiTheme,
) -> Dom {
    let mut b = Button::create(AzString::from_const_str(""));
    b.icon = action.icon;
    b.container_style = OptionCssPropertyWithConditionsVec::Some(container.clone());
    b.icon_style = OptionCssPropertyWithConditionsVec::Some(style.resolved_action_icon_style());
    b.on_click = action.on_click;
    b.set_theme(theme);
    b.dom()
}

/// One window control, built in the band's theme (see [`action_button`]).
fn window_button(
    icon: AzString,
    icon_dom: OptionDom,
    container: CssPropertyWithConditionsVec,
    style: &QuickAccessStyle,
    on_click: OptionButtonOnClick,
    theme: UiTheme,
) -> Dom {
    let mut b = Button::create(AzString::from_const_str(""));
    b.icon = icon;
    b.icon_dom = icon_dom;
    b.container_style = OptionCssPropertyWithConditionsVec::Some(container);
    b.icon_style = OptionCssPropertyWithConditionsVec::Some(style.resolved_window_icon_style());
    b.on_click = on_click;
    b.set_theme(theme);
    b.dom()
}

/// The app's callback if it set one, otherwise the shared window-control
/// default. Takes the default as a plain `fn` so a control needs no `RefAny`
/// of its own: these callbacks read the window state and write it back.
fn or_default(
    supplied: OptionButtonOnClick,
    fallback: super::button::ButtonOnClickCallbackType,
) -> OptionButtonOnClick {
    if supplied.is_some() {
        return supplied;
    }
    OptionButtonOnClick::Some(super::button::ButtonOnClick {
        refany: RefAny::new(()),
        callback: fallback.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // ------------------------------------------------------------------
    // Constructors and invariants
    // ------------------------------------------------------------------

    /// The window controls must ask the DESKTOP first and fall back to the
    /// bundled glyph - the same chain the CSD titlebar uses. Asserted as a
    /// CHAIN, not as a literal name: pinning one icon name is how this last
    /// broke, and an unresolved icon renders as an empty div rather than
    /// failing loudly.
    #[test]
    fn the_window_controls_ask_the_desktop_icon_theme_first() {
        let dom = QuickAccessBar::new(AzString::from("t")).dom();
        let mut icons: Vec<String> = collect_icon_names(&dom);
        // The maximize control's glyph is a VIEW, because it depends on the
        // live window frame - so its chain is what the view DRAWS, not what
        // the tree contains. Both states are asserted in
        // `the_maximize_control_draws_restore_when_the_window_is_maximized`;
        // here it joins the chain check like the other two.
        icons.push(
            super::super::titlebar::glyph_drawn_by_view(
                maximize_view(&dom),
                azul_core::window::WindowFrame::Normal,
            )
            .expect("the maximize control draws an icon"),
        );
        for (system, fallback) in [
            ("system:window-minimize", "minimize"),
            ("system:window-maximize", "crop_square"),
            ("system:titlebar-close", "close"),
        ] {
            let chain = icons
                .iter()
                .find(|i| i.starts_with(system))
                .unwrap_or_else(|| panic!("no window button asks for {system}; got {icons:?}"));
            let mut parts = chain.split(',');
            assert_eq!(
                parts.next(),
                Some(system),
                "the desktop's icon must come FIRST in the chain"
            );
            assert!(
                parts.any(|p| p == fallback),
                "{chain} must fall back to the bundled {fallback} glyph"
            );
        }
    }

    /// The maximize control's icon view inside a rendered band.
    fn maximize_view(dom: &Dom) -> &Dom {
        fn walk<'a>(node: &'a Dom, out: &mut Option<&'a Dom>) {
            if matches!(
                node.root.get_node_type(),
                azul_core::dom::NodeType::VirtualView
            ) && out.is_none()
            {
                *out = Some(node);
            }
            for c in node.children.as_ref() {
                walk(c, out);
            }
        }
        let mut found = None;
        walk(dom, &mut found);
        found.expect("the band renders a maximize icon view")
    }

    #[test]
    fn the_maximize_control_draws_restore_when_the_window_is_maximized() {
        use azul_core::window::WindowFrame;
        let dom = QuickAccessBar::new(AzString::from("t")).dom();
        let view = maximize_view(&dom);
        assert_eq!(
            super::super::titlebar::glyph_drawn_by_view(view, WindowFrame::Normal).as_deref(),
            Some("system:window-maximize,crop_square")
        );
        assert_eq!(
            super::super::titlebar::glyph_drawn_by_view(view, WindowFrame::Maximized).as_deref(),
            Some("system:window-restore,filter_none")
        );
    }

    #[test]
    fn the_window_controls_work_without_the_app_wiring_them() {
        // They did nothing at all before: `on_minimize`/`on_maximize`/
        // `on_close` default to None, and AzWriter never set them, so the
        // band's window buttons were decorative. Each now falls back to the
        // titlebar widget's own callback, which is the same behaviour the
        // auto-injected bar has.
        let dom = QuickAccessBar::new(AzString::from("t")).dom();
        let mut with_callbacks = 0usize;
        fn walk(node: &Dom, n: &mut usize) {
            if !node.root.get_callbacks().as_ref().is_empty() {
                *n += 1;
            }
            for c in node.children.as_ref() {
                walk(c, n);
            }
        }
        walk(&dom, &mut with_callbacks);
        assert!(
            with_callbacks >= 3,
            "minimize, maximize and close must each carry a callback, found {with_callbacks}"
        );
    }

    /// Every icon name in a DOM tree, in document order.
    fn collect_icon_names(dom: &Dom) -> Vec<String> {
        fn walk(node: &Dom, out: &mut Vec<String>) {
            if let azul_core::dom::NodeType::Icon(icon) = node.root.get_node_type() {
                out.push(icon.as_str().to_string());
            }
            for child in node.children.as_ref() {
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        walk(dom, &mut out);
        out
    }

    #[test]
    fn from_system_with_no_reported_colors_falls_back_to_office_2013() {
        // SystemStyle::default() may pre-fill platform colors; the fallback
        // contract is about a system that reports NO colors at all.
        let mut sys = azul_css::system::SystemStyle::default();
        sys.colors = azul_css::system::SystemColors::default();
        sys.metrics.titlebar = azul_css::system::TitlebarMetrics::default();
        assert_eq!(
            QuickAccessTheme::from_system(sys.clone()),
            QuickAccessTheme::office_2013()
        );
        assert_eq!(
            QuickAccessStyle::from_system(sys),
            QuickAccessStyle::office_2013()
        );
    }

    #[test]
    fn from_system_prefers_the_os_titlebar_colours_over_the_window_palette() {
        let header = ColorU {
            r: 61,
            g: 174,
            b: 233,
            a: 255,
        };
        let window_bg = ColorU {
            r: 239,
            g: 240,
            b: 241,
            a: 255,
        };
        let mut sys = azul_css::system::SystemStyle::default();
        sys.colors = azul_css::system::SystemColors::default();
        sys.metrics.titlebar = azul_css::system::TitlebarMetrics::default();
        sys.colors.window_background = Some(window_bg).into();

        // Window background only: the band takes it.
        assert_eq!(QuickAccessTheme::from_system(sys.clone()).bg, window_bg);

        // A reported HEADER colour outranks it — the band is the titlebar.
        sys.metrics.titlebar.background_active = Some(header).into();
        assert_eq!(QuickAccessTheme::from_system(sys).bg, header);
    }

    #[test]
    fn from_system_keeps_the_close_hover_out_of_the_ordinary_hover_fill() {
        let hover = ColorU {
            r: 1,
            g: 2,
            b: 3,
            a: 255,
        };
        let mut sys = azul_css::system::SystemStyle::default();
        sys.colors = azul_css::system::SystemColors::default();
        sys.metrics.titlebar = azul_css::system::TitlebarMetrics::default();
        sys.metrics.titlebar.button_hover_background = Some(hover).into();

        let t = QuickAccessTheme::from_system(sys);
        assert_eq!(t.hover_bg, hover);
        assert_eq!(
            t.close_hover_bg,
            QuickAccessTheme::office_2013().close_hover_bg,
            "the close button keeps its own colour: a desktop that reports a button hover but no \
             close hover must NOT paint the close button in the ordinary fill"
        );
    }

    #[test]
    fn quick_access_new_has_no_actions_and_all_window_buttons() {
        let q = QuickAccessBar::new(AzString::from("t"));
        assert_eq!(q.actions.len(), 0);
        assert_eq!(q.trailing_actions.len(), 0);
        assert!(!q.show_menu_arrow);
        assert!(q.show_minimize && q.show_maximize && q.show_close);
        assert_eq!(q.style, QuickAccessStyle::office_2013());
    }

    #[test]
    fn quick_access_office_2013_has_save_undo_redo_and_help() {
        let q = QuickAccessBar::office_2013(AzString::from("Document1 - AzWriter"));
        let icons: Vec<&str> = q
            .actions
            .as_slice()
            .iter()
            .map(|a| a.icon.as_str())
            .collect();
        assert_eq!(icons, ["save", "undo", "redo"]);
        assert!(q.show_menu_arrow);
        assert_eq!(q.trailing_actions.len(), 1);
    }

    #[test]
    fn quick_access_style_default_is_office_2013() {
        assert_eq!(QuickAccessStyle::default(), QuickAccessStyle::office_2013());
    }

    // ------------------------------------------------------------------
    // DOM shape
    // ------------------------------------------------------------------

    #[test]
    fn dom_renders_actions_arrow_title_trailing_and_window_buttons_in_order() {
        let dom = QuickAccessBar::office_2013(AzString::from("t")).dom();
        // 3 actions + arrow + title + 1 trailing + min + max + close
        assert_eq!(dom.children.as_ref().len(), 9);
    }

    #[test]
    fn dom_without_window_buttons_renders_title_only() {
        let mut q = QuickAccessBar::new(AzString::from("t"));
        q.show_minimize = false;
        q.show_maximize = false;
        q.show_close = false;
        let dom = q.dom();
        assert_eq!(dom.children.as_ref().len(), 1);
    }

    // ------------------------------------------------------------------
    // Safe-area inset (10c-v-a)
    // ------------------------------------------------------------------

    /// Pulls the last `height` and `padding-top` the bar root declares, which
    /// is what the cascade resolves to: later declarations win, the mechanism
    /// `merged_style` already relies on.
    fn bar_height_and_padding_top(dom: &Dom) -> (Option<f32>, Option<f32>) {
        let mut height = None;
        let mut padding = None;
        for (p, _) in dom.root.style.iter_inline_properties() {
            match p {
                P::Height(v) => {
                    if let Some(LayoutHeight::Px(px)) = v.get_property() {
                        height = Some(px.number.get());
                    }
                }
                P::PaddingTop(v) => {
                    if let Some(pt) = v.get_property() {
                        padding = Some(pt.inner.number.get());
                    }
                }
                _ => {}
            }
        }
        (height, padding)
    }

    /// THE regression this closes. A padding-only fix was tried and measured:
    /// it moved nothing, because the band root carries a fixed
    /// `height: BAR_HEIGHT`, so padding squashes the content instead of
    /// displacing it. The inset must ADD to the height by the same amount it
    /// pads, leaving the content box exactly `BAR_HEIGHT` tall.
    #[test]
    fn the_top_inset_grows_the_band_so_the_content_box_stays_bar_height() {
        let inset = 24.0_f32;
        let dom = QuickAccessBar::new(AzString::from("t"))
            .with_top_inset(inset)
            .dom();
        let (height, padding) = bar_height_and_padding_top(&dom);

        let height = height.expect("the band must declare a height");
        let padding = padding.expect("the band must declare a top padding");
        assert!(
            (height - (BAR_HEIGHT as f32 + inset)).abs() < 0.001,
            "height {height} should be BAR_HEIGHT + inset"
        );
        assert!(
            (padding - inset).abs() < 0.001,
            "padding-top {padding} should equal the inset"
        );
        assert!(
            ((height - padding) - BAR_HEIGHT as f32).abs() < 0.001,
            "content box is {} tall, must stay BAR_HEIGHT ({BAR_HEIGHT}) - this is exactly the \
             padding-only attempt that squashed the band",
            height - padding
        );
    }

    /// Desktop has no notch and must be byte-identical to before the field
    /// existed - no extra declarations, no changed height.
    #[test]
    fn a_zero_inset_changes_nothing() {
        let plain = QuickAccessBar::new(AzString::from("t")).dom();
        let zeroed = QuickAccessBar::new(AzString::from("t"))
            .with_top_inset(0.0)
            .dom();
        assert_eq!(
            plain.root.style.iter_inline_properties().count(),
            zeroed.root.style.iter_inline_properties().count(),
            "a zero inset must not append declarations"
        );
        let (h, _) = bar_height_and_padding_top(&plain);
        assert_eq!(h, Some(BAR_HEIGHT as f32));
    }

    /// The default has to be the desktop behaviour, or every existing caller
    /// silently gains a band that is taller than it asked for.
    #[test]
    fn the_default_inset_is_zero() {
        assert_eq!(QuickAccessBar::default().top_inset, 0.0);
        assert_eq!(QuickAccessBar::new(AzString::from("t")).top_inset, 0.0);
        assert_eq!(
            QuickAccessBar::office_2013(AzString::from("t")).top_inset,
            0.0
        );
    }

    #[test]
    fn dom_wraps_the_leading_slot_first() {
        let q = QuickAccessBar::new(AzString::from("t")).with_leading(Dom::create_div());
        let dom = q.dom();
        let first = &dom.children.as_ref()[0];
        let classes = first.root.get_ids_and_classes();
        assert!(classes.as_ref().iter().any(|c| match c {
            Class(s) => s.as_str().contains("quick-access-leading"),
            IdOrClass::Id(_) => false,
        }));
    }
}

/// The title band's flora look (W5a): flora's recessed desk band, the title
/// in flora's intro ink, keys that are bare paper until the pointer lifts
/// them, a close key that warms to clay - on exactly the flat band's metrics.
#[cfg(test)]
mod flora_tests {
    use azul_css::{
        dynamic_selector::{DynamicSelector, PseudoStateType, ThemeCondition},
        props::property::CssPropertyType,
    };

    use super::*;
    use crate::widgets::themes::{flora, theme_checks as tc};

    /// The Office band: save / undo / redo, the customize chevron, the
    /// title, help, and the three window controls.
    fn band(theme: UiTheme) -> Dom {
        QuickAccessBar::office_2013(AzString::from("Document1 - AzWriter"))
            .with_theme(theme)
            .dom()
    }

    /// `node`'s background in the light or dark mode and `state` (`None`: at
    /// rest), as its layers.
    fn face(node: &Dom, dark: bool, state: Option<PseudoStateType>) -> Vec<StyleBackgroundContent> {
        tc::resolve(node, CssPropertyType::BackgroundContent, dark, state)
            .map(|p| tc::bg_layers(&p))
            .unwrap_or_default()
    }

    fn fill(color: ColorU) -> Vec<StyleBackgroundContent> {
        vec![StyleBackgroundContent::Color(color)]
    }

    /// The band's keys in tree order: save, undo, redo, help, minimize,
    /// maximize, close.
    fn keys(dom: &Dom) -> Vec<&Dom> {
        tc::find_all(dom, "__azul-native-button")
    }

    #[test]
    fn a_flora_title_band_is_flora_s_recessed_desk_with_the_title_in_intro_ink() {
        let dom = band(UiTheme::Flora);
        let title = tc::find(&dom, "__azul-native-quick-access-title").expect("a title");
        for (dark, desk, intro) in [
            (false, flora::LIGHT_DESK, flora::LIGHT_INTRO),
            (true, flora::DARK_DESK, flora::DARK_INTRO),
        ] {
            assert_eq!(face(&dom, dark, None), fill(desk), "the band (dark: {dark})");
            assert_eq!(tc::text_color(title, dark), Some(intro), "the title (dark: {dark})");
        }
    }

    #[test]
    fn flora_band_keys_are_bare_paper_that_lift_under_the_pointer_and_ring_on_focus() {
        let dom = band(UiTheme::Flora);
        let keys = keys(&dom);
        assert_eq!(keys.len(), 7);
        let save_glyph = &keys[0].children.as_ref()[0];
        for (dark, hover, icon) in [
            (false, flora::HOVER_FACE_LIGHT, flora::LIGHT_ICON),
            (true, flora::HOVER_FACE_DARK, flora::DARK_ICON),
        ] {
            assert_eq!(tc::text_color(save_glyph, dark), Some(icon), "glyph ink (dark: {dark})");
            for key in &keys[..6] {
                assert_eq!(face(key, dark, None), fill(ColorU::TRANSPARENT));
                assert_eq!(face(key, dark, Some(PseudoStateType::Hover)), vec![hover.clone()]);
            }
            for key in &keys {
                assert!(tc::has_focus_ring(key, dark), "every key is ringed (dark: {dark})");
            }
        }
    }

    #[test]
    fn the_flora_close_key_warms_to_clay_under_the_pointer() {
        let dom = band(UiTheme::Flora);
        let close = *keys(&dom).last().expect("a close key");
        assert_eq!(face(close, false, None), fill(ColorU::TRANSPARENT));
        assert_eq!(
            face(close, false, Some(PseudoStateType::Hover)),
            fill(flora::STONE_CLAY.soft),
            "clay's soft wash by day"
        );
        assert_eq!(
            face(close, true, Some(PseudoStateType::Hover)),
            fill(flora::STONE_CLAY.deep),
            "clay's deep by night"
        );
    }

    #[test]
    fn the_flora_title_band_keeps_every_theme_invariant() {
        tc::assert_theme_invariants("flora quick access band", &band(UiTheme::Flora));
    }

    /// Flora repaints the band; it does not re-measure it (the 28px band and
    /// the 34px window controls are the flat band's numbers).
    #[test]
    fn a_flora_title_band_keeps_every_metric_of_the_flat_one() {
        let moved = flora::chrome_metric_findings(&band(UiTheme::Flat), &band(UiTheme::Flora));
        assert!(moved.is_empty(), "the flora band moves:\n  {}", moved.join("\n  "));
    }

    #[test]
    fn a_pinned_title_band_builds_its_keys_in_its_theme() {
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let marker = match theme {
                UiTheme::Flat => style_kit::FLAT_CLASS,
                UiTheme::Flora => style_kit::FLORA_CLASS,
            };
            let dom = band(theme);
            assert!(tc::has_class(&dom, marker), "the root carries its theme marker");
            for key in keys(&dom) {
                assert!(tc::has_class(key, marker), "a key is built in the band's theme");
            }
            // An unpinned key would carry every theme's `@theme(<name>)`
            // block: a pinned band carries none anywhere.
            let mut blocks = Vec::new();
            for (path, n) in tc::nodes(&dom) {
                for (_, conds) in n.root.style.iter_inline_properties() {
                    let in_block = conds
                        .as_ref()
                        .iter()
                        .any(|c| matches!(c, DynamicSelector::Theme(ThemeCondition::Custom(_))));
                    if in_block {
                        blocks.push(path.clone());
                    }
                }
            }
            assert!(blocks.is_empty(), "{theme:?}: theme blocks at {blocks:?}");
        }
    }
}

#[cfg(test)]
mod base_and_skin_tests {
    //! R5: the title band's structure is its base - the flat part's geometry,
    //! which the flora look keeps (`themes::flora::quick_access_style`) -
    //! declared once for every app theme, never inside a `@theme(<name>)`
    //! block.

    use azul_core::dom::Dom;
    use azul_css::AzString;

    use super::QuickAccessBar;
    use crate::widgets::themes::{
        theme_blocks::checks::{under, BOTH},
        theme_checks::assert_structure_is_shared,
    };

    #[test]
    fn a_quick_access_band_declares_its_structure_once_for_every_theme() {
        let title = || AzString::from("Document1 - AzWriter");
        for t in BOTH {
            // The Office band (actions, chevron, help, window keys), a bare
            // band (title and window keys), and one with leading content.
            let bands = [
                ("office", QuickAccessBar::office_2013(title())),
                ("bare", QuickAccessBar::new(title())),
                (
                    "leading",
                    QuickAccessBar::office_2013(title()).with_leading(Dom::create_div()),
                ),
            ];
            for (name, band) in bands {
                let dom = under(t, || band.dom());
                assert_structure_is_shared(
                    &format!("quick access band ({name}) built for {}", t.name()),
                    &dom,
                    &[],
                );
            }
        }
    }
}
