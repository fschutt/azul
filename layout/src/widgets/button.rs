//! Button widget with Bootstrap-inspired type-based styling (`ButtonType`).

use std::vec::Vec;

use azul_core::{
    callbacks::{CoreCallbackData, Update},
    dom::{Dom, IdOrClass, IdOrClass::Class, IdOrClassVec, NodeType, OptionDom, TabIndex},
    refany::RefAny,
    resources::{ImageRef, OptionImageRef},
};
#[allow(clippy::wildcard_imports)]
// widget/render module pulls in the css property/value types it builds with
use azul_css::{
    accessibility::AccessibilityCondition,
    dynamic_selector::{
        BoolCondition, CssPropertyWithConditions, CssPropertyWithConditionsVec, DynamicSelector,
        OptionCssPropertyWithConditionsVec,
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
    system::SystemFontType,
    *,
};

use crate::{
    callbacks::{Callback, CallbackInfo},
    widgets::themes::control_size::{self, ControlStep},
};

/// The semantic type/role of a button.
///
/// Each type has distinct styling to indicate its purpose to the user.
/// Colors are based on Bootstrap's button variants for familiarity.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ButtonType {
    /// Default button style - neutral/gray appearance
    #[default]
    Default,
    /// Primary action button - blue, uses system accent color on macOS
    Primary,
    /// Secondary button - gray, less prominent than primary
    Secondary,
    /// Success/confirmation button - green with white text
    Success,
    /// Danger/destructive button - red with white text
    Danger,
    /// Warning button rendered in yellow with dark text.
    Warning,
    /// Informational button rendered in teal/cyan with dark text for legibility (1.96:1 white contrast on `#0dcaf0`).
    Info,
    /// Link-style button rendered like a hyperlink with no background (styled in flora as `.btn-quiet` with underlined brass ink).
    Link,
    /// Emphasized primary action button with a metallic border (styled in flora as `.btn-hero-primary` with a gold-leaf border, or flat with a brass edge).
    Illuminated,
}

/// What a button type's face IS, which decides what a theme may do to it
/// in dark mode. The migration's rule: a page-neutral surface takes the
/// theme's dark tokens; a surface that is its own colour keeps it in both
/// modes; a light value never moves.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ButtonSurface {
    /// The standard command: light grey paper, dark text. Page-neutral —
    /// the theme paints it in its dark face and ink.
    Neutral,
    /// A coloured command (primary, success, danger, ...): the colour is the
    /// meaning. The theme leaves face, text and border alone.
    OwnColour,
    /// The link button: no face at all, only text.
    NoSurface,
}

impl ButtonType {
    /// See [`ButtonSurface`].
    #[must_use]
    pub const fn surface(self) -> ButtonSurface {
        match self {
            Self::Default | Self::Illuminated => ButtonSurface::Neutral,
            Self::Link => ButtonSurface::NoSurface,
            Self::Primary
            | Self::Secondary
            | Self::Success
            | Self::Danger
            | Self::Warning
            | Self::Info => ButtonSurface::OwnColour,
        }
    }

    /// Get the CSS class name for this button type
    #[must_use]
    pub const fn class_name(&self) -> &'static str {
        match self {
            Self::Default => "__azul-btn-default",
            Self::Primary => "__azul-btn-primary",
            Self::Secondary => "__azul-btn-secondary",
            Self::Success => "__azul-btn-success",
            Self::Danger => "__azul-btn-danger",
            Self::Warning => "__azul-btn-warning",
            Self::Info => "__azul-btn-info",
            Self::Link => "__azul-btn-link",
            Self::Illuminated => "__azul-btn-illuminated",
        }
    }
}

/// Interactive clickable button widget with optional label, image, keyboard accelerator hint, and form submit/reset role.
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd)]
pub struct Button {
    /// Content (image or text) of this button, centered by default
    pub label: AzString,
    /// Optional image that is displayed next to the label
    pub image: OptionImageRef,
    /// Optional leading icon name resolved through the registered icon provider (for example, `"content_copy"` in the built-in Material Icons pack), or empty for no icon.
    pub icon: AzString,
    /// Custom DOM node used as the button's leading icon instead of resolving `icon`.
    ///
    /// Useful for dynamic glyphs wrapped in a `VirtualView` (such as maximize/restore icons). Still set `icon` when using `icon_dom` so screen readers receive an accessible name.
    pub icon_dom: OptionDom,
    /// Optional trailing icon name (e.g. "`arrow_drop_down`" for menu/split
    /// buttons). An empty string means "no trailing icon".
    pub trailing_icon: AzString,
    /// HTML `alt`: the name of a button that shows only an image
    /// (`<input type=image>`, see `Button::create_image`). Announced as the
    /// button's accessible name; empty for every other button.
    pub alt: AzString,
    /// Style for the button container, or `None` to derive the default style from `button_type` at render time.
    ///
    /// `None` lets the widget apply its default styles, whereas `Some(empty)` clears all properties.
    pub container_style: OptionCssPropertyWithConditionsVec,
    /// Style of the label, or `None` for the widget's default.
    pub label_style: OptionCssPropertyWithConditionsVec,
    /// Style of the image, or `None` for the widget's default.
    pub image_style: OptionCssPropertyWithConditionsVec,
    /// Style of the leading icon, or `None` for the widget's default.
    pub icon_style: OptionCssPropertyWithConditionsVec,
    /// Style of the trailing icon, or `None` for the widget's default.
    pub trailing_icon_style: OptionCssPropertyWithConditionsVec,
    /// Optional: Function to call when the button is clicked
    pub on_click: OptionButtonOnClick,
    /// Explanation shown when the command is unavailable (for example, `"Select a file to delete"`), or empty when enabled.
    ///
    /// A disabled button stays in layout and keyboard focus order, dims without hover/press styling, suppresses `on_click` and form actions, and exposes this reason as both accessibility description and tooltip.
    pub disabled_reason: AzString,
    /// The semantic type of this button (Primary, Success, Danger, etc.)
    /// With the other 4-byte fields at the end: no padding.
    pub button_type: ButtonType,
    /// Optional visual theme override (`None` inherits the window theme).
    pub theme: crate::widgets::themes::OptionUiTheme,
    /// Form action triggered in addition to `on_click` when inside a `Form`: no form action, submit, or reset (`type="button|submit|reset"`).
    pub form_action: ButtonFormAction,
    /// `Some`: a toggle button (Bold, a mode key), announced pressed or not
    /// pressed (`aria-pressed`); `Some(true)` rests on the theme's pressed
    /// face. `None`: an ordinary button.
    pub toggled: OptionBool,
}

/// What a button does to the form it sits in - HTML's `<button type>`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ButtonFormAction {
    /// HTML `type="button"`: runs only `on_click` with no form submission or reset.
    #[default]
    None,
    /// `type=submit` (`type=image` when the button shows an image): hand the
    /// form's values to its `on_submit`.
    Submit,
    /// `type=reset`: put the form's fields back to their initial values.
    Reset,
}

/// Callback type invoked when a `Button` widget is clicked.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type ButtonOnClickCallbackType = extern "C" fn(RefAny, CallbackInfo) -> Update;
impl_widget_callback!(
    ButtonOnClick,
    OptionButtonOnClick,
    ButtonOnClickCallback,
    ButtonOnClickCallbackType
);

// Host-invoker plumbing for managed-FFI bindings — see core/src/host_invoker.rs.
azul_core::impl_managed_callback! {
    wrapper:        ButtonOnClickCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: BUTTON_ON_CLICK_INVOKER,
    invoker_ty:     AzButtonOnClickCallbackInvoker,
    thunk_fn:       az_button_on_click_callback_thunk,
    setter_fn:      AzApp_setButtonOnClickCallbackInvoker,
    from_handle_fn: AzButtonOnClickCallback_createFromHostHandle,
    from_handle_byref_fn: AzButtonOnClickCallback_createFromHostHandleByref,
}

// ButtonType-specific styling
// ============================================================

/// Get the background color for a button type
pub(crate) const fn get_button_colors(button_type: ButtonType) -> (ColorU, ColorU, ColorU) {
    // Returns (normal, hover, active) colors
    match button_type {
        ButtonType::Default => (
            ColorU::rgb(248, 249, 250), // Light gray
            ColorU::rgb(233, 236, 239), // Darker gray on hover
            ColorU::rgb(218, 222, 226), // Even darker on active
        ),
        ButtonType::Primary => (
            ColorU::bootstrap_primary(),
            ColorU::bootstrap_primary_hover(),
            ColorU::bootstrap_primary_active(),
        ),
        ButtonType::Secondary => (
            ColorU::bootstrap_secondary(),
            ColorU::bootstrap_secondary_hover(),
            ColorU::bootstrap_secondary_active(),
        ),
        ButtonType::Success => (
            ColorU::bootstrap_success(),
            ColorU::bootstrap_success_hover(),
            ColorU::bootstrap_success_active(),
        ),
        ButtonType::Danger => (
            ColorU::bootstrap_danger(),
            ColorU::bootstrap_danger_hover(),
            ColorU::bootstrap_danger_active(),
        ),
        ButtonType::Warning => (
            ColorU::bootstrap_warning(),
            ColorU::bootstrap_warning_hover(),
            ColorU::bootstrap_warning_active(),
        ),
        ButtonType::Info => (
            ColorU::bootstrap_info(),
            ColorU::bootstrap_info_hover(),
            ColorU::bootstrap_info_active(),
        ),
        ButtonType::Link => (
            ColorU::TRANSPARENT,
            ColorU::TRANSPARENT,
            ColorU::TRANSPARENT,
        ),
        // Paper, a shade warmer than the Default's grey: the field inside
        // the metal edge.
        ButtonType::Illuminated => (
            ColorU::rgb(251, 248, 238),
            ColorU::rgb(244, 239, 223),
            ColorU::rgb(234, 226, 204),
        ),
    }
}

/// Get the text color for a button type
const fn get_button_text_color(button_type: ButtonType) -> ColorU {
    match button_type {
        ButtonType::Default | ButtonType::Illuminated => ColorU::rgb(33, 37, 41), // Dark text
        ButtonType::Warning => ColorU::BLACK,           // Black text on yellow
        ButtonType::Info => ColorU::BLACK,              // Black text on cyan (white: 1.96:1)
        ButtonType::Link => ColorU::bootstrap_link(),   // Blue link color
        _ => ColorU::WHITE,                             // White text on colored buttons
    }
}

/// The size of a button: the metal-edged command is the prominent one of its page, every other
/// button is a normal control.
const fn control_step(button_type: ButtonType) -> ControlStep {
    match button_type {
        ButtonType::Illuminated => control_size::PROMINENT,
        _ => control_size::NORMAL,
    }
}

/// The person asked the system for buttons that show their shape (`button-shapes: active`).
static BUTTON_SHAPES: &[DynamicSelector] =
    &[DynamicSelector::Accessibility(AccessibilityCondition::ButtonShapes(BoolCondition::True))];

/// Build container style properties for a button type; `icon_only`: it shows an icon and no words.
fn build_button_container_style(button_type: ButtonType, icon_only: bool) -> Vec<CssPropertyWithConditions> {
    // The 2026-06-02 BISECTION PROBE used to `return` a minimal 3-property style
    // HERE, unconditionally — which made every branch below dead code, so all 8
    // button types rendered identically (no background, no border, no hover /
    // active / focus). It was a web-lift experiment ("Remove this `return` to
    // restore the real button styling") that shipped to every target and was
    // never reverted; Default / Primary / Danger were visually indistinguishable.
    //
    // The probe's two findings still hold for the WEB LIFT only: the container's
    // complex props tripped a cascade OOB, and `display: inline-flex` hits the
    // (deferred) taffy flex-algorithm lift gap, so block layout is the
    // known-good shape there. Keep that minimal style — but behind the
    // `web_lift` feature that actually needs it, instead of on every platform.
    if cfg!(feature = "web_lift") {
        return alloc::vec![
            CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Block)),
            CssPropertyWithConditions::simple(CssProperty::const_text_align(StyleTextAlign::Center)),
            CssPropertyWithConditions::simple(CssProperty::const_padding_top(
                LayoutPaddingTop::const_px(6)
            )),
            CssPropertyWithConditions::simple(CssProperty::const_padding_bottom(
                LayoutPaddingBottom::const_px(6)
            )),
        ];
    }

    // Only the RESTING colour is needed here now: the hover and pressed values
    // from this triple, and the focus accent, are read by the theme modules.
    let (bg_normal, _, _) = get_button_colors(button_type);
    let text_color = get_button_text_color(button_type);

    let mut props = Vec::with_capacity(40);

    // Basic layout - use InlineFlex so flex properties (justify-content, align-items) work
    props.push(CssPropertyWithConditions::simple(
        CssProperty::const_display(LayoutDisplay::InlineFlex),
    ));
    props.push(CssPropertyWithConditions::simple(
        CssProperty::const_flex_direction(LayoutFlexDirection::Row),
    ));
    props.push(CssPropertyWithConditions::simple(
        CssProperty::const_justify_content(LayoutJustifyContent::Center),
    ));
    // The text's centre is the button's, as a browser's UA sheet has it: the label inherits
    // it, and a `text-align` an app sets on the button wins.
    props.push(CssPropertyWithConditions::simple(CssProperty::const_text_align(
        StyleTextAlign::Center,
    )));
    props.push(CssPropertyWithConditions::simple(
        CssProperty::const_align_items(LayoutAlignItems::Center),
    ));
    // Prevent stretching when inside a flex column container
    props.push(CssPropertyWithConditions::simple(CssProperty::align_self(
        LayoutAlignSelf::Start,
    )));
    props.push(CssPropertyWithConditions::simple(
        CssProperty::const_cursor(StyleCursor::Pointer),
    ));
    props.push(CssPropertyWithConditions::simple(
        CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0)),
    ));

    // Text color
    props.push(CssPropertyWithConditions::simple(
        CssProperty::const_text_color(StyleTextColor { inner: text_color }),
    ));

    // The step's box: its height, the room beside the words (an icon alone is nearly square), its radius.
    let step = control_step(button_type);
    props.push(CssPropertyWithConditions::simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)));
    props.push(step.min_height());
    if icon_only {
        props.push(step.square_floor());
        props.extend(step.icon_padding());
    } else {
        props.extend(step.button_padding());
    }
    props.extend(crate::widgets::themes::decl::radius(step.radius));

    if button_type == ButtonType::Link {
        // Link buttons have no background or border
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_background_content(StyleBackgroundContentVec::from_const_slice(&[
                StyleBackgroundContent::Color(ColorU::TRANSPARENT),
            ])),
        ));

        // Nothing but its words says that it is a button: they are underlined
        // for somebody who asked the system for button shapes.
        props.push(CssPropertyWithConditions::with_single_condition(
            CssProperty::text_decoration(StyleTextDecoration::Underline),
            BUTTON_SHAPES,
        ));

        // The underline-on-hover lives in the theme modules with the rest of
        // this button's states — see `flat::button_states`.
    } else {
        // Normal background
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_background_content(StyleBackgroundContentVec::from_vec(vec![
                StyleBackgroundContent::Color(bg_normal),
            ])),
        ));

        // Border (subtle for Default, the brass edge for Illuminated -
        // flora.css's `--fl-metal-turn` - and the face colour for the others,
        // to keep their size)
        let border_color = match button_type {
            ButtonType::Default => ColorU::rgb(206, 212, 218),
            ButtonType::Illuminated => ColorU::rgb(198, 178, 121),
            _ => bg_normal,
        };
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_top_width(LayoutBorderTopWidth::const_px(1)),
        ));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_bottom_width(LayoutBorderBottomWidth::const_px(1)),
        ));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_left_width(LayoutBorderLeftWidth::const_px(1)),
        ));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_right_width(LayoutBorderRightWidth::const_px(1)),
        ));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_top_style(StyleBorderTopStyle {
                inner: BorderStyle::Solid,
            }),
        ));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_bottom_style(StyleBorderBottomStyle {
                inner: BorderStyle::Solid,
            }),
        ));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_left_style(StyleBorderLeftStyle {
                inner: BorderStyle::Solid,
            }),
        ));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_right_style(StyleBorderRightStyle {
                inner: BorderStyle::Solid,
            }),
        ));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_top_color(StyleBorderTopColor {
                inner: border_color,
            }),
        ));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_bottom_color(StyleBorderBottomColor {
                inner: border_color,
            }),
        ));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_left_color(StyleBorderLeftColor {
                inner: border_color,
            }),
        ));
        props.push(CssPropertyWithConditions::simple(
            CssProperty::const_border_right_color(StyleBorderRightColor {
                inner: border_color,
            }),
        ));

        // Hover, pressed and focus are NOT here. They live in the theme
        // modules (`flat::button_states`, `flora::button_states`) and are
        // appended by `flat::button` / `flora::button`, because the dark half of
        // each pair needs a palette this file cannot see. Declared here they
        // could only ever name the light-mode colour, which is how a hovered
        // button came to keep its light fill on a dark surface.
    }

    props
}

/// Default style for the optional leading/trailing icon nodes: a fixed-size,
/// non-selectable glyph that does not flex.
static BUTTON_ICON_DEFAULT_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(control_size::NORMAL.icon))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)),
];

/// The room between a button's icon and its words, in px.
pub(crate) const ICON_LABEL_GAP_PX: f32 = 6.0;

/// `style` with `gap` (a margin on the words' side) after it.
fn with_gap(
    style: CssPropertyWithConditionsVec,
    gap: CssPropertyWithConditions,
) -> CssPropertyWithConditionsVec {
    let mut props = style.as_slice().to_vec();
    props.push(gap);
    CssPropertyWithConditionsVec::from_vec(props)
}

/// The label's style. The centre is the button's own (its container style says it, as a
/// browser's UA sheet does on `<button>`), so the label inherits it and a `text-align` set on
/// the button reaches the label; `declares_align` puts it on the label instead, for a
/// container style the caller brought (which says nothing about the label's alignment).
fn build_button_label_style(step: ControlStep, declares_align: bool) -> Vec<CssPropertyWithConditions> {
    // Use system UI font
    let font_family =
        StyleFontFamilyVec::from_vec(vec![StyleFontFamily::SystemType(SystemFontType::Ui)]);

    let mut props = step.label_font().to_vec();
    if declares_align {
        props.push(CssPropertyWithConditions::simple(CssProperty::const_text_align(
            StyleTextAlign::Center,
        )));
    }
    props.push(CssPropertyWithConditions::simple(CssProperty::const_font_family(font_family)));
    props.push(CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)));
    props
}

impl Button {
    /// Create a button with `ButtonType::Default` styling.
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A newly constructed `Button` instance ready for configuration or use.
    #[inline]
    #[must_use]
    pub fn create(label: AzString) -> Self {
        Self::with_type(label, ButtonType::Default)
    }

    /// Creates a primary submit button (`type=submit`) for submitting an enclosing `Form`.
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A new `Button` instance initialized via `create_submit` (for example `Button::create_submit(...)`).
    #[must_use]
    pub fn create_submit(label: AzString) -> Self {
        Self::with_type(label, ButtonType::Primary).with_form_action(ButtonFormAction::Submit)
    }

    /// `<input type=reset>` / `<button type=reset>`: puts the fields of the
    /// form it sits in back to their initial values.
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    ///
    /// # Returns
    ///
    /// A new `Button` instance initialized via `create_reset` (for example `Button::create_reset(...)`).
    #[must_use]
    pub fn create_reset(label: AzString) -> Self {
        Self::with_type(label, ButtonType::Default).with_form_action(ButtonFormAction::Reset)
    }

    /// `<input type=image>`: a submit button that shows only `image`, named
    /// `alt` for assistive technology.
    ///
    /// # Arguments
    ///
    /// * `image` - Encoded or decoded `ImageRef` asset handle (for example `ImageRef::decode_png(...)`).
    /// * `alt` - Alt string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `Button` instance initialized via `create_image` (for example `Button::create_image(...)`).
    #[must_use]
    pub fn create_image(image: ImageRef, alt: AzString) -> Self {
        let mut button = Self::with_type(AzString::from_const_str(""), ButtonType::Default)
            .with_form_action(ButtonFormAction::Submit);
        button.set_image(image);
        button.alt = alt;
        button
    }

    /// What the button does to its form (see `ButtonFormAction`).
    pub const fn set_form_action(&mut self, action: ButtonFormAction) {
        self.form_action = action;
    }

    /// Builder method for `set_form_action`.
    #[must_use]
    pub const fn with_form_action(mut self, action: ButtonFormAction) -> Self {
        self.set_form_action(action);
        self
    }

    /// Create a button with a specific type (Primary, Success, Danger, etc.)
    ///
    /// # Arguments
    ///
    /// * `label` - Visible display label string (for example `"Submit"`).
    /// * `button_type` - Button type parameter (`ButtonType`, passed as `ButtonType`).
    ///
    /// # Returns
    ///
    /// A new `Button` instance initialized via `with_type` (for example `Button::with_type(...)`).
    #[inline]
    #[must_use]
    pub fn with_type(label: AzString, button_type: ButtonType) -> Self {
        Self {
            label,
            image: None.into(),
            icon: AzString::from_const_str(""),
            icon_dom: None.into(),
            trailing_icon: AzString::from_const_str(""),
            alt: AzString::from_const_str(""),
            button_type,
            form_action: ButtonFormAction::None,
            on_click: None.into(),
            container_style: OptionCssPropertyWithConditionsVec::None,
            label_style: OptionCssPropertyWithConditionsVec::None,
            image_style: OptionCssPropertyWithConditionsVec::None,
            // No pin: the button follows the app theme, like every widget.
            theme: crate::widgets::themes::OptionUiTheme::None,
            icon_style: OptionCssPropertyWithConditionsVec::None,
            trailing_icon_style: OptionCssPropertyWithConditionsVec::None,
            disabled_reason: AzString::from_const_str(""),
            toggled: OptionBool::None,
        }
    }

    /// Disables the button: `reason` says why the command cannot run now
    /// (an empty reason enables it again). See `disabled_reason`.
    pub fn set_disabled(&mut self, reason: AzString) {
        self.disabled_reason = reason;
    }

    /// Builder method: disables the button with `reason`.
    #[must_use]
    pub fn with_disabled(mut self, reason: AzString) -> Self {
        self.set_disabled(reason);
        self
    }

    /// Whether the button is disabled (it has a reason).
    #[must_use]
    pub fn is_disabled(&self) -> bool {
        !self.disabled_reason.as_str().is_empty()
    }

    /// Makes this a toggle button, on or off (see `toggled`).
    pub const fn set_toggled(&mut self, toggled: bool) {
        self.toggled = OptionBool::Some(toggled);
    }

    /// Builder method: makes this a toggle button, on or off.
    #[must_use]
    pub const fn with_toggled(mut self, toggled: bool) -> Self {
        self.set_toggled(toggled);
        self
    }

    /// The container CSS this button renders with.
    ///
    /// `None` means no opinion, so `button_type` decides — the same answer both
    /// themes give, asked in one place so they cannot drift. It is also why
    /// `set_button_type` is a plain field write: the type and the colours derived
    /// from it were two facts stored apart, and a caller writing the public
    /// `button_type` field left a Primary button painted like a Default one.
    #[must_use]
    pub fn resolved_container_style(&self) -> CssPropertyWithConditionsVec {
        self.container_style
            .clone()
            .into_option()
            .unwrap_or_else(|| {
                let icons = usize::from(!self.icon.as_str().is_empty() || self.icon_dom.is_some())
                    + usize::from(!self.trailing_icon.as_str().is_empty());
                let icon_only = self.label.as_str().is_empty() && self.image.is_none() && icons == 1;
                CssPropertyWithConditionsVec::from_vec(build_button_container_style(
                    self.button_type,
                    icon_only,
                ))
            })
    }

    /// The label CSS this button renders with.
    #[must_use]
    pub fn resolved_label_style(&self) -> CssPropertyWithConditionsVec {
        self.label_style
            .clone()
            .into_option()
            .unwrap_or_else(|| {
                CssPropertyWithConditionsVec::from_vec(build_button_label_style(
                    control_step(self.button_type),
                    self.container_style.is_some(),
                ))
            })
    }

    /// The image CSS this button renders with.
    ///
    /// Defaults to the label's style: an image sits where the label would and
    /// inherits the same box.
    #[must_use]
    pub fn resolved_image_style(&self) -> CssPropertyWithConditionsVec {
        self.image_style
            .clone()
            .into_option()
            .unwrap_or_else(|| {
                CssPropertyWithConditionsVec::from_vec(build_button_label_style(
                    control_step(self.button_type),
                    self.container_style.is_some(),
                ))
            })
    }

    /// The leading-icon CSS this button renders with.
    #[must_use]
    pub fn resolved_icon_style(&self) -> CssPropertyWithConditionsVec {
        self.icon_style.clone().into_option().unwrap_or_else(|| {
            CssPropertyWithConditionsVec::from_const_slice(BUTTON_ICON_DEFAULT_STYLE)
        })
    }

    /// The leading-icon CSS a theme draws: [`Self::resolved_icon_style`], and when the
    /// widget's default style meets words beside it, [`ICON_LABEL_GAP_PX`] of room on the
    /// words' side. A caller's own icon style is taken as it is.
    #[must_use]
    pub(crate) fn drawn_icon_style(&self) -> CssPropertyWithConditionsVec {
        let style = self.resolved_icon_style();
        if self.icon_style.is_some() || self.label.as_str().is_empty() {
            return style;
        }
        with_gap(style, crate::widgets::themes::decl::px_margin_right(ICON_LABEL_GAP_PX))
    }

    /// The trailing-icon CSS a theme draws, with the room on its left when words come
    /// before it; see [`Self::drawn_icon_style`].
    #[must_use]
    pub(crate) fn drawn_trailing_icon_style(&self) -> CssPropertyWithConditionsVec {
        let style = self.resolved_trailing_icon_style();
        if self.trailing_icon_style.is_some() || self.label.as_str().is_empty() {
            return style;
        }
        with_gap(style, crate::widgets::themes::decl::px_margin_left(ICON_LABEL_GAP_PX))
    }

    /// The trailing-icon CSS this button renders with.
    #[must_use]
    pub fn resolved_trailing_icon_style(&self) -> CssPropertyWithConditionsVec {
        self.trailing_icon_style
            .clone()
            .into_option()
            .unwrap_or_else(|| {
                CssPropertyWithConditionsVec::from_const_slice(BUTTON_ICON_DEFAULT_STYLE)
            })
    }

    /// Set the button type.
    ///
    /// Does not touch `container_style`: the type-specific colours are resolved
    /// from `button_type` when the DOM is built.
    #[inline]
    pub const fn set_button_type(&mut self, button_type: ButtonType) {
        self.button_type = button_type;
    }

    /// Builder method to set the button type
    #[inline]
    #[must_use]
    pub const fn with_button_type(mut self, button_type: ButtonType) -> Self {
        self.set_button_type(button_type);
        self
    }

    /// Replaces `self` in-place with an empty `Button` and returns the previous instance.
    #[inline]
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut m = Self::create(AzString::from_const_str(""));
        core::mem::swap(&mut m, self);
        m
    }

    /// Sets the widget theme (uses the default UI theme when unset).
    pub const fn set_theme(&mut self, theme: crate::widgets::themes::UiTheme) {
        self.theme = crate::widgets::themes::OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[must_use]
    pub const fn with_theme(mut self, theme: crate::widgets::themes::UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Sets an icon or graphic image displayed inside the button.
    #[inline]
    pub fn set_image(&mut self, image: ImageRef) {
        self.image = Some(image).into();
    }

    /// Sets the leading icon name (empty string clears it).
    #[inline]
    pub fn set_icon(&mut self, icon: AzString) {
        self.icon = icon;
    }

    /// Builder method to set the leading icon name.
    #[inline]
    #[must_use]
    pub fn with_icon(mut self, icon: AzString) -> Self {
        self.set_icon(icon);
        self
    }

    /// Sets the trailing icon name (empty string clears it).
    #[inline]
    pub fn set_trailing_icon(&mut self, icon: AzString) {
        self.trailing_icon = icon;
    }

    /// Builder method to set the trailing icon name.
    #[inline]
    #[must_use]
    pub fn with_trailing_icon(mut self, icon: AzString) -> Self {
        self.set_trailing_icon(icon);
        self
    }

    /// Sets the callback invoked when the button is clicked or activated via keyboard.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_click` - Callback of type `ButtonOnClickCallback` invoked by `Button::set_on_click` (`ButtonOnClickCallback` callback wrapper).
    #[inline]
    pub fn set_on_click<C: Into<ButtonOnClickCallback>>(&mut self, data: RefAny, on_click: C) {
        self.on_click = Some(ButtonOnClick::create(data, on_click)).into();
    }

    /// Attaches an `on_click` callback and returns the updated `Button`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_click` - Callback of type `ButtonOnClickCallback` invoked by `Button::with_on_click` (`ButtonOnClickCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Button` with `on click` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_on_click<C: Into<ButtonOnClickCallback>>(
        mut self,
        data: RefAny,
        on_click: C,
    ) -> Self {
        self.set_on_click(data, on_click);
        self
    }

    /// Builds and returns the styled `Dom` subtree representing this `Button`.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `Button::dom`.
    #[inline]
    #[must_use]
    pub fn dom(self) -> Dom {
        crate::widgets::ua_layout::defaults_below_the_apps_css(self.dom_with_defaults())
    }

    /// [`Self::dom`] before the layout defaults of its root move below the app's css.
    fn dom_with_defaults(mut self) -> Dom {
        // Rendering lives in the theme modules, where the palette is in scope:
        // the dark-mode colours, the interactive states and (for flora) the
        // raised face are all appended there. This used to build its own copy of
        // the tree and never reach `flat::button` / `flora::button`, which left
        // both functions dead and the product's buttons without any of that.
        //
        // A pinned theme (`with_theme`) is that look; no theme follows the
        // app theme (flat unless the app chose another), like every widget.
        // A disabled button runs nothing: not the app's click, not its form
        // action. The themes drop its hover / pressed paint and dim it;
        // `mark_disabled` below names it unavailable and says why.
        let disabled_reason = self.is_disabled().then(|| self.disabled_reason.clone());
        if disabled_reason.is_some() {
            self.on_click = OptionButtonOnClick::None;
            self.form_action = ButtonFormAction::None;
        }
        let toggled = self.toggled;
        let form_action = self.form_action;
        let has_image = self.image.is_some();
        let alt = self.alt.clone();
        let dom = match self.theme.into_option() {
            Some(crate::widgets::themes::UiTheme::Flora) => {
                crate::widgets::themes::flora::button(self)
            }
            Some(crate::widgets::themes::UiTheme::Flat) => {
                crate::widgets::themes::flat::button(self)
            }
            // No theme: follow the app theme - both looks in one DOM, each
            // inside its `@theme(<name>)` block, and the app theme picks.
            None => crate::widgets::themes::theme_blocks::follow_app_theme(
                self,
                crate::widgets::themes::flat::button,
                crate::widgets::themes::flora::button,
            ),
        };
        let mut dom = with_form_semantics(dom, form_action, has_image, alt);
        if let Some(on) = toggled.into_option() {
            add_accessibility_state(
                &mut dom,
                if on {
                    azul_core::a11y::AccessibilityState::CheckedTrue
                } else {
                    azul_core::a11y::AccessibilityState::CheckedFalse
                },
            );
        }
        if let Some(reason) = disabled_reason {
            mark_disabled(&mut dom, reason);
        }
        dom
    }
}

/// A piece of DATA a user can open - a task's title, an appointment, a
/// message's sender - drawn as a link button: flat's link button, and in
/// flora flora.css's text link (`a`: brass ink, underlined, in the running
/// hand) rather than flora's quiet COMMAND (`.btn-quiet`), whose box and
/// capitals belong to commands ([`crate::widgets::themes::flora::as_text_link`]).
#[derive(Clone)]
pub(crate) struct DataLink {
    /// What the link reads.
    pub label: AzString,
    /// What its click hands `on_click`.
    pub data: RefAny,
    /// Called on a click.
    pub on_click: ButtonOnClickCallbackType,
    /// The icon after the label (a sort direction's arrow), `""` for none.
    pub trailing_icon: &'static str,
}

impl DataLink {
    /// The link button, pinned to `theme`.
    fn button(self, theme: crate::widgets::themes::UiTheme) -> Button {
        let b = Button::with_type(self.label, ButtonType::Link)
            .with_on_click(self.data, self.on_click)
            .with_theme(theme);
        if self.trailing_icon.is_empty() {
            b
        } else {
            b.with_trailing_icon(AzString::from_const_str(self.trailing_icon))
        }
    }
}

fn flat_data_link(link: DataLink) -> Dom {
    link.button(crate::widgets::themes::UiTheme::Flat).dom()
}

fn flora_data_link(link: DataLink) -> Dom {
    crate::widgets::themes::flora::as_text_link(link.button(crate::widgets::themes::UiTheme::Flora))
        .dom()
}

/// `link` in the widget theme `theme` (`None`: following the app theme,
/// both looks in one DOM, as an unpinned [`Button`] would).
pub(crate) fn data_link(link: DataLink, theme: Option<crate::widgets::themes::UiTheme>) -> Dom {
    use crate::widgets::themes::UiTheme;
    match theme {
        Some(UiTheme::Flat) => flat_data_link(link),
        Some(UiTheme::Flora) => flora_data_link(link),
        None => crate::widgets::themes::theme_blocks::follow_app_theme(
            link,
            flat_data_link,
            flora_data_link,
        ),
    }
}

/// Added to a disabled button ([`Button::disabled_reason`]).
pub const BUTTON_DISABLED_CLASS: &str = "__azul-native-button-disabled";

/// What a disabled button's callbacks carry: why it cannot run.
#[derive(Debug, Clone)]
pub(crate) struct DisabledReason(pub(crate) AzString);

/// The pointer came to a disabled button, the keyboard did, or it was clicked: say why. When and
/// where the tip opens for each is the window's rule (`crate::tooltip`). (Any text in a
/// [`DisabledReason`]: the toolbar shows an icon-only tool's name through it too.)
pub(crate) extern "C" fn show_disabled_reason(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let reason = data.downcast_ref::<DisabledReason>().map(|r| r.0.clone());
    if let Some(reason) = reason {
        info.show_tooltip(reason);
    }
    Update::DoNothing
}

/// The pointer (or the keyboard focus) left a disabled button.
pub(crate) extern "C" fn hide_disabled_reason(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.hide_tooltip();
    Update::DoNothing
}

/// A disabled button's face: `container` without its hover / pressed
/// paint, dimmed, under the arrow. The focus ring stays: a disabled command keeps its
/// keyboard stop. Both themes apply it to the container they build, the
/// caller's (a ribbon button's) included.
pub(crate) fn disabled_style(container: &[CssPropertyWithConditions]) -> Vec<CssPropertyWithConditions> {
    use azul_css::dynamic_selector::PseudoStateType;
    let mut out: Vec<CssPropertyWithConditions> = container
        .iter()
        .filter(|c| {
            let states = c.pseudo_state_conditions();
            !states.contains(&PseudoStateType::Hover) && !states.contains(&PseudoStateType::Active)
        })
        .cloned()
        .collect();
    out.push(CssPropertyWithConditions::simple(CssProperty::const_opacity(
        StyleOpacity {
            inner: PercentageValue::const_new(40),
        },
    )));
    out.push(CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Default)));
    out
}

/// Adds `state` to the accessibility states of `dom`'s root.
fn add_accessibility_state(dom: &mut Dom, state: azul_core::a11y::AccessibilityState) {
    use azul_core::a11y::{AccessibilityInfo, AccessibilityStateVec};
    let mut a11y: AccessibilityInfo = dom.root.get_accessibility_info().cloned().unwrap_or_default();
    let mut states = a11y.states.clone().into_library_owned_vec();
    if !states.contains(&state) {
        states.push(state);
    }
    a11y.states = AccessibilityStateVec::from_vec(states);
    dom.root.set_accessibility_info(a11y);
}

/// Marks a built button disabled: [`BUTTON_DISABLED_CLASS`], the
/// unavailable state with `reason` as its description, and the callbacks
/// that show the reason on hover, on click and on keyboard focus (it keeps
/// its Tab stop, and a keyboard user never hovers).
pub(crate) fn mark_disabled(dom: &mut Dom, reason: AzString) {
    use azul_core::{
        callbacks::CoreCallback,
        dom::{EventFilter, HoverEventFilter},
        events::FocusEventFilter,
        refany::OptionRefAny,
    };
    dom.root.add_class(AzString::from_const_str(BUTTON_DISABLED_CLASS));
    add_accessibility_state(dom, azul_core::a11y::AccessibilityState::Unavailable);
    if let Some(mut a11y) = dom.root.get_accessibility_info().cloned() {
        a11y.description = OptionString::Some(reason.clone());
        dom.root.set_accessibility_info(a11y);
    }
    let mut callbacks = dom.root.get_callbacks().clone().into_library_owned_vec();
    for (event, cb) in [
        (EventFilter::Hover(HoverEventFilter::MouseEnter), show_disabled_reason as usize),
        (EventFilter::Hover(HoverEventFilter::Click), show_disabled_reason as usize),
        (EventFilter::Hover(HoverEventFilter::MouseLeave), hide_disabled_reason as usize),
        (EventFilter::Focus(FocusEventFilter::FocusReceived), show_disabled_reason as usize),
        (EventFilter::Focus(FocusEventFilter::FocusLost), hide_disabled_reason as usize),
    ] {
        callbacks.push(CoreCallbackData {
            event,
            callback: CoreCallback {
                cb,
                ctx: OptionRefAny::None,
            },
            refany: RefAny::new(DisabledReason(reason.clone())),
        });
    }
    dom.root.set_callbacks(callbacks.into());
}

/// What a submit / reset / image button adds on top of the themed button, in
/// one place for both themes: the HTML `type` (which the engine reads - Enter
/// on a `type=reset` control resets its form), the `alt` name, and the click
/// handler that acts on the enclosing form. A plain button is left untouched.
fn with_form_semantics(
    mut dom: Dom,
    action: ButtonFormAction,
    has_image: bool,
    alt: AzString,
) -> Dom {
    use azul_core::{
        callbacks::CoreCallback,
        dom::{AttributeType, EventFilter, HoverEventFilter},
        refany::OptionRefAny,
    };

    if !alt.as_str().is_empty() {
        if let Some(mut a11y) = dom.root.get_accessibility_info().cloned() {
            a11y.accessibility_name = Some(alt.clone()).into();
            dom.root.set_accessibility_info(a11y);
        }
        dom = dom.with_attribute(AttributeType::Alt(alt));
    }

    let html_type = match action {
        ButtonFormAction::None => return dom,
        ButtonFormAction::Submit if has_image => "image",
        ButtonFormAction::Submit => "submit",
        ButtonFormAction::Reset => "reset",
    };
    dom.with_attribute(AttributeType::InputType(AzString::from_const_str(html_type)))
        .with_callback(
            EventFilter::Hover(HoverEventFilter::Click),
            RefAny::new(action),
            CoreCallback {
                cb: crate::widgets::form::default_on_form_button_click as usize,
                ctx: OptionRefAny::None,
            },
        )
}

/// A [`Button`] dressed in a composite widget's look - the ribbon's and the
/// toolbar's tool buttons (one builder; they were twins, WIDGETS9A s10):
/// the label, the leading and trailing icon glyphs, the four part styles the
/// composite decides, its click hook, its disabled reason (the Button drops a
/// disabled command's click, dims it and says why) and its name (`alt`, for
/// an icon-only button; empty = the label names it). Built in `theme`
/// (`None`: it follows the app theme) - a composite pinned to a theme builds
/// its buttons in that theme. The caller adds what is its own (a toggle, its
/// classes, its keys) before and after `dom()`.
pub(crate) fn styled_button(
    icon: AzString,
    label: AzString,
    trailing_icon: AzString,
    container_style: CssPropertyWithConditionsVec,
    icon_style: CssPropertyWithConditionsVec,
    label_style: CssPropertyWithConditionsVec,
    trailing_icon_style: CssPropertyWithConditionsVec,
    on_click: OptionButtonOnClick,
    disabled_reason: AzString,
    alt: AzString,
    theme: crate::widgets::themes::OptionUiTheme,
) -> Button {
    let mut b = Button::create(label);
    b.alt = alt;
    b.icon = icon;
    b.trailing_icon = trailing_icon;
    b.container_style = OptionCssPropertyWithConditionsVec::Some(container_style);
    b.icon_style = OptionCssPropertyWithConditionsVec::Some(icon_style);
    b.label_style = OptionCssPropertyWithConditionsVec::Some(label_style);
    b.trailing_icon_style = OptionCssPropertyWithConditionsVec::Some(trailing_icon_style);
    b.on_click = on_click;
    b.disabled_reason = disabled_reason;
    if let Some(t) = theme.into_option() {
        b.set_theme(t);
    }
    b
}

#[cfg(test)]
mod autotest_generated {
    use std::collections::HashSet;

    use azul_core::{
        dom::{EventFilter, HoverEventFilter},
        resources::RawImageFormat,
    };
    use azul_css::props::basic::{length::SizeMetric, pixel::PixelValue};

    use super::*;
    use crate::widgets::theme_probe;

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    /// Every variant of `ButtonType` - the complete input domain of `class_name`,
    /// `get_button_colors`, `get_button_text_color` and `build_button_container_style`.
    const ALL_TYPES: [ButtonType; 9] = [
        ButtonType::Default,
        ButtonType::Primary,
        ButtonType::Secondary,
        ButtonType::Success,
        ButtonType::Danger,
        ButtonType::Warning,
        ButtonType::Info,
        ButtonType::Link,
        ButtonType::Illuminated,
    ];

    const WHITE: ColorU = ColorU {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
    const BLACK: ColorU = ColorU {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    const TRANSPARENT: ColorU = ColorU {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
    /// The "dark text" of the Default button (Bootstrap `$gray-900`).
    const DARK: ColorU = ColorU {
        r: 33,
        g: 37,
        b: 41,
        a: 255,
    };

    extern "C" fn test_click(_data: RefAny, _info: CallbackInfo) -> Update {
        Update::DoNothing
    }

    extern "C" fn other_click(_data: RefAny, _info: CallbackInfo) -> Update {
        Update::RefreshDom
    }

    fn btn(label: &str, button_type: ButtonType) -> Button {
        Button::with_type(AzString::from(label), button_type)
    }

    /// The declared properties of a style vec, in declaration order.
    fn properties(v: &CssPropertyWithConditionsVec) -> Vec<CssProperty> {
        v.as_ref().iter().map(|p| p.property.clone()).collect()
    }

    /// The `f32` of a `PixelValue`, asserting it is an absolute `px` length - an
    /// `em`/`%` slipping into the button geometry would resolve against the parent
    /// font/box instead of the intended fixed padding or font size.
    fn px(pv: &PixelValue) -> f32 {
        assert_eq!(
            pv.metric,
            SizeMetric::Px,
            "button geometry must be absolute px, got {:?}",
            pv.metric
        );
        pv.number.get()
    }

    fn padding_top_bottom_px(v: &CssPropertyWithConditionsVec) -> (Option<f32>, Option<f32>) {
        let find = |f: &dyn Fn(&CssProperty) -> Option<f32>| {
            v.as_ref().iter().find_map(|p| f(&p.property))
        };
        (
            find(&|p| match p {
                CssProperty::PaddingTop(x) => x.get_property().map(|x| px(&x.inner)),
                _ => None,
            }),
            find(&|p| match p {
                CssProperty::PaddingBottom(x) => x.get_property().map(|x| px(&x.inner)),
                _ => None,
            }),
        )
    }

    fn font_size_px(v: &CssPropertyWithConditionsVec) -> Option<f32> {
        v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::FontSize(f) => f.get_property().map(|f| px(&f.inner)),
            _ => None,
        })
    }

    /// The CSS classes of a rendered node, in declaration order.
    fn classes(dom: &Dom) -> Vec<String> {
        dom.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .filter_map(|c| match c {
                Class(s) => Some(s.as_str().to_string()),
                IdOrClass::Id(_) => None,
            })
            .collect()
    }

    /// The properties of a rendered node's *inline* style, in declaration order.
    fn inline_properties(dom: &Dom) -> Vec<CssProperty> {
        crate::widgets::themes::theme_blocks::checks::live_inline(dom).iter()
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// The label text behind the block wrapper: `<p>` wrapping one text node.
    fn p_label_of(dom: &Dom) -> Option<&str> {
        if !matches!(dom.root.get_node_type(), NodeType::P) {
            return None;
        }
        let inner = dom.children.as_ref();
        if inner.len() != 1 {
            return None;
        }
        text_of(&inner[0])
    }

    fn text_of(dom: &Dom) -> Option<&str> {
        match dom.root.get_node_type() {
            NodeType::Text(s) => Some(s.as_ref().as_str()),
            _ => None,
        }
    }

    /// The recursive descendant count - `Dom::estimated_total_children` is a *cached*
    /// value that, if too small, makes `convert_dom_into_compact_dom` under-allocate
    /// its arenas and panic on out-of-bounds writes.
    fn count_descendants(dom: &Dom) -> usize {
        dom.children
            .as_ref()
            .iter()
            .map(|c| 1 + count_descendants(c))
            .sum()
    }

    /// Perceived brightness (0..=255) of an sRGB colour, Rec.709 weights. Kept to
    /// plain `+`/`*` (no gamma expansion) so the readability assertions stay exact
    /// and toolchain-independent.
    fn luma(c: ColorU) -> f32 {
        0.2126 * f32::from(c.r) + 0.7152 * f32::from(c.g) + 0.0722 * f32::from(c.b)
    }

    /// Adversarial button labels: empty, whitespace, combining marks, ZWJ emoji, RTL,
    /// embedded NULs (`AzString` is length-based, so a NUL must not truncate), bidi
    /// overrides and a string far longer than any plausible button label.
    fn adversarial_labels() -> Vec<String> {
        let mut v: Vec<String> = [
            "",
            " ",
            "OK",
            "e\u{0301}",                                   // e + combining acute
            "\u{1F469}\u{200D}\u{1F469}\u{200D}\u{1F467}", // ZWJ family emoji
            "\u{5E9}\u{5DC}\u{5D5}\u{5DD}",                // RTL Hebrew
            "\0",                                          // a single NUL
            "a\0b",                                        // embedded NUL
            "\u{FFFD}\u{202E}\u{200B}",                    // replacement char, RTL override, ZWSP
            "…\t\r\n",                                     // control chars in a label
            "__azul-btn-primary",                          // a label that looks like a class name
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        v.push("x".repeat(100_000));
        v
    }

    // ------------------------------------------------------------------
    // ButtonType::class_name  (getter)
    // ------------------------------------------------------------------

    #[test]
    fn class_name_returns_the_documented_class_for_every_type() {
        let expected = [
            (ButtonType::Default, "__azul-btn-default"),
            (ButtonType::Primary, "__azul-btn-primary"),
            (ButtonType::Secondary, "__azul-btn-secondary"),
            (ButtonType::Success, "__azul-btn-success"),
            (ButtonType::Danger, "__azul-btn-danger"),
            (ButtonType::Warning, "__azul-btn-warning"),
            (ButtonType::Info, "__azul-btn-info"),
            (ButtonType::Link, "__azul-btn-link"),
            (ButtonType::Illuminated, "__azul-btn-illuminated"),
        ];
        for (ty, class) in expected {
            assert_eq!(ty.class_name(), class, "{ty:?}: wrong CSS class");
        }
        assert_eq!(
            expected.len(),
            ALL_TYPES.len(),
            "a ButtonType variant is missing from this table"
        );
    }

    #[test]
    fn class_name_is_unique_per_type() {
        // Two types sharing a class make the semantic variant unstylable: the
        // stylesheet could not tell a Danger button from a Success one.
        let mut seen = HashSet::new();
        for ty in ALL_TYPES {
            assert!(
                seen.insert(ty.class_name()),
                "{ty:?}: duplicate class name {}",
                ty.class_name()
            );
        }
        assert_eq!(seen.len(), ALL_TYPES.len());
    }

    #[test]
    fn class_name_is_a_well_formed_css_identifier() {
        // A space, quote or `.` would silently split/escape into a *different*
        // selector once written into a stylesheet.
        for ty in ALL_TYPES {
            let c = ty.class_name();
            assert!(!c.is_empty(), "{ty:?}: empty class name");
            assert!(
                c.starts_with("__azul-btn-"),
                "{ty:?}: class {c} lost the widget prefix"
            );
            assert!(c.is_ascii(), "{ty:?}: non-ASCII class name {c}");
            assert!(
                c.chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'),
                "{ty:?}: class {c} contains a character that needs CSS escaping",
            );
        }
    }

    #[test]
    fn class_name_is_pure_and_const_evaluable() {
        // Declared `const fn` returning `&'static str`: the same variant must yield
        // the *same* static, call after call (no per-call allocation).
        const DEFAULT_CLASS: &str = ButtonType::Default.class_name();
        const LINK_CLASS: &str = ButtonType::Link.class_name();
        assert_eq!(DEFAULT_CLASS, "__azul-btn-default");
        assert_eq!(LINK_CLASS, "__azul-btn-link");

        for ty in ALL_TYPES {
            let a = ty.class_name();
            let b = ty.class_name();
            assert_eq!(
                a.as_ptr(),
                b.as_ptr(),
                "{ty:?}: class_name is not returning a stable static"
            );
        }
    }

    #[test]
    fn class_name_of_the_default_type_matches_derived_default() {
        // `#[default] Default` — a reordering of the enum that moves `#[default]`
        // would silently restyle every `Button::create`.
        assert_eq!(ButtonType::default(), ButtonType::Default);
        assert_eq!(ButtonType::default().class_name(), "__azul-btn-default");
    }

    // ------------------------------------------------------------------
    // get_button_colors  (private)
    // ------------------------------------------------------------------

    #[test]
    fn get_button_colors_returns_the_documented_bootstrap_triples() {
        let expected = [
            (
                ButtonType::Default,
                ColorU::rgb(248, 249, 250),
                ColorU::rgb(233, 236, 239),
                ColorU::rgb(218, 222, 226),
            ),
            (
                ButtonType::Primary,
                ColorU::rgb(13, 110, 253),
                ColorU::rgb(11, 94, 215),
                ColorU::rgb(10, 88, 202),
            ),
            (
                ButtonType::Secondary,
                ColorU::rgb(108, 117, 125),
                ColorU::rgb(92, 99, 106),
                ColorU::rgb(86, 94, 100),
            ),
            (
                ButtonType::Success,
                ColorU::rgb(25, 135, 84),
                ColorU::rgb(21, 115, 71),
                ColorU::rgb(20, 108, 67),
            ),
            (
                ButtonType::Danger,
                ColorU::rgb(220, 53, 69),
                ColorU::rgb(187, 45, 59),
                ColorU::rgb(176, 42, 55),
            ),
            (
                ButtonType::Warning,
                ColorU::rgb(255, 193, 7),
                ColorU::rgb(255, 202, 44),
                ColorU::rgb(255, 205, 57),
            ),
            (
                ButtonType::Info,
                ColorU::rgb(13, 202, 240),
                ColorU::rgb(49, 210, 242),
                ColorU::rgb(61, 213, 243),
            ),
            (ButtonType::Link, TRANSPARENT, TRANSPARENT, TRANSPARENT),
            (
                ButtonType::Illuminated,
                ColorU::rgb(251, 248, 238),
                ColorU::rgb(244, 239, 223),
                ColorU::rgb(234, 226, 204),
            ),
        ];
        for (ty, normal, hover, active) in expected {
            assert_eq!(
                get_button_colors(ty),
                (normal, hover, active),
                "{ty:?}: wrong colour triple"
            );
        }
    }

    #[test]
    fn get_button_colors_is_pure() {
        for ty in ALL_TYPES {
            assert_eq!(
                get_button_colors(ty),
                get_button_colors(ty),
                "{ty:?}: colours are not deterministic"
            );
        }
    }

    #[test]
    fn get_button_colors_keeps_link_fully_transparent_and_every_other_type_opaque() {
        // A Link button that paints *any* background stops looking like a hyperlink;
        // a translucent solid button lets the page bleed through and destroys the
        // contrast the type was chosen for.
        for ty in ALL_TYPES {
            let (normal, hover, active) = get_button_colors(ty);
            if ty == ButtonType::Link {
                assert_eq!(
                    (normal, hover, active),
                    (TRANSPARENT, TRANSPARENT, TRANSPARENT),
                    "Link must paint nothing"
                );
            } else {
                for (state, c) in [("normal", normal), ("hover", hover), ("active", active)] {
                    assert_eq!(c.a, 255, "{ty:?}: {state} background {c:?} is not opaque");
                }
            }
        }
    }

    #[test]
    fn get_button_colors_gives_every_state_a_visible_delta() {
        // hover == normal means the button gives no feedback on mouse-over;
        // active == hover means the press is invisible.
        for ty in ALL_TYPES {
            if ty == ButtonType::Link {
                continue; // deliberately identical: a link has no background at all
            }
            let (normal, hover, active) = get_button_colors(ty);
            assert_ne!(
                normal, hover,
                "{ty:?}: hover state is indistinguishable from normal"
            );
            assert_ne!(
                hover, active,
                "{ty:?}: active state is indistinguishable from hover"
            );
            assert_ne!(
                normal, active,
                "{ty:?}: active state is indistinguishable from normal"
            );
        }
    }

    #[test]
    fn get_button_colors_gives_every_type_a_distinguishable_background() {
        // Two types that render identically make the semantic variant useless.
        let mut seen = HashSet::new();
        for ty in ALL_TYPES {
            let (normal, _, _) = get_button_colors(ty);
            assert!(
                seen.insert((normal.r, normal.g, normal.b, normal.a)),
                "{ty:?}: duplicate background {normal:?}"
            );
        }
        assert_eq!(seen.len(), ALL_TYPES.len());
    }

    // ------------------------------------------------------------------
    // get_button_text_color  (private)
    // ------------------------------------------------------------------

    #[test]
    fn get_button_text_color_returns_the_documented_colour_for_every_type() {
        let expected = [
            (ButtonType::Default, DARK),
            (ButtonType::Primary, WHITE),
            (ButtonType::Secondary, WHITE),
            (ButtonType::Success, WHITE),
            (ButtonType::Danger, WHITE),
            (ButtonType::Warning, BLACK), // doc: "Warning button - yellow with BLACK text"
            (ButtonType::Info, BLACK),    // doc: "... with BLACK text" (white reads 1.96:1)
            (ButtonType::Link, ColorU::rgb(13, 110, 253)),
            (ButtonType::Illuminated, DARK),
        ];
        for (ty, text) in expected {
            assert_eq!(get_button_text_color(ty), text, "{ty:?}: wrong text colour");
        }
        // The `_ => WHITE` catch-all is easy to widen by accident: only these four
        // variants may deviate from white.
        for ty in ALL_TYPES {
            let is_special = matches!(
                ty,
                ButtonType::Default
                    | ButtonType::Warning
                    | ButtonType::Info
                    | ButtonType::Link
                    | ButtonType::Illuminated
            );
            assert_eq!(
                get_button_text_color(ty) != WHITE,
                is_special,
                "{ty:?}: text colour contradicts the documented variant"
            );
        }
    }

    #[test]
    fn get_button_text_color_is_pure_and_opaque() {
        for ty in ALL_TYPES {
            let c = get_button_text_color(ty);
            assert_eq!(
                c,
                get_button_text_color(ty),
                "{ty:?}: text colour is not deterministic"
            );
            assert_eq!(
                c.a, 255,
                "{ty:?}: invisible (translucent) text colour {c:?}"
            );
        }
    }

    #[test]
    fn get_button_text_color_stays_readable_on_its_own_background() {
        // The one real invariant of the pair: label must be legible on the fill.
        // `Info` used to be the exception (white on #0dcaf0, 1.96:1); it now
        // carries black text like Bootstrap's and azul's own `Badge`, so every
        // type picks the more readable of the two candidates.
        for ty in ALL_TYPES {
            if ty == ButtonType::Link {
                continue; // no fill: a link is drawn on the page background
            }
            let (bg, _, _) = get_button_colors(ty);
            let text = get_button_text_color(ty);
            let separation = (luma(bg) - luma(text)).abs();
            assert!(
                separation >= 85.0,
                "{ty:?}: text {text:?} on {bg:?} is unreadable (luma separation {separation:.1})"
            );

            // ... and the *more* readable of the two candidates was chosen.
            let alt = if text == WHITE { DARK } else { WHITE };
            let alt_separation = (luma(bg) - luma(alt)).abs();
            assert!(
                separation >= alt_separation,
                "{ty:?}: {alt:?} would be more readable than {text:?} on {bg:?}"
            );
        }
    }

    // ------------------------------------------------------------------
    // build_button_container_style  (private)
    // ------------------------------------------------------------------

    #[test]
    fn build_button_container_style_never_panics_and_is_pure() {
        for ty in ALL_TYPES {
            let a = build_button_container_style(ty, false);
            let b = build_button_container_style(ty, false);
            assert!(
                !a.is_empty(),
                "{ty:?}: a button with no container style is invisible"
            );
            assert_eq!(a, b, "{ty:?}: container style is not deterministic");
        }
    }

    #[test]
    fn build_button_container_style_always_declares_display_and_symmetric_vertical_padding() {
        // Without a `display` the button falls back to the UA default; asymmetric
        // vertical padding makes the label sit off-centre.
        for ty in ALL_TYPES {
            let v = CssPropertyWithConditionsVec::from_vec(build_button_container_style(ty, false));
            assert!(
                v.as_ref()
                    .iter()
                    .any(|p| matches!(p.property, CssProperty::Display(_))),
                "{ty:?}: container declares no `display`",
            );
            let (top, bottom) = padding_top_bottom_px(&v);
            assert_eq!(top, Some(control_step(ty).pad_y as f32), "{ty:?}: wrong padding-top");
            assert_eq!(bottom, Some(control_step(ty).pad_y as f32), "{ty:?}: wrong padding-bottom");
            assert_eq!(
                top, bottom,
                "{ty:?}: vertical padding is asymmetric — the label will not be centred"
            );
        }
    }

    /// Every button type must be VISUALLY DISTINGUISHABLE.
    ///
    /// Replaces the 2026-06-02 characterisation test that pinned the opposite:
    /// a bisection probe `return`ed a 3-property minimal style before any of the
    /// type-dependent styling ran, so Default / Primary / Danger rendered
    /// identically on every platform for months. The probe now applies only
    /// under the `web_lift` feature that needed it (see
    /// `build_button_container_style`), and this test is the guard that it never
    /// escapes again.
    #[test]
    fn build_button_container_style_gives_each_type_its_own_look() {
        // The probe shape is what web_lift deliberately keeps; there the
        // distinction genuinely does not exist, so assert the native contract.
        if cfg!(feature = "web_lift") {
            return;
        }

        fn background_of(v: &CssPropertyWithConditionsVec) -> Option<StyleBackgroundContentVec> {
            v.as_ref().iter().find_map(|p| match &p.property {
                CssProperty::BackgroundContent(b) if p.apply_if.as_ref().is_empty() => {
                    b.get_property().cloned()
                }
                _ => None,
            })
        }

        // A background and a text colour exist at all — the probe emitted neither.
        for ty in ALL_TYPES {
            let v = CssPropertyWithConditionsVec::from_vec(build_button_container_style(ty, false));
            assert!(
                v.as_ref()
                    .iter()
                    .any(|p| matches!(p.property, CssProperty::TextColor(_))),
                "{ty:?}: no text colour — is the bisection probe back?",
            );
            // The conditionals are no longer HERE: hover, pressed and focus moved
            // to the theme modules, which is where the dark half of each pair can
            // be written. What this half of the guard still checks is that the
            // base style did not quietly acquire some other conditional rule. The
            // one exception is the underline of a link, which appears if the user has turned on
            // "button shapes" in the accessibility settings of the system.
            assert!(
                v.as_ref()
                    .iter()
                    .all(|p| p.apply_if.as_ref().is_empty() || p.apply_if.as_ref() == BUTTON_SHAPES),
                "{ty:?}: the base style declares a conditional property; states belong in the \
                 theme modules",
            );
            // ...and the guard's real subject — that SOMETHING reacts to the
            // pointer — is asked of the rendered button, where the theme has
            // appended its states.
            let rendered = Button::with_type(AzString::from_const_str("x"), ty).dom();
            assert!(
                crate::widgets::themes::theme_blocks::checks::live_inline(&rendered).iter()
                    .any(|(_, conds)| !conds.as_ref().is_empty()),
                "{ty:?}: the rendered button has no conditional properties at all, so it gives no \
                 feedback on hover, press or focus",
            );
        }

        // The three the user sees side by side must not collide.
        let default_bg = background_of(&CssPropertyWithConditionsVec::from_vec(
            build_button_container_style(ButtonType::Default, false),
        ));
        let primary_bg = background_of(&CssPropertyWithConditionsVec::from_vec(
            build_button_container_style(ButtonType::Primary, false),
        ));
        let danger_bg = background_of(&CssPropertyWithConditionsVec::from_vec(
            build_button_container_style(ButtonType::Danger, false),
        ));
        assert!(default_bg.is_some(), "Default has no background");
        assert_ne!(default_bg, primary_bg, "Default and Primary look identical");
        assert_ne!(default_bg, danger_bg, "Default and Danger look identical");
        assert_ne!(primary_bg, danger_bg, "Primary and Danger look identical");
    }

    // ------------------------------------------------------------------
    // build_button_label_style  (private)
    // ------------------------------------------------------------------

    /// A browser's UA sheet centres a `<button>`'s text ON THE BUTTON, and its content inherits
    /// that, so an author's `text-align` on the button wins. The label declared its own centre,
    /// which no `text-align` on the button could reach: AzMaps' step rows asked for left and
    /// showed their wrapped lines centred.
    #[test]
    fn a_buttons_text_align_is_the_buttons_so_one_set_on_it_reaches_the_label() {
        let align = |v: &CssPropertyWithConditionsVec| {
            v.as_ref().iter().find_map(|p| match &p.property {
                CssProperty::TextAlign(t) => t.get_property().copied(),
                _ => None,
            })
        };
        let b = Button::create(AzString::from("Turn left onto Main Street"));
        assert_eq!(align(&b.resolved_container_style()), Some(StyleTextAlign::Center));
        assert_eq!(align(&b.resolved_label_style()), None, "the label inherits the button's");
        // A caller with a container style of its own did not ask for the centre there: its
        // label keeps declaring it.
        let mut own = b.clone();
        own.container_style =
            OptionCssPropertyWithConditionsVec::Some(CssPropertyWithConditionsVec::from_vec(vec![]));
        assert_eq!(align(&own.resolved_label_style()), Some(StyleTextAlign::Center));
    }

    #[test]
    fn build_button_label_style_declares_the_four_documented_properties_unconditionally() {
        // The label style of a caller's own container style: the centre is the label's.
        let v = CssPropertyWithConditionsVec::from_vec(build_button_label_style(control_size::NORMAL, true));
        assert_eq!(
            v.len(),
            6, // the text size and its two phone twins, the centre, the font, no selection
            "label style gained/lost a property: {:?}",
            properties(&v)
        );

        assert_eq!(font_size_px(&v), Some(control_size::NORMAL.font as f32), "wrong label font size");

        let align = v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::TextAlign(t) => t.get_property().copied(),
            _ => None,
        });
        assert_eq!(
            align,
            Some(StyleTextAlign::Center),
            "a button label must be centred"
        );

        let family = v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::FontFamily(f) => f.get_property().cloned(),
            _ => None,
        });
        let family = family.expect("label style declares no font-family");
        assert_eq!(
            family.as_ref(),
            [StyleFontFamily::SystemType(SystemFontType::Ui)].as_slice(),
            "the label must use the system UI font",
        );

        let user_select = v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::UserSelect(u) => u.get_property().copied(),
            _ => None,
        });
        assert_eq!(
            user_select,
            Some(StyleUserSelect::None),
            "a button label must not be text-selectable"
        );

        // No declaration depends on a state — a stray `:hover` here would make the label
        // font/size flicker on mouse-over. The platform is the one condition (a phone's size).
        assert!(
            v.as_ref().iter().all(|p| {
                p.apply_if
                    .as_ref()
                    .iter()
                    .all(|c| matches!(c, azul_css::dynamic_selector::DynamicSelector::Os(_)))
            }),
            "label style must depend on the platform alone"
        );
    }

    #[test]
    fn build_button_label_style_is_pure() {
        assert_eq!(
            build_button_label_style(control_size::NORMAL, true),
            build_button_label_style(control_size::NORMAL, true),
            "label style is not deterministic"
        );
    }

    // ------------------------------------------------------------------
    // Button::create / Button::with_type  (constructors)
    // ------------------------------------------------------------------

    #[test]
    fn create_is_exactly_with_type_default() {
        for label in adversarial_labels() {
            let a = Button::create(AzString::from(label.as_str()));
            let b = Button::with_type(AzString::from(label.as_str()), ButtonType::Default);
            assert_eq!(
                a,
                b,
                "create() diverged from with_type(_, Default) for a {}-byte label",
                label.len()
            );
            assert_eq!(a.button_type, ButtonType::Default);
        }
    }

    #[test]
    fn with_type_holds_its_post_construction_invariants_for_every_type() {
        for ty in ALL_TYPES {
            for label in adversarial_labels() {
                let b = btn(&label, ty);

                // Fields match the arguments, byte for byte (a NUL must not truncate).
                assert_eq!(
                    b.label.as_str(),
                    label.as_str(),
                    "{ty:?}: label was mangled"
                );
                assert_eq!(
                    b.label.as_str().len(),
                    label.len(),
                    "{ty:?}: label length changed"
                );
                assert_eq!(
                    b.button_type, ty,
                    "{ty:?}: button_type field does not match the argument"
                );

                // Optionals start empty.
                assert!(
                    b.image.is_none(),
                    "{ty:?}: a freshly built button must have no image"
                );
                assert!(
                    b.on_click.is_none(),
                    "{ty:?}: a freshly built button must have no callback"
                );

                // Styles are the ones the builders produce, and the vec lengths are
                // consistent with what was handed to `from_vec`.
                let container = build_button_container_style(ty, false);
                let label_style = build_button_label_style(control_step(ty), false);
                assert_eq!(
                    b.resolved_container_style().len(),
                    container.len(),
                    "{ty:?}: container_style length is inconsistent"
                );
                assert_eq!(
                    b.resolved_container_style().as_ref(),
                    container.as_slice(),
                    "{ty:?}: container_style does not match the builder"
                );
                assert_eq!(
                    b.resolved_label_style().as_ref(),
                    label_style.as_slice(),
                    "{ty:?}: label_style does not match the builder"
                );
                // `with_type` deliberately reuses the label style for the image.
                assert_eq!(
                    b.resolved_image_style().as_ref(),
                    b.resolved_label_style().as_ref(),
                    "{ty:?}: image_style diverged from label_style"
                );
            }
        }
    }

    #[test]
    fn with_type_survives_a_multi_megabyte_label() {
        // 4 MiB of label: no quadratic copy, no truncation, no panic.
        let huge = "\u{1F600}".repeat(1_000_000); // 4 bytes/char
        let b = btn(&huge, ButtonType::Danger);
        assert_eq!(b.label.as_str().len(), 4_000_000);
        assert_eq!(b.label.as_str(), huge.as_str());
    }

    #[test]
    fn buttons_are_cloneable_and_clones_compare_equal() {
        for ty in ALL_TYPES {
            let b = btn("Clone me", ty);
            let c = b.clone();
            assert_eq!(b, c, "{ty:?}: clone() produced a different button");
            assert_eq!(
                format!("{b:?}"),
                format!("{c:?}"),
                "{ty:?}: Debug output diverged between clones"
            );
        }
    }

    // ------------------------------------------------------------------
    // Button::set_button_type / with_button_type
    // ------------------------------------------------------------------

    #[test]
    fn set_button_type_updates_both_the_field_and_the_container_style() {
        let mut b = btn("Save", ButtonType::Default);
        for ty in ALL_TYPES {
            b.set_button_type(ty);
            assert_eq!(b.button_type, ty, "{ty:?}: field not updated");
            assert_eq!(
                b.resolved_container_style().as_ref(),
                build_button_container_style(ty, false).as_slice(),
                "{ty:?}: container_style was not rebuilt for the new type",
            );
        }
    }

    #[test]
    fn set_button_type_is_idempotent_and_never_accumulates_style() {
        // Re-setting the same type must *replace*, never append: an appending
        // implementation would grow the style vec without bound.
        let mut b = btn("Save", ButtonType::Primary);
        let len = b.resolved_container_style().len();
        for _ in 0..100 {
            b.set_button_type(ButtonType::Primary);
        }
        assert_eq!(
            b.resolved_container_style().len(),
            len,
            "container_style grew across repeated set_button_type calls"
        );
        assert_eq!(
            b,
            btn("Save", ButtonType::Primary),
            "set_button_type(same) is not idempotent"
        );
    }

    #[test]
    fn set_button_type_leaves_the_label_and_the_other_styles_untouched() {
        let mut b = btn("Delete", ButtonType::Default);
        let label_style = b.resolved_label_style().clone();
        let image_style = b.resolved_image_style().clone();
        b.set_button_type(ButtonType::Danger);
        assert_eq!(
            b.label.as_str(),
            "Delete",
            "set_button_type clobbered the label"
        );
        assert_eq!(
            b.resolved_label_style(),
            label_style,
            "set_button_type clobbered label_style"
        );
        assert_eq!(
            b.resolved_image_style(),
            image_style,
            "set_button_type clobbered image_style"
        );
    }

    #[test]
    fn with_button_type_round_trips_to_with_type() {
        // create(l).with_button_type(t) must be indistinguishable from with_type(l, t).
        for ty in ALL_TYPES {
            for label in ["", "OK", "\u{1F600}\0"] {
                let built = Button::create(AzString::from(label)).with_button_type(ty);
                let direct = Button::with_type(AzString::from(label), ty);
                assert_eq!(
                    built, direct,
                    "{ty:?}: builder path diverged from with_type for {label:?}"
                );
            }
        }
    }

    #[test]
    fn with_button_type_chains_take_the_last_type() {
        let b = btn("x", ButtonType::Default)
            .with_button_type(ButtonType::Primary)
            .with_button_type(ButtonType::Link)
            .with_button_type(ButtonType::Warning);
        assert_eq!(b.button_type, ButtonType::Warning);
        assert_eq!(b, btn("x", ButtonType::Warning));
    }

    // ------------------------------------------------------------------
    // Button::swap_with_default
    // ------------------------------------------------------------------

    #[test]
    fn swap_with_default_returns_the_original_and_leaves_a_default_button_behind() {
        let mut b = btn("Delete", ButtonType::Danger);
        b.set_image(ImageRef::null_image(
            1,
            1,
            RawImageFormat::RGBA8,
            Vec::new(),
        ));
        b.set_on_click(RefAny::new(7u32), test_click as ButtonOnClickCallbackType);

        let taken = b.swap_with_default();

        // The returned value is the old button, whole.
        assert_eq!(taken.label.as_str(), "Delete");
        assert_eq!(taken.button_type, ButtonType::Danger);
        assert!(
            taken.image.is_some(),
            "the image did not travel with the swapped-out button"
        );
        assert!(
            taken.on_click.is_some(),
            "the callback did not travel with the swapped-out button"
        );

        // ... and what is left behind is a pristine empty Default button.
        assert_eq!(b.label.as_str(), "");
        assert_eq!(b.button_type, ButtonType::Default);
        assert!(
            b.image.is_none(),
            "the swapped-in default still carries an image"
        );
        assert!(
            b.on_click.is_none(),
            "the swapped-in default still carries a callback"
        );
        assert_eq!(
            b,
            Button::create(AzString::from("")),
            "swap_with_default left a non-default button"
        );
    }

    #[test]
    fn swap_with_default_is_stable_under_repetition() {
        // Repeated swapping must not double-free or drift: after the first call the
        // button is already default, so every further call is a no-op swap.
        let mut b = btn("x", ButtonType::Info);
        let first = b.swap_with_default();
        assert_eq!(first.label.as_str(), "x");
        for _ in 0..1000 {
            let taken = b.swap_with_default();
            assert_eq!(taken, Button::create(AzString::from("")));
            assert_eq!(b, Button::create(AzString::from("")));
        }
    }

    // ------------------------------------------------------------------
    // Button::set_image
    // ------------------------------------------------------------------

    #[test]
    fn set_image_stores_the_image_and_replaces_a_previous_one() {
        let mut b = btn("With icon", ButtonType::Primary);
        assert!(b.image.is_none());

        b.set_image(ImageRef::null_image(
            16,
            16,
            RawImageFormat::RGBA8,
            Vec::new(),
        ));
        assert!(b.image.is_some(), "set_image did not store the image");
        let first_id = b
            .image
            .as_ref()
            .map(|i| i.id)
            .expect("image must be present");

        b.set_image(ImageRef::null_image(
            32,
            32,
            RawImageFormat::RGB8,
            Vec::new(),
        ));
        let second_id = b
            .image
            .as_ref()
            .map(|i| i.id)
            .expect("image must be present");
        assert_ne!(
            first_id, second_id,
            "set_image did not replace the previous image"
        );
    }

    #[test]
    fn set_image_accepts_degenerate_and_extreme_dimensions() {
        // A null image carries only its metadata, so these must not allocate,
        // overflow (`w * h * bpp`) or panic.
        let extremes = [
            (0usize, 0usize),
            (0, 4096),
            (4096, 0),
            (1, usize::MAX),
            (usize::MAX, usize::MAX),
        ];
        for (w, h) in extremes {
            let mut b = btn("x", ButtonType::Default);
            b.set_image(ImageRef::null_image(
                w,
                h,
                RawImageFormat::RGBA8,
                Vec::new(),
            ));
            assert!(b.image.is_some(), "{w}x{h}: image was dropped");
            let dom = b.dom();
            assert_eq!(
                dom.children.as_ref().len(),
                2,
                "{w}x{h}: expected an image child and a label child"
            );
        }
    }

    // ------------------------------------------------------------------
    // Button::set_on_click / with_on_click
    // ------------------------------------------------------------------

    #[test]
    fn set_on_click_stores_the_callback_and_replaces_a_previous_one() {
        let mut b = btn("Click", ButtonType::Primary);
        assert!(b.on_click.is_none());

        b.set_on_click(RefAny::new(1u32), test_click as ButtonOnClickCallbackType);
        assert!(
            b.on_click.is_some(),
            "set_on_click did not store the callback"
        );

        b.set_on_click(RefAny::new(2u32), other_click as ButtonOnClickCallbackType);
        let stored = b.on_click.as_ref().expect("callback must be present");
        assert_eq!(
            stored.callback.cb as *const () as usize,
            other_click as ButtonOnClickCallbackType as *const () as usize,
            "the second set_on_click did not replace the first",
        );

        // ... and it replaced rather than accumulated: the DOM still fires once.
        let dom = b.dom();
        assert_eq!(
            dom.root.callbacks.as_ref().len(),
            1,
            "a re-set callback was appended instead of replaced"
        );
    }

    /// `ButtonOnClick::create` builds the hook `with_on_click` stores, so an
    /// app that hands a widget a ready hook (a status bar's zoom buttons)
    /// writes no struct literal.
    #[test]
    fn a_hook_made_with_create_is_the_one_with_on_click_stores() {
        let made = ButtonOnClick::create(RefAny::new(7u32), test_click as ButtonOnClickCallbackType);
        let stored = btn("Zoom", ButtonType::Primary)
            .with_on_click(RefAny::new(7u32), test_click as ButtonOnClickCallbackType)
            .on_click
            .into_option()
            .expect("with_on_click stores a hook");
        assert_eq!(made.callback, stored.callback);
        assert!(matches!(made.callback.ctx, azul_core::refany::OptionRefAny::None));
        let mut data = made.refany.clone();
        assert_eq!(data.downcast_ref::<u32>().map(|v| *v), Some(7));
    }

    #[test]
    fn with_on_click_round_trips_the_function_pointer_and_the_payload_into_the_dom() {
        let cb: ButtonOnClickCallbackType = test_click;
        let expected_ptr = cb as *const () as usize;

        let dom = btn("Click", ButtonType::Success)
            .with_on_click(RefAny::new(0xDEAD_BEEF_u32), cb)
            .dom();

        let callbacks = dom.root.callbacks.as_ref();
        assert_eq!(callbacks.len(), 1, "exactly one click callback is expected");
        assert_eq!(
            callbacks[0].event,
            EventFilter::Hover(HoverEventFilter::Click),
            "the button must fire on mouse-up, not on any other filter",
        );
        assert_eq!(
            callbacks[0].callback.cb, expected_ptr,
            "the fn pointer was corrupted on the way into the DOM"
        );

        // The RefAny payload survives the move into the DOM (shared, not copied).
        let mut data = callbacks[0].refany.clone();
        assert_eq!(
            *data.downcast_ref::<u32>().expect("payload changed type"),
            0xDEAD_BEEF,
            "payload was corrupted"
        );
        assert!(
            data.downcast_ref::<u64>().is_none(),
            "downcast to the wrong type must fail, not reinterpret"
        );
    }

    #[test]
    fn with_on_click_accepts_a_generic_callback_without_mangling_the_pointer() {
        // The `From<Callback>` arm transmutes the fn pointer — this is the FFI path
        // (Python/C) into the same slot, so the pointer must come out untouched.
        let generic = Callback {
            cb: test_click,
            ctx: azul_core::refany::OptionRefAny::None,
        };
        let raw: ButtonOnClickCallbackType = test_click;
        let expected_ptr = raw as *const () as usize;

        let dom = btn("Click", ButtonType::Info)
            .with_on_click(RefAny::new(1u8), generic)
            .dom();
        let callbacks = dom.root.callbacks.as_ref();
        assert_eq!(callbacks.len(), 1);
        assert_eq!(
            callbacks[0].callback.cb, expected_ptr,
            "the Callback -> ButtonOnClickCallback transmute mangled the pointer"
        );
    }

    #[test]
    fn a_button_without_a_callback_registers_no_callbacks() {
        for ty in ALL_TYPES {
            let dom = btn("Inert", ty).dom();
            assert!(
                dom.root.callbacks.as_ref().is_empty(),
                "{ty:?}: a callback appeared out of nowhere"
            );
        }
    }

    // ------------------------------------------------------------------
    // Button::dom
    // ------------------------------------------------------------------

    #[test]
    fn dom_builds_a_focusable_button_node_with_the_base_and_type_class() {
        for ty in ALL_TYPES {
            let dom = btn("OK", ty).dom();

            assert!(
                matches!(dom.root.get_node_type(), NodeType::Button),
                "{ty:?}: root is not a Button node"
            );
            assert_eq!(
                dom.root.flags.get_tab_index(),
                Some(TabIndex::Auto),
                "{ty:?}: the button is not keyboard-focusable",
            );
            assert_eq!(
                classes(&dom),
                vec![
                    "__azul-native-button".to_string(),
                    ty.class_name().to_string(),
                    // The theme marker the render path adds — `Button::dom` renders through
                    // `flat::button` / `flora::button`, which tag the node with their theme.
                    "__azul-theme-flat".to_string(),
                ],
                "{ty:?}: wrong classes (base class first, then the type class)",
            );
            assert!(
                !dom.root.style.is_empty(),
                "{ty:?}: the container style did not reach the node"
            );
        }
    }

    /// `ButtonType::surface` decides what the theme may do in dark mode: the
    /// neutral (Default) face takes the theme's dark face; a coloured command
    /// keeps its own colour — no dark background twin at all — and the link
    /// has no face. A blue primary button on a dark window stays blue.
    #[test]
    fn only_the_neutral_surface_takes_a_dark_face() {
        use azul_css::props::property::CssPropertyType;

        // RESTING dark twins only — `[Theme(Dark)]` and nothing else. The
        // hover/pressed twins from `button_states` carry a pseudo-state too,
        // and a coloured command legitimately has those (in its own colour).
        let dark_backgrounds = |ty: ButtonType| {
            use azul_css::dynamic_selector::{DynamicSelector, ThemeCondition};
            // Read as the app theme the test builds for sees it: a button
            // with no theme carries every theme's `@theme(<name>)` block.
            crate::widgets::themes::theme_blocks::checks::live_inline(&btn("OK", ty).dom())
                .iter()
                .filter(|(p, c)| {
                    p.get_type() == CssPropertyType::BackgroundContent
                        && !c.as_ref().is_empty()
                        && c.as_ref()
                            .iter()
                            .all(|s| matches!(s, DynamicSelector::Mode(azul_css::dynamic_selector::ModeCondition::Dark)))
                })
                .count()
        };
        assert!(
            dark_backgrounds(ButtonType::Default) >= 1,
            "the neutral face takes the theme's dark face"
        );
        for ty in [
            ButtonType::Primary,
            ButtonType::Secondary,
            ButtonType::Success,
            ButtonType::Danger,
            ButtonType::Warning,
            ButtonType::Info,
        ] {
            assert_eq!(ty.surface(), ButtonSurface::OwnColour);
            assert_eq!(
                dark_backgrounds(ty),
                0,
                "{ty:?}: a coloured command keeps its colour in dark mode"
            );
        }
        assert_eq!(ButtonType::Link.surface(), ButtonSurface::NoSurface);
        assert_eq!(ButtonType::Default.surface(), ButtonSurface::Neutral);
    }

    #[test]
    fn dom_carries_the_container_style_on_the_root_and_the_label_style_on_the_child() {
        for ty in ALL_TYPES {
            let b = btn("OK", ty);
            let container: Vec<CssProperty> = b
                .resolved_container_style()
                .as_ref()
                .iter()
                .filter(|p| p.apply_if.as_ref().is_empty())
                .map(|p| p.property.clone())
                .collect();
            let label_style = properties(&b.resolved_label_style());
            let dom = b.dom();

            // Only the RESTING declarations: the theme appends hover, pressed
            // and focus rules on top of the container style, and those are not
            // part of what the widget declared. Two resting declarations ARE
            // the theme's, after the style the button owns (a caller's own
            // style gets neither): the neutral face's Office 2010 raised
            // gradient (white over silver), and the pointer fade
            // (`decl::state_fade`, its unconditional half) - of the face, or
            // for a link, which has no face, of its opacity: it dims while
            // pressed.
            let mut expected = container;
            {
                use crate::widgets::themes::{decl, flat};
                if ty.surface() == ButtonSurface::Neutral {
                    expected.push(decl::layers(vec![decl::face(flat::LIGHT_RT, flat::LIGHT_RB)]));
                }
                // The unconditional half of the fade: a link dims (`opacity`), any other kind fades its
                // face and steps its label (`flat::flat_face_fade`, the one rule the themes share).
                let fade = if ty == ButtonType::Link {
                    let [fade, _pressed] = decl::state_fade(&["opacity"], decl::BUTTON_FADE_MS);
                    fade
                } else {
                    flat::flat_face_fade(ty).remove(0)
                };
                expected.push(fade.property);
            }
            assert_eq!(
                theme_probe::unconditional(&dom),
                expected,
                "{ty:?}: the root inline style is not the container style (+ the theme's fade)"
            );

            let children = dom.children.as_ref();
            assert_eq!(
                children.len(),
                1,
                "{ty:?}: an image-less button is a Button node with exactly one <p> label child"
            );
            assert_eq!(
                p_label_of(&children[0]),
                Some("OK"),
                "{ty:?}: the label was mangled"
            );
            assert_eq!(
                inline_properties(&children[0]),
                label_style,
                "{ty:?}: the label style is not on the label node"
            );
        }
    }

    #[test]
    fn dom_puts_the_image_before_the_label_and_keeps_the_child_count_cache_honest() {
        let mut b = btn("Save", ButtonType::Primary);
        b.set_image(ImageRef::null_image(
            16,
            16,
            RawImageFormat::RGBA8,
            Vec::new(),
        ));
        let image_style = properties(&b.resolved_image_style());
        let dom = b.dom();

        let children = dom.children.as_ref();
        assert_eq!(
            children.len(),
            2,
            "an image button renders the image and the label"
        );
        assert!(
            matches!(children[0].root.get_node_type(), NodeType::Image(_)),
            "the image must come first (left of the label)"
        );
        assert_eq!(
            p_label_of(&children[1]),
            Some("Save"),
            "the label must be the second child"
        );
        assert_eq!(
            inline_properties(&children[0]),
            image_style,
            "the image style is not on the image node"
        );

        // `estimated_total_children` is a cache that, if wrong, makes the compact-DOM
        // conversion under-allocate its arenas and write out of bounds.
        assert_eq!(
            dom.estimated_total_children,
            count_descendants(&dom),
            "estimated_total_children is out of sync with the real subtree",
        );
    }

    #[test]
    fn dom_child_count_cache_is_honest_without_an_image_too() {
        for ty in ALL_TYPES {
            let dom = btn("x", ty).dom();
            assert_eq!(
                dom.estimated_total_children,
                count_descendants(&dom),
                "{ty:?}: stale estimated_total_children"
            );
            assert_eq!(
                dom.estimated_total_children, 2,
                "{ty:?}: an image-less button has the <p> label and its text node"
            );
        }
    }

    #[test]
    fn dom_holds_adversarial_labels_as_the_input_rule_reads_them() {
        for label in adversarial_labels() {
            // The DOM holds a text as the input rule reads it (NUL, controls and U+FFFE /
            // U+FFFF as U+FFFD, CR LF as LF); nothing else of the label may change.
            let ruled = azul_css::input_chars::normalize_input_text(&label);
            let dom = btn(&label, ButtonType::Default).dom();
            let children = dom.children.as_ref();
            assert_eq!(children.len(), 1);
            let text =
                p_label_of(&children[0]).expect("the label child is not a <p>-wrapped text node");
            assert_eq!(
                text,
                &*ruled,
                "a {}-byte label was mangled",
                label.len()
            );
            assert_eq!(
                text.len(),
                ruled.len(),
                "a NUL or a wide char truncated the label"
            );
        }
    }

    #[test]
    fn dom_of_a_button_whose_label_looks_like_a_class_name_does_not_leak_into_the_classes() {
        // The label is user data — it must never be able to add a CSS class.
        let dom = btn("__azul-btn-danger", ButtonType::Primary).dom();
        assert_eq!(
            classes(&dom),
            vec![
                "__azul-native-button".to_string(),
                "__azul-btn-primary".to_string(),
                // The theme marker the render path adds — `Button::dom` renders through
                // `flat::button` / `flora::button`, which tag the node with their theme.
                "__azul-theme-flat".to_string(),
            ],
            "the label leaked into the class list",
        );
    }

    #[test]
    fn dom_renders_the_type_the_button_was_last_set_to() {
        for ty in ALL_TYPES {
            let dom = btn("x", ButtonType::Default).with_button_type(ty).dom();
            assert!(
                classes(&dom).contains(&ty.class_name().to_string()),
                "{ty:?}: the DOM still carries the old type class",
            );
        }
    }

    #[test]
    fn dom_is_deterministic_across_identical_buttons() {
        // Same inputs, same tree: the node type, classes and inline styles must all
        // be reproducible (only the ImageRef/RefAny identities may differ).
        for ty in ALL_TYPES {
            let a = btn("Same", ty).dom();
            let b = btn("Same", ty).dom();
            assert_eq!(
                a.root.get_node_type(),
                b.root.get_node_type(),
                "{ty:?}: node type differs"
            );
            assert_eq!(classes(&a), classes(&b), "{ty:?}: classes differ");
            assert_eq!(
                inline_properties(&a),
                inline_properties(&b),
                "{ty:?}: inline style differs"
            );
            assert_eq!(
                a.children.as_ref().len(),
                b.children.as_ref().len(),
                "{ty:?}: child count differs"
            );
        }
    }
}

/// Following the app theme (`theme: None`): the DOM carries every widget
/// theme's `@theme(<name>)` block and renders the app theme's; a pinned
/// widget (`with_theme`) ignores the app theme (T2 migration, T1 report
/// section 4).
#[cfg(test)]
mod link_focus_tests {
    use super::*;
    use crate::widgets::themes::{theme_checks::has_focus_ring, UiTheme};

    /// A link button is a keyboard stop like every button, so it shows
    /// focus in both themes and both modes (an icon-only link - a timeline
    /// track's mute toggle - had no visible focus at all).
    #[test]
    fn a_button_without_a_surface_is_underlined_for_who_asked_for_button_shapes() {
        let underlined = |button_type: ButtonType| {
            build_button_container_style(button_type, false).iter().any(|p| {
                matches!(p.property, CssProperty::TextDecoration(_)) && p.apply_if.as_ref() == BUTTON_SHAPES
            })
        };
        assert!(underlined(ButtonType::Link));
        assert!(!underlined(ButtonType::Default) && !underlined(ButtonType::Primary), "these show their shape always");
    }

    /// The words of a link are underlined; under an icon alone the line would read as a stroke of it.
    #[test]
    fn an_icon_that_is_a_link_has_no_line_under_it() {
        use azul_css::props::property::CssPropertyType;

        use crate::widgets::themes::theme_checks::resolve;
        for dark in [false, true] {
            let line = |label: &str| {
                let dom = Button::with_type(AzString::from(label), ButtonType::Link)
                    .with_icon(AzString::from("close"))
                    .with_theme(UiTheme::Flora)
                    .dom();
                resolve(&dom, CssPropertyType::TextDecoration, dark, None)
            };
            assert_eq!(line(""), None, "dark: {dark}");
            assert!(line("Open").is_some(), "dark: {dark}");
        }
    }

    #[test]
    fn a_link_button_shows_where_the_keyboard_focus_is() {
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            for label in ["", "Open"] {
                let dom = Button::with_type(AzString::from(label), ButtonType::Link)
                    .with_icon(AzString::from("volume_up"))
                    .with_theme(theme)
                    .dom();
                assert!(has_focus_ring(&dom, false), "{theme:?} {label:?}: no light focus ring");
                assert!(has_focus_ring(&dom, true), "{theme:?} {label:?}: no dark focus ring");
            }
        }
    }
}

#[cfg(test)]
mod press_tests {
    use azul_css::{dynamic_selector::PseudoStateType, props::property::CssPropertyType};

    use super::*;
    use crate::widgets::themes::{theme_checks::resolve, UiTheme};

    /// What a press can change on a button's face.
    const FACE: [CssPropertyType; 5] = [
        CssPropertyType::BackgroundContent,
        CssPropertyType::Opacity,
        CssPropertyType::TextColor,
        CssPropertyType::BoxShadowTop,
        CssPropertyType::BoxShadowLeft,
    ];

    /// The user's report: Submit plays a press animation, other buttons do
    /// not. Every button type shows a pressed face (`:active`) in both themes
    /// and both modes, the link included - the face the press animation walks
    /// to, for the pointer and for Space / Enter alike.
    #[test]
    fn every_button_type_shows_a_pressed_face() {
        let types = [
            ButtonType::Default,
            ButtonType::Primary,
            ButtonType::Secondary,
            ButtonType::Success,
            ButtonType::Danger,
            ButtonType::Warning,
            ButtonType::Info,
            ButtonType::Link,
            ButtonType::Illuminated,
        ];
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            for ty in types {
                // Labelled, and icon-only as a toolbar's or a player's key.
                let shapes = [
                    ("labelled", Button::with_type(AzString::from("Go"), ty)),
                    (
                        "icon-only",
                        Button::with_type(AzString::from(""), ty)
                            .with_icon(AzString::from("add")),
                    ),
                ];
                for (shape, button) in shapes {
                    let dom = button.with_theme(theme).dom();
                    for dark in [false, true] {
                        let pressed = FACE.iter().any(|prop| {
                            resolve(&dom, *prop, dark, Some(PseudoStateType::Active))
                                .is_some_and(|p| Some(p) != resolve(&dom, *prop, dark, None))
                        });
                        assert!(
                            pressed,
                            "{theme:?} {ty:?} {shape} (dark: {dark}): no pressed face"
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod app_theme_tests {
    use super::*;
    use crate::widgets::themes::{theme_blocks::checks, UiTheme};

    const TYPES: [ButtonType; 8] = [
        ButtonType::Default,
        ButtonType::Primary,
        ButtonType::Secondary,
        ButtonType::Success,
        ButtonType::Danger,
        ButtonType::Warning,
        ButtonType::Info,
        ButtonType::Link,
    ];

    #[test]
    fn a_button_without_a_theme_follows_the_app_theme() {
        for ty in TYPES {
            let button = || Button::create(azul_css::AzString::from("OK")).with_button_type(ty);
            checks::assert_follows_the_app_theme(
                &format!("button {ty:?}"),
                || button().dom(),
                |t: UiTheme| button().with_theme(t).dom(),
            );
        }
    }

    /// R5: the button's centred inline row, its pointer, the label's and the
    /// icons' unselectable text are the button's BASE, declared once outside
    /// every `@theme` block. Every type; plain, with a leading icon and with a
    /// trailing one; a submit button.
    #[test]
    fn a_button_declares_its_structure_once_for_every_theme() {
        use crate::widgets::themes::theme_checks::assert_structure_is_shared;
        for t in checks::BOTH {
            for ty in TYPES {
                let plain = || Button::create(azul_css::AzString::from("OK")).with_button_type(ty);
                let variants = [
                    ("plain", plain()),
                    ("with an icon", plain().with_icon(azul_css::AzString::from("add"))),
                    (
                        "with a trailing icon",
                        plain().with_trailing_icon(azul_css::AzString::from("arrow_drop_down")),
                    ),
                ];
                for (what, button) in variants {
                    let dom = checks::under(t, || button.dom());
                    assert_structure_is_shared(
                        &format!("button {ty:?} {what} built for {}", t.name()),
                        &dom,
                        &[],
                    );
                }
            }
            let submit = checks::under(t, || {
                Button::create_submit(azul_css::AzString::from("Send")).dom()
            });
            assert_structure_is_shared(
                &format!("submit button built for {}", t.name()),
                &submit,
                &[],
            );
        }
    }

    #[test]
    fn a_submit_button_without_a_theme_follows_the_app_theme() {
        let button = || Button::create_submit(azul_css::AzString::from("Send"));
        checks::assert_follows_the_app_theme(
            "submit button",
            || button().dom(),
            |t: UiTheme| button().with_theme(t).dom(),
        );
    }
}

#[cfg(test)]
mod disabled_and_toggled_tests {
    use azul_core::{
        a11y::AccessibilityState,
        dom::{EventFilter, HoverEventFilter, TabIndex},
    };
    use azul_css::{
        dynamic_selector::{DynamicSelector, PseudoStateType},
        props::property::CssProperty,
    };

    use super::*;
    use crate::widgets::themes::UiTheme;

    extern "C" fn app_click(_: RefAny, _: CallbackInfo) -> Update {
        Update::RefreshDom
    }

    fn has_class(dom: &Dom, class: &str) -> bool {
        dom.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .any(|c| matches!(c, IdOrClass::Class(s) if s.as_str() == class))
    }

    fn states(dom: &Dom) -> Vec<AccessibilityState> {
        dom.root
            .get_accessibility_info()
            .map(|a| a.states.as_ref().to_vec())
            .unwrap_or_default()
    }

    /// A command that cannot run now (Calculator's dimmed key, a dialog's
    /// greyed OK) is a DISABLED button, not a dimmed div: it keeps its place
    /// and its keyboard stop, never runs its click, drops the hover / pressed
    /// paint, is dimmed, is announced unavailable with the reason as its
    /// description and shows the reason on hover and click - in both themes,
    /// as RibbonButton's disabled state does.
    #[test]
    fn a_disabled_button_is_dimmed_inert_and_says_why_in_both_themes() {
        let reason = "Select a file to delete";
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let button = Button::with_type(AzString::from("Delete"), ButtonType::Danger)
                .with_on_click(RefAny::new(7u32), app_click as ButtonOnClickCallbackType)
                .with_disabled(AzString::from(reason));
            assert!(button.is_disabled());
            let dom = button.with_theme(theme).dom();

            assert!(has_class(&dom, BUTTON_DISABLED_CLASS), "{theme:?}");
            assert_eq!(dom.root.get_tab_index(), Some(TabIndex::Auto), "{theme:?}: still a stop");
            assert!(states(&dom).contains(&AccessibilityState::Unavailable), "{theme:?}");
            assert_eq!(
                dom.root
                    .get_accessibility_info()
                    .and_then(|a| a.description.as_ref().map(|d| d.as_str().to_string())),
                Some(String::from(reason)),
                "{theme:?}: the reason is the description"
            );

            let mut dimmed = false;
            for (prop, conditions) in dom.root.style.iter_inline_properties() {
                let pressed = conditions.as_ref().iter().any(|c| {
                    matches!(
                        c,
                        DynamicSelector::PseudoState(PseudoStateType::Hover | PseudoStateType::Active)
                    )
                });
                assert!(!pressed, "{theme:?}: a disabled button has no hover / pressed paint: {prop:?}");
                // Dimmed: faded as a whole (the shared rule, flat), or set
                // on flora's disabled paper - its faded ink and rule, the
                // specimen's DISABLED button (no opacity: the paper stays
                // paper).
                if let CssProperty::Opacity(o) = prop {
                    if o.get_property().is_some_and(|o| o.inner.normalized() < 0.75) {
                        dimmed = true;
                    }
                }
                if let CssProperty::TextColor(c) = prop {
                    let paper_ink = crate::widgets::themes::flora::LIGHT_DISTX;
                    if conditions.as_ref().is_empty()
                        && c.get_property().is_some_and(|c| c.inner == paper_ink)
                    {
                        dimmed = true;
                    }
                }
            }
            assert!(dimmed, "{theme:?}: a disabled button is dimmed");

            let callbacks = dom.root.get_callbacks().as_ref();
            for cb in callbacks {
                let mut data = cb.refany.clone();
                assert!(data.downcast_ref::<u32>().is_none(), "{theme:?}: the app's click is gone");
            }
            let events: Vec<EventFilter> = callbacks.iter().map(|cb| cb.event).collect();
            for wanted in [
                EventFilter::Hover(HoverEventFilter::MouseEnter),
                EventFilter::Hover(HoverEventFilter::MouseLeave),
                EventFilter::Hover(HoverEventFilter::Click),
            ] {
                assert!(events.contains(&wanted), "{theme:?}: {wanted:?} shows the reason");
            }
        }
        let enabled = Button::create(AzString::from("Delete")).with_disabled(AzString::from(""));
        assert!(!enabled.is_disabled(), "an empty reason enables it");
    }

    /// A keyboard user never hovers: a disabled button that takes the
    /// focus (it keeps its Tab stop) shows its reason as the pointer's
    /// hover does, and hides it when the focus leaves (user decision D1,
    /// 2026-10-05: the reason on hover AND on keyboard focus).
    #[test]
    fn a_disabled_button_shows_its_reason_on_keyboard_focus_too() {
        use azul_core::{
            dom::{DomId, DomNodeId, NodeId},
            events::FocusEventFilter,
            styled_dom::{NodeHierarchyItemId, StyledDom},
        };

        use crate::{callbacks::CallbackChange, widgets::roving::test_support as rv};

        let reason = "Select a file to delete";
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let dom = Button::create(AzString::from("Delete"))
                .with_disabled(AzString::from(reason))
                .with_theme(theme)
                .dom();
            let events: Vec<EventFilter> =
                dom.root.get_callbacks().as_ref().iter().map(|cb| cb.event).collect();
            for wanted in [
                EventFilter::Focus(FocusEventFilter::FocusReceived),
                EventFilter::Focus(FocusEventFilter::FocusLost),
            ] {
                assert!(events.contains(&wanted), "{theme:?}: {wanted:?} on a disabled button");
            }
            let styled = StyledDom::create_from_dom(dom);
            let root = DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(0))),
            };
            let (_, focused) = rv::fire(&styled, root, EventFilter::Focus(FocusEventFilter::FocusReceived))
                .expect("the focus reaches a disabled button");
            assert!(
                focused
                    .iter()
                    .any(|c| matches!(c, CallbackChange::ShowTooltip { text, .. } if text.as_str() == reason)),
                "{theme:?}: the focus shows the reason: {focused:?}"
            );
            let (_, left) = rv::fire(&styled, root, EventFilter::Focus(FocusEventFilter::FocusLost))
                .expect("the focus leaves a disabled button");
            assert!(
                left.iter().any(|c| matches!(c, CallbackChange::HideTooltip { .. })),
                "{theme:?}: the reason goes with the focus: {left:?}"
            );
        }
    }

    /// A toggle button (Bold, a calculator mode key) is announced pressed or
    /// not pressed (`aria-pressed`) and shows the pressed face while on - in
    /// both themes; switched off it looks like a plain button.
    #[test]
    fn a_toggled_button_is_announced_pressed_and_shows_the_pressed_face_in_both_themes() {
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            for ty in [ButtonType::Default, ButtonType::Primary] {
                let make = || Button::with_type(AzString::from("Bold"), ty).with_theme(theme);
                let on = make().with_toggled(true).dom();
                let off = make().with_toggled(false).dom();
                let plain = make().dom();
                assert!(states(&on).contains(&AccessibilityState::CheckedTrue), "{theme:?} {ty:?}");
                assert!(states(&off).contains(&AccessibilityState::CheckedFalse), "{theme:?} {ty:?}");
                assert!(
                    !states(&plain)
                        .iter()
                        .any(|s| matches!(s, AccessibilityState::CheckedTrue | AccessibilityState::CheckedFalse)),
                    "{theme:?} {ty:?}: a plain button is no toggle"
                );
                assert_ne!(on.root.get_style(), off.root.get_style(), "{theme:?} {ty:?}: on is pressed in");
                assert_eq!(off.root.get_style(), plain.root.get_style(), "{theme:?} {ty:?}: off is the plain face");
            }
        }
    }
}

#[cfg(test)]
#[path = "button_tooltip_test.rs"]
mod button_tooltip_test;

#[cfg(test)]
#[path = "button_icon_gap_test.rs"]
mod button_icon_gap_test;
