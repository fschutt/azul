//! A colour swatch that opens a colour picker in a real popup window.
//!
//! The swatch is the control the app places in its layout; clicking it opens
//! a `<transient-window>` anchored below it (a real OS popup — see
//! `azul_core::transient`) holding a Chrome-style picker: a saturation/value
//! plane, a hue bar, a preview swatch with the hex value, and R/G/B fields.
//! Every change fires `on_value_change` with the new colour; the app stores
//! it and passes it back into `ColorInput::create`, like every other widget
//! here. The popup closes on an outside click, Escape, or a second click on
//! the swatch — the engine handles all three, so the app carries no flag.
//!
//! What persists across the app's rebuilds lives in the swatch's dataset
//! (`ColorPickerData`, kept by a merge callback): whether the picker is open,
//! the hue/saturation the user is on (so dragging through black does not
//! forget the hue), and an in-progress drag.

use alloc::{format, string::String, vec, vec::Vec};

use azul_core::{
    callbacks::Update,
    dom::{Dom, DomNodeId, NodeData, NodeType},
    refany::RefAny,
    transient::{TransientAnchor, TransientDismiss, TransientWindowConfig},
};
use azul_css::dynamic_selector::{
    CssPropertyWithConditions, CssPropertyWithConditionsVec, OptionCssPropertyWithConditionsVec,
};
#[allow(clippy::wildcard_imports)]
// widget/render module pulls in the css property/value types it builds with
use azul_css::{
    props::{
        basic::*,
        layout::*,
        property::{CssProperty, *},
        style::*,
    },
    OptionString, *,
};

use crate::callbacks::{Callback, CallbackInfo};

/// Rectangular input that displays a color and opens a picker when clicked.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct ColorInput {
    /// Wrapped color value, dialog title, and value-change callback.
    pub color_input_state: ColorInputStateWrapper,
    /// CSS properties for the color swatch.
    ///
    /// - `None` applies the widget's default style; `Some(empty)` applies no CSS properties.
    pub style: OptionCssPropertyWithConditionsVec,
    /// Accessible name forwarded to the widget's accessibility node at build time.
    pub accessibility_name: OptionString,
    /// Explicit widget theme (`with_theme`), or `None` to follow the app theme (`AppConfig::with_theme`, `CallbackInfo::set_theme`).
    pub theme: crate::widgets::themes::OptionUiTheme,
}

/// What a theme decides about a colour input: the swatch's own additions and
/// the picker panel's surfaces - SKINS, paint and metrics. [`build`] keeps
/// the structure (the live updates find the panel's parts by position), each
/// part's layout (`PICKER_*_BASE_CSS`, the same in every theme, a sheet of its
/// own before the skin's) and the behaviour; built by
/// `themes::flat::color_input` and `themes::flora::color_input`.
pub(crate) struct ColorInputLook {
    /// Appended to the swatch's own style (after its colour), when the
    /// widget owns that style: its frame and its focus ring.
    pub swatch: Vec<CssPropertyWithConditions>,
    /// The picker panel's skin CSS, light and dark (its layout is
    /// [`PICKER_PANEL_BASE_CSS`]).
    pub panel_css: &'static str,
    /// The preview swatch's frame CSS (its layout is
    /// [`PICKER_PREVIEW_BASE_CSS`]).
    pub preview_css: &'static str,
    /// The eyedropper button's skin CSS (its layout is
    /// [`PICKER_EYEDROPPER_BASE_CSS`]).
    pub eyedropper_css: &'static str,
    /// The grip handle's CSS (a bar: size, radius, paint).
    pub grip_handle_css: &'static str,
    /// Inline additions to the plane, hue and alpha bars - keyboard stops,
    /// so their focus ring.
    pub slider_focus: Vec<CssPropertyWithConditions>,
    /// The theme's marker class on the swatch, if it has one.
    pub marker: Option<&'static str>,
    /// The widget theme this look is: the picker's panel, built when its
    /// popup is shown ([`picker_content`]), is built in the same one.
    pub theme: crate::widgets::themes::UiTheme,
}

// ---- the base: the picker's structure, in every theme ----
//
// What lays the picker out is the same whichever theme paints it, so it is
// the widget's own: `picker_panel` gives each part its base sheet FIRST, then
// the theme's skin sheet (`ColorInputLook`). A CSS string is one rule, and a
// rule is never split between the themes: a layout written in the same
// string as the paint went into each `@theme` block with it. Written apart,
// it is declared once for every theme (R5).

/// The picker panel: a column of its parts.
pub(crate) const PICKER_PANEL_BASE_CSS: &str = "display: flex; flex-direction: column;";
/// The preview: the containing block of its checkerboard and colour overlay
/// (absolutely positioned), clipped to its frame.
pub(crate) const PICKER_PREVIEW_BASE_CSS: &str = "position: relative; overflow: hidden;";
/// The eyedropper: a button that centres its icon.
pub(crate) const PICKER_EYEDROPPER_BASE_CSS: &str =
    "display: flex; align-items: center; justify-content: center; cursor: pointer;";

// ---- the flat skin ----

/// The established panel CSS (the flat look; its layout is
/// [`PICKER_PANEL_BASE_CSS`]).
pub(crate) const PANEL_CSS: &str =
    "gap: 8px; padding: 8px; background: #ffffff; border: 1px solid #c8c8c8; border-radius: 6px; \
     box-shadow: 0px 4px 16px rgba(0, 0, 0, 0.25); font-size: 12px; color: #202020; @media \
     (prefers-color-scheme: dark) { background: system:window-background; border-color: \
     system:separator; color: system:text; }";
/// The established preview frame CSS (the flat look; its layout is
/// [`PICKER_PREVIEW_BASE_CSS`]). The frame's grey had no night value; it
/// takes the desktop's separator, as the panel's own border does.
pub(crate) const PREVIEW_CSS: &str = "width: 28px; height: 28px; border-radius: 4px; border: 1px \
                                      solid #c8c8c8; @media (prefers-color-scheme: dark) { \
                                      border-color: system:separator; }";
/// The established eyedropper CSS (the flat look; its layout is
/// [`PICKER_EYEDROPPER_BASE_CSS`]).
pub(crate) const EYEDROPPER_CSS: &str =
    "width: 28px; height: 28px; border: 1px solid #c8c8c8; border-radius: 4px; background: \
     #f4f4f4; color: #404040; font-size: 18px; @media (prefers-color-scheme: dark) { background: \
     system:button-face; color: system:button-text; border-color: system:separator; }";
/// The established grip-handle CSS (the flat look), with the desktop's
/// separator as its night value (it had none).
pub(crate) const GRIP_HANDLE_CSS: &str =
    "width: 36px; height: 4px; border-radius: 2px; background: #c8c8c8; @media \
     (prefers-color-scheme: dark) { background: system:separator; }";

/// Callback function type invoked when the color input value changes.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `ColorInputState` reflecting the latest user interaction.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type ColorInputOnValueChangeCallbackType =
    extern "C" fn(RefAny, CallbackInfo, ColorInputState) -> Update;
impl_widget_callback!(
    ColorInputOnValueChange,
    OptionColorInputOnValueChange,
    ColorInputOnValueChangeCallback,
    ColorInputOnValueChangeCallbackType
);

// The managed-FFI half of the same callback.
//
// `HOST_INVOKER_KINDS` in `doc/src/codegen/v2/managed_host_invoker.rs` has
// listed `ColorInputOnValueChangeCallback` since the kind was added, so every
// managed binding emits a lookup of the setter symbol below — but the macro
// that DEFINES it was never applied here, so libazul never exported it. Ten
// shipped bindings (lua, ruby, node, fortran, pascal, java, kotlin, scala,
// ocaml, csharp) then failed to LOAD, before running a line of their own code.
//
// That module's doc comment states the order: apply the macro, recompile
// libazul, then append to the list. This is the missing first step.
azul_core::impl_managed_callback! {
    wrapper:        ColorInputOnValueChangeCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: COLOR_INPUT_ON_VALUE_CHANGE_INVOKER,
    invoker_ty:     AzColorInputOnValueChangeCallbackInvoker,
    thunk_fn:       az_color_input_on_value_change_callback_thunk,
    setter_fn:      AzApp_setColorInputOnValueChangeCallbackInvoker,
    from_handle_fn: AzColorInputOnValueChangeCallback_createFromHostHandle,
    from_handle_byref_fn: AzColorInputOnValueChangeCallback_createFromHostHandleByref,
    extra_args:     [ state: ColorInputState ],
}

/// Wrapper around `ColorInputState` that includes a title and an optional value-change callback.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd)]
#[repr(C)]
pub struct ColorInputStateWrapper {
    /// Current inner widget state struct passed to `ColorInputState` callbacks.
    pub inner: ColorInputState,
    /// Dialog title displayed when opening the OS color picker.
    pub title: AzString,
    /// Optional callback invoked when the user chooses a new color.
    pub on_value_change: OptionColorInputOnValueChange,
}

impl Default for ColorInputStateWrapper {
    fn default() -> Self {
        Self {
            inner: ColorInputState::default(),
            title: AzString::tr("azul-action-pick-color"),
            on_value_change: None.into(),
        }
    }
}

/// Holds the current color value of a `ColorInput` widget.
#[derive(Copy, Debug, Clone, PartialEq, PartialOrd, Ord, Eq, Hash)]
#[repr(C)]
pub struct ColorInputState {
    /// Currently selected RGBA `ColorU` value.
    pub color: ColorU,
}

impl Default for ColorInputState {
    fn default() -> Self {
        Self {
            color: ColorU {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
        }
    }
}

static DEFAULT_COLOR_INPUT_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Block)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::const_px(14))),
    CssPropertyWithConditions::simple(CssProperty::const_height(LayoutHeight::const_px(14))),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Pointer)),
];

/// Class on the swatch (the control itself).
pub const COLOR_INPUT_CLASS: &str = "__azul_native_color_input";
/// Class on the picker panel inside the popup.
pub const COLOR_PICKER_CLASS: &str = "__azul_native_color_picker";
/// Class on the saturation/value plane.
pub const COLOR_PICKER_PLANE_CLASS: &str = "__azul_native_color_picker_plane";
/// Class on the hue bar.
pub const COLOR_PICKER_HUE_CLASS: &str = "__azul_native_color_picker_hue";
/// Class on the alpha bar.
pub const COLOR_PICKER_ALPHA_CLASS: &str = "__azul_native_color_picker_alpha";
/// Class on the picker's grip strip: drag it to tear the picker off into a
/// floating palette, drag the palette back over the swatch to dock it.
pub const COLOR_PICKER_GRIP_CLASS: &str = "__azul_native_color_picker_grip";
/// Class on the eyedropper button (`pick_screen_color`).
pub const COLOR_PICKER_EYEDROPPER_CLASS: &str = "__azul_native_color_picker_eyedropper";

/// Width of the plane and hue bar, in px. The panel is this plus padding.
const PLANE_WIDTH: f32 = 216.0;
/// Height of the plane, in px.
const PLANE_HEIGHT: f32 = 150.0;

impl ColorInput {
    /// Creates a new `ColorInput` displaying the given color.
    /// Name this control for assistive technology.
    #[must_use]
    pub fn with_accessibility_name<S: Into<AzString>>(mut self, name: S) -> Self {
        self.accessibility_name = Some(name.into()).into();
        self
    }

    /// Creates a new `ColorInput` displaying the given color.
    ///
    /// # Arguments
    ///
    /// * `color` - RGBA color value (for example `ColorU::rgb(52, 120, 246)`).
    ///
    /// # Returns
    ///
    /// A newly constructed `ColorInput` instance ready for configuration or use.
    #[inline]
    #[must_use]
    pub fn create(color: ColorU) -> Self {
        Self {
            color_input_state: ColorInputStateWrapper {
                inner: ColorInputState { color },
                ..Default::default()
            },
            style: OptionCssPropertyWithConditionsVec::None,
            accessibility_name: OptionString::None,
            theme: crate::widgets::themes::OptionUiTheme::None,
        }
    }

    /// Sets the widget theme (uses the default UI theme when unset).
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

    /// The swatch CSS this input renders with.
    ///
    /// `None` means no opinion, so the widget's default applies — the same
    /// answer both themes give, asked in one place so they cannot drift. The
    /// colour swatch, the checkerboard geometry and the translucency overrides
    /// are all appended to this in `dom()`.
    #[must_use]
    pub fn resolved_style(&self) -> CssPropertyWithConditionsVec {
        self.style.clone().into_option().unwrap_or_else(|| {
            CssPropertyWithConditionsVec::from_const_slice(DEFAULT_COLOR_INPUT_STYLE)
        })
    }

    /// Sets the callback invoked when the color value changes.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `ColorInputOnValueChangeCallback` invoked by `ColorInput::set_on_value_change` (`ColorInputOnValueChangeCallback` callback wrapper).
    #[inline]
    pub fn set_on_value_change<I: Into<ColorInputOnValueChangeCallback>>(
        &mut self,
        data: RefAny,
        callback: I,
    ) {
        self.color_input_state.on_value_change = Some(ColorInputOnValueChange {
            callback: callback.into(),
            refany: data,
        })
        .into();
    }

    /// Builder-style method to set the value-change callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `ColorInputOnValueChangeCallback` invoked by `ColorInput::with_on_value_change` (`ColorInputOnValueChangeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `ColorInput` with `on value change` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_on_value_change<C: Into<ColorInputOnValueChangeCallback>>(
        mut self,
        data: RefAny,
        callback: C,
    ) -> Self {
        self.set_on_value_change(data, callback);
        self
    }

    /// Replaces `self` with a default `ColorInput` and returns the previous value.
    #[inline]
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::default();
        core::mem::swap(&mut s, self);
        s
    }

    /// Converts this `ColorInput` into a styled `Dom` node with a click callback.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `ColorInput::dom`.
    #[inline]
    #[must_use]
    pub fn dom(self) -> Dom {
        use crate::widgets::themes::UiTheme;
        crate::widgets::ua_layout::defaults_below_the_apps_css(match self.theme.into_option() {
            Some(UiTheme::Flora) => crate::widgets::themes::flora::color_input(self),
            Some(UiTheme::Flat) => crate::widgets::themes::flat::color_input(self),
            // No theme: follow the app theme - both looks in one DOM, each
            // inside its `@theme(<name>)` block, and the app theme picks.
            None => crate::widgets::themes::theme_blocks::follow_app_theme(
                self,
                crate::widgets::themes::flat::color_input,
                crate::widgets::themes::flora::color_input,
            ),
        })
    }
}

/// The colour input's DOM in `look`: the swatch (its colour, then the look's
/// additions when the widget owns its style) with the picker popup as its
/// transient child.
// the cast picks the `From<fn pointer>` impl that `set_transient_content` needs: a fn item is another type
#[allow(trivial_casts)]
pub(crate) fn build(input: ColorInput, look: &ColorInputLook) -> Dom {
    use azul_core::{
        a11y::{AccessibilityInfo, AccessibilityRole},
        callbacks::{CoreCallback, CoreCallbackData},
        dom::{ComponentEventFilter, EventFilter, HoverEventFilter, IdOrClass::Class},
    };

    {
        // The picker's own controls wear the input's theme: pinned with it,
        // following the app theme with it.
        let theme = input.theme;
        let color = input.color_input_state.inner.color;
        let title = input.color_input_state.title.clone();
        // Resolved before `input.accessibility_name` is moved out below.
        let resolved_style = input.resolved_style();
        let owns_style = input.style.as_ref().is_none();
        let a11y_name = match input.accessibility_name {
            OptionString::Some(n) => n,
            OptionString::None => title,
        };

        let mut style = resolved_style.into_library_owned_vec();
        style.push(CssPropertyWithConditions::simple(
            CssProperty::const_background_content(
                vec![StyleBackgroundContent::Color(color)].into(),
            ),
        ));

        // The persistent half: hue/sat survive a pass through black, the
        // open flag survives the app's rebuilds, a drag survives a move.
        let data = RefAny::new(ColorPickerData {
            state: input.color_input_state,
            hsv: Hsv::from_color(color),
            open: false,
            drag: Drag::None,
            look: look.theme,
            pin: theme,
            built_for: azul_core::app_theme::current_theme(),
        });

        // `tearoff`: the grip strip at the top of the panel tears the picker
        // off into a floating palette (a real toplevel) and docks it back.
        // `Transparent`: the popup window has per-pixel alpha, so the panel's
        // rounded corners are real corners (the desktop shows through them
        // and a click there falls through) instead of white window corners.
        let mut transient = NodeData::create_node(NodeType::TransientWindow(
            TransientWindowConfig::closed()
                .with_anchor(TransientAnchor::Bottom)
                .with_dismiss(TransientDismiss::Outside)
                .with_tearoff(azul_core::transient::TransientTearoff::Free)
                .with_material(azul_core::window::WindowBackgroundMaterial::Transparent),
        ));
        transient
            .set_attributes(vec![azul_core::dom::AttributeType::Title(AzString::tr("azul-color-window"))].into());
        transient.add_callback(
            EventFilter::Component(ComponentEventFilter::Dismissed),
            data.clone(),
            Callback::from_ptr(on_picker_dismissed).to_core(),
        );
        // A3-solver-34: the panel is not built here. Every rebuild of a DOM
        // with colour inputs built, styled and reconciled the panel of each
        // of them, open or not (some fifty nodes an input; a node of the
        // node graph with a colour field carried one). The popup node asks
        // for it when the engine shows the popup: with the swatch's data,
        // which the dataset merge keeps (`merge_picker_data`) and the
        // reconcile repoints on this node as on the swatch.
        transient.set_transient_content(
            data.clone(),
            picker_content as azul_core::callbacks::TransientContentCallbackType,
        );
        let popup = Dom::create_from_data(transient);

        // A translucent colour shows a checkerboard through it: the board and
        // a colour overlay go in as children, under the popup node. The
        // swatch's own background stays the colour (what an opaque swatch is).
        let translucent = color.a < 255;
        let mut swatch = Dom::create_div();
        if translucent {
            style.push(CssPropertyWithConditions::simple(
                CssProperty::const_position(LayoutPosition::Relative),
            ));
            style.push(CssPropertyWithConditions::simple(
                CssProperty::const_overflow_x(LayoutOverflow::Hidden),
            ));
            style.push(CssPropertyWithConditions::simple(
                CssProperty::const_overflow_y(LayoutOverflow::Hidden),
            ));
            let (w, h) = swatch_size(&style);
            swatch = swatch
                .with_child(checkerboard(w, h, (w.min(h) / 2.0).max(1.0)))
                .with_child(Dom::create_div().with_css(&format!(
                    "position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; \
                     background: {};",
                    css_rgba(ColorU { a: 255, ..color }, color.a)
                )));
        }
        // The theme's frame and focus ring, after everything the swatch
        // needs - and only on the widget's own style: a caller's `style`
        // chose every property.
        if owns_style {
            style.extend(look.swatch.iter().cloned());
        }

        let mut classes = vec![Class(COLOR_INPUT_CLASS.into())];
        if let Some(marker) = look.marker {
            classes.push(Class(marker.into()));
        }

        swatch
            .with_ids_and_classes(classes.into())
            .with_css_props(style.into())
            .with_tab_index(azul_core::dom::TabIndex::Auto)
            .with_accessibility_info(AccessibilityInfo {
                role: AccessibilityRole::PushButton,
                accessibility_name: Some(a11y_name).into(),
                accessibility_value: Some(AzString::from(color_to_hex(color))).into(),
                ..Default::default()
            })
            .with_dataset(Some(data.clone()).into())
            .with_merge_callback(azul_core::dom::DatasetMergeCallback::from_ptr(
                merge_picker_data,
            ))
            .with_callbacks(
                vec![CoreCallbackData {
                    event: EventFilter::Hover(HoverEventFilter::Click),
                    refany: data,
                    callback: CoreCallback {
                        cb: on_color_input_clicked as usize,
                        ctx: azul_core::refany::OptionRefAny::None,
                    },
                }]
                .into(),
            )
            .with_child(popup)
    }
}

/// The swatch's declared width/height (for the checkerboard behind a
/// translucent colour); the 14px default when the style does not say.
fn swatch_size(style: &[CssPropertyWithConditions]) -> (f32, f32) {
    let px = |ty: CssPropertyType, default: f32| -> f32 {
        style
            .iter()
            .rev()
            .find(|p| p.property.get_type() == ty)
            .and_then(|p| match &p.property {
                CssProperty::Width(v) => v.get_property().and_then(|w| match w {
                    LayoutWidth::Px(px) => Some(px.to_pixels_internal(default, 16.0, 16.0)),
                    _ => None,
                }),
                CssProperty::Height(v) => v.get_property().and_then(|h| match h {
                    LayoutHeight::Px(px) => Some(px.to_pixels_internal(default, 16.0, 16.0)),
                    _ => None,
                }),
                _ => None,
            })
            .unwrap_or(default)
    };
    (
        px(CssPropertyType::Width, 14.0),
        px(CssPropertyType::Height, 14.0),
    )
}

impl From<ColorInput> for Dom {
    fn from(c: ColorInput) -> Self {
        c.dom()
    }
}

// ---------------------------------------------------------------------------
// Colour math — pure, so it can be tested without a DOM.
// ---------------------------------------------------------------------------

/// Hue in degrees `[0, 360)`, saturation and value in `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    /// RGB → HSV. Grey has no hue; it reports 0.
    #[must_use]
    #[allow(clippy::many_single_char_names)] // r, g, b, h, s, v: the textbook formula
    pub fn from_color(c: ColorU) -> Self {
        let r = f32::from(c.r) / 255.0;
        let g = f32::from(c.g) / 255.0;
        let b = f32::from(c.b) / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;
        let h = if delta <= f32::EPSILON {
            0.0
        } else if (max - r).abs() <= f32::EPSILON {
            60.0 * (((g - b) / delta) % 6.0)
        } else if (max - g).abs() <= f32::EPSILON {
            60.0 * ((b - r) / delta + 2.0)
        } else {
            60.0 * ((r - g) / delta + 4.0)
        };
        let h = if h < 0.0 { h + 360.0 } else { h };
        let s = if max <= f32::EPSILON {
            0.0
        } else {
            delta / max
        };
        Self { h, s, v: max }
    }

    /// HSV → RGB, alpha as given.
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::many_single_char_names
    )] // 0..=255 by construction; r, g, b, h, s, v, c, x, m: the textbook formula
    pub fn to_color(self, a: u8) -> ColorU {
        let h = self.h.rem_euclid(360.0);
        let s = self.s.clamp(0.0, 1.0);
        let v = self.v.clamp(0.0, 1.0);
        let c = v * s;
        let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
        let m = v - c;
        let (r, g, b) = match (h / 60.0) as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let ch = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
        ColorU {
            r: ch(r),
            g: ch(g),
            b: ch(b),
            a,
        }
    }
}

/// `#rrggbb`, or `#rrggbbaa` when the colour is not fully opaque:
/// [`ColorU::to_hex`] (the one formatter; this name stays for its callers).
#[must_use]
pub fn color_to_hex(c: ColorU) -> String {
    c.to_hex()
}

/// Parse `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa` (the `#` optional,
/// case-insensitive, surrounding whitespace ignored). A missing alpha is
/// opaque: [`ColorU::parse_hex`] (the one parser; this name stays for its
/// callers).
#[must_use]
pub fn color_from_hex(text: &str) -> Option<ColorU> {
    ColorU::parse_hex(text)
}

// ---------------------------------------------------------------------------
// Persistent widget state
// ---------------------------------------------------------------------------

/// Which control is being dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drag {
    None,
    Plane,
    Hue,
    Alpha,
}

/// The swatch's dataset: what must outlive one build of the DOM.
#[derive(Debug)]
pub struct ColorPickerData {
    state: ColorInputStateWrapper,
    hsv: Hsv,
    open: bool,
    drag: Drag,
    /// The widget theme the input was built in: the look its picker's panel
    /// is built in when the popup is shown ([`picker_content`]).
    look: crate::widgets::themes::UiTheme,
    /// The theme the input is pinned to, if it is: the panel's own controls
    /// wear it, or follow the app theme with the input.
    pin: crate::widgets::themes::OptionUiTheme,
    /// The app theme the input's DOM was built for
    /// (`azul_core::app_theme::current_theme`): the panel is built for it
    /// too, outside the layout callback that built the input.
    built_for: AzString,
}

impl ColorPickerData {
    /// Whether the widget believes its picker is open (tests / diagnostics).
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// The colour the picker currently holds (tests / diagnostics).
    #[must_use]
    pub const fn current_color(&self) -> ColorU {
        self.state.inner.color
    }

    const fn color(&self) -> ColorU {
        self.state.inner.color
    }

    /// Adopt a colour the user picked: keeps the hue/sat the controls are on.
    fn set_hsv(&mut self, hsv: Hsv) {
        let a = self.state.inner.color.a;
        self.hsv = hsv;
        self.state.inner.color = hsv.to_color(a);
    }

    /// Adopt a colour that arrived as RGB (hex / number fields / the app).
    /// Hue and saturation are kept when the RGB is what they already
    /// describe — so a pass through black does not snap the hue to red.
    fn set_color(&mut self, c: ColorU) {
        if self.hsv.to_color(c.a) != c {
            self.hsv = Hsv::from_color(c);
        }
        self.state.inner.color = c;
    }
}

/// Reconcile: the old allocation survives (open flag, hsv, drag), adopting
/// the app's colour and callback from the new build — the app owns the
/// value, exactly like every other widget's `on_value_change` contract.
extern "C" fn merge_picker_data(mut new_data: RefAny, mut old_data: RefAny) -> RefAny {
    let merged = {
        let new_guard = new_data.downcast_ref::<ColorPickerData>();
        let old_guard = old_data.downcast_mut::<ColorPickerData>();
        if let (Some(new_g), Some(mut old_g)) = (new_guard, old_guard) {
            let app_color = new_g.state.inner.color;
            old_g.state.on_value_change = new_g.state.on_value_change.clone();
            old_g.state.title = new_g.state.title.clone();
            // The look is the new build's: the app may have changed its theme.
            old_g.look = new_g.look;
            old_g.pin = new_g.pin;
            old_g.built_for = new_g.built_for.clone();
            old_g.set_color(app_color);
            true
        } else {
            false
        }
    };
    if merged {
        old_data
    } else {
        new_data
    }
}

// ---------------------------------------------------------------------------
// The panel
// ---------------------------------------------------------------------------

/// The plane's own background: white → the pure hue, left to right. The
/// darkening towards the bottom is a separate overlay child (see
/// [`SHADE_CSS`]) — stacking it as a second background layer painted only
/// one of the two, so the plane never went to black.
fn plane_background_css(hue: f32) -> String {
    format!(
        "linear-gradient(to right, #ffffff, hsl({}, 100%, 50%))",
        hue.round()
    )
}

/// The plane's shade overlay: transparent at the top, black at the bottom.
const SHADE_CSS: &str = "position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; \
                         border-radius: 4px; background: linear-gradient(to bottom, rgba(0, 0, 0, \
                         0), #000000);";

/// `rgba(r, g, b, a)` for CSS, alpha as a fraction.
fn css_rgba(color: ColorU, alpha: u8) -> String {
    format!(
        "rgba({}, {}, {}, {:.3})",
        color.r,
        color.g,
        color.b,
        f32::from(alpha) / 255.0
    )
}

/// Class on a checkerboard (the thing behind a non-opaque colour).
pub const CHECKERBOARD_CLASS: &str = "__azul_native_checkerboard";
/// Class on a checkerboard's light cells.
pub const CHECKERBOARD_LIGHT_CLASS: &str = "__azul_native_checkerboard_light";
/// Class on a checkerboard's dark cells.
pub const CHECKERBOARD_DARK_CLASS: &str = "__azul_native_checkerboard_dark";

/// How a checkerboard is built, see [`checkerboard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckerboardBuild {
    /// One node whose background draws the cells ([`checkerboard_one_node`]).
    OneNode,
    /// A div per cell ([`checkerboard_cells`]).
    Cells,
}

/// The build a checkerboard gets: ONE node. A div per cell ([`checkerboard_cells`]) is what
/// every checkerboard was built as before; it stays for the tests that compare the two and for
/// a build that restyles the cells by class. The environment variable that asked for it
/// (`AZ_COLOR_PICKER_CHECKER=cells`) is gone: a widget builder has no window to ask for the
/// process's settings, and a switch that no builder can reach is dead.
const fn checkerboard_build() -> CheckerboardBuild {
    CheckerboardBuild::OneNode
}

/// A checkerboard of `cell`-px squares filling `w`×`h`: what sits behind any
/// colour that is not fully opaque. It follows the theme (a light and a dark
/// pair of colours, the dark one gated on dark mode).
///
/// ONE node by default ([`checkerboard_one_node`]). A div per cell was 75
/// nodes for the picker's alpha bar and 21 for its preview - 96 of the 142
/// nodes every colour input carries in its closed popup, styled, laid out and
/// reconciled with every DOM the input is in. [`checkerboard_cells`] builds the
/// cells again: for a stylesheet that restyles them by class
/// (`.__azul_native_checkerboard_dark { … }`; the one node has no cell to carry a
/// class), and to compare the two.
fn checkerboard(w: f32, h: f32, cell: f32) -> Dom {
    match checkerboard_build() {
        CheckerboardBuild::OneNode => checkerboard_one_node(w, h, cell),
        CheckerboardBuild::Cells => checkerboard_cells(w, h, cell),
    }
}

/// The two colours of a checkerboard's cells - the light cell, the dark cell -
/// by day and at night.
const CHECKERBOARD_COLORS: [(ColorU, ColorU); 2] = [
    (
        ColorU {
            r: 0xff,
            g: 0xff,
            b: 0xff,
            a: 255,
        },
        ColorU {
            r: 0xcc,
            g: 0xcc,
            b: 0xcc,
            a: 255,
        },
    ),
    (
        ColorU {
            r: 0x55,
            g: 0x55,
            b: 0x55,
            a: 255,
        },
        ColorU {
            r: 0x33,
            g: 0x33,
            b: 0x33,
            a: 255,
        },
    ),
];

/// [`checkerboard`] as one node. Each row of cells is a layer of the node's
/// background: a strip one cell tall at the row's height that repeats along
/// the row (`background-repeat: repeat-x`), its tile two cells wide and drawn
/// by a linear gradient with a hard stop in the middle - `[light | dark]` for
/// the even rows, `[dark | light]` for the odd ones. The display list tiles a
/// layer that has a `background-size` (one gradient item per tile, in
/// `solver3::display_list`), so both renderers are handed the same items, and
/// both draw a hard stop as an edge.
///
/// The cells are the ones [`checkerboard_cells`] draws: whole px wide (a
/// `cell` of 6.5 is 6), `ceil(w / cell)` by `ceil(h / cell)` of them, and the
/// node is as large as they are together (no larger than `w`×`h`).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)] // small cell counts and px sizes
fn checkerboard_one_node(w: f32, h: f32, cell: f32) -> Dom {
    use azul_core::dom::IdOrClass::Class;
    use azul_css::dynamic_selector::DynamicSelector;

    let side = (cell as isize) as f32;
    let cols = (w / cell).ceil().max(1.0) as usize;
    let rows = (h / cell).ceil().max(1.0) as usize;
    let width = (cols as f32 * side).min(w);
    let height = (rows as f32 * side).min(h);

    let stop = |percent: isize, color: ColorU| NormalizedLinearColorStop {
        offset: PercentageValue::const_new(percent),
        color: ColorOrSystem::color(color),
        offset_px: FloatValue::const_new(0),
    };
    // The rows, the top one first: a strip `[first | second]` each.
    let strips = |(light, dark): (ColorU, ColorU)| -> StyleBackgroundContentVec {
        (0..rows)
            .map(|row| {
                let (first, second) = if row % 2 == 0 {
                    (light, dark)
                } else {
                    (dark, light)
                };
                StyleBackgroundContent::LinearGradient(LinearGradient {
                    direction: Direction::FromTo(DirectionCorners {
                        dir_from: DirectionCorner::Left,
                        dir_to: DirectionCorner::Right,
                    }),
                    extend_mode: ExtendMode::Clamp,
                    stops: vec![
                        stop(0, first),
                        stop(50, first),
                        stop(50, second),
                        stop(100, second),
                    ]
                    .into(),
                })
            })
            .collect::<Vec<_>>()
            .into()
    };
    // Where each row's strip starts: at the left, `row` cells down.
    let positions: Vec<StyleBackgroundPosition> = (0..rows)
        .map(|row| StyleBackgroundPosition {
            horizontal: BackgroundPositionHorizontal::Exact(PixelValue::const_px(0)),
            vertical: BackgroundPositionVertical::Exact(PixelValue::px(row as f32 * side)),
        })
        .collect();

    Dom::create_div()
        .with_ids_and_classes(vec![Class(CHECKERBOARD_CLASS.into())].into())
        .with_css(&format!(
            "position: absolute; left: 0px; top: 0px; width: {width}px; height: {height}px;"
        ))
        .with_css_property(CssPropertyWithConditions::simple(
            CssProperty::const_background_content(strips(CHECKERBOARD_COLORS[0])),
        ))
        .with_css_property(CssPropertyWithConditions {
            property: CssProperty::const_background_content(strips(CHECKERBOARD_COLORS[1])),
            apply_if: vec![DynamicSelector::Mode(dynamic_selector::ModeCondition::Dark)].into(),
        })
        .with_css_property(CssPropertyWithConditions::simple(
            CssProperty::const_background_size(
                vec![StyleBackgroundSize::ExactSize(PixelValueSize {
                    width: PixelValue::px(2.0 * side),
                    height: PixelValue::px(side),
                })]
                .into(),
            ),
        ))
        .with_css_property(CssPropertyWithConditions::simple(
            CssProperty::const_background_repeat(vec![StyleBackgroundRepeat::RepeatX].into()),
        ))
        .with_css_property(CssPropertyWithConditions::simple(
            CssProperty::const_background_position(positions.into()),
        ))
}

/// [`checkerboard`] built from DIVS, a row of cells per row: a stylesheet can
/// restyle the cells by class. What every checkerboard was built as before the one node.
fn checkerboard_cells(w: f32, h: f32, cell: f32) -> Dom {
    use azul_core::dom::IdOrClass::Class;
    use azul_css::dynamic_selector::{DynamicSelector, ThemeCondition};

    let cell_css = |dark: bool| -> CssPropertyWithConditionsVec {
        let (light_mode, dark_mode) = if dark {
            (CHECKERBOARD_COLORS[0].1, CHECKERBOARD_COLORS[1].1)
        } else {
            (CHECKERBOARD_COLORS[0].0, CHECKERBOARD_COLORS[1].0)
        };
        let bg = |c: ColorU| {
            CssProperty::const_background_content(vec![StyleBackgroundContent::Color(c)].into())
        };
        CssPropertyWithConditionsVec::from_vec(vec![
            CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::const_px(
                cell as isize,
            ))),
            CssPropertyWithConditions::simple(CssProperty::const_height(LayoutHeight::const_px(
                cell as isize,
            ))),
            CssPropertyWithConditions::simple(CssProperty::const_flex_grow(
                LayoutFlexGrow::const_new(0),
            )),
            CssPropertyWithConditions::simple(bg(light_mode)),
            CssPropertyWithConditions {
                property: bg(dark_mode),
                apply_if: vec![DynamicSelector::Mode(dynamic_selector::ModeCondition::Dark)].into(),
            },
        ])
    };
    let cols = (w / cell).ceil().max(1.0) as usize;
    let rows = (h / cell).ceil().max(1.0) as usize;
    let mut board = Dom::create_div()
        .with_ids_and_classes(vec![Class(CHECKERBOARD_CLASS.into())].into())
        .with_css(&format!(
            "position: absolute; left: 0px; top: 0px; width: {w}px; height: {h}px; display: flex; \
             flex-direction: column; overflow: hidden;"
        ));
    for y in 0..rows {
        let mut row = Dom::create_div().with_css("display: flex; flex-direction: row;");
        for x in 0..cols {
            let dark = (x + y) % 2 == 1;
            let class = if dark {
                CHECKERBOARD_DARK_CLASS
            } else {
                CHECKERBOARD_LIGHT_CLASS
            };
            row = row.with_child(
                Dom::create_div()
                    .with_ids_and_classes(vec![Class(class.into())].into())
                    .with_css_props(cell_css(dark)),
            );
        }
        board = board.with_child(row);
    }
    board
}

const HUE_BACKGROUND_CSS: &str = "linear-gradient(to right, #ff0000 0%, #ffff00 17%, #00ff00 33%, \
                                  #00ffff 50%, #0000ff 67%, #ff00ff 83%, #ff0000 100%)";

/// A property parsed from its CSS text; `None` if the text does not parse.
fn css_prop(ty: CssPropertyType, value: &str) -> Option<CssProperty> {
    parse_css_property(ty, value).ok()
}

/// The text/number inputs' default container style (border, padding, font)
/// with a fixed width in place of whatever width it declares — extended, not
/// replaced, so the fields inside the picker still look like fields.
fn field_container_style(width_px: isize, grow: bool) -> CssPropertyWithConditionsVec {
    let mut props: Vec<CssPropertyWithConditions> =
        crate::widgets::text_input::TEXT_INPUT_CONTAINER_PROPS.to_vec();
    props.retain(|p| {
        !matches!(
            p.property.get_type(),
            CssPropertyType::Width | CssPropertyType::FlexGrow | CssPropertyType::MinWidth
        )
    });
    props.push(CssPropertyWithConditions::simple(CssProperty::const_width(
        LayoutWidth::const_px(width_px),
    )));
    props.push(CssPropertyWithConditions::simple(
        CssProperty::const_flex_grow(LayoutFlexGrow::const_new(isize::from(grow))),
    ));
    props.into()
}

/// The content of the picker's popup, built when the engine shows the popup
/// (`NodeData::set_transient_content`, A3-solver-34): the panel for the
/// colour `data` holds, in the look and for the app theme the input was
/// built with. `data` is the swatch's `ColorPickerData` - after a rebuild the
/// one the merge kept - and every control of the panel carries it.
extern "C" fn picker_content(mut data: RefAny) -> Dom {
    use crate::widgets::themes::UiTheme;

    let (color, look, pin, built_for) = {
        let Some(picker) = data.downcast_ref::<ColorPickerData>() else {
            return Dom::create_div();
        };
        (
            picker.color(),
            picker.look,
            picker.pin,
            picker.built_for.clone(),
        )
    };
    // The panel's own controls follow the app theme through
    // `UiTheme::current`: the one of the build, not of whoever asks.
    let _built_for = azul_core::app_theme::ThemeScope::enter(built_for);
    let look = match look {
        UiTheme::Flat => crate::widgets::themes::flat::color_input_look(),
        UiTheme::Flora => crate::widgets::themes::flora::color_input_look(),
    };
    picker_panel(&data, color, &look, pin)
}

/// `dom` - a built colour input - with its picker's panel in the popup node,
/// as the engine shows the popup (`azul_core::transient::extract_subtree_as_dom`
/// asks the node's content callback): what the tests of the panel read.
#[cfg(test)]
pub(crate) fn with_panel(mut dom: Dom) -> Dom {
    // The popup is the swatch's last child.
    if let Some(popup) = dom.children.as_mut().last_mut() {
        if let Some(content) = popup.root.take_transient_content() {
            popup.add_child(content.callback.invoke(content.refany));
        }
    }
    dom
}

#[cfg(test)]
impl ColorInput {
    /// [`Self::dom`] with the picker's panel in its popup node
    /// ([`with_panel`]).
    pub(crate) fn dom_with_panel(self) -> Dom {
        with_panel(self.dom())
    }
}

/// The picker panel that lives inside the popup, in `look`. Its structure -
/// grip, plane, hue, alpha, preview row, channel row - is the same in every
/// look: `publish` finds the parts it restyles by position.
fn picker_panel(
    data: &RefAny,
    color: ColorU,
    look: &ColorInputLook,
    theme: crate::widgets::themes::OptionUiTheme,
) -> Dom {
    use azul_core::{
        a11y::{AccessibilityInfo, AccessibilityRole},
        callbacks::{CoreCallback, CoreCallbackData},
        dom::{EventFilter, HoverEventFilter, IdOrClass::Class},
    };

    use crate::widgets::{label::Label, number_input::NumberInput, text_input::TextInput};

    let hsv = Hsv::from_color(color);
    let hex = color_to_hex(color);

    // A control the user can DRAG must also be drivable from the keyboard,
    // or the picker is mouse-only. `key` handles the arrows (see `nudge_hsv`).
    let drag_callbacks = |down: usize, over: usize, up: usize, key: usize| {
        let mk = |event: EventFilter, cb: usize| CoreCallbackData {
            event,
            refany: data.clone(),
            callback: CoreCallback {
                cb,
                ctx: azul_core::refany::OptionRefAny::None,
            },
        };
        // The press captures the pointer (see `capture_pointer`), so the
        // moves and the release reach this node wherever the cursor goes —
        // no `MouseLeave` ends the drag the moment the cursor slips off.
        vec![
            mk(EventFilter::Hover(HoverEventFilter::MouseDown), down),
            mk(EventFilter::Hover(HoverEventFilter::MouseMove), over),
            mk(EventFilter::Hover(HoverEventFilter::MouseUp), up),
            // Focus-scoped: only the FOCUSED control consumes the arrows, so
            // Tab moves between plane / hue / alpha / fields as usual.
            mk(
                EventFilter::Focus(azul_core::events::FocusEventFilter::VirtualKeyDown),
                key,
            ),
        ]
    };

    // Saturation/value plane with its ring marker.
    let plane_marker = Dom::create_div().with_css(&format!(
        "position: absolute; left: {:.1}%; top: {:.1}%; width: 12px; height: 12px; margin-left: \
         -6px; margin-top: -6px; border: 2px solid #ffffff; border-radius: 6px; box-shadow: 0px \
         0px 2px rgba(0, 0, 0, 0.6);",
        hsv.s * 100.0,
        (1.0 - hsv.v) * 100.0
    ));
    // Children: [shade overlay, marker] — the marker stays on top.
    let plane = Dom::create_div()
        .with_ids_and_classes(vec![Class(COLOR_PICKER_PLANE_CLASS.into())].into())
        // A tab stop: the picker must be drivable without a mouse.
        .with_tab_index(azul_core::dom::TabIndex::Auto)
        .with_css(&format!(
            "position: relative; width: {PLANE_WIDTH}px; height: {PLANE_HEIGHT}px; \
                 border-radius: 4px; cursor: crosshair; background: {};",
            plane_background_css(hsv.h)
        ))
        .with_css_props(look.slider_focus.clone().into())
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::Slider,
            accessibility_name: Some(AzString::tr("azul-color-plane")).into(),
            accessibility_value: Some(sv_a11y_value(hsv)).into(),
            ..Default::default()
        })
        .with_callbacks(
            drag_callbacks(
                on_plane_down as usize,
                on_plane_move as usize,
                on_plane_up as usize,
                on_plane_key as usize,
            )
            .into(),
        )
        .with_child(Dom::create_div().with_css(SHADE_CSS))
        .with_child(plane_marker);

    // Hue bar with its marker.
    let hue_marker = Dom::create_div().with_css(&format!(
        "position: absolute; left: {:.1}%; top: 0px; width: 12px; height: 12px; margin-left: \
         -6px; border: 2px solid #ffffff; border-radius: 6px; box-shadow: 0px 0px 2px rgba(0, 0, \
         0, 0.6);",
        hsv.h / 360.0 * 100.0
    ));
    let hue = Dom::create_div()
        .with_ids_and_classes(vec![Class(COLOR_PICKER_HUE_CLASS.into())].into())
        // A tab stop: the picker must be drivable without a mouse.
        .with_tab_index(azul_core::dom::TabIndex::Auto)
        .with_css(&format!(
            "position: relative; width: {PLANE_WIDTH}px; height: 12px; border-radius: 6px; \
                 cursor: pointer; background: {HUE_BACKGROUND_CSS};"
        ))
        .with_css_props(look.slider_focus.clone().into())
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::Slider,
            accessibility_name: Some(AzString::tr("azul-color-hue")).into(),
            accessibility_value: Some(AzString::from(format!("{}°", hsv.h.round()))).into(),
            ..Default::default()
        })
        .with_callbacks(
            drag_callbacks(
                on_hue_down as usize,
                on_hue_move as usize,
                on_hue_up as usize,
                on_hue_key as usize,
            )
            .into(),
        )
        .with_child(hue_marker);

    // Alpha bar: checkerboard, then transparent→colour over it, then the marker.
    let opaque = ColorU { a: 255, ..color };
    let alpha_marker = Dom::create_div().with_css(&format!(
        "position: absolute; left: {:.1}%; top: 0px; width: 12px; height: 12px; margin-left: \
         -6px; border: 2px solid #ffffff; border-radius: 6px; box-shadow: 0px 0px 2px rgba(0, 0, \
         0, 0.6);",
        f32::from(color.a) / 255.0 * 100.0
    ));
    let alpha_fill = Dom::create_div().with_css(&format!(
        "position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; border-radius: 6px; \
         background: linear-gradient(to right, {}, {});",
        css_rgba(opaque, 0),
        css_rgba(opaque, 255)
    ));
    let mut alpha = Dom::create_div()
        .with_ids_and_classes(vec![Class(COLOR_PICKER_ALPHA_CLASS.into())].into())
        // A tab stop: the picker must be drivable without a mouse.
        .with_tab_index(azul_core::dom::TabIndex::Auto)
        .with_css(&format!(
            "position: relative; width: {PLANE_WIDTH}px; height: 12px; border-radius: 6px; \
             cursor: pointer; overflow: hidden;"
        ))
        .with_css_props(look.slider_focus.clone().into())
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::Slider,
            accessibility_name: Some(AzString::tr("azul-color-opacity")).into(),
            accessibility_value: Some(AzString::from(alpha_a11y_value(color.a))).into(),
            ..Default::default()
        })
        .with_callbacks(
            drag_callbacks(
                on_alpha_down as usize,
                on_alpha_move as usize,
                on_alpha_up as usize,
                on_alpha_key as usize,
            )
            .into(),
        );
    alpha = alpha.with_child(checkerboard(PLANE_WIDTH, 12.0, 6.0));
    let alpha = alpha.with_child(alpha_fill).with_child(alpha_marker);

    // Preview + hex. A translucent colour shows the checkerboard through it.
    let mut preview = Dom::create_div()
        .with_css(PICKER_PREVIEW_BASE_CSS)
        .with_css(look.preview_css)
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::Graphic,
            accessibility_name: Some(AzString::tr("azul-color-current")).into(),
            accessibility_value: Some(AzString::from(hex.clone())).into(),
            ..Default::default()
        });
    preview = preview.with_child(checkerboard(26.0, 26.0, 6.5));
    let preview = preview.with_child(Dom::create_div().with_css(&format!(
        "position: absolute; left: 0px; top: 0px; width: 100%; height: 100%; background: {};",
        css_rgba(opaque, color.a)
    )));
    let mut hex_field = TextInput::create()
        .with_text(hex.into())
        .with_accessibility_name(AzString::tr("azul-color-hex"))
        .with_container_style(field_container_style(96, true))
        .with_on_focus_lost(data.clone(), {
            let cb: crate::widgets::text_input::TextInputOnFocusLostCallbackType = on_hex_committed;
            cb
        });
    if let Some(pin) = theme.into_option() {
        hex_field.set_theme(pin);
    }
    let hex_input = hex_field.dom();
    // The eyedropper: `pick_screen_color` runs the platform's sampler (the
    // system loupe on macOS; a screenshot in a fullscreen loupe elsewhere -
    // Wayland asks the user through the portal first). The answer comes
    // back as the window-level `ScreenColorPicked`, registered on this
    // very node so it reaches the picker's data.
    let eyedropper = Dom::create_div()
        .with_ids_and_classes(vec![Class(COLOR_PICKER_EYEDROPPER_CLASS.into())].into())
        .with_css(PICKER_EYEDROPPER_BASE_CSS)
        .with_css(look.eyedropper_css)
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::PushButton,
            accessibility_name: Some(AzString::tr("azul-color-from-screen")).into(),
            ..Default::default()
        })
        .with_callbacks(
            vec![
                CoreCallbackData {
                    event: EventFilter::Hover(HoverEventFilter::Click),
                    refany: data.clone(),
                    callback: CoreCallback {
                        cb: on_eyedropper_clicked as usize,
                        ctx: azul_core::refany::OptionRefAny::None,
                    },
                },
                CoreCallbackData {
                    event: EventFilter::Window(
                        azul_core::events::WindowEventFilter::ScreenColorPicked,
                    ),
                    refany: data.clone(),
                    callback: CoreCallback {
                        cb: on_screen_color_picked as usize,
                        ctx: azul_core::refany::OptionRefAny::None,
                    },
                },
            ]
            .into(),
        )
        .with_child(Dom::create_icon("colorize"));

    let preview_row = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; gap: 8px;")
        .with_child(preview)
        .with_child(hex_input)
        .with_child(eyedropper);

    // R / G / B.
    let channel =
        |name: &'static str,
         short: &str,
         value: u8,
         cb: crate::widgets::number_input::NumberInputOnValueChangeCallbackType| {
            let mut field = NumberInput::create(f32::from(value))
                .with_accessibility_name(AzString::tr(name))
                .with_container_style(field_container_style(44, false))
                .with_on_value_change(data.clone(), cb);
            let mut label = Label::create(short.into());
            if let Some(pin) = theme.into_option() {
                field.set_theme(pin);
                label.set_theme(pin);
            }
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; align-items: center; gap: 4px;")
                .with_child(label.dom())
                .with_child(field.dom())
        };
    let rgb_row = Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; gap: 8px;")
        .with_child(channel("azul-color-red", "R", color.r, on_red_changed))
        .with_child(channel("azul-color-green", "G", color.g, on_green_changed))
        .with_child(channel("azul-color-blue", "B", color.b, on_blue_changed))
        .with_child(channel("azul-color-opacity", "A", color.a, on_alpha_changed));

    // The grip: a drag region (`-azul-app-region: drag`). In the popup the
    // engine runs the tear-off drag on it; in the torn-off palette, a drag
    // back over the swatch docks it.
    let grip = Dom::create_div()
        .with_ids_and_classes(vec![Class(COLOR_PICKER_GRIP_CLASS.into())].into())
        .with_css(
            "display: flex; flex-direction: row; justify-content: center; align-items: center; \
             height: 10px; margin-top: -4px; margin-bottom: -2px; cursor: grab; -azul-app-region: \
             drag;",
        )
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::Separator,
            accessibility_name: Some(AzString::tr("azul-color-tear-off")).into(),
            ..Default::default()
        })
        .with_child(Dom::create_div().with_css(look.grip_handle_css));

    Dom::create_div()
        .with_ids_and_classes(vec![Class(COLOR_PICKER_CLASS.into())].into())
        .with_css(PICKER_PANEL_BASE_CSS)
        .with_css(look.panel_css)
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::Dialog,
            accessibility_name: Some(AzString::tr("azul-color-label")).into(),
            ..Default::default()
        })
        .with_child(grip)
        .with_child(plane)
        .with_child(hue)
        .with_child(alpha)
        .with_child(preview_row)
        .with_child(rgb_row)
}

fn alpha_a11y_value(a: u8) -> String {
    format!("{}%", (f32::from(a) / 255.0 * 100.0).round())
}

fn sv_a11y_value(hsv: Hsv) -> AzString {
    use crate::engine_words::{say, word_with, WordArg};

    say(&word_with(
        "azul-color-plane-value",
        &[
            ("saturation", WordArg::Float((hsv.s * 100.0).round())),
            ("brightness", WordArg::Float((hsv.v * 100.0).round())),
        ],
    ))
}

// ---------------------------------------------------------------------------
// Callbacks
// ---------------------------------------------------------------------------

/// The swatch was clicked: toggle the picker. The engine holds the popup
/// open across rebuilds (`set_transient_window_open`), closes it on an
/// outside click / Escape, and tells us through `Dismissed`.
extern "C" fn on_color_input_clicked(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    let swatch = info.get_hit_node();
    // The popup is the swatch's LAST child: a translucent colour has its
    // checkerboard and the colour over it in front of it (`build`).
    let Some(transient) = info.get_last_child(swatch) else {
        return Update::DoNothing;
    };
    picker.open = !picker.open;
    info.set_transient_window_open(transient, picker.open);
    Update::DoNothing
}

/// The engine closed the popup for the user (outside click, Escape).
extern "C" fn on_picker_dismissed(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut picker) = data.downcast_mut::<ColorPickerData>() {
        picker.open = false;
        picker.drag = Drag::None;
    }
    Update::DoNothing
}

/// Where the cursor is inside the hit node, as fractions of its size.
fn cursor_fraction(info: &CallbackInfo) -> Option<(f32, f32)> {
    let pos = info.get_cursor_relative_to_node().into_option()?;
    // No laid-out rect (a headless test, a node mid-mutation): the nominal
    // size is the right denominator, the same way the slider falls back.
    let rect = info.get_hit_node_rect();
    let w = rect
        .map(|r| r.size.width)
        .filter(|w| *w > 0.0)
        .unwrap_or(PLANE_WIDTH);
    let h = rect
        .map(|r| r.size.height)
        .filter(|h| *h > 0.0)
        .unwrap_or(PLANE_HEIGHT);
    Some(((pos.x / w).clamp(0.0, 1.0), (pos.y / h).clamp(0.0, 1.0)))
}

/// Push the picked colour to the popup's own controls (instant, no relayout)
/// and to the app. `panel` is the picker panel node (the parent of the three
/// bars; the grandparent of the eyedropper button).
fn publish(
    picker: &mut ColorPickerData,
    info: &mut CallbackInfo,
    panel: Option<DomNodeId>,
) -> Update {
    let hsv = picker.hsv;
    let color = picker.color();
    let hex = color_to_hex(color);

    // The panel holds [grip, plane, hue, alpha, preview_row, rgb_row].
    // Children: plane = [shade, marker]; hue = [marker]; alpha = [board?,
    // fill, marker] (the board is the last child of alpha-less builds, so
    // walk from the end).
    if let Some(panel) = panel {
        if let Some(plane) = info
            .get_first_child(panel)
            .and_then(|grip| info.get_next_sibling(grip))
        {
            if let Some(prop) = css_prop(
                CssPropertyType::BackgroundContent,
                &plane_background_css(hsv.h),
            ) {
                info.set_css_property(plane, prop);
            }
            info.set_accessibility_value(plane, sv_a11y_value(hsv));
            if let Some(marker) = info.get_last_child(plane) {
                info.set_css_property(
                    marker,
                    CssProperty::const_left(LayoutLeft {
                        inner: PixelValue::percent(hsv.s * 100.0),
                    }),
                );
                info.set_css_property(
                    marker,
                    CssProperty::const_top(LayoutTop {
                        inner: PixelValue::percent((1.0 - hsv.v) * 100.0),
                    }),
                );
            }
            if let Some(hue) = info.get_next_sibling(plane) {
                info.set_accessibility_value(hue, format!("{}°", hsv.h.round()).into());
                if let Some(marker) = info.get_last_child(hue) {
                    info.set_css_property(
                        marker,
                        CssProperty::const_left(LayoutLeft {
                            inner: PixelValue::percent(hsv.h / 360.0 * 100.0),
                        }),
                    );
                }
                if let Some(alpha) = info.get_next_sibling(hue) {
                    info.set_accessibility_value(alpha, alpha_a11y_value(color.a).into());
                    let opaque = ColorU { a: 255, ..color };
                    if let Some(marker) = info.get_last_child(alpha) {
                        info.set_css_property(
                            marker,
                            CssProperty::const_left(LayoutLeft {
                                inner: PixelValue::percent(f32::from(color.a) / 255.0 * 100.0),
                            }),
                        );
                        if let Some(fill) = info.get_previous_sibling(marker) {
                            if let Some(prop) = css_prop(
                                CssPropertyType::BackgroundContent,
                                &format!(
                                    "linear-gradient(to right, {}, {})",
                                    css_rgba(opaque, 0),
                                    css_rgba(opaque, 255)
                                ),
                            ) {
                                info.set_css_property(fill, prop);
                            }
                        }
                    }
                    if let Some(preview) = info
                        .get_next_sibling(alpha)
                        .and_then(|row| info.get_first_child(row))
                    {
                        info.set_accessibility_value(preview, hex.into());
                        if let Some(overlay) = info.get_last_child(preview) {
                            info.set_css_property(
                                overlay,
                                CssProperty::const_background_content(
                                    vec![StyleBackgroundContent::Color(color)].into(),
                                ),
                            );
                        }
                    }
                }
            }
        }
    }

    let inner = picker.state.inner;
    match picker.state.on_value_change.as_mut() {
        Some(ColorInputOnValueChange { callback, refany }) => {
            callback.invoke(refany.clone(), *info, inner)
        }
        None => Update::DoNothing,
    }
}

/// Keyboard control for the picker's plane, hue bar and alpha bar, so a
/// colour can be set WITHOUT a mouse (WAI-ARIA slider keys; the plane is the
/// de-facto 2-D colour area):
/// - arrows nudge by 1%, or 10% with the large-step modifier (see
///   [`picker_step`]: Shift, or the platform's primary modifier). On the
///   plane Left / Right move saturation and Up / Down brightness; on the
///   bars Left / Down decrease and Right / Up increase.
/// - `PageUp` / `PageDown` are the 10% step (the plane's y-axis, brightness).
/// - Home / End go to the minimum / maximum (the plane's x-axis,
///   saturation).
///
/// A handled key is claimed (`prevent_default`), so spatial navigation and
/// page scrolling never run from inside the picker; any other key - and any
/// chord `picker_step` declines - keeps its default (Tab moves on, Escape
/// dismisses the popup).
///
/// Shares `set_hsv` + `publish` with the drag handlers, so a keyboard change
/// commits through exactly the same path a mouse drag does - one update
/// route, not a parallel one that can drift.
fn nudge_hsv(picker: &mut ColorPickerData, info: &mut CallbackInfo, axis: NudgeAxis) -> Update {
    use azul_core::window::VirtualKeyCode as K;

    let ks = info.get_current_keyboard_state();
    let Some(key) = ks.current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let Some(step) = picker_step(&ks, azul_core::window::mac_shortcut_conventions()) else {
        return Update::DoNothing;
    };

    let mut hsv = picker.hsv;
    match (axis, key) {
        (NudgeAxis::Plane, K::Left) => hsv.s = (hsv.s - step).clamp(0.0, 1.0),
        (NudgeAxis::Plane, K::Right) => hsv.s = (hsv.s + step).clamp(0.0, 1.0),
        (NudgeAxis::Plane, K::Up) => hsv.v = (hsv.v + step).clamp(0.0, 1.0),
        (NudgeAxis::Plane, K::Down) => hsv.v = (hsv.v - step).clamp(0.0, 1.0),
        (NudgeAxis::Plane, K::PageUp) => hsv.v = (hsv.v + COARSE_STEP).clamp(0.0, 1.0),
        (NudgeAxis::Plane, K::PageDown) => hsv.v = (hsv.v - COARSE_STEP).clamp(0.0, 1.0),
        (NudgeAxis::Plane, K::Home) => hsv.s = 0.0,
        (NudgeAxis::Plane, K::End) => hsv.s = 1.0,
        (NudgeAxis::Hue, K::Left | K::Down) => {
            hsv.h = (hsv.h - step * 360.0).rem_euclid(360.0);
        }
        (NudgeAxis::Hue, K::Right | K::Up) => {
            hsv.h = (hsv.h + step * 360.0).rem_euclid(360.0);
        }
        (NudgeAxis::Hue, K::PageDown) => {
            hsv.h = (hsv.h - COARSE_STEP * 360.0).rem_euclid(360.0);
        }
        (NudgeAxis::Hue, K::PageUp) => {
            hsv.h = (hsv.h + COARSE_STEP * 360.0).rem_euclid(360.0);
        }
        (NudgeAxis::Hue, K::Home) => hsv.h = 0.0,
        // The top of the bar, as a drag to its right edge picks it (360
        // would wrap straight back to 0).
        (NudgeAxis::Hue, K::End) => hsv.h = HUE_MAX,
        // Alpha is a channel of the COLOUR, not of `hsv` - go through the
        // same `set_color` the alpha drag uses.
        (
            NudgeAxis::Alpha,
            K::Left
            | K::Down
            | K::Right
            | K::Up
            | K::PageUp
            | K::PageDown
            | K::Home
            | K::End,
        ) => {
            let mut c = picker.color();
            let a = f32::from(c.a) / 255.0;
            let target = match key {
                K::Home => 0.0,
                K::End => 1.0,
                K::PageDown => a - COARSE_STEP,
                K::PageUp => a + COARSE_STEP,
                K::Left | K::Down => a - step,
                _ => a + step,
            };
            c.a = channel_value(target.clamp(0.0, 1.0) * 255.0);
            picker.set_color(c);
            info.prevent_default();
            let panel = info.get_parent(info.get_hit_node());
            return publish(picker, info, panel);
        }
        // Every other key keeps its default behaviour (Tab moves on, Escape
        // dismisses the popup - both handled by the engine).
        _ => return Update::DoNothing,
    }

    picker.set_hsv(hsv);
    // The arrow must not ALSO scroll the panel underneath.
    info.prevent_default();
    let panel = info.get_parent(info.get_hit_node());
    publish(picker, info, panel)
}

/// One keyboard step of a picker control: 1%.
const FINE_STEP: f32 = 0.01;
/// The large keyboard step of a picker control: 10%.
const COARSE_STEP: f32 = 0.10;
/// The top of the hue bar - what a drag to its right edge picks.
const HUE_MAX: f32 = 359.9;

/// The step a picker key takes for the modifiers held: [`FINE_STEP`], or
/// [`COARSE_STEP`] with the large-step modifier. `None` means the chord is
/// not the picker's and must fall through untouched.
///
/// THE one place the modifier decision lives (user ruling, 2026-09-26):
/// - the large step is the platform's PRIMARY modifier - Cmd on a Mac,
///   Ctrl everywhere else (the same split as every editing shortcut,
///   `KeyboardState::primary_down`) - or Shift, the design-tool convention
///   (Figma, Photoshop) that no OS reserves;
/// - Alt, and the OTHER command modifier, are not the picker's: a stock Mac
///   takes Ctrl+arrow for Mission Control / Spaces, Windows takes Win+arrow
///   for window snapping, and Alt+arrow is an app's history / word motion.
///
/// `mac_conventions` is the process's
/// [`azul_core::window::mac_shortcut_conventions`] (false for the X11
/// backend on a Mac, whose keys follow Linux), passed in rather than read
/// here so both conventions are testable on any host.
fn picker_step(ks: &azul_core::window::KeyboardState, mac_conventions: bool) -> Option<f32> {
    let (primary, other_command) = if mac_conventions {
        (ks.super_down(), ks.ctrl_down())
    } else {
        (ks.ctrl_down(), ks.super_down())
    };
    if ks.alt_down() || other_command {
        return None;
    }
    Some(if primary || ks.shift_down() {
        COARSE_STEP
    } else {
        FINE_STEP
    })
}

/// Which control `nudge_hsv` is driving.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NudgeAxis {
    /// The saturation / brightness plane.
    Plane,
    /// The hue bar.
    Hue,
    /// The alpha bar.
    Alpha,
}

extern "C" fn on_plane_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    nudge_hsv(&mut picker, &mut info, NudgeAxis::Plane)
}

extern "C" fn on_hue_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    nudge_hsv(&mut picker, &mut info, NudgeAxis::Hue)
}

extern "C" fn on_alpha_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    nudge_hsv(&mut picker, &mut info, NudgeAxis::Alpha)
}

fn apply_plane(picker: &mut ColorPickerData, info: &mut CallbackInfo) -> Update {
    let Some((x, y)) = cursor_fraction(info) else {
        return Update::DoNothing;
    };
    let hsv = Hsv {
        h: picker.hsv.h,
        s: x,
        v: 1.0 - y,
    };
    picker.set_hsv(hsv);
    let panel = info.get_parent(info.get_hit_node());
    publish(picker, info, panel)
}

fn apply_hue(picker: &mut ColorPickerData, info: &mut CallbackInfo) -> Update {
    let Some((x, _)) = cursor_fraction(info) else {
        return Update::DoNothing;
    };
    let hsv = Hsv {
        h: (x * 360.0).min(359.9),
        s: picker.hsv.s,
        v: picker.hsv.v,
    };
    picker.set_hsv(hsv);
    let panel = info.get_parent(info.get_hit_node());
    publish(picker, info, panel)
}

/// The eyedropper button: ask the platform to sample a screen pixel. The
/// answer arrives in `on_screen_color_picked`.
extern "C" fn on_eyedropper_clicked(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.pick_screen_color();
    Update::DoNothing
}

/// `ScreenColorPicked` (window-level) in the picker's window: adopt the
/// sampled colour - RGB from the screen, the alpha the user had set - and
/// publish it like any other change. A cancelled pick changes nothing.
#[allow(unused_qualifications)]
extern "C" fn on_screen_color_picked(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let azul_css::props::basic::color::OptionColorU::Some(picked) = info.get_picked_screen_color()
    else {
        return Update::DoNothing;
    };
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    let a = picker.color().a;
    picker.set_color(ColorU { a, ..picked });
    // The button sits in the preview row: the panel is two levels up.
    let panel = info
        .get_parent(info.get_hit_node())
        .and_then(|row| info.get_parent(row));
    publish(&mut picker, &mut info, panel)
}

extern "C" fn on_plane_down(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    picker.drag = Drag::Plane;
    info.capture_pointer(info.get_hit_node());
    apply_plane(&mut picker, &mut info)
}

extern "C" fn on_plane_move(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    if picker.drag != Drag::Plane {
        return Update::DoNothing;
    }
    apply_plane(&mut picker, &mut info)
}

extern "C" fn on_plane_up(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut picker) = data.downcast_mut::<ColorPickerData>() {
        if picker.drag == Drag::Plane {
            picker.drag = Drag::None;
        }
    }
    Update::DoNothing
}

extern "C" fn on_hue_down(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    picker.drag = Drag::Hue;
    info.capture_pointer(info.get_hit_node());
    apply_hue(&mut picker, &mut info)
}

extern "C" fn on_hue_move(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    if picker.drag != Drag::Hue {
        return Update::DoNothing;
    }
    apply_hue(&mut picker, &mut info)
}

extern "C" fn on_hue_up(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut picker) = data.downcast_mut::<ColorPickerData>() {
        if picker.drag == Drag::Hue {
            picker.drag = Drag::None;
        }
    }
    Update::DoNothing
}

fn apply_alpha(picker: &mut ColorPickerData, info: &mut CallbackInfo) -> Update {
    let Some((x, _)) = cursor_fraction(info) else {
        return Update::DoNothing;
    };
    let mut c = picker.color();
    c.a = channel_value(x * 255.0);
    picker.set_color(c);
    let panel = info.get_parent(info.get_hit_node());
    publish(picker, info, panel)
}

extern "C" fn on_alpha_down(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    picker.drag = Drag::Alpha;
    info.capture_pointer(info.get_hit_node());
    apply_alpha(&mut picker, &mut info)
}

extern "C" fn on_alpha_move(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    if picker.drag != Drag::Alpha {
        return Update::DoNothing;
    }
    apply_alpha(&mut picker, &mut info)
}

extern "C" fn on_alpha_up(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut picker) = data.downcast_mut::<ColorPickerData>() {
        if picker.drag == Drag::Alpha {
            picker.drag = Drag::None;
        }
    }
    Update::DoNothing
}

/// The hex field lost focus: adopt its text if it is a colour.
extern "C" fn on_hex_committed(
    mut data: RefAny,
    mut info: CallbackInfo,
    text: crate::widgets::text_input::TextInputState,
) -> Update {
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    let Some(c) = color_from_hex(&text.get_text()) else {
        return Update::DoNothing;
    };
    if c == picker.color() {
        return Update::DoNothing;
    }
    picker.set_color(c);
    let inner = picker.state.inner;
    match picker.state.on_value_change.as_mut() {
        Some(ColorInputOnValueChange { callback, refany }) => {
            callback.invoke(refany.clone(), info, inner)
        }
        None => Update::DoNothing,
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // clamped to 0..=255 first
const fn channel_value(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

fn on_channel_changed(
    data: &mut RefAny,
    info: CallbackInfo,
    value: f32,
    set: fn(&mut ColorU, u8),
) -> Update {
    let Some(mut picker) = data.downcast_mut::<ColorPickerData>() else {
        return Update::DoNothing;
    };
    let mut c = picker.color();
    set(&mut c, channel_value(value));
    if c == picker.color() {
        return Update::DoNothing;
    }
    picker.set_color(c);
    let inner = picker.state.inner;
    match picker.state.on_value_change.as_mut() {
        Some(ColorInputOnValueChange { callback, refany }) => {
            callback.invoke(refany.clone(), info, inner)
        }
        None => Update::DoNothing,
    }
}

extern "C" fn on_red_changed(
    mut data: RefAny,
    info: CallbackInfo,
    n: crate::widgets::number_input::NumberInputState,
) -> Update {
    on_channel_changed(&mut data, info, n.number, |c, v| c.r = v)
}

extern "C" fn on_green_changed(
    mut data: RefAny,
    info: CallbackInfo,
    n: crate::widgets::number_input::NumberInputState,
) -> Update {
    on_channel_changed(&mut data, info, n.number, |c, v| c.g = v)
}

extern "C" fn on_alpha_changed(
    mut data: RefAny,
    info: CallbackInfo,
    n: crate::widgets::number_input::NumberInputState,
) -> Update {
    on_channel_changed(&mut data, info, n.number, |c, v| c.a = v)
}

extern "C" fn on_blue_changed(
    mut data: RefAny,
    info: CallbackInfo,
    n: crate::widgets::number_input::NumberInputState,
) -> Update {
    on_channel_changed(&mut data, info, n.number, |c, v| c.b = v)
}

#[cfg(all(test, feature = "std"))]
#[allow(clippy::float_cmp, clippy::too_many_lines)]
mod autotest_generated {
    use std::{
        collections::{hash_map::DefaultHasher, BTreeMap, HashMap},
        hash::{Hash, Hasher},
        mem::discriminant,
        sync::{Arc, Mutex},
    };

    use azul_core::{
        dom::{DomId, DomNodeId, EventFilter, HoverEventFilter, IdOrClass, NodeId, NodeType},
        geom::{LogicalPosition, LogicalRect, OptionLogicalPosition},
        gl::OptionGlContextPtr,
        hit_test::ScrollPosition,
        refany::OptionRefAny,
        resources::RendererResources,
        styled_dom::{NodeHierarchyItemId, StyledDom},
        window::{MonitorVec, RawWindowHandle},
    };
    use azul_css::props::basic::{length::SizeMetric, pixel::PixelValue};
    use rust_fontconfig::FcFontCache;

    use super::*;
    #[cfg(feature = "icu")]
    use crate::icu::IcuLocalizerHandle;
    use crate::{
        callbacks::{CallbackChange, CallbackInfoRefData, ExternalSystemCallbacks},
        solver3::{display_list::DisplayList, layout_tree::LayoutTree},
        window::{DomLayoutResult, LayoutWindow},
        window_state::FullWindowState,
    };

    // ------------------------------------------------------------------
    // Fixtures
    // ------------------------------------------------------------------

    /// The swatch is a fixed 14x14 box — the entire geometry of the widget.
    const SIDE: f32 = 14.0;

    /// The widget's default title, as promised by `ColorInputStateWrapper::default`.
    const DEFAULT_TITLE: &str = "azul-action-pick-color";

    /// The color a freshly-defaulted `ColorInputState` holds: **opaque white**, which is
    /// deliberately *not* `ColorU::default()` (that one is opaque black). A swatch that
    /// silently defaulted to black would be indistinguishable from a "real" black pick.
    const DEFAULT_COLOR: ColorU = ColorU {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };

    /// Adversarial `ColorU` inputs. `create`/`dom` must move all four channels through
    /// verbatim, so the set covers both alpha extremes, the two off-by-one alphas, and
    /// `{1,2,3,4}` — four distinct small values that catch any channel reordering (an
    /// r/b swap is invisible for greys and for anything symmetric).
    const SAMPLE_COLORS: [ColorU; 8] = [
        ColorU {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        },
        ColorU {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        },
        ColorU {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        },
        ColorU {
            r: 255,
            g: 255,
            b: 255,
            a: 0,
        },
        ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 1,
        },
        ColorU {
            r: 0,
            g: 255,
            b: 0,
            a: 254,
        },
        ColorU {
            r: 1,
            g: 2,
            b: 3,
            a: 4,
        },
        ColorU {
            r: 128,
            g: 64,
            b: 32,
            a: 16,
        },
    ];

    // ------------------------------------------------------------------
    // Style-vec / DOM probes
    // ------------------------------------------------------------------

    fn properties(v: &CssPropertyWithConditionsVec) -> Vec<CssProperty> {
        v.as_ref().iter().map(|p| p.property.clone()).collect()
    }

    fn find<T>(
        v: &CssPropertyWithConditionsVec,
        f: impl Fn(&CssProperty) -> Option<T>,
    ) -> Option<T> {
        v.as_ref().iter().find_map(|p| f(&p.property))
    }

    /// The `f32` of a `PixelValue`, asserting it is an absolute `px` length. An `em` or
    /// `%` slipping into the swatch geometry would resolve against the parent font/box,
    /// so the "14px" swatch could render at any size at all.
    fn px(pv: &PixelValue) -> f32 {
        assert_eq!(
            pv.metric,
            SizeMetric::Px,
            "color-input geometry must be absolute px, got {:?}",
            pv.metric,
        );
        pv.number.get()
    }

    fn width_px(v: &CssPropertyWithConditionsVec) -> Option<f32> {
        find(v, |p| match p {
            CssProperty::Width(w) => match w.get_property() {
                Some(LayoutWidth::Px(pv)) => Some(px(pv)),
                _ => None,
            },
            _ => None,
        })
    }

    fn height_px(v: &CssPropertyWithConditionsVec) -> Option<f32> {
        find(v, |p| match p {
            CssProperty::Height(h) => match h.get_property() {
                Some(LayoutHeight::Px(pv)) => Some(px(pv)),
                _ => None,
            },
            _ => None,
        })
    }

    /// The `background-color` of a style vec (first background layer only).
    fn background_color(v: &CssPropertyWithConditionsVec) -> Option<ColorU> {
        v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::BackgroundContent(b) => match b.get_property()?.as_ref().first()? {
                StyleBackgroundContent::Color(c) => Some(*c),
                _ => None,
            },
            _ => None,
        })
    }

    fn classes(dom: &Dom) -> Vec<String> {
        dom.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .filter_map(|c| match c {
                IdOrClass::Class(s) => Some(s.as_str().to_string()),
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

    /// The `background-color` actually declared on the rendered node.
    fn dom_background(dom: &Dom) -> Option<ColorU> {
        inline_properties(dom).into_iter().find_map(|p| match p {
            CssProperty::BackgroundContent(b) => match b.get_property()?.as_ref().first()? {
                StyleBackgroundContent::Color(c) => Some(*c),
                _ => None,
            },
            _ => None,
        })
    }

    /// The exact property `dom()` is expected to append for `c`.
    fn expected_background(c: ColorU) -> CssProperty {
        CssProperty::const_background_content(StyleBackgroundContentVec::from_vec(vec![
            StyleBackgroundContent::Color(c),
        ]))
    }

    fn hash_of<T: Hash>(t: &T) -> u64 {
        let mut h = DefaultHasher::new();
        t.hash(&mut h);
        h.finish()
    }

    // ------------------------------------------------------------------
    // Callback harness
    // ------------------------------------------------------------------

    /// A `DomNodeId` in the root DOM pointing at flattened node `idx`.
    fn node(idx: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
        }
    }

    /// A `DomNodeId` whose node component is `None` — the "no concrete node was hit" case.
    fn node_none() -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::NONE,
        }
    }

    /// A `DomLayoutResult` carrying only a `styled_dom`. `on_color_input_clicked` never
    /// queries the layout at all, so no real layout (and no font) is needed.
    fn layout_result(styled_dom: StyledDom) -> DomLayoutResult {
        DomLayoutResult {
            styled_dom,
            layout_tree: LayoutTree {
                nodes: Vec::new(),
                warm: Vec::new(),
                cold: Vec::new(),
                root: 0,
                dom_to_layout: Default::default(),
                children_arena: Vec::new(),
                children_offsets: Vec::new(),
                subtree_needs_intrinsic: Vec::new(),
            }.into(),
            calculated_positions: Vec::new(),
            viewport: LogicalRect::zero(),
            display_list: Arc::new(DisplayList::default()),
            scroll_ids: HashMap::new(),
            scroll_id_to_node_id: HashMap::new(),
        }
    }

    /// Runs `f` with a `CallbackInfo` whose window holds `styled_dom` as the root DOM and
    /// whose hit node is `hit`. Returns `f`'s value plus every change the callback pushed
    /// onto the transaction log.
    fn with_info<R>(
        styled_dom: StyledDom,
        hit: DomNodeId,
        f: impl FnOnce(&mut CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        with_info_cursor(styled_dom, hit, OptionLogicalPosition::None, f)
    }

    fn with_info_cursor<R>(
        styled_dom: StyledDom,
        hit: DomNodeId,
        cursor: OptionLogicalPosition,
        f: impl FnOnce(&mut CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        let mut layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        layout_window
            .layout_results
            .insert(DomId::ROOT_ID, layout_result(styled_dom));

        let renderer_resources = RendererResources::default();
        let previous_window_state: Option<FullWindowState> = None;
        let current_window_state = FullWindowState::default();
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
            system_style: Arc::new(system::SystemStyle::default()),
            monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
            #[cfg(feature = "icu")]
            icu_localizer: IcuLocalizerHandle::default(),
            ctx: core::cell::RefCell::new(OptionRefAny::None),
        };

        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));

        let mut info = CallbackInfo::new(
            &ref_data,
            &changes,
            hit,
            cursor,
            OptionLogicalPosition::None,
        );

        let r = f(&mut info);
        let pushed = info.take_changes();
        (r, pushed)
    }

    /// Renders `color_input`, then hands back both the laid-out DOM *and* the very `RefAny`
    /// the widget registered on its own mouse-up callback. Driving the handler with these
    /// two is the real wiring — nothing is re-created by hand, so a mismatch between what
    /// `dom()` stores and what the handler expects cannot hide behind the fixture.
    fn laid_out(color_input: ColorInput) -> (StyledDom, RefAny) {
        let dom = color_input.dom_with_panel();
        let state = dom.root.callbacks.as_ref()[0].refany.clone();
        (StyledDom::create_from_dom(dom), state)
    }

    /// One "mouse-up on `hit`" delivered to the widget's own registered handler.
    fn click(
        styled_dom: StyledDom,
        state: &RefAny,
        hit: DomNodeId,
    ) -> (Update, Vec<CallbackChange>) {
        with_info(styled_dom, hit, |info| {
            on_color_input_clicked(state.clone(), *info)
        })
    }

    fn state_color(state: &RefAny) -> ColorU {
        let mut state = state.clone();
        let picker = state
            .downcast_ref::<ColorPickerData>()
            .expect("the widget state changed type");
        picker.state.inner.color
    }

    /// Like `with_info`, with the cursor at `cursor` relative to the hit node.
    fn with_info_at<R>(
        styled_dom: StyledDom,
        hit: DomNodeId,
        cursor: LogicalPosition,
        f: impl FnOnce(&mut CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        with_info_cursor(styled_dom, hit, OptionLogicalPosition::Some(cursor), f)
    }

    /// A payload the value-change callback writes into. It arrives as the `data: RefAny`
    /// argument — a *shared* clone of what the test still holds — so the test can read back
    /// exactly what the widget passed, without any global state.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct ColorLog {
        seen: Vec<ColorU>,
        payload: u32,
    }

    extern "C" fn record_value(
        mut data: RefAny,
        _info: CallbackInfo,
        state: ColorInputState,
    ) -> Update {
        if let Some(mut log) = data.downcast_mut::<ColorLog>() {
            log.seen.push(state.color);
        }
        Update::RefreshDom
    }

    extern "C" fn value_do_nothing(
        _data: RefAny,
        _info: CallbackInfo,
        _state: ColorInputState,
    ) -> Update {
        Update::DoNothing
    }

    extern "C" fn value_refresh_all(
        _data: RefAny,
        _info: CallbackInfo,
        _state: ColorInputState,
    ) -> Update {
        Update::RefreshDomAllWindows
    }

    /// A `Callback`-shaped (2-arg) function — the shape FFI bindings hand in, which the
    /// `From<Callback>` arm *transmutes* into the 3-arg color-input slot. Never called.
    extern "C" fn generic_shaped(_data: RefAny, _info: CallbackInfo) -> Update {
        Update::DoNothing
    }

    fn log_refany() -> RefAny {
        RefAny::new(ColorLog {
            seen: Vec::new(),
            payload: 0xDEAD_BEEF,
        })
    }

    fn read_log(probe: &RefAny) -> ColorLog {
        let mut probe = probe.clone();
        let log = probe
            .downcast_ref::<ColorLog>()
            .expect("the user payload changed type");
        log.clone()
    }

    // ==================================================================
    // ColorInput::create
    // ==================================================================

    #[test]
    fn create_stores_every_channel_verbatim() {
        // A channel swap (r/b) or a dropped alpha still type-checks and still renders
        // *a* color — only an asymmetric fixture catches it.
        for c in SAMPLE_COLORS {
            let w = ColorInput::create(c);
            assert_eq!(
                w.color_input_state.inner.color, c,
                "create({c:?}) did not store the color it was given",
            );
        }
    }

    #[test]
    fn create_installs_no_callback_and_the_default_title() {
        for c in SAMPLE_COLORS {
            let w = ColorInput::create(c);
            assert!(
                w.color_input_state.on_value_change.as_ref().is_none(),
                "create({c:?}) invented a value-change callback out of nowhere",
            );
            assert_eq!(
                w.color_input_state.title.as_str(),
                DEFAULT_TITLE,
                "create({c:?}) did not keep the default title",
            );
        }
    }

    #[test]
    fn create_is_pure_and_distinguishes_every_sample_color() {
        for c in SAMPLE_COLORS {
            assert_eq!(
                ColorInput::create(c),
                ColorInput::create(c),
                "create({c:?}) is not deterministic",
            );
        }
        for (i, a) in SAMPLE_COLORS.iter().enumerate() {
            for b in &SAMPLE_COLORS[i + 1..] {
                assert_ne!(
                    ColorInput::create(*a),
                    ColorInput::create(*b),
                    "the widgets for {a:?} and {b:?} are indistinguishable",
                );
            }
        }
    }

    #[test]
    fn create_treats_alpha_as_significant() {
        // `{255,0,0,0}` and `{255,0,0,255}` differ only in alpha: an invisible swatch and
        // an opaque red one. Comparing on rgb alone would fuse the two.
        let opaque = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let clear = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 0,
        };
        assert_ne!(
            ColorInput::create(opaque),
            ColorInput::create(clear),
            "a transparent swatch compares equal to an opaque one",
        );
    }

    #[test]
    fn create_geometry_is_absolute_14px_for_every_color() {
        // `px()` asserts SizeMetric::Px — an em/% here would scale with the parent.
        for c in SAMPLE_COLORS {
            let w = ColorInput::create(c);
            assert_eq!(
                width_px(&w.resolved_style()),
                Some(SIDE),
                "{c:?}: wrong swatch width"
            );
            assert_eq!(
                height_px(&w.resolved_style()),
                Some(SIDE),
                "{c:?}: wrong swatch height"
            );
        }
    }

    #[test]
    fn create_marks_the_swatch_as_clickable() {
        // Without `cursor: pointer` the swatch looks inert even though it is the node
        // that carries the mouse-up handler.
        let props = properties(&ColorInput::create(DEFAULT_COLOR).resolved_style());
        assert!(
            props.contains(&CssProperty::const_cursor(StyleCursor::Pointer)),
            "the color input does not present as clickable: {props:?}",
        );
    }

    #[test]
    fn create_is_a_non_growing_block() {
        // A swatch with flex-grow != 0 would stretch to fill its row and stop being a
        // 14px square, silently defeating the width/height declarations above.
        let props = properties(&ColorInput::create(DEFAULT_COLOR).resolved_style());
        assert!(
            props.contains(&CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
            "the swatch is allowed to flex-grow: {props:?}",
        );
        assert!(
            props.contains(&CssProperty::const_display(LayoutDisplay::Block)),
            "the swatch is not a block box: {props:?}",
        );
    }

    #[test]
    fn create_declares_no_property_twice() {
        // A duplicate declaration means the later one silently wins — a latent
        // "why is my override ignored" bug that never surfaces as an error.
        let props = properties(&ColorInput::create(DEFAULT_COLOR).resolved_style());
        let mut seen = Vec::new();
        for p in &props {
            let d = discriminant(p);
            assert!(!seen.contains(&d), "the base style declares {p:?} twice");
            seen.push(d);
        }
    }

    #[test]
    fn create_keeps_the_color_out_of_the_base_style() {
        // The color lives in the *state* and is only turned into a background by `dom()`.
        // A background baked into the shared const table would make every swatch on screen
        // render the same color (and `dom()` would then declare it twice).
        for c in SAMPLE_COLORS {
            assert_eq!(
                background_color(&ColorInput::create(c).resolved_style()),
                None,
                "create({c:?}) leaked the color into the base style",
            );
        }
    }

    #[test]
    fn create_style_does_not_depend_on_the_color() {
        let reference = properties(&ColorInput::create(SAMPLE_COLORS[0]).resolved_style());
        for c in SAMPLE_COLORS {
            assert_eq!(
                properties(&ColorInput::create(c).resolved_style()),
                reference,
                "create({c:?}) produced a different style than create({:?})",
                SAMPLE_COLORS[0],
            );
        }
    }

    // ==================================================================
    // Default state invariants
    // ==================================================================

    #[test]
    fn the_default_color_is_opaque_white_not_colorus_own_default() {
        // `ColorU::default()` is opaque *black*. If `ColorInputState` ever fell back to the
        // derived default, every un-set swatch would render black — and a user who really
        // picked black would be indistinguishable from one who picked nothing.
        assert_eq!(ColorInputState::default().color, DEFAULT_COLOR);
        assert_ne!(
            ColorInputState::default().color,
            ColorU::default(),
            "the color input's default silently became ColorU::default()",
        );
        assert_eq!(ColorInputStateWrapper::default().inner.color, DEFAULT_COLOR);
        assert_eq!(
            ColorInputStateWrapper::default().title.as_str(),
            DEFAULT_TITLE,
        );
        assert!(ColorInputStateWrapper::default()
            .on_value_change
            .as_ref()
            .is_none());
    }

    #[test]
    fn color_input_state_ord_and_partial_ord_agree() {
        // `ColorInputState` derives both. A hand-written impl drifting from the other would
        // make sorted containers of states behave inconsistently with `<`.
        for a in SAMPLE_COLORS {
            for b in SAMPLE_COLORS {
                let (x, y) = (ColorInputState { color: a }, ColorInputState { color: b });
                assert_eq!(
                    x.partial_cmp(&y),
                    Some(x.cmp(&y)),
                    "PartialOrd and Ord disagree for {a:?} vs {b:?}",
                );
                assert_eq!(
                    x == y,
                    x.cmp(&y) == core::cmp::Ordering::Equal,
                    "Eq and Ord disagree for {a:?} vs {b:?}",
                );
            }
        }
    }

    #[test]
    fn equal_color_input_states_hash_equal() {
        // The Hash/Eq contract: `a == b` must imply `hash(a) == hash(b)`, or a
        // `HashMap<ColorInputState, _>` loses entries.
        for c in SAMPLE_COLORS {
            let a = ColorInputState { color: c };
            let b = ColorInputState { color: c };
            assert_eq!(a, b);
            assert_eq!(
                hash_of(&a),
                hash_of(&b),
                "equal states hash differently ({c:?})"
            );
        }
    }

    #[test]
    fn color_input_state_equality_is_channel_exact() {
        // One channel bumped by one must break equality — in all four channels.
        let base = ColorU {
            r: 10,
            g: 20,
            b: 30,
            a: 40,
        };
        let variants = [
            ColorU { r: 11, ..base },
            ColorU { g: 21, ..base },
            ColorU { b: 31, ..base },
            ColorU { a: 41, ..base },
        ];
        for v in variants {
            assert_ne!(
                ColorInputState { color: base },
                ColorInputState { color: v },
                "a one-channel difference ({base:?} vs {v:?}) was swallowed",
            );
        }
    }

    // ==================================================================
    // ColorInput::set_on_value_change / with_on_value_change
    // ==================================================================

    #[test]
    fn set_on_value_change_stores_the_function_pointer_and_the_payload_verbatim() {
        let mut w = ColorInput::create(DEFAULT_COLOR);
        w.set_on_value_change(
            RefAny::new(0xDEAD_BEEF_u32),
            value_do_nothing as ColorInputOnValueChangeCallbackType,
        );

        let t = w
            .color_input_state
            .on_value_change
            .as_ref()
            .expect("set_on_value_change did not store anything");
        assert_eq!(
            t.callback.cb as *const () as usize,
            value_do_nothing as ColorInputOnValueChangeCallbackType as *const () as usize,
            "the fn pointer was corrupted on the way in",
        );

        let mut data = t.refany.clone();
        assert_eq!(
            *data
                .downcast_ref::<u32>()
                .expect("the payload changed type"),
            0xDEAD_BEEF,
            "the payload was corrupted",
        );
        assert!(
            data.downcast_ref::<u64>().is_none(),
            "downcasting to the wrong type must fail, not reinterpret the bytes",
        );
    }

    #[test]
    fn set_on_value_change_replaces_rather_than_accumulates() {
        // `OptionColorInputOnValueChange` is a single slot; setting twice must leave the
        // *second* callback installed (and must not leak or free the first one's RefAny).
        let first = log_refany();
        let mut w = ColorInput::create(DEFAULT_COLOR);
        w.set_on_value_change(
            first.clone(),
            value_do_nothing as ColorInputOnValueChangeCallbackType,
        );
        w.set_on_value_change(
            RefAny::new(1u8),
            value_refresh_all as ColorInputOnValueChangeCallbackType,
        );

        let t = w
            .color_input_state
            .on_value_change
            .as_ref()
            .expect("the callback vanished");
        assert_eq!(
            t.callback.cb as *const () as usize,
            value_refresh_all as ColorInputOnValueChangeCallbackType as *const () as usize,
            "the second set_on_value_change did not win",
        );
        // The displaced payload is still a valid, readable RefAny (not freed twice).
        assert_eq!(read_log(&first).payload, 0xDEAD_BEEF);
    }

    #[test]
    fn set_on_value_change_does_not_disturb_the_color_or_the_style() {
        for c in SAMPLE_COLORS {
            let pristine = ColorInput::create(c);
            let mut w = ColorInput::create(c);
            w.set_on_value_change(
                RefAny::new(0u8),
                value_do_nothing as ColorInputOnValueChangeCallbackType,
            );

            assert_eq!(
                w.color_input_state.inner.color, c,
                "installing a callback rewrote the color",
            );
            assert_eq!(
                properties(&w.resolved_style()),
                properties(&pristine.resolved_style()),
                "installing a callback rewrote the style",
            );
            assert_eq!(
                w.color_input_state.title.as_str(),
                pristine.color_input_state.title.as_str(),
                "installing a callback rewrote the title",
            );
        }
    }

    #[test]
    fn with_on_value_change_is_exactly_set_on_value_change_in_builder_form() {
        let by_builder = ColorInput::create(SAMPLE_COLORS[6]).with_on_value_change(
            RefAny::new(7u32),
            value_do_nothing as ColorInputOnValueChangeCallbackType,
        );

        let mut by_setter = ColorInput::create(SAMPLE_COLORS[6]);
        by_setter.set_on_value_change(
            RefAny::new(7u32),
            value_do_nothing as ColorInputOnValueChangeCallbackType,
        );

        assert_eq!(
            by_builder.color_input_state.inner,
            by_setter.color_input_state.inner
        );
        assert_eq!(
            properties(&by_builder.resolved_style()),
            properties(&by_setter.resolved_style())
        );

        let a = by_builder
            .color_input_state
            .on_value_change
            .as_ref()
            .expect("builder lost the callback");
        let b = by_setter
            .color_input_state
            .on_value_change
            .as_ref()
            .expect("setter lost the callback");
        assert_eq!(
            a.callback.cb as *const () as usize,
            b.callback.cb as *const () as usize,
        );

        let (mut a, mut b) = (a.refany.clone(), b.refany.clone());
        assert_eq!(
            *a.downcast_ref::<u32>()
                .expect("builder payload changed type"),
            *b.downcast_ref::<u32>()
                .expect("setter payload changed type"),
        );
    }

    #[test]
    fn with_on_value_change_accepts_a_generic_callback_without_mangling_the_pointer() {
        // The `From<Callback>` arm *transmutes* a 2-arg fn pointer into the 3-arg
        // color-input slot — this is the FFI (Python/C) path. The pointer must come out
        // bit-identical; a mangled one would be called as a wild jump on the first click.
        let generic = Callback {
            cb: generic_shaped,
            ctx: OptionRefAny::None,
        };
        let expected = generic_shaped as *const () as usize;

        let w = ColorInput::create(DEFAULT_COLOR).with_on_value_change(RefAny::new(0u8), generic);
        let t = w
            .color_input_state
            .on_value_change
            .as_ref()
            .expect("the generic callback was dropped");
        assert_eq!(
            t.callback.cb as *const () as usize, expected,
            "the Callback -> ColorInputOnValueChangeCallback transmute mangled the pointer",
        );
    }

    // ==================================================================
    // ColorInput::swap_with_default
    // ==================================================================

    #[test]
    fn swap_with_default_returns_the_old_widget_and_leaves_a_default_behind() {
        for c in SAMPLE_COLORS {
            let mut w = ColorInput::create(c);
            let old = w.swap_with_default();

            assert_eq!(
                old,
                ColorInput::create(c),
                "{c:?}: the old widget was not returned intact"
            );
            assert_eq!(
                w,
                ColorInput::default(),
                "{c:?}: what was left behind is not a default widget"
            );
        }
    }

    #[test]
    fn swap_with_default_leaves_a_canonical_widget_behind() {
        // `ColorInput::default()` is *derived*, so it used to leave `style` an
        // empty vec while `create()` installed the 14x14 + cursor table — two
        // widgets with identical state that rendered differently, which this
        // test pinned as a known trap. Neither constructor stores a style now,
        // so the trap is gone: `default()` resolves the same table `create()`
        // used to copy in, and the two ARE interchangeable. Asserted in that
        // direction, because the old `assert_ne!` would now be asserting the
        // absence of the fix.
        assert_eq!(
            ColorInput::default().color_input_state,
            ColorInput::create(DEFAULT_COLOR).color_input_state,
            "default() and create(white) no longer agree on the state",
        );
        assert!(
            ColorInput::default().style.as_ref().is_none(),
            "ColorInput::default() gained an opinion on its style",
        );
        assert_eq!(
            ColorInput::default(),
            ColorInput::create(DEFAULT_COLOR),
            "default() and create(white) drifted apart again",
        );
        assert!(
            !ColorInput::default().resolved_style().as_ref().is_empty(),
            "both resolve to the real default table, not to nothing",
        );

        // What `swap_with_default` leaves behind used to have no geometry at all,
        // because the derived `Default` left the style empty. It resolves the
        // canonical table now, so the swapped-in widget is a usable 14x14 swatch
        // rather than a zero-sized one — assert the geometry is there.
        let mut w = ColorInput::create(SAMPLE_COLORS[6]);
        let _ = w.swap_with_default();
        assert_eq!(
            width_px(&w.resolved_style()),
            Some(SIDE),
            "the swapped-in widget lost the default swatch width"
        );
        assert_eq!(
            height_px(&w.resolved_style()),
            Some(SIDE),
            "the swapped-in widget lost the default swatch height"
        );
    }

    #[test]
    fn swap_with_default_moves_the_callback_out_rather_than_copying_or_dropping_it() {
        let probe = log_refany();
        let mut w = ColorInput::create(SAMPLE_COLORS[4]).with_on_value_change(
            probe.clone(),
            record_value as ColorInputOnValueChangeCallbackType,
        );

        let old = w.swap_with_default();

        // The callback (and its payload) left with the returned value ...
        let moved = old
            .color_input_state
            .on_value_change
            .as_ref()
            .expect("the value-change callback vanished during the swap");
        assert_eq!(
            moved.callback.cb as *const () as usize,
            record_value as ColorInputOnValueChangeCallbackType as *const () as usize,
            "the fn pointer was mangled by the swap",
        );

        // ... and did NOT stay behind: a duplicated callback would fire twice, and a
        // duplicated RefAny would double-free its payload.
        assert!(
            w.color_input_state.on_value_change.as_ref().is_none(),
            "the callback was copied instead of moved",
        );

        // The payload is still alive and unchanged after the move.
        assert_eq!(read_log(&probe).payload, 0xDEAD_BEEF);
    }

    #[test]
    fn swapping_twice_round_trips_the_original_widget() {
        let mut a = ColorInput::create(SAMPLE_COLORS[6]);
        let mut b = a.swap_with_default(); // a = default, b = the original
        let c = b.swap_with_default(); // b = default, c = the original

        assert_eq!(c, ColorInput::create(SAMPLE_COLORS[6]));
        assert_eq!(a, ColorInput::default());
        assert_eq!(b, ColorInput::default());
    }

    // ==================================================================
    // ColorInput::dom
    // ==================================================================

    #[test]
    fn dom_is_a_div_with_the_native_class_and_a_closed_popup_child() {
        for c in SAMPLE_COLORS {
            let dom = ColorInput::create(c).dom_with_panel();
            assert!(
                matches!(dom.root.get_node_type(), NodeType::Div),
                "{c:?}: the color input is not a div",
            );
            assert_eq!(
                classes(&dom),
                vec!["__azul_native_color_input".to_string()],
                "{c:?}: wrong class list",
            );
            // The LAST child is the picker's transient window, CLOSED by
            // attribute (a click opens it through the engine), anchored below
            // the swatch, dismissed by an outside click. An opaque swatch has
            // nothing else; a translucent one carries a checkerboard and a
            // colour overlay before it.
            let kids = dom.children.as_ref();
            let expected = if c.a < 255 { 3 } else { 1 };
            assert_eq!(kids.len(), expected, "{c:?}: wrong children for the swatch");
            if c.a < 255 {
                assert_eq!(
                    classes(&kids[0]),
                    vec![CHECKERBOARD_CLASS.to_string()],
                    "{c:?}: board first"
                );
            }
            let NodeType::TransientWindow(cfg) = kids[expected - 1].root.get_node_type() else {
                panic!("{c:?}: the last child is not a <transient-window>");
            };
            assert!(!cfg.open, "{c:?}: the popup must start closed");
            assert_eq!(cfg.anchor, TransientAnchor::Bottom);
            assert_eq!(cfg.dismiss, TransientDismiss::Outside);
            // ...holding the panel.
            let panel = &kids[expected - 1].children.as_ref()[0];
            assert_eq!(classes(panel), vec![COLOR_PICKER_CLASS.to_string()]);
            assert_eq!(
                panel.children.as_ref().len(),
                6,
                "grip, plane, hue, alpha, preview row, rgb row"
            );
            assert_eq!(
                cfg.tearoff,
                azul_core::transient::TransientTearoff::Free,
                "{c:?}: the picker tears off"
            );
            assert_eq!(
                classes(&panel.children.as_ref()[0]),
                vec![COLOR_PICKER_GRIP_CLASS.to_string()],
                "{c:?}: the grip comes first"
            );
        }
    }
    #[test]
    fn dom_appends_the_color_as_the_last_background_and_keeps_the_base_style() {
        // The round trip: the color goes in through `create` and must come back out of the
        // rendered node's background, byte-identical, with the base style untouched and the
        // background appended *after* it (so a user override earlier in the table can't win).
        for c in SAMPLE_COLORS {
            let base = properties(&ColorInput::create(c).resolved_style());
            let rendered = inline_properties(&ColorInput::create(c).dom_with_panel());

            // The colour, plus — for a translucent swatch only — the three
            // props that let the checkerboard sit under it (relative
            // positioning, overflow hidden x/y), then the theme's focus ring
            // (the halo and its night twin): the swatch is a keyboard stop.
            let extra = if c.a < 255 { 4 } else { 1 } + 2;
            assert_eq!(
                rendered.len(),
                base.len() + extra,
                "{c:?}: dom() added {} properties instead of {extra}",
                rendered.len() as i64 - base.len() as i64,
            );
            assert_eq!(
                &rendered[..base.len()],
                &base[..],
                "{c:?}: dom() rewrote the base style"
            );
            assert_eq!(
                rendered[base.len()],
                expected_background(c),
                "{c:?}: the appended background is not this widget's color",
            );
        }
    }

    #[test]
    fn dom_round_trips_every_channel_of_every_sample_color() {
        for c in SAMPLE_COLORS {
            assert_eq!(
                dom_background(&ColorInput::create(c).dom_with_panel()),
                Some(c),
                "create({c:?}).dom_with_panel() does not paint {c:?}",
            );
        }
    }

    #[test]
    fn dom_declares_exactly_one_background_and_no_property_twice() {
        for c in SAMPLE_COLORS {
            // At rest: the focus ring is a `:focus` declaration with a night
            // twin of the same property, which is a pair, not a duplicate.
            let props = crate::widgets::theme_probe::unconditional(&ColorInput::create(c).dom_with_panel());
            let backgrounds = props
                .iter()
                .filter(|p| matches!(p, CssProperty::BackgroundContent(_)))
                .count();
            assert_eq!(
                backgrounds, 1,
                "{c:?}: expected exactly one background declaration"
            );

            let mut seen = Vec::new();
            for p in &props {
                let d = discriminant(p);
                assert!(
                    !seen.contains(&d),
                    "{c:?}: the rendered node declares {p:?} twice"
                );
                seen.push(d);
            }
        }
    }

    #[test]
    fn dom_preserves_the_swatch_geometry() {
        // The geometry has to survive the const-slice -> owned-vec -> vec round trip that
        // `dom()` performs; losing it would leave a background-only, zero-sized node.
        for c in SAMPLE_COLORS {
            let rendered: CssPropertyWithConditionsVec =
                inline_properties(&ColorInput::create(c).dom_with_panel())
                    .into_iter()
                    .map(CssPropertyWithConditions::simple)
                    .collect();
            assert_eq!(
                width_px(&rendered),
                Some(SIDE),
                "{c:?}: the rendered swatch lost its width"
            );
            assert_eq!(
                height_px(&rendered),
                Some(SIDE),
                "{c:?}: the rendered swatch lost its height"
            );
        }
    }

    #[test]
    fn dom_registers_exactly_one_activation_handler_and_it_is_the_widgets_own() {
        for c in SAMPLE_COLORS {
            let dom = ColorInput::create(c).dom_with_panel();
            let callbacks = dom.root.callbacks.as_ref();

            assert_eq!(callbacks.len(), 1, "{c:?}: expected exactly one callback");
            assert_eq!(
                callbacks[0].event,
                EventFilter::Hover(HoverEventFilter::Click),
                "{c:?}: the swatch must fire on ACTIVATION (Click), not on a raw MouseUp - a real \
                 pointer release emits BOTH, so a MouseUp handler ran the open/close toggle twice \
                 and the picker opened and instantly closed (2026-09-01)",
            );
            assert_eq!(
                callbacks[0].callback.cb, on_color_input_clicked as usize,
                "{c:?}: the registered handler is not on_color_input_clicked",
            );
            assert_eq!(
                callbacks[0].callback.ctx,
                OptionRefAny::None,
                "{c:?}: a native handler must not carry an FFI context",
            );
        }
    }

    #[test]
    fn dom_hands_the_widget_state_to_the_handler_not_the_user_payload() {
        // `dom()` moves `color_input_state` (state + on_value_change + user RefAny) into the
        // persistent picker data the handler downcasts to. If it stored the *user's* payload
        // instead, every click would be a silent no-op.
        for c in SAMPLE_COLORS {
            let dom = ColorInput::create(c)
                .with_on_value_change(
                    RefAny::new(9u32),
                    value_do_nothing as ColorInputOnValueChangeCallbackType,
                )
                .dom_with_panel();

            let mut state = dom.root.callbacks.as_ref()[0].refany.clone();
            let picker = state
                .downcast_ref::<ColorPickerData>()
                .expect("the handler's RefAny is not the picker data");

            assert_eq!(
                picker.state.inner.color, c,
                "the color was lost on the way into the DOM"
            );
            assert_eq!(
                picker.state.title.as_str(),
                DEFAULT_TITLE,
                "the title was lost"
            );
            assert!(
                picker.state.on_value_change.as_ref().is_some(),
                "the user's value-change callback was lost on the way into the DOM",
            );
            assert!(!picker.open, "a freshly built picker is closed");
            // The same allocation is the node's dataset, so it survives rebuilds.
            let mut ds = dom.root.get_dataset().cloned().expect("dataset");
            assert!(ds.downcast_ref::<ColorPickerData>().is_some());
        }
    }
    #[test]
    fn dom_of_a_callback_less_color_input_still_registers_the_click_handler() {
        // The handler must always be installed: it is what opens the picker.
        let dom = ColorInput::create(DEFAULT_COLOR).dom_with_panel();
        assert_eq!(dom.root.callbacks.as_ref().len(), 1);

        let mut state = dom.root.callbacks.as_ref()[0].refany.clone();
        let picker = state
            .downcast_ref::<ColorPickerData>()
            .expect("wrong RefAny type");
        assert!(picker.state.on_value_change.as_ref().is_none());
    }
    #[test]
    fn dom_of_an_unstyled_widget_still_carries_its_background() {
        // "Unstyled" is spelled `Some(empty)` now: `ColorInput::default()` leaves
        // the field `None`, which means "no opinion" and resolves to the full
        // default table. An explicitly empty style is the case this test is
        // about — pushing the background onto nothing must still work and must
        // produce exactly the one property.
        let w = ColorInput {
            style: OptionCssPropertyWithConditionsVec::Some(CssPropertyWithConditionsVec::new()),
            ..ColorInput::default()
        };
        let dom = w.dom_with_panel();
        assert_eq!(
            inline_properties(&dom),
            vec![expected_background(DEFAULT_COLOR)],
            "an explicitly unstyled color input did not render its background alone",
        );

        // ...and the no-opinion default still gets the real table around it.
        let dom = ColorInput::default().dom_with_panel();
        assert!(
            inline_properties(&dom).len() > 1,
            "a no-opinion default must resolve its style, not render bare",
        );
        assert!(
            inline_properties(&dom).contains(&expected_background(DEFAULT_COLOR)),
            "the background must survive being appended to the resolved style",
        );
    }

    #[test]
    fn the_rendered_dom_flattens_with_exactly_one_transient_window() {
        // `Dom::estimated_total_children` is a *cached* count; if it under-reports, the
        // flatten under-allocates its arenas. The picker panel is a real subtree.
        let styled = StyledDom::create_from_dom(ColorInput::create(SAMPLE_COLORS[6]).dom_with_panel());
        let nodes = styled.node_data.as_ref();
        assert!(
            nodes.len() > 10,
            "the picker panel did not flatten: {} nodes",
            nodes.len()
        );
        let transient = nodes
            .iter()
            .filter(|n| matches!(n.get_node_type(), NodeType::TransientWindow(_)))
            .count();
        assert_eq!(transient, 1, "exactly one popup per swatch");
        assert!(
            matches!(nodes[0].get_node_type(), NodeType::Div),
            "the swatch stays the root",
        );
    }
    // ==================================================================
    // on_color_input_clicked
    // ==================================================================

    #[test]
    fn clicking_toggles_the_picker_through_the_engine_and_never_touches_the_color() {
        for c in SAMPLE_COLORS {
            let (styled, state) = laid_out(ColorInput::create(c));
            // Open: the only thing a click does is ask the engine to hold the
            // popup (the swatch's last child) open.
            let (update, changes) = click(styled.clone(), &state, node(0));
            assert_eq!(
                update,
                Update::DoNothing,
                "{c:?}: a click asked for a redraw itself"
            );
            assert_eq!(
                changes.len(),
                1,
                "{c:?}: a click must push exactly one change"
            );
            // The popup: node 1 of an opaque swatch; behind the checkerboard
            // and the colour over it for a translucent one (A3-solver-34b:
            // the click named node 1 - the checkerboard - for those too).
            let popup_node = node(
                styled
                    .node_data
                    .as_ref()
                    .iter()
                    .position(|n| matches!(n.get_node_type(), NodeType::TransientWindow(_)))
                    .expect("the swatch has a popup"),
            );
            assert!(
                matches!(
                    &changes[0],
                    CallbackChange::SetTransientWindowOpen { node: n, open: true } if *n == popup_node
                ),
                "{c:?}: expected SetTransientWindowOpen(the popup, true), got {:?}",
                changes[0]
            );
            assert_eq!(
                state_color(&state),
                c,
                "{c:?}: the click changed the stored color"
            );
            // Close: the second click asks for it closed.
            let (_, changes) = click(styled, &state, node(0));
            assert!(
                matches!(
                    &changes[0],
                    CallbackChange::SetTransientWindowOpen { open: false, .. }
                ),
                "{c:?}: the second click must close"
            );
        }
    }
    #[test]
    fn clicking_with_a_refany_of_the_wrong_type_is_a_silent_no_op() {
        // The handler downcasts blind; a foreign RefAny must bail out, not reinterpret the
        // bytes as a ColorInputStateWrapper.
        let (styled, _) = laid_out(ColorInput::create(DEFAULT_COLOR));
        let foreign = RefAny::new(0xDEAD_BEEF_u32);

        let (update, changes) = click(styled, &foreign, node(0));

        assert_eq!(update, Update::DoNothing);
        assert!(
            changes.is_empty(),
            "the handler wrote to the DOM through a foreign RefAny"
        );

        let mut foreign = foreign;
        assert_eq!(
            *foreign
                .downcast_ref::<u32>()
                .expect("the foreign payload was reinterpreted"),
            0xDEAD_BEEF,
            "the handler corrupted a RefAny it did not understand",
        );
    }

    #[test]
    fn clicking_never_fires_on_value_change() {
        // A click opens the picker; it is not a value change. The user callback must not
        // run, and the event loop sees the click's own (empty) verdict.
        let cases: [ColorInputOnValueChangeCallbackType; 3] =
            [value_do_nothing, record_value, value_refresh_all];
        for cb in cases {
            let probe = log_refany();
            let (styled, state) = laid_out(
                ColorInput::create(SAMPLE_COLORS[6]).with_on_value_change(probe.clone(), cb),
            );
            let (update, _) = click(styled, &state, node(0));
            assert_eq!(update, Update::DoNothing);
            assert!(
                read_log(&probe).seen.is_empty(),
                "a click must not report a value"
            );
        }
    }

    /// Press on the plane at (x, y) as fractions of its size, through the
    /// widget's own handler.
    fn press_plane(
        styled: StyledDom,
        state: &RefAny,
        fx: f32,
        fy: f32,
    ) -> (Update, Vec<CallbackChange>) {
        // The panel is node 2 (swatch=0, transient=1, panel=2), the plane node 3.
        with_info_at(
            styled,
            node(3),
            LogicalPosition::new(fx * PLANE_WIDTH, fy * PLANE_HEIGHT),
            |info| on_plane_down(state.clone(), *info),
        )
    }

    /// Press on the hue bar at `fx` of its width.
    fn press_hue(styled: StyledDom, state: &RefAny, fx: f32) -> (Update, Vec<CallbackChange>) {
        // The hue bar is the plane's next sibling: plane=3, marker=4, hue=5.
        with_info_at(
            styled,
            node(5),
            LogicalPosition::new(fx * PLANE_WIDTH, 6.0),
            |info| on_hue_down(state.clone(), *info),
        )
    }

    #[test]
    fn pressing_the_plane_picks_saturation_and_brightness_and_reports_it() {
        // Start from pure red (hue 0): bottom-left of the plane is black, top-right is
        // the full hue, top-left is white.
        let probe = log_refany();
        let (styled, state) = laid_out(
            ColorInput::create(ColorU {
                r: 255,
                g: 0,
                b: 0,
                a: 255,
            })
            .with_on_value_change(
                probe.clone(),
                record_value as ColorInputOnValueChangeCallbackType,
            ),
        );
        let (update, changes) = press_plane(styled.clone(), &state, 1.0, 0.0);
        assert_eq!(
            update,
            Update::RefreshDom,
            "the user's verdict is forwarded"
        );
        assert_eq!(
            state_color(&state),
            ColorU {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            }
        );
        assert!(
            changes
                .iter()
                .any(|c| matches!(c, CallbackChange::ChangeNodeCssProperties { .. })),
            "the marker/preview must move without a relayout; got {changes:?}"
        );

        let _ = press_plane(styled.clone(), &state, 0.0, 0.0);
        assert_eq!(
            state_color(&state),
            ColorU {
                r: 255,
                g: 255,
                b: 255,
                a: 255
            },
            "top-left is white"
        );
        let _ = press_plane(styled.clone(), &state, 0.5, 1.0);
        assert_eq!(
            state_color(&state),
            ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 255
            },
            "the bottom edge is black"
        );
        // Going through black must not forget the hue: half saturation, full value
        // afterwards is still a RED, not grey.
        let _ = press_plane(styled, &state, 0.5, 0.0);
        assert_eq!(
            state_color(&state),
            ColorU {
                r: 255,
                g: 128,
                b: 128,
                a: 255
            }
        );
        assert_eq!(read_log(&probe).seen.len(), 4, "every pick reported");
    }

    #[test]
    fn pressing_the_hue_bar_rotates_the_hue_and_keeps_saturation_and_brightness() {
        let (styled, state) = laid_out(ColorInput::create(ColorU {
            r: 255,
            g: 128,
            b: 128,
            a: 255,
        }));
        let _ = press_hue(styled.clone(), &state, 1.0 / 3.0); // 120° = green
        assert_eq!(
            state_color(&state),
            ColorU {
                r: 128,
                g: 255,
                b: 128,
                a: 255
            }
        );
        let _ = press_hue(styled.clone(), &state, 2.0 / 3.0); // 240° = blue
        assert_eq!(
            state_color(&state),
            ColorU {
                r: 128,
                g: 128,
                b: 255,
                a: 255
            }
        );
        let _ = press_hue(styled, &state, 0.0);
        assert_eq!(
            state_color(&state),
            ColorU {
                r: 255,
                g: 128,
                b: 128,
                a: 255
            }
        );
    }

    #[test]
    fn moving_without_a_press_does_nothing() {
        let (styled, state) = laid_out(ColorInput::create(SAMPLE_COLORS[6]));
        let (update, changes) =
            with_info_at(styled, node(3), LogicalPosition::new(10.0, 10.0), |info| {
                on_plane_move(state.clone(), *info)
            });
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        assert_eq!(state_color(&state), SAMPLE_COLORS[6]);
    }
    #[test]
    fn the_callback_sees_the_picked_color_not_the_default() {
        // The handler reads the picker's current colour and passes it on. Passing
        // `ColorInputState::default()` (opaque white) instead would type-check.
        let probe = log_refany();
        let (styled, state) = laid_out(
            ColorInput::create(ColorU {
                r: 0,
                g: 0,
                b: 255,
                a: 255,
            })
            .with_on_value_change(
                probe.clone(),
                record_value as ColorInputOnValueChangeCallbackType,
            ),
        );
        let (update, _) = press_plane(styled, &state, 1.0, 0.0);
        assert_eq!(update, Update::RefreshDom);
        assert_eq!(
            read_log(&probe).seen,
            vec![ColorU {
                r: 0,
                g: 0,
                b: 255,
                a: 255
            }]
        );
    }
    #[test]
    fn the_callback_receives_the_user_payload_not_the_widget_state() {
        let probe = log_refany();
        let (styled, state) = laid_out(ColorInput::create(SAMPLE_COLORS[6]).with_on_value_change(
            probe.clone(),
            record_value as ColorInputOnValueChangeCallbackType,
        ));
        press_plane(styled, &state, 0.25, 0.25);

        // It wrote into the ColorLog, so it got the user's payload ...
        assert_eq!(read_log(&probe).seen.len(), 1);
        assert_eq!(read_log(&probe).payload, 0xDEAD_BEEF);

        // ... and that payload is emphatically not the widget state.
        let mut probe = probe;
        assert!(
            probe.downcast_ref::<ColorPickerData>().is_none(),
            "the user payload and the widget state got confused",
        );
    }
    #[test]
    fn clicking_never_mutates_the_stored_color() {
        // The swatch click only toggles the popup; the colour changes through the picker.
        let probe = log_refany();
        let c = SAMPLE_COLORS[6];
        let (_, state) = laid_out(ColorInput::create(c).with_on_value_change(
            probe.clone(),
            record_value as ColorInputOnValueChangeCallbackType,
        ));

        for i in 0..8 {
            let (styled, _) = laid_out(ColorInput::create(c));
            let _ = click(styled, &state, node(0));
            assert_eq!(state_color(&state), c, "click {i} altered the stored color");
        }
        assert!(read_log(&probe).seen.is_empty(), "a click reported a value");
    }
    #[test]
    fn clicking_a_stale_or_missing_hit_node_does_not_panic() {
        // Stale hit ids reach callbacks after a DOM mutation, and `node_none()` is the
        // "nothing concrete was hit" case. With no popup child to find, the click is a
        // no-op — never a panic, never a stray change.
        let c = SAMPLE_COLORS[4];
        for hit in [node(9_999), node(usize::MAX - 1), node_none()] {
            let (styled, state) = laid_out(ColorInput::create(c));
            let (update, changes) = click(styled, &state, hit);
            assert_eq!(update, Update::DoNothing, "{hit:?}: wrong verdict");
            assert!(
                changes.is_empty(),
                "{hit:?}: a change was pushed for a missing node"
            );
            assert_eq!(state_color(&state), c);
        }
    }
    #[test]
    fn two_widgets_built_from_the_same_color_do_not_share_state() {
        // `dom()` allocates a fresh `RefAny` per widget. If two swatches aliased one state,
        // picking in one would report through the other's callback as well.
        let a_probe = log_refany();
        let b_probe = log_refany();
        let (a_styled, a_state) =
            laid_out(ColorInput::create(SAMPLE_COLORS[1]).with_on_value_change(
                a_probe.clone(),
                record_value as ColorInputOnValueChangeCallbackType,
            ));
        let (_b_styled, b_state) =
            laid_out(ColorInput::create(SAMPLE_COLORS[1]).with_on_value_change(
                b_probe.clone(),
                record_value as ColorInputOnValueChangeCallbackType,
            ));

        press_plane(a_styled, &a_state, 1.0, 0.0);

        assert_eq!(
            read_log(&a_probe).seen.len(),
            1,
            "the picked widget did not report"
        );
        assert!(
            read_log(&b_probe).seen.is_empty(),
            "the other widget reported too"
        );
        assert_eq!(
            state_color(&b_state),
            SAMPLE_COLORS[1],
            "the other widget's colour moved"
        );
    }

    // ==================================================================
    // Colour math, hex, persistence
    // ==================================================================

    #[test]
    fn hsv_round_trips_every_sample_color() {
        for c in SAMPLE_COLORS {
            let back = Hsv::from_color(c).to_color(c.a);
            assert_eq!(back, c, "{c:?} did not survive rgb→hsv→rgb");
        }
        assert_eq!(
            Hsv::from_color(ColorU {
                r: 0,
                g: 255,
                b: 0,
                a: 255
            })
            .h,
            120.0
        );
        assert_eq!(
            Hsv::from_color(ColorU {
                r: 0,
                g: 0,
                b: 255,
                a: 255
            })
            .h,
            240.0
        );
        let grey = Hsv::from_color(ColorU {
            r: 90,
            g: 90,
            b: 90,
            a: 255,
        });
        assert_eq!(
            (grey.h, grey.s),
            (0.0, 0.0),
            "grey has no hue and no saturation"
        );
    }

    #[test]
    fn hex_parses_both_lengths_and_rejects_junk() {
        assert_eq!(
            color_to_hex(ColorU {
                r: 255,
                g: 87,
                b: 51,
                a: 255
            }),
            "#ff5733"
        );
        assert_eq!(
            color_from_hex("#ff5733"),
            Some(ColorU {
                r: 255,
                g: 87,
                b: 51,
                a: 255
            })
        );
        assert_eq!(
            color_from_hex("  FF5733 "),
            Some(ColorU {
                r: 255,
                g: 87,
                b: 51,
                a: 255
            })
        );
        assert_eq!(
            color_from_hex("#f53"),
            Some(ColorU {
                r: 255,
                g: 85,
                b: 51,
                a: 255
            })
        );
        assert_eq!(color_from_hex("#ff573"), None);
        assert_eq!(color_from_hex("#gg5733"), None);
        assert_eq!(color_from_hex(""), None);
    }

    #[test]
    fn committing_a_hex_value_adopts_it_and_reports_once() {
        use crate::widgets::text_input::TextInputState;
        let probe = log_refany();
        let (styled, state) = laid_out(ColorInput::create(SAMPLE_COLORS[6]).with_on_value_change(
            probe.clone(),
            record_value as ColorInputOnValueChangeCallbackType,
        ));
        let text = TextInputState {
            text: "#00ff00"
                .chars()
                .map(|c| c as u32)
                .collect::<Vec<_>>()
                .into(),
            ..Default::default()
        };
        let (update, _) = with_info(styled.clone(), node(0), |info| {
            on_hex_committed(state.clone(), *info, text.clone())
        });
        assert_eq!(update, Update::RefreshDom);
        assert_eq!(
            state_color(&state),
            ColorU {
                r: 0,
                g: 255,
                b: 0,
                a: 255
            }
        );
        // Committing the SAME value again is not a change.
        let (update, _) = with_info(styled.clone(), node(0), |info| {
            on_hex_committed(state.clone(), *info, text.clone())
        });
        assert_eq!(update, Update::DoNothing);
        // Junk is ignored.
        let junk = TextInputState {
            text: "nope".chars().map(|c| c as u32).collect::<Vec<_>>().into(),
            ..Default::default()
        };
        let (update, _) = with_info(styled, node(0), |info| {
            on_hex_committed(state.clone(), *info, junk)
        });
        assert_eq!(update, Update::DoNothing);
        assert_eq!(
            read_log(&probe).seen,
            vec![ColorU {
                r: 0,
                g: 255,
                b: 0,
                a: 255
            }]
        );
    }

    #[test]
    fn a_channel_field_changes_only_its_channel() {
        use crate::widgets::number_input::NumberInputState;
        let (styled, state) = laid_out(ColorInput::create(ColorU {
            r: 10,
            g: 20,
            b: 30,
            a: 255,
        }));
        let n = |v: f32| NumberInputState {
            number: v,
            ..Default::default()
        };
        let _ = with_info(styled.clone(), node(0), |info| {
            on_red_changed(state.clone(), *info, n(200.0))
        });
        assert_eq!(
            state_color(&state),
            ColorU {
                r: 200,
                g: 20,
                b: 30,
                a: 255
            }
        );
        let _ = with_info(styled.clone(), node(0), |info| {
            on_green_changed(state.clone(), *info, n(999.0))
        });
        assert_eq!(
            state_color(&state),
            ColorU {
                r: 200,
                g: 255,
                b: 30,
                a: 255
            },
            "clamped"
        );
        let _ = with_info(styled, node(0), |info| {
            on_blue_changed(state.clone(), *info, n(-5.0))
        });
        assert_eq!(
            state_color(&state),
            ColorU {
                r: 200,
                g: 255,
                b: 0,
                a: 255
            },
            "clamped"
        );
    }

    #[test]
    fn the_merge_keeps_the_old_allocation_and_adopts_the_apps_color() {
        // The old data (open, mid-drag, a hue the user is on) survives a rebuild; the
        // colour and callback come from the new build, because the app owns the value.
        let old_dom = ColorInput::create(ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        })
        .dom_with_panel();
        let old = old_dom.root.get_dataset().cloned().unwrap();
        {
            let mut o = old.clone();
            let mut d = o.downcast_mut::<ColorPickerData>().unwrap();
            d.open = true;
            d.drag = Drag::Hue;
            d.set_hsv(Hsv {
                h: 200.0,
                s: 0.0,
                v: 0.0,
            }); // black, but "on" hue 200
        }
        // The app rebuilds with the SAME colour (black): hue must be kept.
        let probe = log_refany();
        let new_dom = ColorInput::create(ColorU {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        })
        .with_on_value_change(probe, record_value as ColorInputOnValueChangeCallbackType)
        .dom_with_panel();
        let new = new_dom.root.get_dataset().cloned().unwrap();
        let mut merged = merge_picker_data(new, old.clone());
        let d = merged.downcast_ref::<ColorPickerData>().unwrap();
        assert!(d.open && d.drag == Drag::Hue, "runtime state survived");
        assert_eq!(
            d.hsv.h, 200.0,
            "the hue the user is on survived a pass through black"
        );
        assert!(
            d.state.on_value_change.as_ref().is_some(),
            "the new callback was adopted"
        );
        drop(d);
        // The app rebuilds with a DIFFERENT colour: adopted, hue recomputed.
        let new_dom = ColorInput::create(ColorU {
            r: 0,
            g: 255,
            b: 0,
            a: 255,
        })
        .dom_with_panel();
        let new = new_dom.root.get_dataset().cloned().unwrap();
        let mut merged = merge_picker_data(new, old);
        let d = merged.downcast_ref::<ColorPickerData>().unwrap();
        assert_eq!(
            d.state.inner.color,
            ColorU {
                r: 0,
                g: 255,
                b: 0,
                a: 255
            }
        );
        assert_eq!(d.hsv.h, 120.0);
        // A foreign old payload is not merged into.
        let new_dom = ColorInput::create(DEFAULT_COLOR).dom_with_panel();
        let new = new_dom.root.get_dataset().cloned().unwrap();
        let mut out = merge_picker_data(new, RefAny::new(7u8));
        assert!(out.downcast_ref::<ColorPickerData>().is_some());
    }

    #[test]
    fn dismissal_closes_the_picker_state() {
        let (styled, state) = laid_out(ColorInput::create(SAMPLE_COLORS[2]));
        let _ = click(styled.clone(), &state, node(0));
        {
            let mut s = state.clone();
            assert!(s.downcast_ref::<ColorPickerData>().unwrap().open);
        }
        let _ = with_info(styled.clone(), node(1), |info| {
            on_picker_dismissed(state.clone(), *info)
        });
        {
            let mut s = state.clone();
            assert!(
                !s.downcast_ref::<ColorPickerData>().unwrap().open,
                "dismiss closed it"
            );
        }
        // The next click OPENS again (not a stale "close").
        let (_, changes) = click(styled, &state, node(0));
        assert!(matches!(
            &changes[0],
            CallbackChange::SetTransientWindowOpen { open: true, .. }
        ));
    }
    // ==================================================================
    // KEYBOARD COLOUR CONTROL, through the real key handlers
    // ==================================================================
    //
    // The picker must be usable with no mouse at all. These drive the
    // widget's own `Focus(VirtualKeyDown)` handlers with a real keyboard
    // state; the test they replace re-implemented `(s + step).clamp(..)`
    // and never called the handler.

    /// The colour the key tests start from: h ~11deg, s 0.8, v 1.0.
    const KEY_START: ColorU = ColorU {
        r: 255,
        g: 87,
        b: 51,
        a: 255,
    };

    /// Like `with_info`, with `ks` as the window's live keyboard state - what
    /// a key handler reads through `get_current_keyboard_state`.
    fn with_info_keys<R>(
        styled_dom: StyledDom,
        hit: DomNodeId,
        ks: azul_core::window::KeyboardState,
        f: impl FnOnce(&mut CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        let mut layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        layout_window
            .layout_results
            .insert(DomId::ROOT_ID, layout_result(styled_dom));

        let renderer_resources = RendererResources::default();
        let previous_window_state: Option<FullWindowState> = None;
        let current_window_state = FullWindowState {
            keyboard_state: ks,
            ..Default::default()
        };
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
            system_style: Arc::new(system::SystemStyle::default()),
            monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
            #[cfg(feature = "icu")]
            icu_localizer: IcuLocalizerHandle::default(),
            ctx: core::cell::RefCell::new(OptionRefAny::None),
        };

        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));

        let mut info = CallbackInfo::new(
            &ref_data,
            &changes,
            hit,
            OptionLogicalPosition::None,
            OptionLogicalPosition::None,
        );

        let r = f(&mut info);
        let pushed = info.take_changes();
        (r, pushed)
    }

    /// A keyboard with `key` just pressed while `held` are down.
    fn keys(
        key: azul_core::window::VirtualKeyCode,
        held: &[azul_core::window::VirtualKeyCode],
    ) -> azul_core::window::KeyboardState {
        let mut ks = azul_core::window::KeyboardState::default();
        let mut pressed: Vec<azul_core::window::VirtualKeyCode> = held.to_vec();
        pressed.push(key);
        ks.pressed_virtual_keycodes = pressed.into();
        ks.current_virtual_keycode = Some(key).into();
        ks.sync_modifiers();
        ks
    }

    /// The rendered widget, the state its controls share, and the node of
    /// the picker control carrying `class` (plane / hue / alpha).
    fn picker_control(color: ColorU, class: &str) -> (StyledDom, RefAny, DomNodeId) {
        let dom = ColorInput::create(color).dom_with_panel();
        let state = dom.root.callbacks.as_ref()[0].refany.clone();
        let styled = StyledDom::create_from_dom(dom);
        let idx = styled
            .node_data
            .as_ref()
            .iter()
            .position(|n| {
                n.get_ids_and_classes()
                    .as_ref()
                    .iter()
                    .any(|c| matches!(c, IdOrClass::Class(s) if s.as_str() == class))
            })
            .expect("the picker control is in the widget's dom");
        (styled, state, node(idx))
    }

    /// One key press on `control`, through the handler the widget registered
    /// for `axis`. Returns what the handler pushed.
    fn press_key(
        styled: StyledDom,
        state: &RefAny,
        control: DomNodeId,
        axis: NudgeAxis,
        ks: azul_core::window::KeyboardState,
    ) -> Vec<CallbackChange> {
        let (_, changes) = with_info_keys(styled, control, ks, |info| match axis {
            NudgeAxis::Plane => on_plane_key(state.clone(), *info),
            NudgeAxis::Hue => on_hue_key(state.clone(), *info),
            NudgeAxis::Alpha => on_alpha_key(state.clone(), *info),
        });
        changes
    }

    fn hsv_of(state: &RefAny) -> Hsv {
        let mut state = state.clone();
        let picker = state
            .downcast_ref::<ColorPickerData>()
            .expect("the widget state changed type");
        picker.hsv
    }

    /// Whether the handler claimed the key (no default action after it).
    fn claimed(changes: &[CallbackChange]) -> bool {
        changes
            .iter()
            .any(|c| matches!(c, CallbackChange::PreventDefault))
    }

    /// THE MODIFIER RULE, both conventions pinned on any host (user ruling,
    /// 2026-09-26): a plain arrow is 1%; the large step (10%) is the
    /// platform's PRIMARY modifier - Cmd on a Mac, Ctrl everywhere else -
    /// or Shift (the design-tool convention, reserved by no OS). Alt and the
    /// OTHER command modifier are not the picker's and fall through, so OS
    /// and app shortcuts survive (a stock Mac gives Ctrl+arrow to Mission
    /// Control; Windows gives Win+arrow to window snapping).
    #[test]
    fn the_large_step_is_the_platforms_primary_modifier_or_shift() {
        use azul_core::window::VirtualKeyCode as K;
        for mac in [true, false] {
            assert_eq!(
                picker_step(&keys(K::Right, &[]), mac),
                Some(FINE_STEP),
                "a plain arrow is 1% (mac={mac})"
            );
            assert_eq!(
                picker_step(&keys(K::Right, &[K::LShift]), mac),
                Some(COARSE_STEP),
                "Shift is the large step on every platform (mac={mac})"
            );
            assert_eq!(
                picker_step(&keys(K::Right, &[K::LAlt]), mac),
                None,
                "Alt+arrow falls through (mac={mac})"
            );
        }
        assert_eq!(
            picker_step(&keys(K::Right, &[K::LWin]), true),
            Some(COARSE_STEP),
            "Cmd is the Mac's large step"
        );
        assert_eq!(
            picker_step(&keys(K::Right, &[K::LControl]), true),
            None,
            "Ctrl+arrow belongs to the OS on a Mac"
        );
        assert_eq!(
            picker_step(&keys(K::Right, &[K::LControl]), false),
            Some(COARSE_STEP),
            "Ctrl is the large step everywhere else"
        );
        assert_eq!(
            picker_step(&keys(K::Right, &[K::LWin]), false),
            None,
            "the Super key's arrows belong to the OS everywhere else"
        );
    }

    /// Guard: a plain Right on the plane adds 1% saturation through the
    /// same `set_hsv` a drag uses, and claims the key (no scroll under it).
    #[test]
    fn right_on_the_plane_adds_one_percent_saturation() {
        use azul_core::window::VirtualKeyCode as K;
        let (styled, state, plane) = picker_control(KEY_START, COLOR_PICKER_PLANE_CLASS);
        let s0 = hsv_of(&state).s;
        let changes = press_key(styled, &state, plane, NudgeAxis::Plane, keys(K::Right, &[]));
        assert!(
            (hsv_of(&state).s - (s0 + FINE_STEP)).abs() < 1e-4,
            "{s0} -> {}",
            hsv_of(&state).s
        );
        assert!(claimed(&changes), "the arrow is the plane's");
    }

    #[test]
    fn shift_right_on_the_plane_is_the_large_step() {
        use azul_core::window::VirtualKeyCode as K;
        let (styled, state, plane) = picker_control(KEY_START, COLOR_PICKER_PLANE_CLASS);
        let s0 = hsv_of(&state).s;
        let changes = press_key(
            styled,
            &state,
            plane,
            NudgeAxis::Plane,
            keys(K::Right, &[K::LShift]),
        );
        assert!(
            (hsv_of(&state).s - (s0 + COARSE_STEP)).abs() < 1e-4,
            "Shift+Right adds 10% saturation: {s0} -> {}",
            hsv_of(&state).s
        );
        assert!(claimed(&changes));
    }

    /// WAI-ARIA slider "large step": PageUp / PageDown move the plane's
    /// y-axis (brightness) by 10%.
    #[test]
    fn page_up_and_down_on_the_plane_step_brightness_by_ten_percent() {
        use azul_core::window::VirtualKeyCode as K;
        let (styled, state, plane) = picker_control(KEY_START, COLOR_PICKER_PLANE_CLASS);
        let v0 = hsv_of(&state).v;
        let changes = press_key(
            styled.clone(),
            &state,
            plane,
            NudgeAxis::Plane,
            keys(K::PageDown, &[]),
        );
        assert!(
            (hsv_of(&state).v - (v0 - COARSE_STEP)).abs() < 1e-4,
            "PageDown darkens by 10%: {v0} -> {}",
            hsv_of(&state).v
        );
        assert!(claimed(&changes), "PageDown is the plane's, not a page scroll");
        let _ = press_key(styled, &state, plane, NudgeAxis::Plane, keys(K::PageUp, &[]));
        assert!(
            (hsv_of(&state).v - v0).abs() < 1e-4,
            "PageUp brightens it back"
        );
    }

    /// Home / End go to the ends of the plane's x-axis: no saturation, full.
    #[test]
    fn home_and_end_on_the_plane_go_to_the_saturation_ends() {
        use azul_core::window::VirtualKeyCode as K;
        let (styled, state, plane) = picker_control(KEY_START, COLOR_PICKER_PLANE_CLASS);
        let changes = press_key(
            styled.clone(),
            &state,
            plane,
            NudgeAxis::Plane,
            keys(K::Home, &[]),
        );
        assert!(
            hsv_of(&state).s.abs() < 1e-4,
            "Home is zero saturation, got {}",
            hsv_of(&state).s
        );
        assert!(claimed(&changes));
        let _ = press_key(styled, &state, plane, NudgeAxis::Plane, keys(K::End, &[]));
        assert!(
            (hsv_of(&state).s - 1.0).abs() < 1e-4,
            "End is full saturation"
        );
    }

    /// The hue and alpha bars: Home / End are their minimum / maximum.
    #[test]
    fn home_and_end_on_the_hue_and_alpha_bars_go_to_their_ends() {
        use azul_core::window::VirtualKeyCode as K;
        let (styled, state, hue) = picker_control(KEY_START, COLOR_PICKER_HUE_CLASS);
        let _ = press_key(styled.clone(), &state, hue, NudgeAxis::Hue, keys(K::Home, &[]));
        assert!(hsv_of(&state).h.abs() < 1e-3, "Home is hue 0");
        let _ = press_key(styled, &state, hue, NudgeAxis::Hue, keys(K::End, &[]));
        assert!(hsv_of(&state).h > 359.0, "End is the top of the hue bar");

        let (styled, state, alpha) = picker_control(KEY_START, COLOR_PICKER_ALPHA_CLASS);
        let _ = press_key(
            styled.clone(),
            &state,
            alpha,
            NudgeAxis::Alpha,
            keys(K::Home, &[]),
        );
        assert_eq!(state_color(&state).a, 0, "Home is fully transparent");
        let _ = press_key(styled, &state, alpha, NudgeAxis::Alpha, keys(K::End, &[]));
        assert_eq!(state_color(&state).a, 255, "End is fully opaque");
    }

    /// Alt+arrow is not the picker's: nothing moves and the key is not
    /// claimed, so an app or OS shortcut on it still runs.
    #[test]
    fn alt_arrow_is_not_consumed_by_the_picker() {
        use azul_core::window::VirtualKeyCode as K;
        let (styled, state, plane) = picker_control(KEY_START, COLOR_PICKER_PLANE_CLASS);
        let before = hsv_of(&state);
        let changes = press_key(
            styled,
            &state,
            plane,
            NudgeAxis::Plane,
            keys(K::Right, &[K::LAlt]),
        );
        assert_eq!(hsv_of(&state), before, "Alt+Right changed the colour");
        assert!(!claimed(&changes), "Alt+Right must fall through");
    }

    /// The hue is an angle: stepping past either end wraps.
    #[test]
    fn the_hue_bar_wraps_around() {
        use azul_core::window::VirtualKeyCode as K;
        let (styled, state, hue) = picker_control(KEY_START, COLOR_PICKER_HUE_CLASS);
        let h0 = hsv_of(&state).h;
        let _ = press_key(styled, &state, hue, NudgeAxis::Hue, keys(K::Left, &[K::LShift]));
        let expected = (h0 - COARSE_STEP * 360.0).rem_euclid(360.0);
        assert!(
            (hsv_of(&state).h - expected).abs() < 1e-3,
            "Shift+Left from {h0} wraps below 0 to {expected}, got {}",
            hsv_of(&state).h
        );
    }
}

/// The theme option: which look a colour input renders in, and what each
/// look is.
#[cfg(test)]
mod theme_tests {
    use azul_core::dom::IdOrClass::Class;
    use azul_css::{
        css::CssDeclaration,
        dynamic_selector::{DynamicSelector, PseudoStateType, ThemeCondition},
    };

    use super::*;
    use crate::widgets::{
        theme_probe,
        themes::{flora, OptionUiTheme, UiTheme},
    };

    const RED: ColorU = ColorU {
        r: 200,
        g: 30,
        b: 30,
        a: 255,
    };

    fn input(theme: UiTheme) -> Dom {
        ColorInput::create(RED).with_theme(theme).dom_with_panel()
    }

    /// The picker panel inside the swatch's popup (the popup is the swatch's
    /// last child; the panel is its only one).
    fn panel(swatch: &Dom) -> &Dom {
        let popup = swatch.children.as_ref().last().expect("the popup");
        &popup.children.as_ref()[0]
    }

    /// The panel's parts, in the order `publish` relies on.
    fn part(swatch: &Dom, i: usize) -> &Dom {
        &panel(swatch).children.as_ref()[i]
    }

    fn preview(swatch: &Dom) -> &Dom {
        &part(swatch, 4).children.as_ref()[0]
    }

    fn grip_handle(swatch: &Dom) -> &Dom {
        &part(swatch, 0).children.as_ref()[0]
    }

    fn declarations(node: &Dom) -> Vec<CssPropertyWithConditions> {
        crate::widgets::themes::theme_blocks::checks::live_inline(node).iter()
            .map(|(p, c)| CssPropertyWithConditions {
                property: p.clone(),
                apply_if: c.clone(),
            })
            .collect()
    }

    fn in_state<T>(
        node: &Dom,
        state: PseudoStateType,
        pick: impl Fn(&CssProperty) -> Option<T>,
    ) -> (Option<T>, Option<T>) {
        let mut light = None;
        let mut dark = None;
        for d in declarations(node) {
            // Keyboard focus raises `:focus` and `:focus-visible` together: a
            // probe of the focused state sees the rings declared for either.
            let conds = d.pseudo_state_conditions();
            let focus_ring = state == PseudoStateType::Focus
                && conds == [PseudoStateType::FocusVisible];
            if conds != [state] && !focus_ring {
                continue;
            }
            let Some(v) = pick(&d.property) else {
                continue;
            };
            if d.is_dark_twin() {
                dark = Some(v);
            } else {
                light = Some(v);
            }
        }
        (light, dark)
    }

    /// The `(light, dark)` value `pick` finds among the RESTING declarations
    /// (no pseudo-state). `theme_probe::dark` would also return the
    /// `:hover` / `:focus` dark twins, declared after the resting pair.
    fn at_rest<T>(node: &Dom, pick: impl Fn(&CssProperty) -> Option<T>) -> (Option<T>, Option<T>) {
        let mut light = None;
        let mut dark = None;
        for d in declarations(node) {
            if !d.pseudo_state_conditions().is_empty() {
                continue;
            }
            let Some(v) = pick(&d.property) else {
                continue;
            };
            if d.is_dark_twin() {
                dark = Some(v);
            } else {
                light = Some(v);
            }
        }
        (light, dark)
    }

    fn shadow(p: &CssProperty) -> Option<ColorU> {
        match p {
            CssProperty::BoxShadowTop(v)
            | CssProperty::BoxShadowRight(v)
            | CssProperty::BoxShadowBottom(v)
            | CssProperty::BoxShadowLeft(v) => v.get_property().map(|s| s.as_ref().color),
            _ => None,
        }
    }

    fn top_edge(p: &CssProperty) -> Option<ColorU> {
        match p {
            CssProperty::BorderTopColor(v) => v.get_property().map(|c| c.inner),
            _ => None,
        }
    }

    fn bg(p: &CssProperty) -> Option<Vec<StyleBackgroundContent>> {
        match p {
            CssProperty::BackgroundContent(v) => v.get_property().map(|v| v.as_ref().to_vec()),
            _ => None,
        }
    }

    /// The `background-color` a declaration sets (a stylesheet's `background:`).
    fn bg_colour(p: &CssProperty) -> Option<StyleBackgroundContent> {
        match p {
            CssProperty::BackgroundColor(v) => v.get_property().cloned(),
            _ => None,
        }
    }

    fn last<T>(props: &[CssProperty], f: impl Fn(&CssProperty) -> Option<T>) -> Option<T> {
        props.iter().rev().find_map(f)
    }

    /// The declarations of a node's component stylesheet (`with_css`), those
    /// under `@media (prefers-color-scheme: dark)` or those outside it.
    fn component(node: &Dom, dark: bool) -> Vec<CssProperty> {
        node.css
            .as_ref()
            .iter()
            .flat_map(|css| css.rules.as_ref().iter())
            .filter(|r| {
                r.conditions
                    .as_ref()
                    .iter()
                    .any(|c| matches!(c, DynamicSelector::Mode(azul_css::dynamic_selector::ModeCondition::Dark)))
                    == dark
            })
            .flat_map(|r| r.declarations.as_ref().iter())
            .filter_map(|d| match d {
                CssDeclaration::Static(p) => Some(p.clone()),
                CssDeclaration::Dynamic(_) | CssDeclaration::CustomProperty(_) => None,
            })
            .collect()
    }

    fn has_class(dom: &Dom, name: &str) -> bool {
        dom.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .any(|c| matches!(c, Class(s) if s.as_str() == name))
    }

    #[test]
    fn a_color_input_without_a_theme_renders_flat() {
        let plain = ColorInput::create(RED);
        assert_eq!(plain.theme, OptionUiTheme::None, "no opinion by default");
        assert_eq!(
            declarations(&plain.clone().dom_with_panel()),
            declarations(&plain.with_theme(UiTheme::Flat).dom_with_panel())
        );
    }

    #[test]
    fn set_theme_and_with_theme_record_the_same_theme() {
        let mut set = ColorInput::create(RED);
        set.set_theme(UiTheme::Flora);
        assert_eq!(set.theme, OptionUiTheme::Some(UiTheme::Flora));
        assert_eq!(ColorInput::create(RED).with_theme(UiTheme::Flora), set);
    }

    #[test]
    fn a_flat_swatch_and_the_pickers_bars_ring_on_focus_by_day_and_night() {
        let dom = input(UiTheme::Flat);
        let (l, d) = in_state(&dom, PseudoStateType::Focus, shadow);
        assert!(l.is_some() && d.is_some(), "the swatch is a keyboard stop: {l:?} {d:?}");
        for (name, i) in [("plane", 1), ("hue", 2), ("alpha", 3)] {
            let (l, d) = in_state(part(&dom, i), PseudoStateType::Focus, shadow);
            assert!(l.is_some() && d.is_some(), "{name}: a keyboard stop with no ring");
        }
    }

    #[test]
    fn a_flat_pickers_preview_frame_and_grip_follow_the_night() {
        let dom = input(UiTheme::Flat);
        assert!(
            last(&component(preview(&dom), true), top_edge).is_some(),
            "the preview's #c8c8c8 frame has a night colour"
        );
        assert!(
            last(&component(grip_handle(&dom), true), bg).is_some(),
            "the grip's #c8c8c8 handle has a night colour"
        );
    }

    #[test]
    fn a_flora_swatch_is_framed_in_a_hairline_and_rings_in_the_accent() {
        let dom = input(UiTheme::Flora);
        let rest = theme_probe::unconditional(&dom);
        assert_eq!(
            last(&rest, bg),
            Some(vec![StyleBackgroundContent::Color(RED)]),
            "the swatch is its colour"
        );
        assert_eq!(
            at_rest(&dom, top_edge),
            (Some(flora::LIGHT_BD2), Some(flora::DARK_BD2)),
            "a --fl-bd2 hairline (#4A4A4A at night)"
        );
        assert_eq!(
            in_state(&dom, PseudoStateType::Hover, top_edge),
            (Some(flora::LIGHT_BD3), Some(flora::DARK_BD3)),
            "--fl-bd3 under the pointer"
        );
        assert_eq!(
            in_state(&dom, PseudoStateType::Focus, top_edge),
            (Some(flora::LIGHT_ACC), Some(flora::DARK_GLOW)),
            "flora's focus colour on the frame"
        );
        for (name, i) in [("plane", 1), ("hue", 2), ("alpha", 3)] {
            assert_eq!(
                in_state(part(&dom, i), PseudoStateType::Focus, shadow),
                (Some(flora::LIGHT_ACC), Some(flora::DARK_GLOW)),
                "{name}"
            );
        }
    }

    #[test]
    fn a_flora_picker_is_a_leaf_by_day_and_at_night() {
        let dom = input(UiTheme::Flora);
        let p = panel(&dom);
        assert_eq!(
            last(&component(p, false), bg_colour),
            Some(StyleBackgroundContent::Color(flora::LIGHT_SUR))
        );
        assert_eq!(last(&component(p, false), top_edge), Some(flora::LIGHT_BD));
        assert_eq!(
            last(&component(p, true), bg_colour),
            Some(StyleBackgroundContent::Color(flora::DARK_SUR))
        );
        assert_eq!(last(&component(p, true), top_edge), Some(flora::DARK_BD));
    }

    #[test]
    fn a_flora_color_input_keeps_the_swatch_and_the_pickers_structure() {
        let flora = input(UiTheme::Flora);
        let flat = input(UiTheme::Flat);
        assert!(flora.root.get_tab_index().is_some());
        assert_eq!(
            flora.root.get_accessibility_info().map(|a| a.role),
            flat.root.get_accessibility_info().map(|a| a.role)
        );
        assert_eq!(flora.root.get_callbacks().as_ref().len(), 1, "opens the picker");
        let classes = |d: &Dom| -> Vec<String> {
            d.children
                .as_ref()
                .iter()
                .map(|c| {
                    c.root
                        .get_ids_and_classes()
                        .as_ref()
                        .iter()
                        .filter_map(|k| match k {
                            Class(s) => Some(s.as_str().to_string()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect()
        };
        assert_eq!(classes(panel(&flora)), classes(panel(&flat)), "the parts publish finds");
        assert!(has_class(&flora, "__azul-theme-flora"));
        assert!(has_class(&flora, COLOR_INPUT_CLASS));
    }
}

/// Following the app theme (`theme: None`): the DOM carries every widget
/// theme's `@theme(<name>)` block and renders the app theme's; a pinned
/// widget (`with_theme`) ignores the app theme (T2 migration, T1 report
/// section 4).
#[cfg(test)]
mod app_theme_tests {
    use super::*;
    use crate::widgets::themes::{theme_blocks::checks, UiTheme};

    #[test]
    fn a_color_input_without_a_theme_follows_the_app_theme() {
        let color = azul_css::props::basic::ColorU {
            r: 200,
            g: 60,
            b: 20,
            a: 255,
        };
        checks::assert_follows_the_app_theme(
            "color_input",
            || ColorInput::create(color).dom_with_panel(),
            |t: UiTheme| ColorInput::create(color).with_theme(t).dom_with_panel(),
        );
    }

    /// The classes of the widgets the picker nests (the hex field and the
    /// channel fields are text inputs, the channel names labels). Each
    /// follows the app theme on its own and answers for its own structure in
    /// its own tests.
    const NESTED_WIDGETS: [&str; 2] = [
        crate::widgets::text_input::TEXT_INPUT_CONTAINER_CLASS,
        "__azul-native-label",
    ];

    /// `dom` with every nested widget's subtree replaced by an empty div:
    /// what the colour input itself builds.
    fn own_nodes(mut dom: Dom) -> Dom {
        use crate::widgets::themes::theme_checks::has_class;
        let children = core::mem::take(&mut dom.children).into_library_owned_vec();
        dom.children = children
            .into_iter()
            .map(|child| {
                if NESTED_WIDGETS.iter().any(|c| has_class(&child, c)) {
                    Dom::create_div()
                } else {
                    own_nodes(child)
                }
            })
            .collect::<Vec<Dom>>()
            .into();
        dom
    }

    /// R5: the swatch's box and pointer, the picker panel's column, the
    /// preview's positioned clip, the eyedropper's centred box and pointer,
    /// the grip's and the rows' layout are the colour input's BASE, declared
    /// once outside every `@theme` block. An opaque colour and a translucent
    /// one (the swatch then clips a checkerboard).
    #[test]
    fn a_color_input_declares_its_structure_once_for_every_theme() {
        use crate::widgets::themes::theme_checks::assert_structure_is_shared;
        let opaque = azul_css::props::basic::ColorU {
            r: 200,
            g: 60,
            b: 20,
            a: 255,
        };
        let translucent = azul_css::props::basic::ColorU { a: 128, ..opaque };
        for t in checks::BOTH {
            for color in [opaque, translucent] {
                let dom = checks::under(t, || ColorInput::create(color).dom_with_panel());
                assert_structure_is_shared(
                    &format!("color_input alpha {} built for {}", color.a, t.name()),
                    &own_nodes(dom),
                    &[],
                );
            }
        }
    }
}

/// A3-solver-34a: a checkerboard is one node whose background draws the
/// cells, not a div per cell. Counted: the nodes of a checkerboard and of a
/// closed picker.
#[cfg(all(test, feature = "std"))]
mod audit_a3_solver_tests {
    use azul_core::dom::IdOrClass;

    use super::*;

    /// The picker's alpha bar, its preview, a translucent swatch of 14 px:
    /// `(w, h, cell)` as `picker_panel` and `build` ask for them.
    const BOARDS: [(f32, f32, f32); 3] = [(216.0, 12.0, 6.0), (26.0, 26.0, 6.5), (14.0, 14.0, 7.0)];

    fn nodes(dom: &Dom) -> usize {
        1 + dom.children.as_ref().iter().map(nodes).sum::<usize>()
    }

    /// How many nodes of `dom` carry the class `name`.
    fn with_class(dom: &Dom, name: &str) -> usize {
        let own = dom
            .root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .any(|c| matches!(c, IdOrClass::Class(s) if s.as_str() == name));
        usize::from(own)
            + dom
                .children
                .as_ref()
                .iter()
                .map(|child| with_class(child, name))
                .sum::<usize>()
    }

    /// What `node` declares for `ty` whatever the mode (its first
    /// declaration of it under no condition).
    fn declared(node: &Dom, ty: CssPropertyType) -> Option<&CssProperty> {
        node.root
            .get_style()
            .rules
            .as_ref()
            .iter()
            .filter(|rule| rule.conditions.as_ref().is_empty())
            .flat_map(|rule| rule.declarations.as_ref().iter())
            .find_map(|declaration| match declaration {
                azul_css::css::CssDeclaration::Static(property) if property.get_type() == ty => {
                    Some(property)
                }
                _ => None,
            })
    }

    /// The layers of the background `node` declares by day.
    fn day_layers(node: &Dom) -> Vec<StyleBackgroundContent> {
        match declared(node, CssPropertyType::BackgroundContent) {
            Some(CssProperty::BackgroundContent(layers)) => layers
                .get_property()
                .map(|layers| layers.as_ref().to_vec())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// A checkerboard was a div per cell under a div per row: 75 nodes for
    /// the alpha bar (2 x 36 cells), 21 for the preview (4 x 4), 7 for a
    /// 14 px swatch (2 x 2). It is one node.
    ///
    /// Mutation: `checkerboard_one_node` building a child per cell (or
    /// `checkerboard` answering with `checkerboard_cells`) counts the cells.
    #[test]
    fn a_checkerboard_is_one_node_where_it_was_a_div_per_cell() {
        for ((w, h, cell), cells) in BOARDS.into_iter().zip([75_usize, 21, 7]) {
            assert_eq!(
                nodes(&checkerboard_cells(w, h, cell)),
                cells,
                "harness: the cells of a {w} x {h} board"
            );
            let one = checkerboard_one_node(w, h, cell);
            assert_eq!(nodes(&one), 1, "the {w} x {h} board");
            assert_eq!(with_class(&one, CHECKERBOARD_CLASS), 1);
        }
    }

    /// The one node draws the picture the cells draw: a strip per row of
    /// cells, at the row's height, one cell tall, repeated along the row;
    /// its tile two cells wide with a hard stop in the middle, and the colour
    /// of each half the colour of the cells it stands for (cell `x` of a row
    /// is the tile's first half for an even `x`, its second for an odd one).
    ///
    /// Mutation: the same strip for every row (stripes), a tile of another
    /// size, or a strip at another height fails.
    #[test]
    fn the_one_node_checkerboard_declares_the_cells_colours_cell_for_cell() {
        for (w, h, cell) in BOARDS {
            let cells = checkerboard_cells(w, h, cell);
            let one = checkerboard_one_node(w, h, cell);
            // the cells are whole px wide: 6.5 is 6
            let side = cell.trunc();
            let rows = cells.children.as_ref();
            let strips = day_layers(&one);
            assert_eq!(strips.len(), rows.len(), "{w} x {h}: a strip per row of cells");
            assert_eq!(
                declared(&one, CssPropertyType::BackgroundSize),
                Some(&CssProperty::const_background_size(
                    vec![StyleBackgroundSize::ExactSize(PixelValueSize {
                        width: PixelValue::px(2.0 * side),
                        height: PixelValue::px(side),
                    })]
                    .into()
                )),
                "{w} x {h}: a tile is two cells wide and one tall"
            );
            assert_eq!(
                declared(&one, CssPropertyType::BackgroundRepeat),
                Some(&CssProperty::const_background_repeat(
                    vec![StyleBackgroundRepeat::RepeatX].into()
                )),
                "{w} x {h}: a strip repeats along its row only"
            );
            let Some(CssProperty::BackgroundPosition(positions)) =
                declared(&one, CssPropertyType::BackgroundPosition)
            else {
                panic!("{w} x {h}: the strips have no positions");
            };
            let positions = positions
                .get_property()
                .map(|p| p.as_ref().to_vec())
                .unwrap_or_default();
            assert_eq!(positions.len(), rows.len(), "{w} x {h}: a position per strip");
            for (y, row) in rows.iter().enumerate() {
                #[allow(clippy::cast_precision_loss)] // a handful of rows
                let top = y as f32 * side;
                assert_eq!(
                    positions[y],
                    StyleBackgroundPosition {
                        horizontal: BackgroundPositionHorizontal::Exact(PixelValue::const_px(0)),
                        vertical: BackgroundPositionVertical::Exact(PixelValue::px(top)),
                    },
                    "{w} x {h}: strip {y} stands where row {y} of the cells does"
                );
                let StyleBackgroundContent::LinearGradient(strip) = &strips[y] else {
                    panic!("{w} x {h}: strip {y} is no linear gradient");
                };
                let stops = strip.stops.as_ref();
                assert_eq!(stops.len(), 4, "{w} x {h}: strip {y}");
                assert!(
                    stops[0].color == stops[1].color
                        && stops[2].color == stops[3].color
                        && stops[1].offset == stops[2].offset,
                    "{w} x {h}: strip {y} is two flat halves with a hard stop between"
                );
                for (x, cell_div) in row.children.as_ref().iter().enumerate() {
                    let of_the_cell = day_layers(cell_div);
                    let [StyleBackgroundContent::Color(color)] = of_the_cell.as_slice() else {
                        panic!("harness: cell ({x}, {y}) declares one colour");
                    };
                    let half = if x % 2 == 0 { &stops[0] } else { &stops[3] };
                    assert!(
                        half.color == ColorOrSystem::color(*color),
                        "{w} x {h}: cell ({x}, {y}) is {color:?}, its half of the strip {:?}",
                        half.color
                    );
                }
            }
        }
    }

    /// The picker's panel (as its popup shows it, `dom_with_panel`; since
    /// A3-solver-34 a closed input builds none): its alpha bar and its
    /// preview are a checkerboard node each, where they were 96 nodes. (A
    /// process started with `AZ_COLOR_PICKER_CHECKER=cells` builds the cells:
    /// the test then has nothing to say.)
    ///
    /// Mutation: `checkerboard` building cells without being asked carries
    /// 88 cell divs and at least 142 nodes.
    #[test]
    fn a_closed_picker_carries_a_node_per_checkerboard_not_a_div_per_cell() {
        if checkerboard_build() != CheckerboardBuild::OneNode {
            return;
        }
        let opaque = ColorU {
            r: 200,
            g: 60,
            b: 20,
            a: 255,
        };
        let cell_divs = |dom: &Dom| {
            with_class(dom, CHECKERBOARD_LIGHT_CLASS) + with_class(dom, CHECKERBOARD_DARK_CLASS)
        };
        let closed = ColorInput::create(opaque).dom_with_panel();
        assert_eq!(with_class(&closed, CHECKERBOARD_CLASS), 2, "the alpha bar's and the preview's");
        assert_eq!(cell_divs(&closed), 0);
        let total = nodes(&closed);
        assert!(
            total < 75,
            "a closed picker is {total} nodes: more than its alpha bar's cells alone were"
        );
        // A translucent colour: the swatch has a checkerboard of its own.
        let translucent = ColorInput::create(ColorU { a: 128, ..opaque }).dom_with_panel();
        assert_eq!(with_class(&translucent, CHECKERBOARD_CLASS), 3);
        assert_eq!(cell_divs(&translucent), 0);
        assert_eq!(nodes(&translucent), total + 2, "the swatch's board and the colour over it");
    }

    /// A3-solver-34. Every colour input of a DOM carried its picker's panel -
    /// grip, plane, hue and alpha bars, preview, hex field, four channel
    /// fields: some fifty nodes - whether its picker was open or not, and
    /// every rebuild built, styled and reconciled all of them. The popup node
    /// asks for the panel when the engine shows the popup.
    ///
    /// Counted: a closed input is 2 nodes, the swatch and the popup node (4
    /// for a translucent colour: its board and the colour over it), none of
    /// them of the panel's class; ten inputs are 20 nodes. The engine's own
    /// extraction of the popup shows the panel, the same nodes the popup of
    /// a built-in-place panel held.
    ///
    /// Mutation: `build` giving the popup its panel as a child again
    /// (`.with_child(picker_panel(..))`) counts the panel's nodes per input.
    #[test]
    fn a_closed_colour_input_builds_no_panel() {
        let opaque = ColorU {
            r: 200,
            g: 60,
            b: 20,
            a: 255,
        };
        let closed = ColorInput::create(opaque).dom();
        assert_eq!(nodes(&closed), 2, "the swatch and its popup node");
        assert_eq!(with_class(&closed, COLOR_PICKER_CLASS), 0);
        let popup = closed.children.as_ref().last().expect("the popup node");
        assert!(matches!(popup.root.get_node_type(), NodeType::TransientWindow(_)));
        assert!(popup.children.as_ref().is_empty(), "a closed popup holds no panel");
        assert!(
            popup.root.get_transient_content().is_some(),
            "the popup asks for its panel when it is shown"
        );
        if checkerboard_build() == CheckerboardBuild::OneNode {
            let translucent = ColorInput::create(ColorU { a: 128, ..opaque }).dom();
            assert_eq!(nodes(&translucent), 4, "and the swatch's board and the colour over it");
        }
        let mut page = Dom::create_body();
        for _ in 0..10 {
            page = page.with_child(ColorInput::create(opaque).dom());
        }
        assert_eq!(nodes(&page), 1 + 10 * 2, "ten closed inputs");

        // What the engine shows: body 0 > swatch 1 > popup 2.
        let styled = azul_core::styled_dom::StyledDom::create_from_dom(
            Dom::create_body().with_child(ColorInput::create(opaque).dom()),
        );
        let shown = azul_core::transient::extract_subtree_as_dom(
            &styled,
            azul_core::dom::NodeId::new(2),
        )
        .expect("the popup's content");
        assert_eq!(shown.children.as_ref().len(), 1, "the popup's root holds the panel");
        assert_eq!(with_class(&shown, COLOR_PICKER_CLASS), 1);
        for part in [
            COLOR_PICKER_GRIP_CLASS,
            COLOR_PICKER_PLANE_CLASS,
            COLOR_PICKER_HUE_CLASS,
            COLOR_PICKER_ALPHA_CLASS,
            COLOR_PICKER_EYEDROPPER_CLASS,
        ] {
            assert_eq!(with_class(&shown, part), 1, "the panel's {part}");
        }
        // The same panel the tests of the panel read (`with_panel`).
        let in_place = ColorInput::create(opaque).dom_with_panel();
        let popup = in_place.children.as_ref().last().expect("the popup node");
        assert_eq!(nodes(&shown), nodes(popup));
        assert!(nodes(popup) > 20, "harness: the panel is the bulk of an open input");
    }

    /// A3-solver-34, the state. The panel is built from the data the popup
    /// node carries, and that is the swatch's dataset - one allocation - so
    /// what the dataset merge keeps across a rebuild (the hue at black, a
    /// drag, the open flag) is what the panel's controls carry: the reconcile
    /// repoints the node's content data with its other `RefAny`s
    /// (`azul_core::layout_inputs::NodeField::TransientContent`).
    ///
    /// Mutation: `build` handing the popup a dataset of its own
    /// (`RefAny::new(..)` for `data.clone()`) fails the first assertion; a
    /// `picker_content` that builds from another `RefAny` than the one it is
    /// given fails the second.
    #[test]
    fn the_panel_is_built_from_the_state_the_swatch_keeps() {
        let dom = ColorInput::create(ColorU {
            r: 10,
            g: 200,
            b: 30,
            a: 255,
        })
        .dom();
        let dataset = dom.root.get_dataset().expect("the swatch's dataset").clone();
        let popup = dom.children.as_ref().last().expect("the popup node");
        let content = popup
            .root
            .get_transient_content()
            .expect("the popup's content callback");
        assert_eq!(
            content.refany.sharing_info.ptr, dataset.sharing_info.ptr,
            "the popup's content is built from the swatch's dataset"
        );
        let panel = content.callback.invoke(content.refany.clone());
        assert_eq!(with_class(&panel, COLOR_PICKER_CLASS), 1);
        // panel > [grip, plane, ..]: the plane's handlers carry the state.
        let plane = &panel.children.as_ref()[1];
        assert_eq!(with_class(plane, COLOR_PICKER_PLANE_CLASS), 1);
        assert_eq!(
            plane.root.callbacks.as_ref()[0].refany.sharing_info.ptr,
            dataset.sharing_info.ptr,
            "the panel's controls write into the state the swatch keeps"
        );
    }
}

#[cfg(test)]
#[path = "color_input_pointer_test.rs"]
mod color_input_pointer_test;
