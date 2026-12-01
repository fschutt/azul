//! Split-pane / splitter widget — a two-pane container (horizontal or vertical)
//! holding two arbitrary child `Dom`s with a draggable divider between them that
//! resizes the panes.
//!
//! This is [`crate::widgets::frame::Frame`]'s "two bordered boxes" composed with
//! the pointer-drag state machine of [`crate::widgets::map`] /
//! [`crate::widgets::slider::Slider`]: the drag callbacks live on the **container**
//! (so the cursor stays inside the callback node for the whole drag, exactly like
//! the map's pan), `MouseDown` near the divider begins the drag, `MouseOver` while
//! dragging recomputes the split ratio from the cursor delta and live-resizes the
//! two panes via `set_css_property` (`flex-grow`), and `MouseUp` ends it. The
//! grabbing press captures the pointer for the container, so the drag goes on
//! outside it; a `MouseLeave` ends it only when the button is already up (a
//! lost release). A rebuild of the app's DOM mid-drag keeps the drag
//! (`merge_split_pane_state`).
//!
//! ## Keyboard + accessibility (the APG window splitter)
//! The DIVIDER is the focusable separator: a tab stop with the splitter role,
//! a name and the first pane's share as its value. The arrow keys along the
//! split's axis move it by 1% (10% with Ctrl / Cmd), Home / End to the ends
//! of the clamp - the same commit path as a drag (`flex-grow` + `on_resize`).
//!
//! ## Layout model
//! The container is a flex row (horizontal split: panes left/right) or column
//! (vertical split: panes top/bottom). Its three children are
//! `[first-pane, divider, second-pane]`. Both panes use `flex-basis: 0` and a
//! `flex-grow` of `ratio` / `1 - ratio`, so they split the container's main-axis
//! space proportionally while the divider keeps its fixed thickness. Dragging
//! rewrites the two `flex-grow` values.
//!
//! ## Drag tracking (mirrors `map::MapTileCache`)
//! The transient drag fields (`is_dragging`, `drag_start_px`, `ratio_at_drag_start`)
//! live in [`SplitPaneStateWrapper`] (not the user-visible [`SplitPaneState`]),
//! the same way the map keeps `drag_anchor` in its cache. On press we record the
//! cursor's main-axis position and the ratio at that moment; each move applies
//! `ratio_at_drag_start + delta / main_size`, so grabbing the divider anywhere
//! keeps it under the cursor (the map's anchor-delta feel).
//!
//! TODO2 / PARTIAL — continuous drag is NOT verifiable in this headless build.
//! Like `map.rs`'s pan, the live resize depends on the runtime delivering
//! `MouseOver` (with a node-relative cursor) repeatedly while the button is held,
//! and on `set_css_property(flex-grow)` triggering a relayout per move — both are
//! GUI-runtime behaviours with no headless test here. The DOM, the divider, the
//! proportional `flex-grow` sizing, and the press/move/release wiring all compile
//! and mirror the proven map/slider pattern exactly; the moment-to-moment motion
//! is the only unverified part. No motion is faked.
//!
//! Key types: [`SplitPane`], [`SplitPaneState`], [`SplitDirection`],
//! [`SplitPaneOnResize`].

use std::vec::Vec;

use azul_core::{
    callbacks::{CoreCallbackData, Update},
    dom::{Dom, IdOrClass, IdOrClass::Class, IdOrClassVec, TabIndex},
    geom::{CursorNodePosition, LogicalSize},
    refany::RefAny,
};
use azul_css::{
    dynamic_selector::{
        CssPropertyWithConditions, CssPropertyWithConditionsVec, OptionCssPropertyWithConditionsVec,
    },
    props::{
        basic::{color::ColorU, FloatValue, PixelValue},
        layout::{
            LayoutBoxSizing, LayoutDisplay, LayoutFlexBasis, LayoutFlexDirection, LayoutFlexGrow,
            LayoutFlexShrink, LayoutHeight, LayoutLeft, LayoutMinHeight, LayoutMinWidth,
            LayoutOverflow, LayoutPosition, LayoutTop, LayoutWidth,
        },
        property::{
            CssProperty, LayoutFlexBasisValue, LayoutFlexGrowValue, LayoutHeightValue,
            LayoutWidthValue,
        },
        style::{StyleBackgroundContent, StyleBackgroundContentVec, StyleCursor},
    },
    AzString,
};

use crate::{
    callbacks::CallbackInfo,
    solver3::layout_tree::LayoutNodeId,
    widgets::themes::{style_kit, OptionUiTheme, UiTheme},
};

static SPLIT_PANE_CLASS: &[IdOrClass] =
    &[Class(AzString::from_const_str("__azul-native-split-pane"))];
static SPLIT_PANE_FIRST_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-split-pane-first",
))];
static SPLIT_PANE_DIVIDER_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-split-pane-divider",
))];
static SPLIT_PANE_SECOND_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-split-pane-second",
))];
static SPLIT_PANE_SASH_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str(
    "__azul-native-split-pane-sash",
))];

/// Orientation of a `SplitPane`.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
#[repr(C)]
pub enum SplitDirection {
    /// Panes side by side (left / right); a vertical divider dragged horizontally.
    #[default]
    Horizontal,
    /// Panes stacked (top / bottom); a horizontal divider dragged vertically.
    Vertical,
}

/// Callback function type invoked when the split ratio changes (during a drag).
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `SplitPaneState` reflecting the latest user interaction.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type SplitPaneOnResizeCallbackType =
    extern "C" fn(RefAny, CallbackInfo, SplitPaneState) -> Update;
impl_widget_callback!(
    SplitPaneOnResize,
    OptionSplitPaneOnResize,
    SplitPaneOnResizeCallback,
    SplitPaneOnResizeCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        SplitPaneOnResizeCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: SPLIT_PANE_ON_RESIZE_INVOKER,
    invoker_ty:     AzSplitPaneOnResizeCallbackInvoker,
    thunk_fn:       az_split_pane_on_resize_callback_thunk,
    setter_fn:      AzApp_setSplitPaneOnResizeCallbackInvoker,
    from_handle_fn: AzSplitPaneOnResizeCallback_createFromHostHandle,
    from_handle_byref_fn: AzSplitPaneOnResizeCallback_createFromHostHandleByref,
    extra_args:     [ state: SplitPaneState ],
}

/// A two-pane resizable container with a draggable divider.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct SplitPane {
    /// Wrapped split orientation, ratio, and drag-resize callback.
    pub split_pane_state: SplitPaneStateWrapper,
    /// The first pane's content (left for horizontal, top for vertical).
    pub first: Dom,
    /// The second pane's content (right for horizontal, bottom for vertical).
    pub second: Dom,
    /// Style for the outer container.
    pub container_style: OptionCssPropertyWithConditionsVec,
    /// The widget theme, or `None` to follow the app theme (`AppConfig::with_theme`). A
    /// theme is a DOM-level choice: it picks the skin the divider is built
    /// from, so switching it rebuilds the pane.
    pub theme: OptionUiTheme,
}

/// Retained FFI state wrapper holding split ratio, orientation, and resize callback.
#[derive(Debug, Default, Clone, PartialEq)]
#[repr(C)]
pub struct SplitPaneStateWrapper {
    /// The user-visible orientation + split ratio.
    pub inner: SplitPaneState,
    /// Optional: function to call when the split ratio changes.
    pub on_resize: OptionSplitPaneOnResize,
    /// `true` while a divider drag is in flight (mirrors `map::MapTileCache::drag_anchor`).
    /// Transient - not part of the user-visible `SplitPaneState`.
    pub is_dragging: bool,
    /// Cursor main-axis position (relative to the container) at drag start.
    pub drag_start_px: f32,
    /// Split ratio captured at drag start (the anchor for the delta-based update).
    pub ratio_at_drag_start: f32,
    /// A fixed pane's size captured at drag start (the same anchor, in px).
    pub size_at_drag_start: f32,
}

/// Which pane of a `SplitPane` keeps a size of its own while the container
/// resizes (Explorer's navigation pane, a preview pane): the other one takes
/// every change.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
#[repr(C)]
pub enum SplitPaneFixed {
    /// Neither: the panes share the container by `ratio`.
    #[default]
    None,
    /// The first pane is `fixed_size` px along the split.
    First,
    /// The second pane is `fixed_size` px along the split.
    Second,
}

/// State of a `SplitPane`: the orientation and how the two panes share it.
#[derive(Debug, Copy, Clone, PartialEq)]
#[repr(C)]
pub struct SplitPaneState {
    /// Orientation of the split.
    pub direction: SplitDirection,
    /// Fraction `[0, 1]` of the container's main-axis size taken by the first
    /// pane. Clamped to `[MIN_RATIO, MAX_RATIO]` so a pane never fully collapses.
    /// Not read while a pane is `fixed`.
    pub ratio: f32,
    /// The pane that keeps its own size, if any.
    pub fixed: SplitPaneFixed,
    /// That pane's size along the split, in logical px (dragging the divider
    /// changes it).
    pub fixed_size: f32,
}

impl Default for SplitPaneState {
    fn default() -> Self {
        Self {
            direction: SplitDirection::Horizontal,
            ratio: 0.5,
            fixed: SplitPaneFixed::None,
            fixed_size: 0.0,
        }
    }
}

// ---- dimensions / limits ----
/// Divider thickness in logical px - every theme's divider has it (the drag
/// arithmetic subtracts it).
pub(crate) const DIVIDER_THICKNESS: isize = 6;
/// How far (logical px) from the divider centre a press still grabs it:
/// half the sash (`DIVIDER_THICKNESS + 2 * SASH_REACH`).
const GRAB_THRESHOLD: f32 = 9.0;
/// How far (logical px) the divider's grab area - its transparent sash -
/// reaches past each side of the visible bar, over the panes' edges.
const SASH_REACH: isize = 6;
/// Smallest / largest allowed first-pane fraction (keeps both panes visible).
const MIN_RATIO: f32 = 0.05;
const MAX_RATIO: f32 = 0.95;
/// How far one arrow key on the focused divider moves it, as a share of the
/// split - and with Ctrl (Cmd on macOS) held, the coarse step. The slider's
/// fine / coarse pair.
const KEY_STEP: f32 = 0.01;
const KEY_STEP_COARSE: f32 = 0.10;
/// The divider's accessible name (the APG window splitter's label).
const DIVIDER_NAME: &str = "Resize panes";

// ---- colours ----
/// Divider colour (#adb5bd, mid grey).
static DIVIDER_COLOR: ColorU = ColorU {
    r: 173,
    g: 181,
    b: 189,
    a: 255,
};

static DIVIDER_BG_ITEMS: &[StyleBackgroundContent] = &[StyleBackgroundContent::Color(DIVIDER_COLOR)];
const DIVIDER_BG: StyleBackgroundContentVec =
    StyleBackgroundContentVec::from_const_slice(DIVIDER_BG_ITEMS);

/// The divider in the dark theme: the desktop's separator colour, the slot
/// every other widget draws its dividers with.
static DIVIDER_DARK_BG_ITEMS: &[StyleBackgroundContent] = &[StyleBackgroundContent::SystemColor(
    azul_css::props::basic::color::SystemColorRef::Separator,
)];
const DIVIDER_DARK_BG: StyleBackgroundContentVec =
    StyleBackgroundContentVec::from_const_slice(DIVIDER_DARK_BG_ITEMS);

/// `flex-grow: v` as a runtime `CssProperty` (floating-point ratio).
fn flex_grow_prop(v: f32) -> CssProperty {
    CssProperty::FlexGrow(LayoutFlexGrowValue::Exact(LayoutFlexGrow {
        inner: FloatValue::new(v),
    }))
}

/// The cursor's main-axis (drag-axis) coordinate for the given direction.
const fn main_axis(dir: SplitDirection, pos: CursorNodePosition) -> f32 {
    match dir {
        SplitDirection::Horizontal => pos.x,
        SplitDirection::Vertical => pos.y,
    }
}

/// The container's main-axis (drag-axis) size for the given direction.
const fn main_size(dir: SplitDirection, size: LogicalSize) -> f32 {
    match dir {
        SplitDirection::Horizontal => size.width,
        SplitDirection::Vertical => size.height,
    }
}

/// [`DIVIDER_THICKNESS`] as a length.
const DIVIDER_THICKNESS_PX: f32 = DIVIDER_THICKNESS as f32;

/// The main-axis space the two panes share: the container's, less the
/// divider's fixed thickness (`flex-basis: 0` panes grow into what the
/// divider leaves). A container no thicker than the divider has no such
/// space; its whole size stands in, so the ratio stays a proportion.
const fn pane_space(msize: f32) -> f32 {
    if msize > DIVIDER_THICKNESS_PX {
        msize - DIVIDER_THICKNESS_PX
    } else {
        msize
    }
}

/// Where the divider's centre is along the main axis at `ratio`, the way
/// the layout places it: the first pane takes `ratio` of the shared space,
/// then comes half the divider. (`ratio * container` missed it by up to half
/// the divider away from the middle, and the grab zone with it.)
const fn divider_centre(ratio: f32, msize: f32) -> f32 {
    if msize > DIVIDER_THICKNESS_PX {
        ratio * pane_space(msize) + DIVIDER_THICKNESS_PX / 2.0
    } else {
        ratio * msize
    }
}

/// Builds the outer-container style: a full-size flex box laid out along the
/// split's main axis. Overridable via [`SplitPane::with_container_style`].
fn container_style(dir: SplitDirection) -> CssPropertyWithConditionsVec {
    let flex_dir = match dir {
        SplitDirection::Horizontal => LayoutFlexDirection::Row,
        SplitDirection::Vertical => LayoutFlexDirection::Column,
    };
    CssPropertyWithConditionsVec::from_vec(vec![
        CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
        CssPropertyWithConditions::simple(CssProperty::const_flex_direction(flex_dir)),
        CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(
            1,
        ))),
        CssPropertyWithConditions::simple(CssProperty::Width(LayoutWidthValue::Exact(
            LayoutWidth::Px(PixelValue::percent(100.0)),
        ))),
        CssPropertyWithConditions::simple(CssProperty::Height(LayoutHeightValue::Exact(
            LayoutHeight::Px(PixelValue::percent(100.0)),
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
        CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
    ])
}

/// Builds a pane's style: `flex-grow: grow; flex-basis: 0` so the two panes split
/// the container's main-axis space proportionally, plus `overflow: hidden` and
/// `min-width/height: 0` so a shrinking pane clips its content instead of forcing
/// the container wider.
fn pane_style(grow: f32) -> CssPropertyWithConditionsVec {
    CssPropertyWithConditionsVec::from_vec(vec![
        CssPropertyWithConditions::simple(flex_grow_prop(grow)),
        CssPropertyWithConditions::simple(CssProperty::FlexBasis(LayoutFlexBasisValue::Exact(
            LayoutFlexBasis::Exact(PixelValue::const_px(0)),
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(
            0,
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_min_height(
            LayoutMinHeight::const_px(0),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
        CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
    ])
}

/// The style of the pane that keeps `px` along the split: it neither grows
/// nor shrinks, its basis is its size.
fn fixed_pane_style(px: f32) -> CssPropertyWithConditionsVec {
    CssPropertyWithConditionsVec::from_vec(vec![
        CssPropertyWithConditions::simple(flex_grow_prop(0.0)),
        CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
            inner: FloatValue::const_new(0),
        })),
        CssPropertyWithConditions::simple(flex_basis_prop(px)),
        CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(
            0,
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_min_height(
            LayoutMinHeight::const_px(0),
        )),
        CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
        CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
    ])
}

/// `flex-basis: px` as a runtime `CssProperty`.
fn flex_basis_prop(px: f32) -> CssProperty {
    CssProperty::FlexBasis(LayoutFlexBasisValue::Exact(LayoutFlexBasis::Exact(
        PixelValue::px(px),
    )))
}

/// The smallest size, in logical px, a pane of fixed size can be dragged to,
/// and the least the other pane keeps.
const MIN_FIXED_PX: f32 = 40.0;

/// A fixed pane's size `px` clamped so both panes keep [`MIN_FIXED_PX`] in a
/// container `msize` long; `None` for a NaN.
fn clamp_fixed(px: f32, msize: f32) -> Option<f32> {
    let max = (pane_space(msize) - MIN_FIXED_PX).max(MIN_FIXED_PX);
    let v = px.clamp(MIN_FIXED_PX, max);
    (!v.is_nan()).then_some(v)
}

/// Where the divider's centre is along the main axis, for the split's own
/// sharing: a fixed pane puts it at its size from its side.
fn divider_at(state: &SplitPaneState, msize: f32) -> f32 {
    match state.fixed {
        SplitPaneFixed::None => divider_centre(state.ratio, msize),
        SplitPaneFixed::First => state.fixed_size + DIVIDER_THICKNESS_PX / 2.0,
        SplitPaneFixed::Second => msize - state.fixed_size - DIVIDER_THICKNESS_PX / 2.0,
    }
}

/// The divider's BASE: how the splitter lays out, the same in every theme
/// (R5). A bar that neither grows nor shrinks (either would let it eat the
/// panes' space and silently change the split ratio), measured border-box
/// (a theme that draws hairlines draws them INSIDE the
/// [`DIVIDER_THICKNESS`] the drag arithmetic subtracts), the resize cursor
/// of its drag axis, and the containing block of its sash (`sash_style`).
/// Every theme's divider starts with it - flat's [`divider_style`],
/// `themes::flora::split_pane_skin` - and adds its skin after it: the
/// thickness, the fill, the hairlines, the states.
///
/// Declared once here, it is declared once in a divider that follows the
/// app theme too (`themes::theme_blocks`): outside every `@theme` block, so
/// it holds under an app theme no widget knows.
pub(crate) fn divider_base(dir: SplitDirection) -> Vec<CssPropertyWithConditions> {
    let cursor = match dir {
        SplitDirection::Horizontal => StyleCursor::ColResize,
        SplitDirection::Vertical => StyleCursor::RowResize,
    };
    vec![
        CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(
            0,
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink {
            inner: FloatValue::const_new(0),
        })),
        CssPropertyWithConditions::simple(CssProperty::const_box_sizing(
            LayoutBoxSizing::BorderBox,
        )),
        CssPropertyWithConditions::simple(CssProperty::const_cursor(cursor)),
        CssPropertyWithConditions::simple(CssProperty::const_position(LayoutPosition::Relative)),
    ]
}

/// Builds the divider's style: the [`divider_base`], then the flat skin -
/// the fixed thickness and a visible fill. The cross-axis size is left to
/// the flex default (stretch), so the divider spans the container. The flat
/// theme's resting divider.
pub(crate) fn divider_style(dir: SplitDirection) -> CssPropertyWithConditionsVec {
    let mut v = divider_base(dir);
    v.extend([
        CssPropertyWithConditions::simple(divider_thickness(dir)),
        CssPropertyWithConditions::simple(CssProperty::const_background_content(DIVIDER_BG)),
        CssPropertyWithConditions::dark_mode(CssProperty::const_background_content(
            DIVIDER_DARK_BG,
        )),
    ]);
    CssPropertyWithConditionsVec::from_vec(v)
}

/// The divider's [`DIVIDER_THICKNESS`] along the drag axis: its width in a
/// horizontal split, its height in a vertical one. Every theme's skin
/// declares it (the drag arithmetic subtracts it).
pub(crate) const fn divider_thickness(dir: SplitDirection) -> CssProperty {
    match dir {
        SplitDirection::Horizontal => {
            CssProperty::const_width(LayoutWidth::const_px(DIVIDER_THICKNESS))
        }
        SplitDirection::Vertical => {
            CssProperty::const_height(LayoutHeight::const_px(DIVIDER_THICKNESS))
        }
    }
}

/// Builds the divider's SASH: its grab area, transparent, `2 * GRAB_THRESHOLD`
/// px along the drag axis and centred on the divider, spanning it across, with
/// the divider's resize cursor. Absolutely positioned in the divider, so it
/// lies over the panes' edges without taking their space: the visible line
/// stays thin while the whole grab zone shows that it can be grabbed. (The
/// grab itself is geometric - `on_split_pointer_down` - and matches the sash.)
fn sash_style(dir: SplitDirection) -> CssPropertyWithConditionsVec {
    let extent = DIVIDER_THICKNESS + 2 * SASH_REACH;
    let full = PixelValue::percent(100.0);
    let (along, start, extent_prop, across, cursor) = match dir {
        SplitDirection::Horizontal => (
            CssProperty::const_left(LayoutLeft::const_px(-SASH_REACH)),
            CssProperty::const_top(LayoutTop::const_px(0)),
            CssProperty::const_width(LayoutWidth::const_px(extent)),
            CssProperty::Height(LayoutHeightValue::Exact(LayoutHeight::Px(full))),
            StyleCursor::ColResize,
        ),
        SplitDirection::Vertical => (
            CssProperty::const_top(LayoutTop::const_px(-SASH_REACH)),
            CssProperty::const_left(LayoutLeft::const_px(0)),
            CssProperty::const_height(LayoutHeight::const_px(extent)),
            CssProperty::Width(LayoutWidthValue::Exact(LayoutWidth::Px(full))),
            StyleCursor::RowResize,
        ),
    };
    CssPropertyWithConditionsVec::from_vec(vec![
        CssPropertyWithConditions::simple(CssProperty::const_position(LayoutPosition::Absolute)),
        CssPropertyWithConditions::simple(along),
        CssPropertyWithConditions::simple(start),
        CssPropertyWithConditions::simple(extent_prop),
        CssPropertyWithConditions::simple(across),
        CssPropertyWithConditions::simple(CssProperty::const_cursor(cursor)),
    ])
}

/// What a theme supplies for a split pane: the divider's style, built for
/// the pane's direction (`themes::flat::split_pane` /
/// `themes::flora::split_pane`). The container, the panes and the sash are
/// layout only, the same in every theme.
pub(crate) struct SplitPaneSkin {
    pub theme: UiTheme,
    /// The divider - the focusable splitter, so it owes the focus ring - at
    /// [`DIVIDER_THICKNESS`] along the drag axis.
    pub divider: CssPropertyWithConditionsVec,
}

/// The skin `theme` draws a pane split in `direction` with.
#[must_use]
pub(crate) fn skin_for(theme: UiTheme, direction: SplitDirection) -> SplitPaneSkin {
    match theme {
        UiTheme::Flat => crate::widgets::themes::flat::split_pane_skin(direction),
        UiTheme::Flora => crate::widgets::themes::flora::split_pane_skin(direction),
    }
}

impl SplitPane {
    /// Creates a split pane with the two child `Dom`s, split 50/50.
    ///
    /// # Arguments
    ///
    /// * `direction` - Direction parameter (`SplitDirection`, passed as `SplitDirection`).
    /// * `first` - First parameter (`Dom`, for example `Dom::create_div()`).
    /// * `second` - Second parameter (`Dom`, for example `Dom::create_div()`).
    ///
    /// # Returns
    ///
    /// A newly constructed `SplitPane` instance ready for configuration or use.
    #[must_use]
    pub fn create(direction: SplitDirection, first: Dom, second: Dom) -> Self {
        Self {
            split_pane_state: SplitPaneStateWrapper {
                inner: SplitPaneState {
                    direction,
                    ratio: 0.5,
                    fixed: SplitPaneFixed::None,
                    fixed_size: 0.0,
                },
                ..Default::default()
            },
            first,
            second,
            // No opinion: `resolved_container_style` derives it from the
            // direction when the DOM is built.
            container_style: OptionCssPropertyWithConditionsVec::None,
            theme: OptionUiTheme::None,
        }
    }

    /// Pick the widget theme. Unset (`None`), the pane renders in the default
    /// theme (`UiTheme::default()`, flat).
    #[inline]
    pub const fn set_theme(&mut self, theme: UiTheme) {
        self.theme = OptionUiTheme::Some(theme);
    }

    /// Builder method for `set_theme`.
    #[inline]
    #[must_use]
    pub const fn with_theme(mut self, theme: UiTheme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Sets the first-pane fraction, clamped into `[MIN_RATIO, MAX_RATIO]`.
    #[inline]
    pub const fn set_ratio(&mut self, ratio: f32) {
        self.split_pane_state.inner.ratio = ratio.clamp(MIN_RATIO, MAX_RATIO);
    }

    /// Builder-style setter for the first-pane fraction.
    #[inline]
    #[must_use]
    pub const fn with_ratio(mut self, ratio: f32) -> Self {
        self.set_ratio(ratio);
        self
    }

    /// The first pane keeps `px` along the split while the container
    /// resizes; the second takes the rest.
    #[inline]
    pub const fn set_fixed_first(&mut self, px: f32) {
        self.split_pane_state.inner.fixed = SplitPaneFixed::First;
        self.split_pane_state.inner.fixed_size = px;
    }

    /// Builder method for `set_fixed_first`.
    #[inline]
    #[must_use]
    pub const fn with_fixed_first(mut self, px: f32) -> Self {
        self.set_fixed_first(px);
        self
    }

    /// The second pane keeps `px` along the split while the container
    /// resizes; the first takes the rest.
    #[inline]
    pub const fn set_fixed_second(&mut self, px: f32) {
        self.split_pane_state.inner.fixed = SplitPaneFixed::Second;
        self.split_pane_state.inner.fixed_size = px;
    }

    /// Builder method for `set_fixed_second`.
    #[inline]
    #[must_use]
    pub const fn with_fixed_second(mut self, px: f32) -> Self {
        self.set_fixed_second(px);
        self
    }

    /// Sets the orientation.
    ///
    /// Does not write `container_style`: the default is derived from the
    /// direction when the DOM is built, so this stays correct, and a caller who
    /// set their own style no longer loses it the first time the orientation
    /// changes.
    #[inline]
    pub const fn set_direction(&mut self, direction: SplitDirection) {
        self.split_pane_state.inner.direction = direction;
    }

    /// Builder-style setter for the orientation.
    #[inline]
    #[must_use]
    pub const fn with_direction(mut self, direction: SplitDirection) -> Self {
        self.set_direction(direction);
        self
    }

    /// The container CSS this pane renders with.
    ///
    /// `None` means no opinion, so the direction's default applies. The old
    /// fallback here was an EMPTY vec, which would have left the pane with no
    /// flex box at all had the field ever actually been `None` — it never was,
    /// because the constructor pre-filled it.
    #[must_use]
    pub fn resolved_container_style(&self) -> CssPropertyWithConditionsVec {
        self.container_style
            .clone()
            .into_option()
            .unwrap_or_else(|| container_style(self.split_pane_state.inner.direction))
    }

    /// Replaces the default container style.
    #[inline]
    #[must_use]
    pub fn with_container_style(mut self, css: CssPropertyWithConditionsVec) -> Self {
        self.container_style = OptionCssPropertyWithConditionsVec::Some(css);
        self
    }

    /// Swaps `self` with a default horizontal `SplitPane` and returns the previous instance.
    #[inline]
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::create(
            SplitDirection::Horizontal,
            Dom::create_div(),
            Dom::create_div(),
        );
        core::mem::swap(&mut s, self);
        s
    }

    /// Registers a callback fired while the divider handle resizes panes.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_resize` - Callback of type `SplitPaneOnResizeCallback` invoked by `SplitPane::set_on_resize` (`SplitPaneOnResizeCallback` callback wrapper).
    #[inline]
    pub fn set_on_resize<C: Into<SplitPaneOnResizeCallback>>(
        &mut self,
        data: RefAny,
        on_resize: C,
    ) {
        self.split_pane_state.on_resize = Some(SplitPaneOnResize {
            callback: on_resize.into(),
            refany: data,
        })
        .into();
    }

    /// Attaches an `on_resize` callback and returns `self`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_resize` - Callback of type `SplitPaneOnResizeCallback` invoked by `SplitPane::with_on_resize` (`SplitPaneOnResizeCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `SplitPane` with `on resize` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_on_resize<C: Into<SplitPaneOnResizeCallback>>(
        mut self,
        data: RefAny,
        on_resize: C,
    ) -> Self {
        self.set_on_resize(data, on_resize);
        self
    }

    /// Renders the pane. Rendering goes through the theme modules (as
    /// `Button::dom` does): each hands `build` its skin. Unpinned
    /// (`theme: None`), the pane follows the APP theme: built in the look of
    /// the theme its DOM is built for.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `SplitPane::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        match crate::widgets::themes::theme_blocks::live_theme(self.theme) {
            UiTheme::Flora => crate::widgets::themes::flora::split_pane(self),
            UiTheme::Flat => crate::widgets::themes::flat::split_pane(self),
        }
    }

    /// Renders the pane with `skin` styling its divider - what
    /// `themes::flat::split_pane` / `themes::flora::split_pane` call.
    #[must_use]
    pub(crate) fn build(self, skin: SplitPaneSkin) -> Dom {
        // Resolved before the children are moved out below; the resolver reads
        // the direction off `self`.
        let container_css = self.resolved_container_style();
        use azul_core::{
            callbacks::CoreCallback,
            dom::{EventFilter, HoverEventFilter},
            refany::OptionRefAny,
        };

        let direction = self.split_pane_state.inner.direction;
        let ratio = self.split_pane_state.inner.ratio;
        let fixed = self.split_pane_state.inner.fixed;
        let fixed_size = self.split_pane_state.inner.fixed_size;
        // A fixed pane is its size; the other one takes the rest.
        let (first_style, second_style) = match fixed {
            SplitPaneFixed::None => (pane_style(ratio), pane_style(1.0 - ratio)),
            SplitPaneFixed::First => (fixed_pane_style(fixed_size), pane_style(1.0)),
            SplitPaneFixed::Second => (pane_style(1.0), fixed_pane_style(fixed_size)),
        };

        // One shared RefAny across all pointer callbacks so the transient drag
        // fields set on press are visible to the move/release handlers (RefAny::clone
        // shares the underlying data — same pattern as map.rs / slider.rs).
        let state = RefAny::new(self.split_pane_state);
        let mk = |event: EventFilter, cb: usize| CoreCallbackData {
            event,
            callback: CoreCallback {
                cb,
                ctx: OptionRefAny::None,
            },
            refany: state.clone(),
        };
        let callbacks = vec![
            mk(
                EventFilter::Hover(HoverEventFilter::MouseDown),
                on_split_pointer_down as usize,
            ),
            mk(
                EventFilter::Hover(HoverEventFilter::MouseMove),
                on_split_pointer_move as usize,
            ),
            mk(
                EventFilter::Hover(HoverEventFilter::MouseUp),
                on_split_pointer_up as usize,
            ),
            mk(
                EventFilter::Hover(HoverEventFilter::MouseLeave),
                on_split_pointer_leave as usize,
            ),
            mk(
                EventFilter::Hover(HoverEventFilter::TouchStart),
                on_split_pointer_down as usize,
            ),
            mk(
                EventFilter::Hover(HoverEventFilter::TouchMove),
                on_split_pointer_move as usize,
            ),
            mk(
                EventFilter::Hover(HoverEventFilter::TouchEnd),
                on_split_pointer_up as usize,
            ),
        ];
        // The keyboard's handle is the DIVIDER - the focusable separator of
        // the APG window splitter - sharing the pointer callbacks' state.
        let divider_callbacks = vec![mk(
            EventFilter::Focus(azul_core::events::FocusEventFilter::VirtualKeyDown),
            on_split_key as usize,
        )];

        // Children: [first-pane, divider, second-pane] — the order the drag
        // handler relies on (first_child = pane0, then divider, then pane1).
        let first_pane = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_const_slice(SPLIT_PANE_FIRST_CLASS))
            .with_css_props(first_style)
            .with_children(vec![self.first].into());

        // The separator: a tab stop, the splitter role (`Grip`, which the a11y
        // tree maps to a splitter), a name, and the first pane's share in
        // percent as its value. It carries the role, not the container: a
        // separator's children are presentational, so on the container the
        // role hid both panes' content from a screen reader.
        let divider = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_const_slice(SPLIT_PANE_DIVIDER_CLASS))
            .with_css_props(skin.divider)
            .with_callbacks(divider_callbacks.into())
            .with_tab_index(TabIndex::Auto)
            .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                role: azul_core::a11y::AccessibilityRole::Grip,
                accessibility_name: Some(AzString::from_const_str(DIVIDER_NAME)).into(),
                accessibility_value: Some(AzString::from(format!(
                    "{}",
                    (ratio * 100.0).round() as i32
                )))
                .into(),
                ..Default::default()
            })
            // The grab area, wider than the thin bar (`sash_style`).
            .with_children(
                vec![Dom::create_div()
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(SPLIT_PANE_SASH_CLASS))
                    .with_css_props(sash_style(direction))]
                .into(),
            );

        let second_pane = Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_const_slice(SPLIT_PANE_SECOND_CLASS))
            .with_css_props(second_style)
            .with_children(vec![self.second].into());

        let mut classes: Vec<IdOrClass> = SPLIT_PANE_CLASS.to_vec();
        classes.push(style_kit::marker(skin.theme));
        Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(classes))
            .with_css_props(container_css)
            .with_callbacks(callbacks.into())
            // The callbacks' state is also the container's DATASET, so the
            // reconciler can carry a drag across an app rebuild
            // (`merge_split_pane_state`).
            .with_dataset(OptionRefAny::Some(state))
            .with_merge_callback(azul_core::dom::DatasetMergeCallback::from_ptr(
                merge_split_pane_state,
            ))
            .with_children(vec![first_pane, divider, second_pane].into())
    }
}

impl Default for SplitPane {
    fn default() -> Self {
        Self::create(
            SplitDirection::Horizontal,
            Dom::create_div(),
            Dom::create_div(),
        )
    }
}

/// Pointer down → if the press lands near the divider, begin a drag, record
/// the anchor (cursor position + ratio at this moment) and CAPTURE the
/// pointer for the container, so the moves and the release reach it wherever
/// the cursor goes until the button is up. A press elsewhere is left alone so
/// it can reach the pane content.
extern "C" fn on_split_pointer_down(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(pos) = info.get_cursor_relative_to_node().into_option() else {
        return Update::DoNothing;
    };
    let size = match info.get_hit_node_rect() {
        Some(r) => r.size,
        None => return Update::DoNothing,
    };
    let Some(mut sp) = data.downcast_mut::<SplitPaneStateWrapper>() else {
        return Update::DoNothing;
    };
    let dir = sp.inner.direction;
    let msize = main_size(dir, size);
    if msize <= 0.0 {
        return Update::DoNothing;
    }
    let main = main_axis(dir, pos);
    if (main - divider_at(&sp.inner, msize)).abs() <= GRAB_THRESHOLD {
        sp.is_dragging = true;
        sp.drag_start_px = main;
        sp.ratio_at_drag_start = sp.inner.ratio;
        sp.size_at_drag_start = sp.inner.fixed_size;
        let container = info.get_hit_node();
        info.capture_pointer(container);
    }
    Update::DoNothing
}

/// Pointer move → while dragging, recompute the ratio from the cursor delta and
/// live-resize the two panes' `flex-grow`, then fire the user's `on_resize`.
extern "C" fn on_split_pointer_move(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut sp) = data.downcast_mut::<SplitPaneStateWrapper>() else {
        return Update::DoNothing;
    };
    if !sp.is_dragging {
        return Update::DoNothing;
    }
    let dir = sp.inner.direction;
    let Some(pos) = info.get_cursor_relative_to_node().into_option() else {
        return Update::DoNothing;
    };
    let size = match info.get_hit_node_rect() {
        Some(r) => r.size,
        None => return Update::DoNothing,
    };
    let msize = main_size(dir, size);
    if msize <= 0.0 {
        return Update::DoNothing;
    }
    let main = main_axis(dir, pos);
    let delta = main - sp.drag_start_px;
    // A fixed pane follows the divider by the cursor's own distance.
    if sp.inner.fixed != SplitPaneFixed::None {
        let towards = if sp.inner.fixed == SplitPaneFixed::First { delta } else { -delta };
        let Some(px) = clamp_fixed(sp.size_at_drag_start + towards, msize) else {
            return Update::DoNothing;
        };
        sp.inner.fixed_size = px;
        let container = info.get_hit_node();
        if let Some(pane0) = info.get_first_child(container) {
            let fixed_pane = if sp.inner.fixed == SplitPaneFixed::First {
                Some(pane0)
            } else {
                info.get_next_sibling(pane0).and_then(|d| info.get_next_sibling(d))
            };
            if let Some(pane) = fixed_pane {
                info.set_css_property(pane, flex_basis_prop(px));
            }
        }
        let inner = sp.inner;
        return match sp.on_resize.as_mut() {
            Some(SplitPaneOnResize { callback, refany }) => {
                callback.invoke(refany.clone(), info, inner)
            }
            None => Update::DoNothing,
        };
    }
    // Over the space the panes share, not the whole container: a ratio step
    // of `delta / container` moved the divider by `delta * (W - 6) / W`, so
    // it slid out from under the cursor.
    let new_ratio =
        (sp.ratio_at_drag_start + delta / pane_space(msize)).clamp(MIN_RATIO, MAX_RATIO);
    // `clamp` passes NaN through (a NaN cursor or container size): a NaN
    // ratio wrote `flex-grow: 0` on both panes, an invisible split. Such a
    // move is dropped; the drag goes on with the next one.
    if new_ratio.is_nan() {
        return Update::DoNothing;
    }
    sp.inner.ratio = new_ratio;

    // Resize the two panes. Children are [pane0, divider, pane1]; the callback
    // node (hit node) is the container.
    let container = info.get_hit_node();
    if let Some(pane0) = info.get_first_child(container) {
        info.set_css_property(pane0, flex_grow_prop(new_ratio));
        if let Some(divider) = info.get_next_sibling(pane0) {
            if let Some(pane1) = info.get_next_sibling(divider) {
                info.set_css_property(pane1, flex_grow_prop(1.0 - new_ratio));
            }
        }
    }

    let inner = sp.inner;
    match sp.on_resize.as_mut() {
        Some(SplitPaneOnResize { callback, refany }) => callback.invoke(refany.clone(), info, inner),
        None => Update::DoNothing,
    }
}

/// Pointer up → end the drag.
extern "C" fn on_split_pointer_up(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut sp) = data.downcast_mut::<SplitPaneStateWrapper>() {
        sp.is_dragging = false;
    }
    Update::DoNothing
}

/// Pointer leave → end a drag only if its release was lost.
///
/// Every event bubbles to the container (W3C `mouseleave` does not), so the
/// DIVIDER's leave arrives here too - and the first pixels of every drag
/// leave the 6px divider, which follows the cursor only after the relayout
/// the move asks for. Ending the drag on that let the divider follow the
/// cursor for a move or two and stop. While the button is held the press's
/// pointer capture delivers the moves and the release to the container, so
/// a leave means nothing; a leave with the button already UP is a release
/// that never reached the container, and ends the drag so the divider cannot
/// stay stuck to a hovering cursor.
extern "C" fn on_split_pointer_leave(mut data: RefAny, info: CallbackInfo) -> Update {
    if info.get_current_mouse_state().left_down {
        return Update::DoNothing;
    }
    if let Some(mut sp) = data.downcast_mut::<SplitPaneStateWrapper>() {
        sp.is_dragging = false;
    }
    Update::DoNothing
}

/// The arrow keys on the focused divider (the APG window splitter), so the
/// split is usable without a pointer: Left / Right move a side-by-side
/// divider, Up / Down a stacked one, by [`KEY_STEP`] - [`KEY_STEP_COARSE`]
/// with Ctrl (Cmd on macOS) held - and Home / End put it at either end of
/// the clamp. Both panes follow and the app hears of it through
/// `on_resize`, exactly like a drag; the key is consumed so it does not also
/// move the focus or scroll. Any other key is left alone.
extern "C" fn on_split_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    use azul_core::window::VirtualKeyCode as K;

    let Some(mut sp) = data.downcast_mut::<SplitPaneStateWrapper>() else {
        return Update::DoNothing;
    };
    let ks = info.get_current_keyboard_state();
    let Some(key) = ks.current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let step = if ks.primary_down() {
        KEY_STEP_COARSE
    } else {
        KEY_STEP
    };
    if sp.inner.fixed != SplitPaneFixed::None {
        // A fixed pane steps by px: the same share of a typical 1000 px split.
        let step_px = step * 1000.0;
        let grows_first = match (sp.inner.direction, key) {
            (SplitDirection::Horizontal, K::Left) | (SplitDirection::Vertical, K::Up) => Some(-step_px),
            (SplitDirection::Horizontal, K::Right) | (SplitDirection::Vertical, K::Down) => Some(step_px),
            (_, K::Home) => Some(f32::NEG_INFINITY),
            (_, K::End) => Some(f32::INFINITY),
            _ => None,
        };
        let Some(d) = grows_first else {
            return Update::DoNothing;
        };
        let towards = if sp.inner.fixed == SplitPaneFixed::First { d } else { -d };
        let msize = info
            .get_parent(info.get_hit_node())
            .and_then(|c| info.get_node_size(c))
            .map_or(sp.inner.fixed_size * 4.0, |s| main_size(sp.inner.direction, s));
        let Some(px) = clamp_fixed(sp.inner.fixed_size + towards, msize) else {
            return Update::DoNothing;
        };
        info.prevent_default();
        sp.inner.fixed_size = px;
        let divider = info.get_hit_node();
        let pane = if sp.inner.fixed == SplitPaneFixed::First {
            info.get_previous_sibling(divider)
        } else {
            info.get_next_sibling(divider)
        };
        if let Some(pane) = pane {
            info.set_css_property(pane, flex_basis_prop(px));
        }
        let inner = sp.inner;
        return match sp.on_resize.as_mut() {
            Some(SplitPaneOnResize { callback, refany }) => {
                callback.invoke(refany.clone(), info, inner)
            }
            None => Update::DoNothing,
        };
    }
    let ratio = sp.inner.ratio;
    let target = match (sp.inner.direction, key) {
        (SplitDirection::Horizontal, K::Left) | (SplitDirection::Vertical, K::Up) => ratio - step,
        (SplitDirection::Horizontal, K::Right) | (SplitDirection::Vertical, K::Down) => {
            ratio + step
        }
        (_, K::Home) => MIN_RATIO,
        (_, K::End) => MAX_RATIO,
        _ => return Update::DoNothing,
    };
    // `clamp` passes NaN through: a split built with a NaN ratio is left
    // as it is rather than written with it.
    let new_ratio = target.clamp(MIN_RATIO, MAX_RATIO);
    if new_ratio.is_nan() {
        return Update::DoNothing;
    }
    info.prevent_default();
    sp.inner.ratio = new_ratio;

    // The divider sits between the two panes.
    let divider = info.get_hit_node();
    if let Some(first) = info.get_previous_sibling(divider) {
        info.set_css_property(first, flex_grow_prop(new_ratio));
    }
    if let Some(second) = info.get_next_sibling(divider) {
        info.set_css_property(second, flex_grow_prop(1.0 - new_ratio));
    }

    let inner = sp.inner;
    match sp.on_resize.as_mut() {
        Some(SplitPaneOnResize { callback, refany }) => callback.invoke(refany.clone(), info, inner),
        None => Update::DoNothing,
    }
}

/// Carry a divider drag across a parent rebuild.
///
/// An `on_resize` that returns `RefreshDom` - the `AzWidgets` demo's does,
/// like every callback there - rebuilds the split pane from the app's state
/// on the FIRST move of a drag. Without this the rebuilt pane started idle,
/// at the ratio the app built it with: the second move found no drag in
/// flight, and the divider snapped back to where the app last stored it.
/// That was the "pretty much unusable" splitter.
///
/// Rule (the slider's, `merge_slider_state`): the pointer wins while it is
/// down. Mid-drag the drag's anchor and the live ratio carry over (the app
/// was told the ratio through `on_resize`; one that stores it builds the
/// same number, one that does not would otherwise yank the divider from
/// under the cursor). Once the pointer is up the app's ratio is the truth
/// again, as for any controlled widget. A rebuild that turned the split
/// round (the other direction) starts over: the anchor is on the other axis.
/// The `on_resize` hook is always the FRESH build's.
#[must_use]
pub extern "C" fn merge_split_pane_state(mut new_data: RefAny, mut old_data: RefAny) -> RefAny {
    {
        let new_guard = new_data.downcast_mut::<SplitPaneStateWrapper>();
        let old_guard = old_data.downcast_ref::<SplitPaneStateWrapper>();
        if let (Some(mut new_g), Some(old_g)) = (new_guard, old_guard) {
            if old_g.is_dragging && old_g.inner.direction == new_g.inner.direction {
                new_g.is_dragging = true;
                new_g.drag_start_px = old_g.drag_start_px;
                new_g.ratio_at_drag_start = old_g.ratio_at_drag_start;
                new_g.inner.ratio = old_g.inner.ratio;
                new_g.size_at_drag_start = old_g.size_at_drag_start;
                if new_g.inner.fixed == old_g.inner.fixed {
                    new_g.inner.fixed_size = old_g.inner.fixed_size;
                }
            }
        }
    }
    new_data
}

impl From<SplitPane> for Dom {
    fn from(s: SplitPane) -> Self {
        s.dom()
    }
}

#[cfg(test)]
#[allow(
    clippy::float_cmp,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::unreadable_literal
)]
mod autotest_generated {
    use std::{
        collections::{BTreeMap, HashMap},
        string::{String, ToString},
        sync::{Arc, Mutex},
    };

    use azul_core::{
        dom::{DomId, DomNodeId, EventFilter, FormattingContext, HoverEventFilter, NodeId},
        geom::{LogicalPosition, LogicalRect, OptionLogicalPosition},
        gl::OptionGlContextPtr,
        hit_test::ScrollPosition,
        refany::OptionRefAny,
        resources::RendererResources,
        styled_dom::{NodeHierarchyItemId, StyledDom},
        window::{MonitorVec, RawWindowHandle},
    };
    use azul_css::{props::basic::length::SizeMetric, system::SystemStyle};
    use rust_fontconfig::FcFontCache;

    use super::*;
    #[cfg(feature = "icu")]
    use crate::icu::IcuLocalizerHandle;
    use crate::{
        callbacks::{CallbackChange, CallbackInfoRefData, ExternalSystemCallbacks},
        solver3::{
            display_list::DisplayList,
            geometry::PackedBoxProps,
            layout_tree::{LayoutNodeHot, LayoutTree},
        },
        window::{DomLayoutResult, LayoutWindow},
        window_state::FullWindowState,
    };

    // ==================================================================
    // Fixtures / probes
    // ==================================================================

    const BOTH_DIRECTIONS: [SplitDirection; 2] =
        [SplitDirection::Horizontal, SplitDirection::Vertical];

    /// Ratios that survive the `[MIN_RATIO, MAX_RATIO]` clamp untouched *and*
    /// round-trip exactly through `FloatValue`'s ×1000 fixed-point encoding.
    const IN_RANGE_RATIOS: [f32; 7] = [0.05, 0.1, 0.25, 0.5, 0.75, 0.9, 0.95];

    fn size(width: f32, height: f32) -> LogicalSize {
        LogicalSize::new(width, height)
    }

    fn cursor(x: f32, y: f32) -> OptionLogicalPosition {
        OptionLogicalPosition::Some(LogicalPosition::new(x, y))
    }

    fn pos(x: f32, y: f32) -> CursorNodePosition {
        CursorNodePosition::new(x, y)
    }

    fn pane(first: Dom, second: Dom) -> SplitPane {
        SplitPane::create(SplitDirection::Horizontal, first, second)
    }

    fn plain(direction: SplitDirection) -> SplitPane {
        SplitPane::create(direction, Dom::create_div(), Dom::create_div())
    }

    fn div_with_class(class: &str) -> Dom {
        Dom::create_div().with_ids_and_classes(vec![Class(AzString::from(class))].into())
    }

    /// The declared properties of a style vec, in declaration order.
    fn properties(v: &CssPropertyWithConditionsVec) -> Vec<CssProperty> {
        v.as_ref().iter().map(|p| p.property.clone()).collect()
    }

    /// The *kind* of every declared property, in order (values ignored).
    fn kinds(v: &CssPropertyWithConditionsVec) -> Vec<core::mem::Discriminant<CssProperty>> {
        v.as_ref()
            .iter()
            .map(|p| core::mem::discriminant(&p.property))
            .collect()
    }

    fn find<T>(
        v: &CssPropertyWithConditionsVec,
        f: impl Fn(&CssProperty) -> Option<T>,
    ) -> Option<T> {
        v.as_ref().iter().find_map(|p| f(&p.property))
    }

    fn flex_grow_of(p: &CssProperty) -> Option<f32> {
        match p {
            CssProperty::FlexGrow(g) => g.get_property().map(|g| g.inner.get()),
            _ => None,
        }
    }

    /// The raw ×1000 fixed-point encoding behind a `flex-grow` declaration —
    /// the thing that actually saturates, not the `f32` it decodes back to.
    fn flex_grow_raw(p: &CssProperty) -> Option<isize> {
        match p {
            CssProperty::FlexGrow(g) => g.get_property().map(|g| g.inner.number()),
            _ => None,
        }
    }

    fn grow(v: &CssPropertyWithConditionsVec) -> Option<f32> {
        find(v, flex_grow_of)
    }

    fn shrink(v: &CssPropertyWithConditionsVec) -> Option<f32> {
        find(v, |p| match p {
            CssProperty::FlexShrink(s) => s.get_property().map(|s| s.inner.get()),
            _ => None,
        })
    }

    fn width_pv(v: &CssPropertyWithConditionsVec) -> Option<PixelValue> {
        find(v, |p| match p {
            CssProperty::Width(w) => match w.get_property() {
                Some(LayoutWidth::Px(pv)) => Some(*pv),
                _ => None,
            },
            _ => None,
        })
    }

    fn height_pv(v: &CssPropertyWithConditionsVec) -> Option<PixelValue> {
        find(v, |p| match p {
            CssProperty::Height(h) => match h.get_property() {
                Some(LayoutHeight::Px(pv)) => Some(*pv),
                _ => None,
            },
            _ => None,
        })
    }

    fn flex_basis_pv(v: &CssPropertyWithConditionsVec) -> Option<PixelValue> {
        find(v, |p| match p {
            CssProperty::FlexBasis(b) => match b.get_property() {
                Some(LayoutFlexBasis::Exact(pv)) => Some(*pv),
                _ => None,
            },
            _ => None,
        })
    }

    fn min_width_pv(v: &CssPropertyWithConditionsVec) -> Option<PixelValue> {
        find(v, |p| match p {
            CssProperty::MinWidth(w) => w.get_property().map(|w| w.inner),
            _ => None,
        })
    }

    fn min_height_pv(v: &CssPropertyWithConditionsVec) -> Option<PixelValue> {
        find(v, |p| match p {
            CssProperty::MinHeight(h) => h.get_property().map(|h| h.inner),
            _ => None,
        })
    }

    fn display(v: &CssPropertyWithConditionsVec) -> Option<LayoutDisplay> {
        find(v, |p| match p {
            CssProperty::Display(d) => d.get_property().copied(),
            _ => None,
        })
    }

    fn flex_direction(v: &CssPropertyWithConditionsVec) -> Option<LayoutFlexDirection> {
        find(v, |p| match p {
            CssProperty::FlexDirection(d) => d.get_property().copied(),
            _ => None,
        })
    }

    fn cursor_style(v: &CssPropertyWithConditionsVec) -> Option<StyleCursor> {
        find(v, |p| match p {
            CssProperty::Cursor(c) => c.get_property().copied(),
            _ => None,
        })
    }

    fn background_color(v: &CssPropertyWithConditionsVec) -> Option<ColorU> {
        v.as_ref().iter().find_map(|p| match &p.property {
            CssProperty::BackgroundContent(b) => match b.get_property()?.as_ref().first()? {
                StyleBackgroundContent::Color(c) => Some(*c),
                _ => None,
            },
            _ => None,
        })
    }

    /// `(overflow-x, overflow-y)` declarations, if any.
    fn overflows(
        v: &CssPropertyWithConditionsVec,
    ) -> (Option<LayoutOverflow>, Option<LayoutOverflow>) {
        (
            find(v, |p| match p {
                CssProperty::OverflowX(o) => o.get_property().copied(),
                _ => None,
            }),
            find(v, |p| match p {
                CssProperty::OverflowY(o) => o.get_property().copied(),
                _ => None,
            }),
        )
    }

    /// The `f32` of a `PixelValue`, asserting it is an absolute `px` length —
    /// an `em`/`%` slipping into the divider thickness or the pane's zero basis
    /// would resolve against the parent font/box instead of being fixed.
    fn px(pv: PixelValue) -> f32 {
        assert_eq!(pv.metric, SizeMetric::Px, "expected an absolute px length");
        pv.number.get()
    }

    fn percent(pv: PixelValue) -> f32 {
        assert_eq!(pv.metric, SizeMetric::Percent, "expected a percentage");
        pv.number.get()
    }

    // ---- DOM probes ----

    fn dom_classes(d: &Dom) -> Vec<String> {
        d.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .filter_map(|c| match c {
                Class(s) => Some(s.as_str().to_string()),
                IdOrClass::Id(_) => None,
            })
            .collect()
    }

    /// The inline (`with_css_props`) declarations of a rendered node, in order.
    fn inline_properties(d: &Dom) -> Vec<CssProperty> {
        d.root
            .style
            .iter_inline_properties()
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// A node's declarations WITHOUT the interactive-state rules the theme
    /// appends after its resting style (hover, press, focus).
    fn resting_properties(d: &Dom) -> Vec<CssProperty> {
        d.root
            .style
            .iter_inline_properties()
            .filter(|(_, c)| {
                !c.as_ref().iter().any(|s| {
                    matches!(s, azul_css::dynamic_selector::DynamicSelector::PseudoState(_))
                })
            })
            .map(|(p, _)| p.clone())
            .collect()
    }

    fn inline_grow(d: &Dom) -> Option<f32> {
        inline_properties(d).iter().find_map(flex_grow_of)
    }

    fn child(d: &Dom, idx: usize) -> &Dom {
        &d.children.as_ref()[idx]
    }

    // ---- callback harness ----

    fn node(idx: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
        }
    }

    fn node_none() -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::NONE,
        }
    }

    fn empty_layout_tree() -> LayoutTree {
        LayoutTree {
            nodes: Vec::new(),
            warm: Vec::new(),
            cold: Vec::new(),
            root: 0,
            dom_to_layout: Default::default(),
            children_arena: Vec::new(),
            children_offsets: Vec::new(),
            subtree_needs_intrinsic: Vec::new(),
        }
    }

    /// A `DomLayoutResult` over `styled_dom` in which every `(dom node, size)`
    /// pair in `boxes` has a real laid-out box at the origin — enough for
    /// `get_hit_node_rect()` to report a size. An empty `boxes` models the
    /// "callback fired before the first layout" case (no rect at all).
    fn layout_result(styled_dom: StyledDom, boxes: &[(usize, LogicalSize)]) -> DomLayoutResult {
        let mut lr = DomLayoutResult {
            styled_dom,
            layout_tree: empty_layout_tree().into(),
            calculated_positions: Vec::new(),
            viewport: LogicalRect::zero(),
            display_list: Arc::new(DisplayList::default()),
            scroll_ids: HashMap::new(),
            scroll_id_to_node_id: HashMap::new(),
        };
        for (layout_index, (node_index, used)) in boxes.iter().enumerate() {
            std::sync::Arc::make_mut(&mut lr.layout_tree).dom_to_layout.insert(
                NodeId::new(*node_index),
                vec![LayoutNodeId::new(layout_index)],
            );
            std::sync::Arc::make_mut(&mut lr.layout_tree).nodes.push(LayoutNodeHot {
                box_props: PackedBoxProps::default(),
                dom_node_id: Some(NodeId::new(*node_index)),
                used_size: Some(*used),
                formatting_context: FormattingContext::Flex,
                parent: None,
            });
            lr.calculated_positions.push(LogicalPosition::zero());
        }
        lr
    }

    /// Runs `f` against a real `CallbackInfo` over `styled_dom`, with `hit` as
    /// the hit node and `cur` as the node-relative cursor. Returns `f`'s value
    /// plus every change the callback pushed onto the transaction log.
    fn drive<R>(
        styled_dom: StyledDom,
        boxes: &[(usize, LogicalSize)],
        hit: DomNodeId,
        cur: OptionLogicalPosition,
        f: impl FnOnce(CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        drive_in(FullWindowState::default(), styled_dom, boxes, hit, cur, f)
    }

    /// [`drive`] with the window in `current_window_state` - the pointer's
    /// buttons and the keyboard as the callback reads them.
    fn drive_in<R>(
        current_window_state: FullWindowState,
        styled_dom: StyledDom,
        boxes: &[(usize, LogicalSize)],
        hit: DomNodeId,
        cur: OptionLogicalPosition,
        f: impl FnOnce(CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        let mut layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        layout_window
            .layout_results
            .insert(DomId::ROOT_ID, layout_result(styled_dom, boxes));

        let renderer_resources = RendererResources::default();
        let previous_window_state: Option<FullWindowState> = None;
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
        let info = CallbackInfo::new(&ref_data, &changes, hit, cur, OptionLogicalPosition::None);

        let out = f(info);
        let recorded = core::mem::take(&mut *changes.lock().expect("change log poisoned"));
        (out, recorded)
    }

    /// Renders `sp` and hands back both the styled DOM *and* the very `RefAny`
    /// the widget registered on its own pointer callbacks. Driving the handlers
    /// with these two is the real wiring — nothing is rebuilt by hand, so a
    /// mismatch between what `dom()` stores and what the handlers expect cannot
    /// hide behind the fixture.
    fn laid_out(sp: SplitPane) -> (StyledDom, RefAny) {
        let dom = sp.dom();
        let state = dom.root.callbacks.as_ref()[0].refany.clone();
        (StyledDom::create_from_dom(dom), state)
    }

    fn wrapper(state: &mut RefAny) -> SplitPaneStateWrapper {
        let guard = state
            .downcast_ref::<SplitPaneStateWrapper>()
            .expect("the widget state changed type");
        (*guard).clone()
    }

    /// The `(node, flex-grow)` pairs a callback wrote through `set_css_property`.
    fn css_changes(changes: &[CallbackChange]) -> Vec<(NodeId, f32)> {
        changes
            .iter()
            .filter_map(|c| match c {
                CallbackChange::ChangeNodeCssProperties {
                    node_id,
                    properties,
                    ..
                } => properties
                    .as_ref()
                    .first()
                    .and_then(flex_grow_of)
                    .map(|g| (*node_id, g)),
                _ => None,
            })
            .collect()
    }

    /// Payload for the user's `on_resize` hook: every state it was handed.
    #[derive(Debug, Default)]
    struct ResizeLog {
        seen: Vec<SplitPaneState>,
    }

    extern "C" fn record_resize(
        mut data: RefAny,
        _info: CallbackInfo,
        state: SplitPaneState,
    ) -> Update {
        if let Some(mut log) = data.downcast_mut::<ResizeLog>() {
            log.seen.push(state);
        }
        Update::RefreshDom
    }

    extern "C" fn resize_do_nothing(
        _data: RefAny,
        _info: CallbackInfo,
        _state: SplitPaneState,
    ) -> Update {
        Update::DoNothing
    }

    fn logged(log: &mut RefAny) -> Vec<SplitPaneState> {
        let guard = log.downcast_ref::<ResizeLog>().expect("payload type");
        guard.seen.clone()
    }

    // ==================================================================
    // flex_grow_prop  (numeric)
    // ==================================================================

    #[test]
    fn flex_grow_prop_round_trips_the_representative_ratios() {
        for v in IN_RANGE_RATIOS {
            let got = flex_grow_of(&flex_grow_prop(v)).expect("flex-grow declaration");
            assert!((got - v).abs() < 1e-6, "flex-grow({v}) decoded as {got}");
        }
    }

    #[test]
    fn flex_grow_prop_zero_is_exactly_zero() {
        assert_eq!(flex_grow_raw(&flex_grow_prop(0.0)), Some(0));
        assert_eq!(flex_grow_of(&flex_grow_prop(0.0)), Some(0.0));
        // -0.0 encodes to the same slot (no negative-zero isize).
        assert_eq!(flex_grow_raw(&flex_grow_prop(-0.0)), Some(0));
    }

    #[test]
    fn flex_grow_prop_quantizes_to_three_decimals_by_rounding() {
        // FloatValue stores value * 1000 rounded to an isize (A2-cpu-24: it
        // was cut off, and this test pinned 666 for two thirds and 0 for
        // 0.0009): a third and two thirds add up to the whole again.
        assert_eq!(flex_grow_raw(&flex_grow_prop(1.0 / 3.0)), Some(333));
        assert_eq!(flex_grow_raw(&flex_grow_prop(2.0 / 3.0)), Some(667));
        // Sub-precision ratios are indistinguishable from a fully collapsed
        // pane: anything under 0.0005 encodes as flex-grow: 0.
        assert_eq!(flex_grow_raw(&flex_grow_prop(0.0004)), Some(0));
        assert_eq!(flex_grow_of(&flex_grow_prop(0.0004)), Some(0.0));
    }

    #[test]
    fn flex_grow_prop_nan_silently_becomes_zero_not_a_panic() {
        // `NaN as isize` saturates to 0, so a NaN ratio does not panic — it
        // renders as `flex-grow: 0`, i.e. a fully collapsed pane.
        assert_eq!(flex_grow_raw(&flex_grow_prop(f32::NAN)), Some(0));
        assert_eq!(flex_grow_of(&flex_grow_prop(f32::NAN)), Some(0.0));
    }

    #[test]
    fn flex_grow_prop_infinities_saturate_to_the_isize_bounds() {
        assert_eq!(
            flex_grow_raw(&flex_grow_prop(f32::INFINITY)),
            Some(isize::MAX)
        );
        assert_eq!(
            flex_grow_raw(&flex_grow_prop(f32::NEG_INFINITY)),
            Some(isize::MIN)
        );
        // ...and decode back to a finite (huge) number, never inf/NaN.
        for v in [f32::INFINITY, f32::NEG_INFINITY] {
            let got = flex_grow_of(&flex_grow_prop(v)).expect("flex-grow declaration");
            assert!(got.is_finite(), "flex-grow({v}) decoded as {got}");
        }
    }

    #[test]
    fn flex_grow_prop_f32_extremes_do_not_panic() {
        for v in [
            f32::MAX,
            f32::MIN,
            f32::MIN_POSITIVE,
            -f32::MIN_POSITIVE,
            1.0e30,
            -1.0e30,
            f32::EPSILON,
        ] {
            let got = flex_grow_of(&flex_grow_prop(v)).expect("flex-grow declaration");
            assert!(!got.is_nan(), "flex-grow({v}) decoded as NaN");
        }
        // f32::MAX * 1000 overflows to +inf before the cast, so it saturates
        // exactly like +inf does (no wrap, no debug panic).
        assert_eq!(flex_grow_raw(&flex_grow_prop(f32::MAX)), Some(isize::MAX));
        assert_eq!(flex_grow_raw(&flex_grow_prop(f32::MIN)), Some(isize::MIN));
    }

    #[test]
    fn flex_grow_prop_passes_negative_values_through_unclamped() {
        // The primitive does not clamp: clamping is `set_ratio`'s job.
        assert_eq!(flex_grow_raw(&flex_grow_prop(-1.0)), Some(-1000));
        assert_eq!(flex_grow_of(&flex_grow_prop(-1.0)), Some(-1.0));
        assert_eq!(flex_grow_of(&flex_grow_prop(-0.5)), Some(-0.5));
    }

    #[test]
    fn flex_grow_prop_is_deterministic() {
        for v in [0.0, 0.5, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(
                flex_grow_raw(&flex_grow_prop(v)),
                flex_grow_raw(&flex_grow_prop(v))
            );
        }
    }

    // ==================================================================
    // main_axis  (other)
    // ==================================================================

    #[test]
    fn main_axis_picks_x_for_horizontal_and_y_for_vertical() {
        // Distinct components: an x/y swap cannot hide behind a square input.
        let p = pos(3.0, 7.0);
        assert_eq!(main_axis(SplitDirection::Horizontal, p), 3.0);
        assert_eq!(main_axis(SplitDirection::Vertical, p), 7.0);
    }

    #[test]
    fn main_axis_propagates_nan_and_infinities_verbatim() {
        assert!(main_axis(SplitDirection::Horizontal, pos(f32::NAN, 0.0)).is_nan());
        assert!(main_axis(SplitDirection::Vertical, pos(0.0, f32::NAN)).is_nan());
        assert_eq!(
            main_axis(SplitDirection::Horizontal, pos(f32::INFINITY, 0.0)),
            f32::INFINITY
        );
        assert_eq!(
            main_axis(SplitDirection::Vertical, pos(0.0, f32::NEG_INFINITY)),
            f32::NEG_INFINITY
        );
        // The *other* axis being NaN must not leak into the selected one.
        assert_eq!(
            main_axis(SplitDirection::Horizontal, pos(5.0, f32::NAN)),
            5.0
        );
        assert_eq!(main_axis(SplitDirection::Vertical, pos(f32::NAN, 5.0)), 5.0);
    }

    #[test]
    fn main_axis_extreme_finite_values_are_exact() {
        for v in [0.0, -0.0, f32::MAX, f32::MIN, 1.0e30, -1.0e30, f32::EPSILON] {
            assert_eq!(main_axis(SplitDirection::Horizontal, pos(v, 1.0)), v);
            assert_eq!(main_axis(SplitDirection::Vertical, pos(1.0, v)), v);
        }
    }

    // ==================================================================
    // main_size  (numeric)
    // ==================================================================

    #[test]
    fn main_size_picks_width_for_horizontal_and_height_for_vertical() {
        let s = size(11.0, 22.0);
        assert_eq!(main_size(SplitDirection::Horizontal, s), 11.0);
        assert_eq!(main_size(SplitDirection::Vertical, s), 22.0);
    }

    #[test]
    fn main_size_zero_and_negative_pass_straight_through() {
        // The callers - not this helper - reject non-positive sizes.
        assert_eq!(main_size(SplitDirection::Horizontal, size(0.0, 5.0)), 0.0);
        assert_eq!(main_size(SplitDirection::Vertical, size(5.0, 0.0)), 0.0);
        assert_eq!(
            main_size(SplitDirection::Horizontal, size(-40.0, 5.0)),
            -40.0
        );
        assert_eq!(main_size(SplitDirection::Vertical, size(5.0, -40.0)), -40.0);
    }

    #[test]
    fn main_size_nan_and_infinities_do_not_panic() {
        assert!(main_size(SplitDirection::Horizontal, size(f32::NAN, 1.0)).is_nan());
        assert!(main_size(SplitDirection::Vertical, size(1.0, f32::NAN)).is_nan());
        assert_eq!(
            main_size(SplitDirection::Horizontal, size(f32::INFINITY, 1.0)),
            f32::INFINITY
        );
        assert_eq!(
            main_size(SplitDirection::Vertical, size(1.0, f32::NEG_INFINITY)),
            f32::NEG_INFINITY
        );
    }

    #[test]
    fn main_size_nan_slips_past_the_non_positive_guard_the_callers_use() {
        // Both pointer handlers gate on `msize <= 0.0`. NaN fails that
        // comparison, so a NaN container size is treated as usable and
        // poisons every ratio computed from it (see the pointer_move tests).
        let msize = main_size(SplitDirection::Horizontal, size(f32::NAN, 1.0));
        // Spelled out as a binding so the assertion is `!caught`, not a negated
        // partial-ord comparison — the guard below is verbatim what the handlers use.
        let caught_by_the_guard = msize <= 0.0;
        assert!(
            !caught_by_the_guard,
            "NaN must not be caught by the <= 0 guard"
        );
    }

    #[test]
    fn main_size_extreme_finite_values_are_exact() {
        for v in [f32::MAX, f32::MIN, f32::MIN_POSITIVE, 1.0e30, -1.0e30] {
            assert_eq!(main_size(SplitDirection::Horizontal, size(v, 1.0)), v);
            assert_eq!(main_size(SplitDirection::Vertical, size(1.0, v)), v);
        }
    }

    // ==================================================================
    // container_style  (other)
    // ==================================================================

    #[test]
    fn container_style_declares_a_full_size_flex_box() {
        for dir in BOTH_DIRECTIONS {
            let s = container_style(dir);
            assert_eq!(properties(&s).len(), 7, "{dir:?}");
            assert_eq!(display(&s), Some(LayoutDisplay::Flex), "{dir:?}");
            assert_eq!(grow(&s), Some(1.0), "{dir:?}");
            assert_eq!(percent(width_pv(&s).expect("width")), 100.0, "{dir:?}");
            assert_eq!(percent(height_pv(&s).expect("height")), 100.0, "{dir:?}");
            assert_eq!(
                overflows(&s),
                (Some(LayoutOverflow::Hidden), Some(LayoutOverflow::Hidden)),
                "{dir:?}"
            );
        }
    }

    #[test]
    fn container_style_direction_only_changes_the_flex_direction() {
        let h = container_style(SplitDirection::Horizontal);
        let v = container_style(SplitDirection::Vertical);
        assert_eq!(
            flex_direction(&h),
            Some(LayoutFlexDirection::Row),
            "horizontal splits lay the panes out left/right"
        );
        assert_eq!(
            flex_direction(&v),
            Some(LayoutFlexDirection::Column),
            "vertical splits lay the panes out top/bottom"
        );
        // Same declarations, same order — only the direction value differs.
        assert_eq!(kinds(&h), kinds(&v));
        let (ph, pv) = (properties(&h), properties(&v));
        let differing = ph.iter().zip(pv.iter()).filter(|(a, b)| a != b).count();
        assert_eq!(
            differing, 1,
            "exactly one declaration may depend on the axis"
        );
    }

    #[test]
    fn container_style_is_deterministic() {
        for dir in BOTH_DIRECTIONS {
            assert_eq!(
                properties(&container_style(dir)),
                properties(&container_style(dir))
            );
        }
    }

    // ==================================================================
    // pane_style  (numeric)
    // ==================================================================

    #[test]
    fn pane_style_declares_the_same_six_properties_for_every_grow() {
        let reference = kinds(&pane_style(0.5));
        assert_eq!(reference.len(), 6);
        for g in [
            0.0,
            1.0,
            -1.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MIN,
            1.0e30,
        ] {
            assert_eq!(kinds(&pane_style(g)), reference, "grow = {g}");
        }
    }

    #[test]
    fn pane_style_basis_and_minimums_are_zero_px() {
        let s = pane_style(0.5);
        // flex-basis: 0 is what makes the grow values a *proportion* of the
        // container instead of a share of the leftover space.
        assert_eq!(px(flex_basis_pv(&s).expect("flex-basis")), 0.0);
        assert_eq!(px(min_width_pv(&s).expect("min-width")), 0.0);
        assert_eq!(px(min_height_pv(&s).expect("min-height")), 0.0);
        assert_eq!(
            overflows(&s),
            (Some(LayoutOverflow::Hidden), Some(LayoutOverflow::Hidden))
        );
    }

    #[test]
    fn pane_style_carries_the_grow_through_verbatim() {
        for g in IN_RANGE_RATIOS {
            let got = grow(&pane_style(g)).expect("flex-grow");
            assert!((got - g).abs() < 1e-6, "pane_style({g}) declared {got}");
        }
        assert_eq!(grow(&pane_style(0.0)), Some(0.0));
        assert_eq!(grow(&pane_style(1.0)), Some(1.0));
    }

    #[test]
    fn pane_style_complementary_grows_sum_to_one() {
        // `FloatValue` truncates at 1/1000, so each pane can lose up to 0.001:
        // the pair must still add up to the whole container.
        for r in IN_RANGE_RATIOS {
            let a = grow(&pane_style(r)).expect("first pane grow");
            let b = grow(&pane_style(1.0 - r)).expect("second pane grow");
            assert!(
                (a + b - 1.0).abs() < 3e-3,
                "ratio {r}: {a} + {b} does not fill the container"
            );
        }
    }

    #[test]
    fn pane_style_nan_grow_collapses_the_pane_instead_of_panicking() {
        // A NaN ratio produces NaN for *both* panes (1.0 - NaN is NaN), and
        // both encode as flex-grow: 0 — the split collapses to nothing rather
        // than crashing.
        assert_eq!(grow(&pane_style(f32::NAN)), Some(0.0));
        assert_eq!(grow(&pane_style(1.0 - f32::NAN)), Some(0.0));
    }

    #[test]
    fn pane_style_extreme_grows_do_not_panic() {
        for g in [
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MIN,
            -1.0e30,
        ] {
            let got = grow(&pane_style(g)).expect("flex-grow");
            assert!(got.is_finite(), "pane_style({g}) declared {got}");
        }
    }

    // ==================================================================
    // divider_style  (other)
    // ==================================================================

    #[test]
    fn divider_style_horizontal_is_a_fixed_width_col_resize_bar() {
        let s = divider_style(SplitDirection::Horizontal);
        assert_eq!(px(width_pv(&s).expect("width")), DIVIDER_THICKNESS as f32);
        assert_eq!(cursor_style(&s), Some(StyleCursor::ColResize));
        // The cross axis is deliberately left to the flex default (stretch).
        assert!(height_pv(&s).is_none(), "vertical size must stay unset");
    }

    #[test]
    fn divider_style_vertical_is_a_fixed_height_row_resize_bar() {
        let s = divider_style(SplitDirection::Vertical);
        assert_eq!(px(height_pv(&s).expect("height")), DIVIDER_THICKNESS as f32);
        assert_eq!(cursor_style(&s), Some(StyleCursor::RowResize));
        assert!(width_pv(&s).is_none(), "horizontal size must stay unset");
    }

    #[test]
    fn divider_style_never_grows_or_shrinks_and_is_visible() {
        for dir in BOTH_DIRECTIONS {
            let s = divider_style(dir);
            // Seven for the light bar (the base's grow, shrink, border-box,
            // cursor and `position: relative` - the sash's containing block -
            // then the thickness and the fill), plus its dark-theme colour.
            assert_eq!(properties(&s).len(), 8, "{dir:?}");
            assert_eq!(
                s.as_ref().iter().filter(|p| p.is_dark_twin()).count(),
                1,
                "{dir:?}: the bar needs exactly one dark-theme colour"
            );
            // A grow/shrink of anything but 0 would let the divider eat the
            // panes' space and silently change the split ratio.
            assert_eq!(grow(&s), Some(0.0), "{dir:?}");
            assert_eq!(shrink(&s), Some(0.0), "{dir:?}");
            assert_eq!(background_color(&s), Some(DIVIDER_COLOR), "{dir:?}");
        }
    }

    #[test]
    fn divider_style_axes_never_agree() {
        let h = divider_style(SplitDirection::Horizontal);
        let v = divider_style(SplitDirection::Vertical);
        assert_ne!(cursor_style(&h), cursor_style(&v));
        assert_ne!(properties(&h), properties(&v));
    }

    // ==================================================================
    // SplitPane::create / Default  (constructor)
    // ==================================================================

    #[test]
    fn create_starts_centred_idle_and_hookless() {
        for dir in BOTH_DIRECTIONS {
            let sp = plain(dir);
            assert_eq!(sp.split_pane_state.inner.direction, dir);
            assert_eq!(sp.split_pane_state.inner.ratio, 0.5);
            assert!(!sp.split_pane_state.is_dragging, "{dir:?}");
            assert_eq!(sp.split_pane_state.drag_start_px, 0.0, "{dir:?}");
            assert_eq!(sp.split_pane_state.ratio_at_drag_start, 0.0, "{dir:?}");
            assert!(sp.split_pane_state.on_resize.is_none(), "{dir:?}");
            assert_eq!(
                properties(&sp.resolved_container_style()),
                properties(&container_style(dir)),
                "{dir:?}"
            );
        }
    }

    #[test]
    fn default_split_pane_matches_a_horizontal_create() {
        let d = SplitPane::default();
        let c = plain(SplitDirection::Horizontal);
        assert_eq!(d.split_pane_state, c.split_pane_state);
        assert_eq!(
            properties(&d.resolved_container_style()),
            properties(&c.resolved_container_style())
        );
    }

    #[test]
    fn create_keeps_the_children_in_first_second_order() {
        let sp = pane(div_with_class("alpha"), div_with_class("beta"));
        assert_eq!(dom_classes(&sp.first), vec!["alpha".to_string()]);
        assert_eq!(dom_classes(&sp.second), vec!["beta".to_string()]);
    }

    // ==================================================================
    // set_ratio / with_ratio  (numeric)
    // ==================================================================

    #[test]
    fn set_ratio_keeps_in_range_values_verbatim() {
        for r in IN_RANGE_RATIOS {
            let mut sp = plain(SplitDirection::Horizontal);
            sp.set_ratio(r);
            assert_eq!(sp.split_pane_state.inner.ratio, r);
        }
    }

    #[test]
    fn set_ratio_clamps_everything_out_of_range_into_min_max() {
        let below = [
            0.0_f32,
            -0.0,
            -1.0,
            0.049_999,
            f32::MIN,
            f32::NEG_INFINITY,
            -1.0e30,
        ];
        let above = [1.0_f32, 2.0, 0.950_001, f32::MAX, f32::INFINITY, 1.0e30];
        for r in below {
            let mut sp = plain(SplitDirection::Horizontal);
            sp.set_ratio(r);
            assert_eq!(
                sp.split_pane_state.inner.ratio, MIN_RATIO,
                "{r} must clamp up to MIN_RATIO"
            );
        }
        for r in above {
            let mut sp = plain(SplitDirection::Horizontal);
            sp.set_ratio(r);
            assert_eq!(
                sp.split_pane_state.inner.ratio, MAX_RATIO,
                "{r} must clamp down to MAX_RATIO"
            );
        }
    }

    #[test]
    fn set_ratio_nan_escapes_the_documented_clamp() {
        // PIN + KNOWN DEFECT: `f32::clamp` returns NaN for a NaN input, so a
        // NaN ratio is stored verbatim even though the doc comment promises
        // `[MIN_RATIO, MAX_RATIO]`. Downstream it renders as flex-grow: 0 on
        // BOTH panes (see `dom_with_a_nan_ratio_collapses_both_panes`), i.e. an
        // empty split pane rather than a panic. Flip this test loudly if the
        // clamp is ever made NaN-safe.
        let mut sp = plain(SplitDirection::Horizontal);
        sp.set_ratio(f32::NAN);
        assert!(
            sp.split_pane_state.inner.ratio.is_nan(),
            "NaN is currently stored as-is"
        );
    }

    #[test]
    fn set_ratio_is_idempotent_and_a_projection() {
        for r in [-5.0_f32, 0.0, 0.3, 0.5, 0.95, 7.0, f32::INFINITY] {
            let mut once = plain(SplitDirection::Horizontal);
            once.set_ratio(r);
            let settled = once.split_pane_state.inner.ratio;
            once.set_ratio(settled);
            assert_eq!(once.split_pane_state.inner.ratio, settled, "input {r}");
            assert!(
                (MIN_RATIO..=MAX_RATIO).contains(&settled),
                "input {r} settled outside the documented range at {settled}"
            );
        }
    }

    #[test]
    fn set_ratio_touches_nothing_but_the_ratio() {
        let mut sp = plain(SplitDirection::Vertical);
        let before = properties(&sp.resolved_container_style());
        sp.set_ratio(0.2);
        assert_eq!(
            sp.split_pane_state.inner.direction,
            SplitDirection::Vertical
        );
        assert!(!sp.split_pane_state.is_dragging);
        assert_eq!(properties(&sp.resolved_container_style()), before);
    }

    #[test]
    fn with_ratio_agrees_with_set_ratio_on_every_input() {
        for r in [
            -1.0_f32,
            0.0,
            0.05,
            0.5,
            0.95,
            1.0,
            f32::MAX,
            f32::NEG_INFINITY,
        ] {
            let built = plain(SplitDirection::Horizontal).with_ratio(r);
            let mut mutated = plain(SplitDirection::Horizontal);
            mutated.set_ratio(r);
            assert_eq!(
                built.split_pane_state.inner.ratio, mutated.split_pane_state.inner.ratio,
                "input {r}"
            );
        }
    }

    #[test]
    fn with_ratio_preserves_the_rest_of_the_widget() {
        let sp = SplitPane::create(
            SplitDirection::Vertical,
            div_with_class("alpha"),
            div_with_class("beta"),
        )
        .with_ratio(0.25);
        assert_eq!(sp.split_pane_state.inner.ratio, 0.25);
        assert_eq!(
            sp.split_pane_state.inner.direction,
            SplitDirection::Vertical
        );
        assert_eq!(dom_classes(&sp.first), vec!["alpha".to_string()]);
        assert_eq!(dom_classes(&sp.second), vec!["beta".to_string()]);
        assert_eq!(
            properties(&sp.resolved_container_style()),
            properties(&container_style(SplitDirection::Vertical))
        );
    }

    // ==================================================================
    // set_direction / with_direction  (other / constructor)
    // ==================================================================

    #[test]
    fn set_direction_updates_both_the_state_and_the_container_style() {
        let mut sp = plain(SplitDirection::Horizontal);
        sp.set_direction(SplitDirection::Vertical);
        assert_eq!(
            sp.split_pane_state.inner.direction,
            SplitDirection::Vertical
        );
        assert_eq!(
            flex_direction(&sp.resolved_container_style()),
            Some(LayoutFlexDirection::Column),
            "a stale Row here would lay a vertical split out sideways"
        );
    }

    #[test]
    fn set_direction_is_idempotent_and_round_trips() {
        let mut sp = plain(SplitDirection::Horizontal);
        let original = properties(&sp.resolved_container_style());
        sp.set_direction(SplitDirection::Vertical);
        sp.set_direction(SplitDirection::Vertical);
        assert_eq!(
            properties(&sp.resolved_container_style()),
            properties(&container_style(SplitDirection::Vertical))
        );
        sp.set_direction(SplitDirection::Horizontal);
        assert_eq!(properties(&sp.resolved_container_style()), original);
    }

    #[test]
    fn set_direction_keeps_a_custom_container_style() {
        // `with_container_style` then `set_direction` used to throw the custom
        // style away, because `set_direction` recomputed the stored default over
        // the top of it — the two builders were order-dependent. The style is
        // resolved rather than stored now, so the caller's answer survives, and
        // an explicitly empty one is still an answer.
        let sp = plain(SplitDirection::Horizontal)
            .with_container_style(CssPropertyWithConditionsVec::from_vec(vec![]))
            .with_direction(SplitDirection::Vertical);
        assert!(
            properties(&sp.resolved_container_style()).is_empty(),
            "an explicit empty style means no properties, in either direction"
        );

        // Order-independence, the property the old behaviour lacked.
        let marker = container_style(SplitDirection::Horizontal);
        let before = plain(SplitDirection::Horizontal)
            .with_container_style(marker.clone())
            .with_direction(SplitDirection::Vertical);
        let after = plain(SplitDirection::Horizontal)
            .with_direction(SplitDirection::Vertical)
            .with_container_style(marker.clone());
        assert_eq!(
            properties(&before.resolved_container_style()),
            properties(&marker),
            "the caller's style must survive a later set_direction"
        );
        assert_eq!(
            properties(&before.resolved_container_style()),
            properties(&after.resolved_container_style()),
            "the two builders must commute"
        );
    }

    #[test]
    fn with_direction_leaves_the_ratio_and_children_alone() {
        let sp = SplitPane::create(
            SplitDirection::Horizontal,
            div_with_class("alpha"),
            div_with_class("beta"),
        )
        .with_ratio(0.3)
        .with_direction(SplitDirection::Vertical);
        assert_eq!(sp.split_pane_state.inner.ratio, 0.3);
        assert_eq!(dom_classes(&sp.first), vec!["alpha".to_string()]);
        assert_eq!(dom_classes(&sp.second), vec!["beta".to_string()]);
    }

    // ==================================================================
    // with_container_style  (constructor)
    // ==================================================================

    #[test]
    fn with_container_style_replaces_the_default_verbatim() {
        let custom =
            CssPropertyWithConditionsVec::from_vec(vec![CssPropertyWithConditions::simple(
                CssProperty::const_display(LayoutDisplay::Block),
            )]);
        let sp = plain(SplitDirection::Horizontal).with_container_style(custom.clone());
        assert_eq!(
            properties(&sp.resolved_container_style()),
            properties(&custom)
        );
        assert_eq!(
            display(&sp.resolved_container_style()),
            Some(LayoutDisplay::Block)
        );
    }

    #[test]
    fn with_container_style_accepts_an_empty_vec() {
        let sp = plain(SplitDirection::Horizontal)
            .with_container_style(CssPropertyWithConditionsVec::from_vec(vec![]));
        assert!(properties(&sp.resolved_container_style()).is_empty());
        // The state is untouched, and rendering an unstyled container must not
        // panic even though the flex layout is gone.
        assert_eq!(sp.split_pane_state.inner.ratio, 0.5);
        let dom = sp.dom();
        assert_eq!(dom.children.as_ref().len(), 3);
    }

    // ==================================================================
    // swap_with_default  (other)
    // ==================================================================

    #[test]
    fn swap_with_default_returns_the_old_value_and_leaves_a_default() {
        let mut sp = SplitPane::create(
            SplitDirection::Vertical,
            div_with_class("alpha"),
            div_with_class("beta"),
        )
        .with_ratio(0.8);
        let old = sp.swap_with_default();

        assert_eq!(old.split_pane_state.inner.ratio, 0.8);
        assert_eq!(
            old.split_pane_state.inner.direction,
            SplitDirection::Vertical
        );
        assert_eq!(dom_classes(&old.first), vec!["alpha".to_string()]);
        assert_eq!(dom_classes(&old.second), vec!["beta".to_string()]);

        assert_eq!(sp.split_pane_state, SplitPaneStateWrapper::default());
        assert!(dom_classes(&sp.first).is_empty());
        assert_eq!(
            properties(&sp.resolved_container_style()),
            properties(&container_style(SplitDirection::Horizontal))
        );
    }

    #[test]
    fn swap_with_default_moves_the_on_resize_hook_out() {
        let log = RefAny::new(ResizeLog::default());
        let mut sp = plain(SplitDirection::Horizontal)
            .with_on_resize(log, record_resize as SplitPaneOnResizeCallbackType);
        let old = sp.swap_with_default();
        assert!(old.split_pane_state.on_resize.is_some());
        assert!(sp.split_pane_state.on_resize.is_none());
    }

    #[test]
    fn swap_with_default_twice_is_stable() {
        let mut sp = plain(SplitDirection::Vertical).with_ratio(0.1);
        let _first = sp.swap_with_default();
        let second = sp.swap_with_default();
        assert_eq!(second.split_pane_state, SplitPaneStateWrapper::default());
        assert_eq!(sp.split_pane_state, SplitPaneStateWrapper::default());
    }

    // ==================================================================
    // set_on_resize / with_on_resize  (other / constructor)
    // ==================================================================

    #[test]
    fn set_on_resize_installs_the_hook_and_keeps_the_payload() {
        let mut log = RefAny::new(ResizeLog::default());
        let mut sp = plain(SplitDirection::Horizontal);
        sp.set_on_resize(log.clone(), record_resize as SplitPaneOnResizeCallbackType);
        let hook = sp.split_pane_state.on_resize.as_ref().expect("hook");
        assert_eq!(hook.callback.cb as usize, record_resize as usize);
        // The payload is shared, not copied: the widget holds the same data.
        assert!(logged(&mut log).is_empty());
    }

    #[test]
    fn set_on_resize_replaces_a_previous_hook() {
        let mut sp = plain(SplitDirection::Horizontal);
        sp.set_on_resize(
            RefAny::new(ResizeLog::default()),
            record_resize as SplitPaneOnResizeCallbackType,
        );
        sp.set_on_resize(
            RefAny::new(ResizeLog::default()),
            resize_do_nothing as SplitPaneOnResizeCallbackType,
        );
        let hook = sp.split_pane_state.on_resize.as_ref().expect("hook");
        assert_eq!(hook.callback.cb as usize, resize_do_nothing as usize);
    }

    #[test]
    fn with_on_resize_matches_set_on_resize() {
        let built = plain(SplitDirection::Horizontal).with_on_resize(
            RefAny::new(ResizeLog::default()),
            record_resize as SplitPaneOnResizeCallbackType,
        );
        let mut mutated = plain(SplitDirection::Horizontal);
        mutated.set_on_resize(
            RefAny::new(ResizeLog::default()),
            record_resize as SplitPaneOnResizeCallbackType,
        );
        assert_eq!(
            built
                .split_pane_state
                .on_resize
                .as_ref()
                .map(|h| h.callback.cb as usize),
            mutated
                .split_pane_state
                .on_resize
                .as_ref()
                .map(|h| h.callback.cb as usize),
        );
        // ...and it changes nothing else.
        assert_eq!(built.split_pane_state.inner, mutated.split_pane_state.inner);
    }

    // ==================================================================
    // SplitPane::dom  (other)
    // ==================================================================

    #[test]
    fn dom_is_first_pane_divider_second_pane_in_that_order() {
        let dom = plain(SplitDirection::Horizontal).dom();
        assert_eq!(
            dom_classes(&dom),
            vec![
                "__azul-native-split-pane".to_string(),
                // The marker of the theme that drew it (flat, the default).
                "__azul-theme-flat".to_string(),
            ]
        );
        // The tab stop is the divider (the separator), not the container.
        assert_eq!(dom.root.get_tab_index(), None);
        assert_eq!(child(&dom, 1).root.get_tab_index(), Some(TabIndex::Auto));
        let children = dom.children.as_ref();
        assert_eq!(children.len(), 3);
        assert_eq!(
            dom_classes(&children[0]),
            vec!["__azul-native-split-pane-first".to_string()]
        );
        assert_eq!(
            dom_classes(&children[1]),
            vec!["__azul-native-split-pane-divider".to_string()]
        );
        assert_eq!(
            dom_classes(&children[2]),
            vec!["__azul-native-split-pane-second".to_string()]
        );
    }

    #[test]
    fn dom_wraps_the_user_children_one_per_pane() {
        let dom = pane(div_with_class("alpha"), div_with_class("beta")).dom();
        let first = child(&dom, 0);
        let second = child(&dom, 2);
        assert_eq!(first.children.as_ref().len(), 1);
        assert_eq!(second.children.as_ref().len(), 1);
        assert_eq!(dom_classes(child(first, 0)), vec!["alpha".to_string()]);
        assert_eq!(dom_classes(child(second, 0)), vec!["beta".to_string()]);
        // The divider holds its sash (the grab area) and nothing else: no
        // user content sits under the cursor during a drag.
        let divider = child(&dom, 1);
        assert_eq!(divider.children.as_ref().len(), 1);
        assert_eq!(
            dom_classes(child(divider, 0)),
            vec!["__azul-native-split-pane-sash".to_string()]
        );
        assert!(child(divider, 0).children.as_ref().is_empty());
    }

    #[test]
    fn dom_pane_grows_are_complementary_for_every_ratio() {
        for r in IN_RANGE_RATIOS {
            let dom = plain(SplitDirection::Horizontal).with_ratio(r).dom();
            let a = inline_grow(child(&dom, 0)).expect("first pane grow");
            let b = inline_grow(child(&dom, 2)).expect("second pane grow");
            assert!((a - r).abs() < 2e-3, "ratio {r}: first pane got {a}");
            assert!((a + b - 1.0).abs() < 3e-3, "ratio {r}: {a} + {b} != 1");
        }
    }

    #[test]
    fn dom_clamped_extremes_still_leave_both_panes_visible() {
        for r in [-100.0_f32, 0.0, 1.0, f32::INFINITY] {
            let dom = plain(SplitDirection::Horizontal).with_ratio(r).dom();
            let a = inline_grow(child(&dom, 0)).expect("first pane grow");
            let b = inline_grow(child(&dom, 2)).expect("second pane grow");
            assert!(a > 0.0 && b > 0.0, "ratio {r} collapsed a pane ({a}, {b})");
            assert!((a + b - 1.0).abs() < 3e-3, "ratio {r}: {a} + {b} != 1");
        }
    }

    #[test]
    fn dom_with_a_nan_ratio_collapses_both_panes() {
        // Consequence of `set_ratio_nan_escapes_the_documented_clamp`: NaN
        // survives into the layout and both panes render at flex-grow: 0.
        let dom = plain(SplitDirection::Horizontal).with_ratio(f32::NAN).dom();
        assert_eq!(inline_grow(child(&dom, 0)), Some(0.0));
        assert_eq!(inline_grow(child(&dom, 2)), Some(0.0));
    }

    #[test]
    fn dom_divider_matches_divider_style_for_the_direction() {
        for dir in BOTH_DIRECTIONS {
            // The flat look.
            let dom = plain(dir).with_theme(UiTheme::Flat).dom();
            assert_eq!(
                resting_properties(child(&dom, 1)),
                properties(&divider_style(dir)),
                "{dir:?}: the flat divider rests as divider_style (its states follow)"
            );
        }
    }

    #[test]
    fn dom_container_keeps_the_configured_style() {
        for dir in BOTH_DIRECTIONS {
            let dom = plain(dir).dom();
            assert_eq!(
                inline_properties(&dom),
                properties(&container_style(dir)),
                "{dir:?}"
            );
        }
    }

    #[test]
    fn dom_registers_every_pointer_event_on_the_container() {
        let dom = plain(SplitDirection::Horizontal).dom();
        let wired: Vec<(EventFilter, usize)> = dom
            .root
            .callbacks
            .as_ref()
            .iter()
            .map(|c| (c.event, c.callback.cb))
            .collect();
        let expected: Vec<(EventFilter, usize)> = vec![
            (
                EventFilter::Hover(HoverEventFilter::MouseDown),
                on_split_pointer_down as usize,
            ),
            (
                EventFilter::Hover(HoverEventFilter::MouseMove),
                on_split_pointer_move as usize,
            ),
            (
                EventFilter::Hover(HoverEventFilter::MouseUp),
                on_split_pointer_up as usize,
            ),
            (
                EventFilter::Hover(HoverEventFilter::MouseLeave),
                on_split_pointer_leave as usize,
            ),
            (
                EventFilter::Hover(HoverEventFilter::TouchStart),
                on_split_pointer_down as usize,
            ),
            (
                EventFilter::Hover(HoverEventFilter::TouchMove),
                on_split_pointer_move as usize,
            ),
            (
                EventFilter::Hover(HoverEventFilter::TouchEnd),
                on_split_pointer_up as usize,
            ),
        ];
        assert_eq!(wired, expected);
        // The drag lives on the container, never on the divider or the panes -
        // otherwise the cursor would leave the callback node mid-drag. The
        // divider carries the keyboard's handler and nothing else.
        for i in [0, 2] {
            assert!(
                child(&dom, i).root.callbacks.as_ref().is_empty(),
                "pane {i} must not carry callbacks"
            );
        }
        let divider: Vec<(EventFilter, usize)> = child(&dom, 1)
            .root
            .callbacks
            .as_ref()
            .iter()
            .map(|c| (c.event, c.callback.cb))
            .collect();
        assert_eq!(
            divider,
            vec![(
                EventFilter::Focus(azul_core::events::FocusEventFilter::VirtualKeyDown),
                on_split_key as usize,
            )]
        );
    }

    #[test]
    fn dom_shares_one_state_refany_across_all_callbacks() {
        let dom = plain(SplitDirection::Horizontal).dom();
        let mut first = dom.root.callbacks.as_ref()[0].refany.clone();
        let mut last = dom.root.callbacks.as_ref()[6].refany.clone();
        {
            let mut sp = first
                .downcast_mut::<SplitPaneStateWrapper>()
                .expect("state type");
            sp.is_dragging = true;
            sp.drag_start_px = 42.0;
        }
        let seen = wrapper(&mut last);
        assert!(
            seen.is_dragging && seen.drag_start_px == 42.0,
            "press/move/release must observe one shared drag state"
        );
    }

    #[test]
    fn dom_carries_the_state_into_the_callback_payload() {
        let mut sp = plain(SplitDirection::Vertical).with_ratio(0.25);
        sp.set_on_resize(
            RefAny::new(ResizeLog::default()),
            record_resize as SplitPaneOnResizeCallbackType,
        );
        let (_sd, mut state) = laid_out(sp);
        let w = wrapper(&mut state);
        assert_eq!(w.inner.direction, SplitDirection::Vertical);
        assert_eq!(w.inner.ratio, 0.25);
        assert!(!w.is_dragging);
        assert!(w.on_resize.is_some());
    }

    #[test]
    fn dom_of_deeply_nested_children_does_not_panic() {
        // A pathological child tree must survive the flatten that `dom()`
        // feeds into `StyledDom`.
        let mut deep = Dom::create_div();
        for _ in 0..200 {
            deep = Dom::create_div().with_children(vec![deep].into());
        }
        let (sd, _state) = laid_out(pane(deep, Dom::create_div()));
        assert!(sd.node_count() > 200);
    }

    #[test]
    fn from_split_pane_for_dom_matches_dom() {
        let via_into: Dom = plain(SplitDirection::Vertical).with_ratio(0.3).into();
        let direct = plain(SplitDirection::Vertical).with_ratio(0.3).dom();
        assert_eq!(dom_classes(&via_into), dom_classes(&direct));
        assert_eq!(
            via_into.children.as_ref().len(),
            direct.children.as_ref().len()
        );
        assert_eq!(
            inline_grow(child(&via_into, 0)),
            inline_grow(child(&direct, 0))
        );
    }

    // ==================================================================
    // on_split_pointer_down  (other)
    // ==================================================================

    #[test]
    fn pointer_down_without_a_cursor_is_a_no_op() {
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let (update, changes) = drive(
            sd,
            &[(0, size(200.0, 100.0))],
            node(0),
            OptionLogicalPosition::None,
            |info| on_split_pointer_down(state.clone(), info),
        );
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        let mut state = state;
        assert!(!wrapper(&mut state).is_dragging);
    }

    #[test]
    fn pointer_down_without_a_laid_out_rect_is_a_no_op() {
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let (update, changes) = drive(sd, &[], node(0), cursor(100.0, 50.0), |info| {
            on_split_pointer_down(state.clone(), info)
        });
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
        let mut state = state;
        assert!(!wrapper(&mut state).is_dragging);
    }

    #[test]
    fn pointer_down_on_a_zero_sized_container_is_a_no_op() {
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let (update, _) = drive(
            sd,
            &[(0, size(0.0, 0.0))],
            node(0),
            cursor(0.0, 0.0),
            |info| on_split_pointer_down(state.clone(), info),
        );
        assert_eq!(update, Update::DoNothing);
        let mut state = state;
        assert!(
            !wrapper(&mut state).is_dragging,
            "a 0-wide container has no divider to grab"
        );
    }

    #[test]
    fn pointer_down_on_a_negative_sized_container_is_a_no_op() {
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let (update, _) = drive(
            sd,
            &[(0, size(-200.0, -100.0))],
            node(0),
            cursor(-100.0, -50.0),
            |info| on_split_pointer_down(state.clone(), info),
        );
        assert_eq!(update, Update::DoNothing);
        let mut state = state;
        assert!(!wrapper(&mut state).is_dragging);
    }

    #[test]
    fn pointer_down_records_the_anchor_when_it_lands_on_the_divider() {
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal).with_ratio(0.25));
        // 200px wide, ratio 0.25 -> the divider's centre (and the grab
        // zone's) is at 0.25 * 194 + 3 = 51.5.
        let (update, changes) = drive(
            sd,
            &[(0, size(200.0, 100.0))],
            node(0),
            cursor(52.0, 10.0),
            |info| on_split_pointer_down(state.clone(), info),
        );
        assert_eq!(update, Update::DoNothing, "the press itself never redraws");
        assert!(
            matches!(
                changes.as_slice(),
                [CallbackChange::CapturePointer { node: n, .. }] if *n == node(0)
            ),
            "the press captures the pointer for the container and touches nothing else: \
             {changes:?}"
        );
        let mut state = state;
        let w = wrapper(&mut state);
        assert!(w.is_dragging);
        assert_eq!(w.drag_start_px, 52.0);
        assert_eq!(w.ratio_at_drag_start, 0.25);
        assert_eq!(w.inner.ratio, 0.25, "the press must not move the divider");
    }

    #[test]
    fn pointer_down_far_from_the_divider_leaves_the_press_to_the_pane() {
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let (update, _) = drive(
            sd,
            &[(0, size(200.0, 100.0))],
            node(0),
            cursor(10.0, 50.0),
            |info| on_split_pointer_down(state.clone(), info),
        );
        assert_eq!(update, Update::DoNothing);
        let mut state = state;
        assert!(!wrapper(&mut state).is_dragging);
    }

    #[test]
    fn pointer_down_grabs_exactly_within_the_threshold() {
        // 200px, ratio 0.5 -> divider centre at 100. GRAB_THRESHOLD is 9.0 and
        // the comparison is inclusive.
        for (x, expected) in [
            (100.0_f32, true),
            (109.0, true),
            (91.0, true),
            (109.5, false),
            (90.5, false),
            (0.0, false),
            (200.0, false),
        ] {
            let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
            let (_, _) = drive(
                sd,
                &[(0, size(200.0, 100.0))],
                node(0),
                cursor(x, 50.0),
                |info| on_split_pointer_down(state.clone(), info),
            );
            let mut state = state;
            assert_eq!(
                wrapper(&mut state).is_dragging,
                expected,
                "press at x = {x} (|{x} - 100| vs {GRAB_THRESHOLD})"
            );
        }
    }

    #[test]
    fn pointer_down_uses_the_axis_that_matches_the_direction() {
        // 200x100. Horizontal: centre x = 100. Vertical: centre y = 50.
        // The same cursor must grab in one orientation and miss in the other.
        for (dir, cur, expected) in [
            (SplitDirection::Horizontal, (100.0, 5.0), true),
            (SplitDirection::Vertical, (100.0, 5.0), false),
            (SplitDirection::Horizontal, (5.0, 50.0), false),
            (SplitDirection::Vertical, (5.0, 50.0), true),
        ] {
            let (sd, state) = laid_out(plain(dir));
            let (_, _) = drive(
                sd,
                &[(0, size(200.0, 100.0))],
                node(0),
                cursor(cur.0, cur.1),
                |info| on_split_pointer_down(state.clone(), info),
            );
            let mut state = state;
            assert_eq!(
                wrapper(&mut state).is_dragging,
                expected,
                "{dir:?} press at {cur:?}"
            );
        }
    }

    #[test]
    fn pointer_down_with_a_nan_cursor_or_size_never_grabs() {
        for (s, cur) in [
            (size(200.0, 100.0), (f32::NAN, 50.0)),
            (size(f32::NAN, 100.0), (100.0, 50.0)),
            (size(f32::INFINITY, 100.0), (100.0, 50.0)),
            (size(200.0, 100.0), (f32::INFINITY, 50.0)),
        ] {
            let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
            let (update, _) = drive(sd, &[(0, s)], node(0), cursor(cur.0, cur.1), |info| {
                on_split_pointer_down(state.clone(), info)
            });
            assert_eq!(update, Update::DoNothing);
            let mut state = state;
            assert!(
                !wrapper(&mut state).is_dragging,
                "a non-finite comparison must fail closed, not grab"
            );
        }
    }

    #[test]
    fn pointer_down_with_a_wrong_typed_payload_is_a_no_op() {
        let (sd, _state) = laid_out(plain(SplitDirection::Horizontal));
        let stranger = RefAny::new(0u16);
        let (update, changes) = drive(
            sd,
            &[(0, size(200.0, 100.0))],
            node(0),
            cursor(100.0, 50.0),
            |info| on_split_pointer_down(stranger.clone(), info),
        );
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    #[test]
    fn pointer_down_re_anchors_on_every_press() {
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let boxes = [(0, size(200.0, 100.0))];
        for x in [95.0_f32, 104.0] {
            let sd_clone = sd.clone();
            let (_, _) = drive(sd_clone, &boxes, node(0), cursor(x, 50.0), |info| {
                on_split_pointer_down(state.clone(), info)
            });
        }
        let mut state = state;
        let w = wrapper(&mut state);
        assert!(w.is_dragging);
        assert_eq!(w.drag_start_px, 104.0, "the newest press wins");
    }

    // ==================================================================
    // on_split_pointer_move  (other)
    // ==================================================================

    /// Presses at `press` (which must land on the divider), then moves to
    /// `to`. Returns the move's `Update` plus the CSS writes it made.
    fn press_then_move(
        sp: SplitPane,
        boxes: &[(usize, LogicalSize)],
        press: (f32, f32),
        to: (f32, f32),
    ) -> (Update, Vec<CallbackChange>, RefAny) {
        let (sd, state) = laid_out(sp);
        let down_sd = sd.clone();
        let (_, _) = drive(down_sd, boxes, node(0), cursor(press.0, press.1), |info| {
            on_split_pointer_down(state.clone(), info)
        });
        let (update, changes) = drive(sd, boxes, node(0), cursor(to.0, to.1), |info| {
            on_split_pointer_move(state.clone(), info)
        });
        (update, changes, state)
    }

    #[test]
    fn pointer_move_without_a_drag_changes_nothing() {
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let (update, changes) = drive(
            sd,
            &[(0, size(200.0, 100.0))],
            node(0),
            cursor(180.0, 50.0),
            |info| on_split_pointer_move(state.clone(), info),
        );
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty(), "a hover must not resize the panes");
        let mut state = state;
        assert_eq!(wrapper(&mut state).inner.ratio, 0.5);
    }

    /// The ratio a drag of `delta` px from `anchor` lands on in a container
    /// `main` px long: the delta over the space the panes share (the
    /// container less the divider), so the divider tracks the cursor.
    fn tracked(anchor: f32, delta: f32, main: f32) -> f32 {
        anchor + delta / (main - DIVIDER_THICKNESS as f32)
    }

    #[test]
    fn pointer_move_applies_the_cursor_delta_and_resizes_both_panes() {
        let boxes = [(0, size(200.0, 100.0))];
        let (update, changes, mut state) = press_then_move(
            plain(SplitDirection::Horizontal),
            &boxes,
            (100.0, 50.0),
            (150.0, 50.0),
        );
        // +50px over the 194px the panes share, on the anchor ratio of 0.5.
        let expected = tracked(0.5, 50.0, 200.0);
        assert!((wrapper(&mut state).inner.ratio - expected).abs() < 1e-6);
        assert_eq!(update, Update::DoNothing, "no hook installed");

        let writes = css_changes(&changes);
        assert_eq!(writes.len(), 2, "exactly one flex-grow per pane");
        // flex-grow is stored x1000 and truncated.
        assert!((writes[0].1 - expected).abs() < 2e-3, "{writes:?}");
        assert!((writes[1].1 - (1.0 - expected)).abs() < 2e-3, "{writes:?}");
        assert_ne!(
            writes[0].0, writes[1].0,
            "the two panes must be distinct nodes"
        );
    }

    #[test]
    fn pointer_move_writes_to_the_first_and_third_children() {
        // The handler walks first_child -> next_sibling -> next_sibling, so
        // the pane/divider/pane order in `dom()` is load-bearing.
        let boxes = [(0, size(200.0, 100.0))];
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let classes: Vec<Vec<String>> = sd
            .node_data
            .as_ref()
            .iter()
            .map(|n| {
                n.get_ids_and_classes()
                    .as_ref()
                    .iter()
                    .filter_map(|c| match c {
                        Class(s) => Some(s.as_str().to_string()),
                        IdOrClass::Id(_) => None,
                    })
                    .collect()
            })
            .collect();
        let down_sd = sd.clone();
        let (_, _) = drive(down_sd, &boxes, node(0), cursor(100.0, 50.0), |info| {
            on_split_pointer_down(state.clone(), info)
        });
        let (_, changes) = drive(sd, &boxes, node(0), cursor(150.0, 50.0), |info| {
            on_split_pointer_move(state.clone(), info)
        });
        let writes = css_changes(&changes);
        assert_eq!(writes.len(), 2);
        assert_eq!(
            classes[writes[0].0.index()],
            vec!["__azul-native-split-pane-first".to_string()],
            "the larger grow must land on the first pane"
        );
        assert_eq!(
            classes[writes[1].0.index()],
            vec!["__azul-native-split-pane-second".to_string()]
        );
    }

    #[test]
    fn pointer_move_clamps_at_both_ends_and_never_collapses_a_pane() {
        let boxes = [(0, size(200.0, 100.0))];
        for (to_x, expected) in [(-10_000.0_f32, MIN_RATIO), (10_000.0, MAX_RATIO)] {
            let (_, changes, mut state) = press_then_move(
                plain(SplitDirection::Horizontal),
                &boxes,
                (100.0, 50.0),
                (to_x, 50.0),
            );
            assert_eq!(wrapper(&mut state).inner.ratio, expected, "moved to {to_x}");
            let writes = css_changes(&changes);
            assert_eq!(writes.len(), 2);
            assert!(writes[0].1 > 0.0 && writes[1].1 > 0.0, "moved to {to_x}");
            assert!(
                (writes[0].1 + writes[1].1 - 1.0).abs() < 3e-3,
                "moved to {to_x}"
            );
        }
    }

    #[test]
    fn pointer_move_grows_always_sum_to_one() {
        let boxes = [(0, size(400.0, 100.0))];
        for to_x in [0.0_f32, 40.0, 133.0, 200.0, 267.0, 360.0, 400.0] {
            let (_, changes, _) = press_then_move(
                plain(SplitDirection::Horizontal),
                &boxes,
                (200.0, 50.0),
                (to_x, 50.0),
            );
            let writes = css_changes(&changes);
            assert_eq!(writes.len(), 2, "moved to {to_x}");
            // Budget: the ×1000 truncation can shave up to 0.001 off each pane.
            assert!(
                (writes[0].1 + writes[1].1 - 1.0).abs() < 3e-3,
                "moved to {to_x}: {} + {} != 1",
                writes[0].1,
                writes[1].1
            );
        }
    }

    #[test]
    fn pointer_move_is_anchor_relative_not_cursor_absolute() {
        // Grabbing the divider off-centre must not teleport it under the
        // cursor: the ratio moves by the *delta*, from the ratio at press.
        let boxes = [(0, size(200.0, 100.0))];
        let (_, _, mut state) = press_then_move(
            plain(SplitDirection::Horizontal),
            &boxes,
            (108.0, 50.0),
            (128.0, 50.0),
        );
        // press at 108 (within 9 of the 100 centre), moved +20 over the
        // 194px the panes share.
        let r = wrapper(&mut state).inner.ratio;
        let expected = tracked(0.5, 20.0, 200.0);
        assert!((r - expected).abs() < 1e-6, "expected 0.5 + 20/194, got {r}");
    }

    #[test]
    fn pointer_move_back_to_the_press_point_restores_the_ratio() {
        let boxes = [(0, size(200.0, 100.0))];
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal).with_ratio(0.4));
        // ratio 0.4 over 200px -> the divider's centre is at 0.4 * 194 + 3 = 80.6.
        let a = sd.clone();
        let (_, _) = drive(a, &boxes, node(0), cursor(80.0, 50.0), |info| {
            on_split_pointer_down(state.clone(), info)
        });
        let b = sd.clone();
        let (_, _) = drive(b, &boxes, node(0), cursor(160.0, 50.0), |info| {
            on_split_pointer_move(state.clone(), info)
        });
        let (_, changes) = drive(sd, &boxes, node(0), cursor(80.0, 50.0), |info| {
            on_split_pointer_move(state.clone(), info)
        });
        let mut state = state;
        assert_eq!(
            wrapper(&mut state).inner.ratio,
            0.4,
            "the drag is not cumulative"
        );
        assert_eq!(css_changes(&changes)[0].1, 0.4);
    }

    #[test]
    fn pointer_move_uses_the_axis_that_matches_the_direction() {
        let boxes = [(0, size(200.0, 100.0))];
        // Vertical: centre y = 50, main size = 100 (94 shared). +25px.
        let (_, _, mut state) = press_then_move(
            plain(SplitDirection::Vertical),
            &boxes,
            (10.0, 50.0),
            (999.0, 75.0),
        );
        let r = wrapper(&mut state).inner.ratio;
        assert!(
            (r - tracked(0.5, 25.0, 100.0)).abs() < 1e-6,
            "a vertical split must ignore horizontal cursor motion, got {r}"
        );
    }

    #[test]
    fn pointer_move_fires_the_hook_with_the_new_state_and_returns_its_update() {
        let boxes = [(0, size(200.0, 100.0))];
        let mut log = RefAny::new(ResizeLog::default());
        let sp = plain(SplitDirection::Horizontal)
            .with_on_resize(log.clone(), record_resize as SplitPaneOnResizeCallbackType);
        let (update, _, _) = press_then_move(sp, &boxes, (100.0, 50.0), (150.0, 50.0));
        assert_eq!(
            update,
            Update::RefreshDom,
            "the hook's Update is returned verbatim"
        );
        let seen = logged(&mut log);
        assert_eq!(seen.len(), 1);
        assert!((seen[0].ratio - tracked(0.5, 50.0, 200.0)).abs() < 1e-6);
        assert_eq!(seen[0].direction, SplitDirection::Horizontal);
    }

    #[test]
    fn pointer_move_returns_the_hooks_do_nothing_too() {
        let boxes = [(0, size(200.0, 100.0))];
        let sp = plain(SplitDirection::Horizontal).with_on_resize(
            RefAny::new(ResizeLog::default()),
            resize_do_nothing as SplitPaneOnResizeCallbackType,
        );
        let (update, changes, _) = press_then_move(sp, &boxes, (100.0, 50.0), (150.0, 50.0));
        assert_eq!(update, Update::DoNothing);
        assert_eq!(css_changes(&changes).len(), 2, "the panes still resize");
    }

    #[test]
    fn pointer_move_fires_the_hook_even_when_the_ratio_did_not_change() {
        let boxes = [(0, size(200.0, 100.0))];
        let mut log = RefAny::new(ResizeLog::default());
        let sp = plain(SplitDirection::Horizontal)
            .with_on_resize(log.clone(), record_resize as SplitPaneOnResizeCallbackType);
        let (_, changes, mut state) = press_then_move(sp, &boxes, (100.0, 50.0), (100.0, 50.0));
        assert_eq!(wrapper(&mut state).inner.ratio, 0.5);
        assert_eq!(
            logged(&mut log).len(),
            1,
            "a zero-delta move still notifies"
        );
        assert_eq!(css_changes(&changes).len(), 2);
    }

    #[test]
    fn pointer_move_without_a_cursor_or_rect_keeps_the_drag_alive() {
        let boxes = [(0, size(200.0, 100.0))];
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let a = sd.clone();
        let (_, _) = drive(a, &boxes, node(0), cursor(100.0, 50.0), |info| {
            on_split_pointer_down(state.clone(), info)
        });
        // No cursor.
        let b = sd.clone();
        let (u1, c1) = drive(b, &boxes, node(0), OptionLogicalPosition::None, |info| {
            on_split_pointer_move(state.clone(), info)
        });
        // No laid-out rect.
        let (u2, c2) = drive(sd, &[], node(0), cursor(150.0, 50.0), |info| {
            on_split_pointer_move(state.clone(), info)
        });
        assert_eq!((u1, u2), (Update::DoNothing, Update::DoNothing));
        assert!(c1.is_empty() && c2.is_empty());
        let mut state = state;
        let w = wrapper(&mut state);
        assert!(
            w.is_dragging,
            "a dropped move event must not cancel the drag"
        );
        assert_eq!(w.inner.ratio, 0.5);
    }

    #[test]
    fn pointer_move_on_a_zero_sized_container_is_a_no_op() {
        let boxes = [(0, size(200.0, 100.0))];
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let a = sd.clone();
        let (_, _) = drive(a, &boxes, node(0), cursor(100.0, 50.0), |info| {
            on_split_pointer_down(state.clone(), info)
        });
        let (update, changes) = drive(
            sd,
            &[(0, size(0.0, 0.0))],
            node(0),
            cursor(0.0, 0.0),
            |info| on_split_pointer_move(state.clone(), info),
        );
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty(), "no division by a zero main size");
        let mut state = state;
        assert_eq!(wrapper(&mut state).inner.ratio, 0.5);
    }

    #[test]
    fn pointer_move_with_a_wrong_typed_payload_is_a_no_op() {
        let (sd, _state) = laid_out(plain(SplitDirection::Horizontal));
        let stranger = RefAny::new([0u8; 3]);
        let (update, changes) = drive(
            sd,
            &[(0, size(200.0, 100.0))],
            node(0),
            cursor(150.0, 50.0),
            |info| on_split_pointer_move(stranger.clone(), info),
        );
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    #[test]
    fn pointer_move_on_a_childless_hit_node_still_tracks_the_ratio() {
        // The handler assumes the hit node is the container. Aim it at a leaf
        // (the divider's DOM node) instead: the CSS writes are skipped, but
        // nothing panics and the ratio bookkeeping still runs.
        let boxes = [(0, size(200.0, 100.0)), (3, size(6.0, 100.0))];
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let a = sd.clone();
        let (_, _) = drive(a, &boxes, node(0), cursor(100.0, 50.0), |info| {
            on_split_pointer_down(state.clone(), info)
        });
        let (update, changes) = drive(sd, &boxes, node(3), cursor(3.0, 50.0), |info| {
            on_split_pointer_move(state.clone(), info)
        });
        assert_eq!(update, Update::DoNothing);
        assert!(
            css_changes(&changes).len() <= 2,
            "at most the two panes may be written"
        );
        let mut state = state;
        assert!(wrapper(&mut state).inner.ratio.is_finite());
    }

    // The NaN cursor / NaN container size cases: see
    // `a_non_finite_move_leaves_the_split_where_it_was` (they used to be pinned
    // here as a known defect - a NaN ratio, flex-grow 0 on both panes).

    #[test]
    fn pointer_move_with_extreme_cursors_stays_inside_the_clamp() {
        let boxes = [(0, size(200.0, 100.0))];
        for x in [
            f32::MAX,
            f32::MIN,
            1.0e30,
            -1.0e30,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            let (_, _, mut state) = press_then_move(
                plain(SplitDirection::Horizontal),
                &boxes,
                (100.0, 50.0),
                (x, 50.0),
            );
            let r = wrapper(&mut state).inner.ratio;
            assert!(
                (MIN_RATIO..=MAX_RATIO).contains(&r),
                "cursor {x} produced ratio {r}"
            );
        }
    }

    #[test]
    fn pointer_move_on_a_huge_container_is_still_a_proportion() {
        let boxes = [(0, size(1.0e9, 100.0))];
        let (_, _, mut state) = press_then_move(
            plain(SplitDirection::Horizontal),
            &boxes,
            (5.0e8, 50.0),
            (7.5e8, 50.0),
        );
        let r = wrapper(&mut state).inner.ratio;
        assert!((r - 0.75).abs() < 1e-4, "expected ~0.75, got {r}");
    }

    #[test]
    fn pointer_move_on_a_sub_pixel_container_does_not_explode() {
        let boxes = [(0, size(f32::MIN_POSITIVE, 100.0))];
        let (_, _, mut state) = press_then_move(
            plain(SplitDirection::Horizontal),
            &boxes,
            (0.0, 50.0),
            (1.0, 50.0),
        );
        // delta / MIN_POSITIVE is astronomically large; the clamp catches it
        // instead of letting a garbage ratio through.
        assert_eq!(wrapper(&mut state).inner.ratio, MAX_RATIO);
    }

    // ==================================================================
    // on_split_pointer_up  (other)
    // ==================================================================

    #[test]
    fn pointer_up_ends_the_drag_and_keeps_the_ratio() {
        let boxes = [(0, size(200.0, 100.0))];
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let a = sd.clone();
        let (_, _) = drive(a, &boxes, node(0), cursor(100.0, 50.0), |info| {
            on_split_pointer_down(state.clone(), info)
        });
        let b = sd.clone();
        let (_, _) = drive(b, &boxes, node(0), cursor(150.0, 50.0), |info| {
            on_split_pointer_move(state.clone(), info)
        });
        let (update, changes) = drive(sd, &boxes, node(0), cursor(150.0, 50.0), |info| {
            on_split_pointer_up(state.clone(), info)
        });
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty(), "release must not rewrite the panes");
        let mut state = state;
        let w = wrapper(&mut state);
        assert!(!w.is_dragging);
        assert_eq!(
            w.inner.ratio,
            tracked(0.5, 50.0, 200.0),
            "the drag result survives the release"
        );
    }

    #[test]
    fn pointer_up_is_idempotent_and_safe_without_a_drag() {
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let a = sd.clone();
        let (u1, _) = drive(a, &[], node_none(), OptionLogicalPosition::None, |info| {
            on_split_pointer_up(state.clone(), info)
        });
        let (u2, _) = drive(sd, &[], node_none(), OptionLogicalPosition::None, |info| {
            on_split_pointer_up(state.clone(), info)
        });
        assert_eq!((u1, u2), (Update::DoNothing, Update::DoNothing));
        let mut state = state;
        let w = wrapper(&mut state);
        assert!(!w.is_dragging);
        assert_eq!(w.inner.ratio, 0.5);
    }

    #[test]
    fn pointer_up_with_a_wrong_typed_payload_is_a_no_op() {
        let (sd, _state) = laid_out(plain(SplitDirection::Horizontal));
        let stranger = RefAny::new("not a split pane".to_string());
        let (update, changes) = drive(sd, &[], node_none(), OptionLogicalPosition::None, |info| {
            on_split_pointer_up(stranger.clone(), info)
        });
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    #[test]
    fn a_released_drag_ignores_further_motion() {
        let boxes = [(0, size(200.0, 100.0))];
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let a = sd.clone();
        let (_, _) = drive(a, &boxes, node(0), cursor(100.0, 50.0), |info| {
            on_split_pointer_down(state.clone(), info)
        });
        let b = sd.clone();
        let (_, _) = drive(b, &boxes, node(0), cursor(150.0, 50.0), |info| {
            on_split_pointer_move(state.clone(), info)
        });
        let c = sd.clone();
        let (_, _) = drive(c, &boxes, node(0), cursor(150.0, 50.0), |info| {
            on_split_pointer_up(state.clone(), info)
        });
        let (update, changes) = drive(sd, &boxes, node(0), cursor(20.0, 50.0), |info| {
            on_split_pointer_move(state.clone(), info)
        });
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty(), "post-release motion must not resize");
        let mut state = state;
        assert_eq!(wrapper(&mut state).inner.ratio, tracked(0.5, 50.0, 200.0));
    }

    // ==================================================================
    // A drag across the app's rebuilds
    // ==================================================================

    /// The split-pane container in a flattened DOM (found by its class).
    fn split_container(data: &[azul_core::dom::NodeData]) -> &azul_core::dom::NodeData {
        data.iter()
            .find(|nd| {
                nd.get_ids_and_classes()
                    .as_ref()
                    .iter()
                    .any(|c| matches!(c, Class(s) if s.as_str() == "__azul-native-split-pane"))
            })
            .expect("a split-pane container")
    }

    /// The state the container's callbacks see - what the next pointer
    /// event reads.
    fn callback_state(container: &azul_core::dom::NodeData) -> SplitPaneStateWrapper {
        let mut r = container.callbacks.as_ref()[0].refany.clone();
        let w = r
            .downcast_ref::<SplitPaneStateWrapper>()
            .expect("split-pane state");
        (*w).clone()
    }

    /// The reconciler's pass over an app rebuild: match `old` to `new` and
    /// carry the matched nodes' states (merge callbacks) across. Returns the
    /// new build's node data as the next frame sees it.
    fn rebuild(old: &StyledDom, new: &StyledDom) -> Vec<azul_core::dom::NodeData> {
        use azul_core::{
            diff::{reconcile_dom, transfer_states},
            dom::NodeData,
            styled_dom::NodeHierarchyItem,
            task::Instant,
            OrderedMap,
        };
        let mut old_data: Vec<NodeData> = old.node_data.as_ref().to_vec();
        let mut new_data: Vec<NodeData> = new.node_data.as_ref().to_vec();
        let old_h: Vec<NodeHierarchyItem> = old.node_hierarchy.as_ref().to_vec();
        let new_h: Vec<NodeHierarchyItem> = new.node_hierarchy.as_ref().to_vec();
        let diff = reconcile_dom(
            &old_data,
            &new_data,
            &old_h,
            &new_h,
            &OrderedMap::default(),
            &OrderedMap::default(),
            DomId::ROOT_ID,
            Instant::now(),
            azul_core::diff::NodeIdentityConfig::default(),
        );
        transfer_states(&mut old_data, &mut new_data, &diff.node_moves);
        new_data
    }

    /// The app's page: a caption the app rewrites on every callback, and the
    /// split pane at the ratio the app stores.
    fn app_dom(ratio: f32, caption: &str) -> StyledDom {
        StyledDom::create_from_dom(
            Dom::create_body()
                .with_child(Dom::create_div().with_child(
                    Dom::create_text_do_not_use_without_block_level_wrapper(caption),
                ))
                .with_child(plain(SplitDirection::Horizontal).with_ratio(ratio).dom()),
        )
    }

    /// Device bug (AzWidgets, 2026-09-28: the splitter is "pretty much
    /// unusable"): the demo's `on_resize` returns `RefreshDom`, like every
    /// callback there, so the FIRST move of a drag rebuilds the app's DOM -
    /// and the rebuilt split pane starts idle, at the ratio the app built it
    /// with. The second move found no drag in flight and the divider snapped
    /// back. The reconciler matches the old container to the new one; the
    /// drag has to survive that, the way a slider's does
    /// (`merge_slider_state`).
    #[test]
    fn a_divider_drag_survives_the_rebuild_its_on_resize_asks_for() {
        // Frame 1: a press on the divider at x = 100 and one move, to 0.7.
        let old = app_dom(0.5, "callbacks: 0");
        {
            let mut r = split_container(old.node_data.as_ref()).callbacks.as_ref()[0]
                .refany
                .clone();
            let mut w = r
                .downcast_mut::<SplitPaneStateWrapper>()
                .expect("split-pane state");
            w.is_dragging = true;
            w.drag_start_px = 100.0;
            w.ratio_at_drag_start = 0.5;
            w.inner.ratio = 0.7;
        }
        // Frame 2: the app rebuilt everything, the split pane at the ratio
        // it was built with.
        let new = app_dom(0.5, "callbacks: 1");

        let new_data = rebuild(&old, &new);
        let after = callback_state(split_container(&new_data));
        assert!(
            after.is_dragging,
            "the drag must survive the rebuild - the next move must still resize"
        );
        assert_eq!(after.drag_start_px, 100.0, "the drag keeps its anchor");
        assert_eq!(after.ratio_at_drag_start, 0.5);
        assert_eq!(
            after.inner.ratio, 0.7,
            "mid-drag the pointer's ratio wins over the one the app rebuilt with"
        );
    }

    /// Once the pointer is up the app's ratio is the truth again, as for any
    /// controlled widget: an idle split pane takes the rebuilt ratio.
    #[test]
    fn an_idle_split_pane_takes_the_ratio_the_app_rebuilds_it_with() {
        let old = app_dom(0.5, "callbacks: 0");
        {
            let mut r = split_container(old.node_data.as_ref()).callbacks.as_ref()[0]
                .refany
                .clone();
            let mut w = r
                .downcast_mut::<SplitPaneStateWrapper>()
                .expect("split-pane state");
            w.inner.ratio = 0.7;
        }
        let new = app_dom(0.3, "callbacks: 1");

        let new_data = rebuild(&old, &new);
        let after = callback_state(split_container(&new_data));
        assert!(!after.is_dragging);
        assert_eq!(
            after.inner.ratio, 0.3,
            "idle: the app's rebuilt ratio is kept"
        );
    }

    // ==================================================================
    // A drag holds the pointer
    // ==================================================================

    /// The window with the primary button held.
    fn button_held() -> FullWindowState {
        let mut ws = FullWindowState::default();
        ws.mouse_state.left_down = true;
        ws
    }

    /// The callback `dom`'s container registered for `filter`, the way the
    /// dispatcher runs it.
    fn registered(dom: &Dom, filter: EventFilter) -> crate::callbacks::Callback {
        let core = dom
            .root
            .callbacks
            .as_ref()
            .iter()
            .find(|c| c.event == filter)
            .unwrap_or_else(|| panic!("no {filter:?} callback on the container"))
            .callback
            .clone();
        crate::callbacks::Callback::from_core(core)
    }

    /// Device bug (AzWidgets, 2026-09-28): the first pixels of every drag
    /// leave the 6px divider (it follows the cursor only after the relayout
    /// the move asks for), and every event bubbles to the container - the
    /// divider's `MouseLeave` too. It was wired to end the drag, so the
    /// divider followed the cursor for a move or two and stopped. With the
    /// button still held, a leave must not end the drag: the press holds
    /// the pointer until the release.
    #[test]
    fn a_drag_that_leaves_the_divider_keeps_resizing_until_the_release() {
        let boxes = [(0, size(200.0, 100.0))];
        let dom = plain(SplitDirection::Horizontal).dom();
        let leave = registered(&dom, EventFilter::Hover(HoverEventFilter::MouseLeave));
        let state = dom.root.callbacks.as_ref()[0].refany.clone();
        let sd = StyledDom::create_from_dom(dom);

        let (_, _) = drive_in(
            button_held(),
            sd.clone(),
            &boxes,
            node(0),
            cursor(100.0, 50.0),
            |info| on_split_pointer_down(state.clone(), info),
        );
        // The divider's leave, bubbled to the container: the button is held.
        let (_, _) = drive_in(
            button_held(),
            sd.clone(),
            &boxes,
            node(0),
            cursor(104.0, 50.0),
            |info| leave.invoke(state.clone(), info),
        );
        let (_, changes) = drive_in(
            button_held(),
            sd,
            &boxes,
            node(0),
            cursor(150.0, 50.0),
            |info| on_split_pointer_move(state.clone(), info),
        );

        let mut state = state;
        let w = wrapper(&mut state);
        assert!(
            w.is_dragging,
            "a leave with the button held ended the drag"
        );
        assert!(
            w.inner.ratio > 0.7,
            "the move after the leave must still move the divider, ratio is {}",
            w.inner.ratio
        );
        assert_eq!(
            css_changes(&changes).len(),
            2,
            "the move after the leave must still resize both panes"
        );
    }

    /// A leave that comes after the button went up - a release that never
    /// reached the container - does end the drag, so a lost release cannot
    /// leave the divider stuck to a hovering cursor.
    #[test]
    fn a_leave_after_a_lost_release_ends_the_drag() {
        let boxes = [(0, size(200.0, 100.0))];
        let dom = plain(SplitDirection::Horizontal).dom();
        let leave = registered(&dom, EventFilter::Hover(HoverEventFilter::MouseLeave));
        let state = dom.root.callbacks.as_ref()[0].refany.clone();
        let sd = StyledDom::create_from_dom(dom);

        let (_, _) = drive_in(
            button_held(),
            sd.clone(),
            &boxes,
            node(0),
            cursor(100.0, 50.0),
            |info| on_split_pointer_down(state.clone(), info),
        );
        let (_, _) = drive(sd, &boxes, node(0), cursor(250.0, 50.0), |info| {
            leave.invoke(state.clone(), info)
        });
        let mut state = state;
        assert!(!wrapper(&mut state).is_dragging);
    }

    /// The press that grabs the divider CAPTURES the pointer for the
    /// container (W3C `setPointerCapture`): the moves and the release go to
    /// it wherever the cursor is - past the pane's edge, over another
    /// widget - until the release. Without it a drag outside the split pane
    /// stopped moving the divider and its release was never seen.
    #[test]
    fn a_press_on_the_divider_captures_the_pointer_for_the_split_pane() {
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let (_, changes) = drive_in(
            button_held(),
            sd,
            &[(0, size(200.0, 100.0))],
            node(0),
            cursor(100.0, 50.0),
            |info| on_split_pointer_down(state.clone(), info),
        );
        assert!(
            changes.iter().any(
                |c| matches!(c, CallbackChange::CapturePointer { node: n, .. } if *n == node(0))
            ),
            "the grab must capture the pointer for the container: {changes:?}"
        );
    }

    // ==================================================================
    // The keyboard's handle: the divider
    // ==================================================================

    /// The window with `key` going down while `held` are held.
    fn key_down(
        key: azul_core::window::VirtualKeyCode,
        held: &[azul_core::window::VirtualKeyCode],
    ) -> FullWindowState {
        let mut ws = FullWindowState::default();
        ws.keyboard_state.current_virtual_keycode = Some(key).into();
        let mut pressed: Vec<azul_core::window::VirtualKeyCode> = held.to_vec();
        pressed.push(key);
        ws.keyboard_state.pressed_virtual_keycodes = pressed.into();
        ws
    }

    /// Presses `key` (with `held`) on the divider (node 3 of the flattened
    /// `[container 0, pane 1 > user 2, divider 3 > sash 4, pane 5 > user 6]`) through
    /// the key handler the divider registered. Returns the handler's update
    /// and changes.
    fn press_key_on_divider(
        sp: SplitPane,
        key: azul_core::window::VirtualKeyCode,
        held: &[azul_core::window::VirtualKeyCode],
    ) -> (Update, Vec<CallbackChange>, RefAny) {
        let dom = sp.dom();
        let registered_key = child(&dom, 1)
            .root
            .callbacks
            .as_ref()
            .iter()
            .find(|c| {
                c.event
                    == EventFilter::Focus(azul_core::events::FocusEventFilter::VirtualKeyDown)
            })
            .expect("the divider has no key handler, so the keyboard cannot move the split")
            .clone();
        let state = registered_key.refany.clone();
        let handler = crate::callbacks::Callback::from_core(registered_key.callback.clone());
        let sd = StyledDom::create_from_dom(dom);
        let boxes = [(0, size(200.0, 100.0)), (3, size(6.0, 100.0))];
        let (update, changes) = drive_in(
            key_down(key, held),
            sd,
            &boxes,
            node(3),
            OptionLogicalPosition::None,
            |info| handler.invoke(state.clone(), info),
        );
        (update, changes, state)
    }

    fn prevented(changes: &[CallbackChange]) -> bool {
        changes
            .iter()
            .any(|c| matches!(c, CallbackChange::PreventDefault))
    }

    /// The APG window splitter: the DIVIDER is the focusable separator - a
    /// tab stop of its own, the splitter role (`Grip`, which the a11y tree
    /// maps to a splitter), a name and its position as the value. The
    /// container holds both panes' content and is no stop and no splitter:
    /// a separator's children are presentational, so the role on the
    /// container hid the panes from a screen reader.
    #[test]
    fn the_divider_is_the_split_panes_focusable_separator() {
        let dom = plain(SplitDirection::Horizontal).with_ratio(0.25).dom();
        let divider = child(&dom, 1);
        assert_eq!(
            divider.root.get_tab_index(),
            Some(TabIndex::Auto),
            "the divider is not a tab stop"
        );
        let a11y = divider
            .root
            .get_accessibility_info()
            .expect("the divider carries no accessibility info");
        assert_eq!(a11y.role, azul_core::a11y::AccessibilityRole::Grip);
        assert!(
            a11y.accessibility_name.clone().into_option().is_some(),
            "the separator needs a name"
        );
        assert_eq!(
            a11y.accessibility_value
                .clone()
                .into_option()
                .map(|v| v.as_str().to_string()),
            Some("25".to_string()),
            "the separator's value is the first pane's share, in percent"
        );

        assert!(dom.root.get_tab_index().is_none(), "the container is a tab stop");
        assert_ne!(
            dom.root.get_accessibility_info().map(|a| a.role),
            Some(azul_core::a11y::AccessibilityRole::Grip),
            "the container must not be the splitter"
        );
    }

    /// Left / Right move a side-by-side divider by 1% (10% with Ctrl),
    /// Home / End to the ends of the clamp; both panes follow, the app hears
    /// of it through `on_resize`, and the key does nothing else.
    #[test]
    fn the_arrow_keys_move_a_focused_divider() {
        use azul_core::window::VirtualKeyCode as K;

        let mut log = RefAny::new(ResizeLog::default());
        let sp = plain(SplitDirection::Horizontal)
            .with_ratio(0.5)
            .with_on_resize(log.clone(), record_resize as SplitPaneOnResizeCallbackType);
        let (update, changes, mut state) = press_key_on_divider(sp, K::Right, &[]);
        let r = wrapper(&mut state).inner.ratio;
        assert!((r - 0.51).abs() < 1e-6, "Right: 0.5 -> {r}, expected 0.51");
        let writes = css_changes(&changes);
        assert_eq!(writes.len(), 2, "both panes follow the key: {changes:?}");
        assert_eq!(writes[0].0, NodeId::new(1), "the first pane");
        assert!((writes[0].1 - 0.51).abs() < 2e-3);
        assert_eq!(writes[1].0, NodeId::new(5), "the second pane");
        assert!((writes[1].1 - 0.49).abs() < 2e-3);
        assert!(prevented(&changes), "the arrow must not also move the focus or scroll");
        assert_eq!(update, Update::RefreshDom, "on_resize's update is returned");
        assert_eq!(logged(&mut log).len(), 1);

        let (_, _, mut state) =
            press_key_on_divider(plain(SplitDirection::Horizontal), K::Left, &[]);
        let r = wrapper(&mut state).inner.ratio;
        assert!((r - 0.49).abs() < 1e-6, "Left: 0.5 -> {r}");

        // The coarse step is the platform's PRIMARY modifier's (Cmd on a
        // Mac, Ctrl elsewhere); the other command key is no modifier of the
        // divider's (DEDUP_WIDGETS_API F9).
        let (primary, other) = crate::widgets::roving::test_support::command_keys();
        let (_, _, mut state) =
            press_key_on_divider(plain(SplitDirection::Horizontal), K::Right, &[primary]);
        let r = wrapper(&mut state).inner.ratio;
        assert!((r - 0.6).abs() < 1e-6, "{primary:?}+Right: 0.5 -> {r}");
        let (_, _, mut state) =
            press_key_on_divider(plain(SplitDirection::Horizontal), K::Right, &[other]);
        let r = wrapper(&mut state).inner.ratio;
        assert!((r - 0.51).abs() < 1e-6, "{other:?}+Right is a fine step: 0.5 -> {r}");

        let (_, _, mut state) =
            press_key_on_divider(plain(SplitDirection::Horizontal), K::Home, &[]);
        assert_eq!(wrapper(&mut state).inner.ratio, MIN_RATIO);
        let (_, _, mut state) =
            press_key_on_divider(plain(SplitDirection::Horizontal), K::End, &[]);
        assert_eq!(wrapper(&mut state).inner.ratio, MAX_RATIO);
    }

    /// A stacked split moves on Up / Down; Left / Right are not its keys and
    /// are left to the rest of the app (spatial navigation).
    #[test]
    fn a_stacked_divider_moves_on_up_and_down_only() {
        use azul_core::window::VirtualKeyCode as K;

        let (_, changes, mut state) =
            press_key_on_divider(plain(SplitDirection::Vertical), K::Down, &[]);
        let r = wrapper(&mut state).inner.ratio;
        assert!((r - 0.51).abs() < 1e-6, "Down: 0.5 -> {r}");
        assert!(prevented(&changes));

        let (update, changes, mut state) =
            press_key_on_divider(plain(SplitDirection::Vertical), K::Right, &[]);
        assert_eq!(wrapper(&mut state).inner.ratio, 0.5);
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty(), "a key that is not the split's is left alone: {changes:?}");
    }

    // ==================================================================
    // The divider tracks the cursor
    // ==================================================================

    /// Where the divider's centre is along the main axis at `ratio`, the way
    /// the layout places it: the first pane is `ratio` of the space the two
    /// panes share (the container LESS the fixed divider), then half the
    /// divider.
    fn laid_out_divider_centre(ratio: f32, main: f32) -> f32 {
        let thickness = DIVIDER_THICKNESS as f32;
        ratio * (main - thickness) + thickness / 2.0
    }

    /// The divider stays under the cursor that drags it. The panes share the
    /// container's main size less the divider's thickness, so a ratio step
    /// of `delta / container` moved the divider by `delta * (W - 6) / W`: it
    /// slid out from under the cursor, 3% of the travel on a 200px pane.
    #[test]
    fn the_divider_stays_under_the_cursor_that_drags_it() {
        let boxes = [(0, size(200.0, 100.0))];
        for to in [150.0_f32, 60.0, 180.0] {
            let (_, _, mut state) = press_then_move(
                plain(SplitDirection::Horizontal),
                &boxes,
                (100.0, 50.0),
                (to, 50.0),
            );
            let centre = laid_out_divider_centre(wrapper(&mut state).inner.ratio, 200.0);
            assert!(
                (centre - to).abs() < 1e-3,
                "the cursor went to {to}, the divider's centre to {centre}"
            );
        }
    }

    /// The grab zone is centred on the divider as it is laid out - off the
    /// middle too, where `ratio * container` missed its centre by up to
    /// half the divider.
    #[test]
    fn the_grab_zone_is_centred_on_an_off_centre_divider() {
        for (ratio, x) in [(0.25_f32, 60.0_f32), (0.75, 139.5)] {
            let centre = laid_out_divider_centre(ratio, 200.0);
            assert!((x - centre).abs() <= GRAB_THRESHOLD, "fixture: {x} vs {centre}");
            let (sd, state) = laid_out(plain(SplitDirection::Horizontal).with_ratio(ratio));
            let (_, _) = drive(
                sd,
                &[(0, size(200.0, 100.0))],
                node(0),
                cursor(x, 50.0),
                |info| on_split_pointer_down(state.clone(), info),
            );
            let mut state = state;
            assert!(
                wrapper(&mut state).is_dragging,
                "ratio {ratio}: a press at {x}, {} from the divider's centre, missed it",
                (x - centre).abs()
            );
        }
    }

    /// A non-finite cursor or container size mid-drag leaves the split where
    /// it was: `clamp` passes NaN through, and a NaN ratio wrote
    /// `flex-grow: 0` on BOTH panes - an invisible split.
    #[test]
    fn a_non_finite_move_leaves_the_split_where_it_was() {
        let boxes = [(0, size(200.0, 100.0))];
        let (_, changes, mut state) = press_then_move(
            plain(SplitDirection::Horizontal),
            &boxes,
            (100.0, 50.0),
            (f32::NAN, 50.0),
        );
        let w = wrapper(&mut state);
        assert_eq!(w.inner.ratio, 0.5, "a NaN cursor moved the split");
        assert!(w.is_dragging, "a NaN cursor must not end the drag either");
        assert!(css_changes(&changes).is_empty(), "{changes:?}");

        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let (_, _) = drive(sd.clone(), &boxes, node(0), cursor(100.0, 50.0), |info| {
            on_split_pointer_down(state.clone(), info)
        });
        let (_, changes) = drive(
            sd,
            &[(0, size(f32::NAN, 100.0))],
            node(0),
            cursor(150.0, 50.0),
            |info| on_split_pointer_move(state.clone(), info),
        );
        let mut state = state;
        assert_eq!(
            wrapper(&mut state).inner.ratio,
            0.5,
            "a NaN container size moved the split"
        );
        assert!(css_changes(&changes).is_empty(), "{changes:?}");
    }

    // ==================================================================
    // The grab area
    // ==================================================================

    /// The visible divider is a thin 6px bar, but a press grabs it up to
    /// `GRAB_THRESHOLD` px either side of its centre - and only the bar
    /// showed the resize cursor, so two thirds of the grab zone looked like
    /// plain pane content. The divider carries a transparent SASH exactly as
    /// wide as the grab zone, centred on it, with the resize cursor, laid
    /// over the panes' edges without taking their space.
    #[test]
    fn the_grab_area_reaches_past_the_thin_visible_line() {
        use azul_css::props::layout::LayoutPosition;

        for dir in BOTH_DIRECTIONS {
            let dom = plain(dir).dom();
            let divider = child(&dom, 1);
            assert!(
                inline_properties(divider).iter().any(|p| matches!(
                    p,
                    CssProperty::Position(v) if v.get_property() == Some(&LayoutPosition::Relative)
                )),
                "{dir:?}: the divider must be the sash's containing block"
            );
            assert_eq!(
                divider.children.as_ref().len(),
                1,
                "{dir:?}: the divider has no grab area wider than itself"
            );
            let sash = inline_properties(child(divider, 0));
            let position = sash.iter().find_map(|p| match p {
                CssProperty::Position(v) => v.get_property().copied(),
                _ => None,
            });
            assert_eq!(
                position,
                Some(LayoutPosition::Absolute),
                "{dir:?}: the sash must take no layout space"
            );
            let sash_cursor = sash.iter().find_map(|p| match p {
                CssProperty::Cursor(c) => c.get_property().copied(),
                _ => None,
            });
            assert_eq!(
                sash_cursor,
                cursor_style(&divider_style(dir)),
                "{dir:?}: the whole grab area shows the resize cursor"
            );
            let (extent, offset) = match dir {
                SplitDirection::Horizontal => (
                    sash.iter().find_map(|p| match p {
                        CssProperty::Width(w) => match w.get_property() {
                            Some(LayoutWidth::Px(pv)) => Some(px(*pv)),
                            _ => None,
                        },
                        _ => None,
                    }),
                    sash.iter().find_map(|p| match p {
                        CssProperty::Left(l) => l.get_property().map(|l| px(l.inner)),
                        _ => None,
                    }),
                ),
                SplitDirection::Vertical => (
                    sash.iter().find_map(|p| match p {
                        CssProperty::Height(h) => match h.get_property() {
                            Some(LayoutHeight::Px(pv)) => Some(px(*pv)),
                            _ => None,
                        },
                        _ => None,
                    }),
                    sash.iter().find_map(|p| match p {
                        CssProperty::Top(t) => t.get_property().map(|t| px(t.inner)),
                        _ => None,
                    }),
                ),
            };
            assert_eq!(
                extent,
                Some(2.0 * GRAB_THRESHOLD),
                "{dir:?}: the sash is exactly the grab zone"
            );
            assert_eq!(
                offset,
                Some(DIVIDER_THICKNESS as f32 / 2.0 - GRAB_THRESHOLD),
                "{dir:?}: the sash is centred on the divider"
            );
        }
    }

    /// A press on a pane (not the divider) is the pane's: nothing captured.
    #[test]
    fn a_press_beside_the_divider_captures_nothing() {
        let (sd, state) = laid_out(plain(SplitDirection::Horizontal));
        let (_, changes) = drive_in(
            button_held(),
            sd,
            &[(0, size(200.0, 100.0))],
            node(0),
            cursor(10.0, 50.0),
            |info| on_split_pointer_down(state.clone(), info),
        );
        assert!(changes.is_empty(), "{changes:?}");
    }
}

#[cfg(test)]
mod theme_tests {
    //! The split pane's theme is a DOM-level choice: the divider - the only
    //! part with a look of its own - is built from the skin of the theme the
    //! pane carries, flat by default. Its geometry (the thickness the drag
    //! arithmetic relies on) is the same in every theme.

    use azul_core::dom::Dom;
    use azul_css::{
        dynamic_selector::PseudoStateType,
        props::{
            basic::color::ColorU,
            property::{CssProperty, CssPropertyType},
        },
    };

    use super::*;
    use crate::widgets::themes::{flora, theme_checks as tc, OptionUiTheme, UiTheme};

    const FLAT: &str = "__azul-theme-flat";
    const FLORA: &str = "__azul-theme-flora";

    fn split(dir: SplitDirection, theme: Option<UiTheme>) -> Dom {
        let sp = SplitPane::create(dir, Dom::create_div(), Dom::create_div());
        match theme {
            Some(t) => sp.with_theme(t).dom(),
            None => sp.dom(),
        }
    }

    fn divider(dom: &Dom) -> &Dom {
        &dom.children.as_ref()[1]
    }

    fn edge_color(node: &Dom, ty: CssPropertyType, dark: bool) -> Option<ColorU> {
        tc::resolve(node, ty, dark, None).as_ref().and_then(tc::border_color)
    }

    #[test]
    fn a_split_pane_without_a_theme_follows_the_app_theme_flat_by_default() {
        let sp = SplitPane::create(SplitDirection::Horizontal, Dom::create_div(), Dom::create_div());
        assert_eq!(sp.theme, OptionUiTheme::None);
        assert!(tc::has_class(&split(SplitDirection::Horizontal, None), FLAT));
        let dom = {
            let _app = azul_core::app_theme::ThemeScope::enter(AzString::from_const_str("flora"));
            split(SplitDirection::Horizontal, None)
        };
        assert!(tc::has_class(&dom, FLORA), "built for flora, it is flora's");
        assert!(!tc::has_class(&dom, FLAT));
    }

    #[test]
    fn set_theme_and_with_theme_agree() {
        let mut a =
            SplitPane::create(SplitDirection::Vertical, Dom::create_div(), Dom::create_div());
        a.set_theme(UiTheme::Flora);
        assert_eq!(a.theme, OptionUiTheme::Some(UiTheme::Flora));
        let b = SplitPane::create(SplitDirection::Vertical, Dom::create_div(), Dom::create_div())
            .with_theme(UiTheme::Flora);
        assert_eq!(b.theme, a.theme);
    }

    #[test]
    fn a_flat_divider_keeps_its_grey_bar_and_the_desktop_separator_in_the_dark() {
        let dom = split(SplitDirection::Horizontal, Some(UiTheme::Flat));
        let d = divider(&dom);
        assert_eq!(
            tc::background(d, false).and_then(|p| tc::bg_color(&p)),
            Some(ColorU::rgb(173, 181, 189))
        );
        assert_eq!(
            tc::background(d, true).map(|p| tc::bg_layers(&p)),
            Some(alloc::vec![azul_css::props::style::StyleBackgroundContent::SystemColor(
                azul_css::props::basic::color::SystemColorRef::Separator
            )])
        );
    }

    #[test]
    fn a_flora_divider_is_a_channel_between_two_hairlines() {
        for (dir, sides) in [
            (
                SplitDirection::Horizontal,
                [CssPropertyType::BorderLeftColor, CssPropertyType::BorderRightColor],
            ),
            (
                SplitDirection::Vertical,
                [CssPropertyType::BorderTopColor, CssPropertyType::BorderBottomColor],
            ),
        ] {
            let dom = split(dir, Some(UiTheme::Flora));
            assert!(tc::has_class(&dom, FLORA));
            let d = divider(&dom);
            assert_eq!(
                tc::background(d, false).and_then(|p| tc::bg_color(&p)),
                Some(flora::LIGHT_STRIP),
                "{dir:?}"
            );
            assert_eq!(
                tc::background(d, true).and_then(|p| tc::bg_color(&p)),
                Some(flora::DARK_STRIP),
                "{dir:?}"
            );
            for side in sides {
                assert_eq!(edge_color(d, side, false), Some(flora::LIGHT_BD), "{dir:?} {side:?}");
                assert_eq!(edge_color(d, side, true), Some(flora::DARK_BD), "{dir:?} {side:?}");
            }
        }
    }

    #[test]
    fn the_divider_keeps_its_thickness_in_every_theme() {
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let d = split(SplitDirection::Horizontal, Some(theme));
            let d = divider(&d);
            assert_eq!(
                tc::resolve(d, CssPropertyType::Width, false, None),
                Some(CssProperty::const_width(LayoutWidth::const_px(DIVIDER_THICKNESS))),
                "{theme:?}"
            );
        }
        // Flora's hairlines sit INSIDE the bar, so the drag arithmetic's
        // thickness is still the rendered one.
        let dom = split(SplitDirection::Horizontal, Some(UiTheme::Flora));
        assert_eq!(
            tc::resolve(divider(&dom), CssPropertyType::BoxSizing, false, None),
            Some(CssProperty::const_box_sizing(
                azul_css::props::layout::LayoutBoxSizing::BorderBox
            ))
        );
    }

    #[test]
    fn the_divider_shows_a_focus_ring_in_every_theme_and_mode() {
        for dir in [SplitDirection::Horizontal, SplitDirection::Vertical] {
            for theme in [UiTheme::Flat, UiTheme::Flora] {
                let dom = split(dir, Some(theme));
                let d = divider(&dom);
                assert!(tc::has_focus_ring(d, false), "{dir:?} {theme:?}: light");
                assert!(tc::has_focus_ring(d, true), "{dir:?} {theme:?}: dark");
                tc::assert_theme_invariants(&format!("split_pane {dir:?} {theme:?}"), &dom);
            }
        }
        let dom = split(SplitDirection::Horizontal, Some(UiTheme::Flora));
        assert_eq!(tc::focus_ring_color(divider(&dom), false), Some(flora::LIGHT_ACC));
        assert_eq!(tc::focus_ring_color(divider(&dom), true), Some(flora::DARK_GLOW));
        // Flat lights the whole bar in the ring colour, so a thin divider still
        // reads as focused.
        let dom = split(SplitDirection::Horizontal, Some(UiTheme::Flat));
        let focus = Some(PseudoStateType::Focus);
        let lit = |dark: bool| {
            tc::resolve(divider(&dom), CssPropertyType::BackgroundContent, dark, focus)
                .and_then(|p| tc::bg_color(&p))
        };
        assert_eq!(lit(false), Some(crate::widgets::themes::flat::FIELD_RING));
        assert_eq!(lit(true), Some(crate::widgets::themes::flat::DARK_ACC));
    }

    #[test]
    fn the_theme_changes_the_look_not_the_accessibility_tree() {
        for dir in [SplitDirection::Horizontal, SplitDirection::Vertical] {
            let flat = split(dir, Some(UiTheme::Flat));
            let flora_dom = split(dir, Some(UiTheme::Flora));
            assert_eq!(tc::a11y_outline(&flat).len(), 1, "the divider");
            assert_eq!(tc::a11y_outline(&flat), tc::a11y_outline(&flora_dom));
        }
    }
}

#[cfg(test)]
mod base_and_skin_tests {
    //! R5: a split pane's structure is its base, declared once for every app
    //! theme - never inside a `@theme(<name>)` block.

    use azul_core::dom::Dom;

    use super::{SplitDirection, SplitPane};
    use crate::widgets::themes::{
        theme_blocks::checks::{under, BOTH},
        theme_checks::assert_structure_is_shared,
    };

    #[test]
    fn a_split_pane_declares_its_structure_once_for_every_theme() {
        for t in BOTH {
            for dir in [SplitDirection::Horizontal, SplitDirection::Vertical] {
                let dom = under(t, || {
                    SplitPane::create(dir, Dom::create_div(), Dom::create_div()).dom()
                });
                assert_structure_is_shared(
                    &format!("split pane {dir:?} built for {}", t.name()),
                    &dom,
                    &[],
                );
            }
        }
    }
}
