//! Dialog widget — HTML `<dialog>` semantics on a `<transient-window>`.
//!
//! A dialog is a real OS window drawn from a subtree of the app's one DOM
//! (see `azul_core::transient`), so it sits in the TOP LAYER by construction:
//! above everything in its parent, never clipped by an `overflow: hidden`
//! ancestor.
//!
//! | HTML                                   | here                                                    |
//! |----------------------------------------|---------------------------------------------------------|
//! | `<dialog open>`, `show()`              | [`Dialog::with_open`], [`Dialog::show`]                 |
//! | `showModal()`                          | [`Dialog::show_modal`] (`with_open` + `with_modal`)     |
//! | `<button commandfor command=show-modal>` | [`Dialog::with_invoker`]: clicking it shows the dialog |
//! | `close(returnValue)`                   | [`Dialog::close_from`] from a control inside it         |
//! | `requestClose(returnValue)`            | [`Dialog::request_close_from`] (`cancel` first)         |
//! | `returnValue`                          | [`DialogState::return_value`]                           |
//! | `cancel` event (cancelable)            | [`Dialog::with_on_cancel`]; `info.prevent_default()` keeps it open |
//! | `close` event                          | [`Dialog::with_on_close`]                               |
//! | `closedby="any\|closerequest\|none"`    | [`DialogClosedBy`]                                      |
//! | `::backdrop`                           | none: a modal dialog lies over an inert parent                     |
//! | `role=dialog` + name                   | the panel: `AccessibilityRole::Dialog`, named by the title |
//!
//! ## How the pieces map onto the transient-window machinery
//!
//! - **Open / closed.** The dialog is open while its `<transient-window>` is: the app's `open`
//!   (declarative, like the attribute) or a click on the invoker
//!   (`set_transient_window_open`). The widget keeps NO open flag of its own: it asks the engine
//!   ([`CallbackInfo::is_transient_window_open`]). A private flag in a callback payload is what
//!   made the old popover impossible to close - the app's rebuild re-minted it as "closed" while
//!   the panel stayed visible.
//! - **Modal.** `anchor="dialog"`: a borderless window that belongs to its parent - centred over
//!   it, above it, moving with it, sized to the panel (so it may be bigger than the parent). The
//!   panel is the whole of it: it draws the title row and the "x", the system draws nothing. The
//!   parent is inert: the shell drops a press in it while the dialog is open, and the dialog's
//!   window holds the keyboard (it is the key window; X11 forwards the parent's keys to it).
//! - **Too tall for the screen.** The window is never taller than the screen's work area. The
//!   title row stays at the top and a last row of buttons at the bottom ([`keep_buttons_in_sight`]);
//!   what is between them scrolls.
//! - **Non-modal.** A popup below the invoker (or at `with_anchor`).
//! - **Escape (close request).** The engine leaves Escape to the dialog (`TransientDismiss::None`
//!   / `OutsideOnly`). The dialog's window root answers it: `cancel` runs first, and unless the
//!   app prevented it, the dialog closes. `closedby="none"` ignores Escape.
//! - **Light dismiss (`closedby="any"`).** A non-modal dialog closes on a press outside or when
//!   its window loses focus - that is the engine's (`OutsideOnly`), and it is not cancelable
//!   (neither is an HTML popover's). A modal dialog has no backdrop to press: like any desktop's
//!   modal dialog it closes by a request (Escape, its close box) or its own buttons.
//! - **Focus.** The engine autofocuses the dialog's `autofocus` control, else its first tab stop,
//!   and hands focus back to wherever it was (the invoker) when the dialog closes. The close
//!   button is LAST in tree order, so it is not what gets focus first.
//! - **State across rebuilds.** The wrapper carries the dialog's state (`DialogData`) as its
//!   dataset with a merge callback, so the return value survives the app's rebuilds; the app's
//!   new callbacks and `closedby` are adopted on every build.
//!
//! [`crate::widgets::popover::Popover`] and [`crate::widgets::modal::Modal`] are front-ends over
//! the same core ([`build_dialog`]).
//!
//! Key types: [`Dialog`], [`DialogState`], [`DialogClosedBy`], [`DialogOnCancel`],
//! [`DialogOnClose`].

use alloc::vec::Vec;

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole},
    callbacks::Update,
    dom::{
        AttributeType, ComponentEventFilter, DatasetMergeCallback, Dom, DomNodeId, DomVec,
        EventFilter, HoverEventFilter, WindowEventFilter, IdOrClass, IdOrClass::Class,
        IdOrClassVec, NodeData, NodeType, OptionDom, TabIndex,
    },
    refany::{OptionRefAny, RefAny},
    transient::{TransientAnchor, TransientDismiss, TransientWindowConfig},
    window::VirtualKeyCode,
};
use azul_css::{
    css::{CssDeclaration, CssPathSelector},
    dynamic_selector::{
        CssPropertyWithConditions, CssPropertyWithConditionsVec, OptionCssPropertyWithConditionsVec,
    },
    props::{
        basic::{
            color::ColorU,
            font::{StyleFontFamily, StyleFontFamilyVec},
            PixelValue, StyleFontSize,
        },
        layout::{
            LayoutAlignItems, LayoutBoxSizing, LayoutDisplay, LayoutFlexDirection, LayoutFlexGrow,
            LayoutFlexShrink, LayoutHeight, LayoutJustifyContent, LayoutLeft, LayoutMarginLeft,
            LayoutMarginRight, LayoutMaxWidth, LayoutMinHeight, LayoutMinWidth, LayoutOverflow,
            LayoutPaddingBottom, LayoutPaddingLeft, LayoutPaddingRight, LayoutPaddingTop,
            LayoutPosition, LayoutRight, LayoutTop, LayoutWidth,
        },
        property::{CssProperty, *},
        style::{
            BorderStyle, LayoutBorderBottomWidth, LayoutBorderLeftWidth, LayoutBorderRightWidth,
            LayoutBorderTopWidth, StyleBackgroundContent, StyleBackgroundContentVec,
            StyleBorderBottomColor, StyleBorderBottomLeftRadius, StyleBorderBottomRightRadius,
            StyleBorderBottomStyle, StyleBorderLeftColor, StyleBorderLeftStyle,
            StyleBorderRightColor, StyleBorderRightStyle, StyleBorderTopColor,
            StyleBorderTopLeftRadius, StyleBorderTopRightRadius, StyleBorderTopStyle, StyleCursor,
            StyleTextAlign, StyleTextColor, StyleUserSelect,
        },
    },
    AzString,
};

use crate::{
    callbacks::{Callback, CallbackInfo},
    widgets::{
        modal::{ModalOnClose, ModalState, OptionModalOnClose},
        popover::{OptionPopoverOnToggle, PopoverOnToggle, PopoverState},
        themes::{style_kit, system_palette, OptionUiTheme, UiTheme},
    },
};

// ---- classes ----
const DIALOG_CLASS: &str = "__azul-native-dialog";
const DIALOG_INVOKER_CLASS: &str = "__azul-native-dialog-invoker";
const DIALOG_WINDOW_CLASS: &str = "__azul-native-dialog-window";
const DIALOG_PANEL_CLASS: &str = "__azul-native-dialog-panel";
pub(crate) const DIALOG_TITLE_CLASS: &str = "__azul-native-dialog-title";
/// The row that stands in for the title of a dialog without one.
pub(crate) const DIALOG_CLOSE_ROW_CLASS: &str = "__azul-native-dialog-close-row";
pub(crate) const DIALOG_CONTENT_CLASS: &str = "__azul-native-dialog-content";
/// The last row of buttons, which stays in sight while the content scrolls.
const DIALOG_BUTTONS_CLASS: &str = "__azul-native-dialog-buttons";
/// The inline CSS a paragraph that is the whole content gets: no margin above or below it, the panel's padding is the room round it.
pub(crate) const DIALOG_CONTENT_EDGES_CSS: &str = "margin-top: 0px; margin-bottom: 0px;";

/// The content as the panel holds it: a paragraph that is the whole content loses its margin above and below (the panel's padding
/// is the room round the text); any other content is taken as it is.
pub(crate) fn content_without_edge_margins(mut content: Dom) -> Dom {
    if matches!(content.root.get_node_type(), NodeType::P) {
        content.root.set_css(DIALOG_CONTENT_EDGES_CSS);
    }
    content
}
pub(crate) const DIALOG_CLOSE_CLASS: &str = "__azul-native-dialog-close";

/// How the content of a dialog says what the dialog is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnHeading {
    /// It does not: the panel's title row does.
    Missing,
    /// It is a message named by a heading of its own ([`AccessibilityRole::Alert`]), or its first line
    /// is the title with something beside it: a title row over it would be a second heading.
    Stands,
}

/// Looks how `content` begins. A heading that stands alone and says exactly the `title` is taken out:
/// the title row says it, and that one stays in sight while the content scrolls.
fn own_heading(content: &mut Dom, title: &str) -> OwnHeading {
    let named_alert = content.root.get_accessibility_info().is_some_and(|info| {
        info.role == AccessibilityRole::Alert && info.accessibility_name.is_some()
    });
    if named_alert {
        return OwnHeading::Stands;
    }
    if title.trim().is_empty() {
        return OwnHeading::Missing;
    }
    match first_words(content, title.trim(), 0) {
        FirstWords::Repeated => OwnHeading::Stands,
        FirstWords::TakenOut => {
            content.fixup_children_estimated();
            OwnHeading::Missing
        }
        FirstWords::None | FirstWords::Others => OwnHeading::Missing,
    }
}

/// What the first words in a part of a dialog's content are, against its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FirstWords {
    /// It has no words.
    None,
    /// Something else than the title.
    Others,
    /// The title, in one line with something else.
    Repeated,
    /// They were the title, and are gone.
    TakenOut,
}

fn first_words(dom: &mut Dom, title: &str, depth: usize) -> FirstWords {
    if depth > DEEPEST_CONTENT || !is_plain_box(dom) {
        return FirstWords::Others;
    }
    dom.expand_flat();
    let side_by_side = lays_its_children_side_by_side(dom);
    let mut children = core::mem::take(&mut dom.children).into_library_owned_vec();
    let mut found = FirstWords::None;
    for i in 0..children.len() {
        children[i].expand_flat();
        let words = crate::form_controls::text_content(&children[i]);
        found = if words.trim() == title && is_words(&mut children[i]) {
            if side_by_side && children.len() > 1 {
                FirstWords::Repeated
            } else {
                drop(children.remove(i));
                FirstWords::TakenOut
            }
        } else {
            first_words(&mut children[i], title, depth + 1)
        };
        if found != FirstWords::None {
            break;
        }
    }
    dom.children = DomVec::from_vec(children);
    found
}

/// A box that only holds other things: nothing to press, to type into or to look at.
fn is_plain_box(dom: &Dom) -> bool {
    matches!(
        dom.root.get_node_type(),
        NodeType::Div | NodeType::Section | NodeType::Header | NodeType::Main | NodeType::Article
    ) && dom.root.get_callbacks().as_ref().is_empty()
}

/// Whether `dom` is words and the boxes round them, with nothing to press in it.
fn is_words(dom: &mut Dom) -> bool {
    let words = matches!(
        dom.root.get_node_type(),
        NodeType::Text(_)
            | NodeType::Span
            | NodeType::P
            | NodeType::H1
            | NodeType::H2
            | NodeType::H3
            | NodeType::H4
            | NodeType::H5
            | NodeType::H6
    ) && dom.root.get_callbacks().as_ref().is_empty();
    if !words && !is_plain_box(dom) {
        return false;
    }
    dom.expand_flat();
    dom.children.as_mut().iter_mut().all(is_words)
}

/// Deeper than any dialog nests its heading or its buttons.
const DEEPEST_CONTENT: usize = 32;

/// What a part of a dialog's content holds, as far as the row of its buttons goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// Nothing to see or press: a spacer.
    Nothing,
    /// Buttons, and spacers between them.
    Buttons,
    /// Anything else.
    Content,
}

fn what_it_holds(dom: &mut Dom) -> Holds {
    match dom.root.get_node_type() {
        NodeType::Button => return Holds::Buttons,
        NodeType::Div | NodeType::Section | NodeType::Footer | NodeType::Span => {}
        _ => return Holds::Content,
    }
    if dom
        .root
        .get_accessibility_info()
        .is_some_and(|info| info.role == AccessibilityRole::PushButton)
    {
        return Holds::Buttons;
    }
    dom.expand_flat();
    let mut holds = Holds::Nothing;
    for child in dom.children.as_mut() {
        match what_it_holds(child) {
            Holds::Nothing => {}
            Holds::Buttons => holds = Holds::Buttons,
            Holds::Content => return Holds::Content,
        }
    }
    holds
}

/// The style of the box around the last row of buttons: it stays at the bottom edge of what
/// scrolls. The paddings are the room for the buttons' focus ring and between the row and the text
/// that goes by under it. The one above lies over the gap to the form (the margin takes it back).
/// The one below counts: taken back, it stood out under the form, and a dialog that fits had scroll
/// bars for it.
///
/// No `flex-shrink: 0`: the box is never lower than its buttons without it, and of an item that has
/// it taffy 0.10 takes a negative margin off its column once per pixel of the item's height, so the
/// column of the form had no height left.
const DIALOG_BUTTONS_CSS: &str = "position: sticky; bottom: 0px; display: flex; \
     flex-direction: column; padding-top: 6px; margin-top: -6px; padding-bottom: 4px;";

/// Keeps the last row of buttons of `content` in sight when the content is taller than the dialog:
/// the row is put in a box that sticks to the bottom edge, painted in `background` (the panel's).
/// The row is the last thing of the content that holds buttons and nothing else; content that ends
/// in something else, or that is nothing but buttons, scrolls as a whole.
fn keep_buttons_in_sight(content: &mut Dom, background: &[CssPropertyWithConditions]) {
    fn last_row(dom: &mut Dom, depth: usize) -> Option<&mut Dom> {
        if depth > DEEPEST_CONTENT {
            return None;
        }
        dom.expand_flat();
        let side_by_side = lays_its_children_side_by_side(dom);
        for last in dom.children.as_mut().iter_mut().rev() {
            match what_it_holds(last) {
                Holds::Nothing => {}
                // A button beside a text or a tick box is part of that line.
                Holds::Buttons => return (!side_by_side).then_some(last),
                Holds::Content => return last_row(last, depth + 1),
            }
        }
        None
    }

    if what_it_holds(content) != Holds::Content {
        return;
    }
    let Some(row) = last_row(content, 0) else {
        return;
    };
    let buttons = core::mem::replace(row, Dom::create_div());
    let mut style = CssPropertyWithConditionsVec::parse(DIALOG_BUTTONS_CSS).into_library_owned_vec();
    style.extend(background.iter().cloned());
    *row = Dom::create_div()
        .with_ids_and_classes(classes(DIALOG_BUTTONS_CLASS, &[]))
        .with_css_props(CssPropertyWithConditionsVec::from_vec(style))
        .with_child(buttons);
    content.fixup_children_estimated();
}

/// What `dom` declares for its own box outside of any condition: its inline style, then what
/// `Dom::with_css` gave it (the bare declarations of a scoped sheet).
fn own_declarations(dom: &Dom) -> Vec<&CssProperty> {
    let inline = dom
        .root
        .style
        .iter_inline_properties()
        .filter(|(_, conditions)| conditions.as_ref().is_empty())
        .map(|(property, _)| property);
    let scoped = dom
        .css
        .as_ref()
        .iter()
        .flat_map(|css| css.rules.as_ref().iter())
        .filter(|rule| {
            rule.conditions.as_ref().is_empty()
                && matches!(rule.path.selectors.as_ref(), [CssPathSelector::Global])
        })
        .flat_map(|rule| rule.declarations.as_ref().iter())
        .filter_map(|declaration| match declaration {
            CssDeclaration::Static(property) => Some(property),
            CssDeclaration::Dynamic(_) | CssDeclaration::CustomProperty(_) => None,
        });
    inline.chain(scoped).collect()
}

/// Whether `dom` is a flex row.
fn lays_its_children_side_by_side(dom: &Dom) -> bool {
    let mut display = LayoutDisplay::Block;
    let mut direction = LayoutFlexDirection::Row;
    for property in own_declarations(dom) {
        match property {
            CssProperty::Display(v) => display = v.get_property().copied().unwrap_or(display),
            CssProperty::FlexDirection(v) => {
                direction = v.get_property().copied().unwrap_or(direction);
            }
            _ => {}
        }
    }
    matches!(display, LayoutDisplay::Flex | LayoutDisplay::InlineFlex)
        && matches!(
            direction,
            LayoutFlexDirection::Row | LayoutFlexDirection::RowReverse
        )
}

/// How wide `content` asks to be in px: the `width` or `min-width` its root names, with its frame. 0
/// for content that takes the width it gets.
fn width_asked_by(content: &Dom) -> f32 {
    let px = |v: &PixelValue| v.to_pixels_absolute().into_option().unwrap_or(0.0).max(0.0);
    let mut width = 0.0_f32;
    let mut min_width = 0.0_f32;
    let mut frame = 0.0_f32;
    let mut sizing = LayoutBoxSizing::ContentBox;
    for property in own_declarations(content) {
        match property {
            CssProperty::Width(v) => {
                if let Some(LayoutWidth::Px(w)) = v.get_property() {
                    width = px(w);
                }
            }
            CssProperty::MinWidth(v) => min_width = v.get_property().map_or(0.0, |w| px(&w.inner)),
            CssProperty::BoxSizing(v) => sizing = v.get_property().copied().unwrap_or_default(),
            CssProperty::PaddingLeft(v) => frame += v.get_property().map_or(0.0, |p| px(&p.inner)),
            CssProperty::PaddingRight(v) => {
                frame += v.get_property().map_or(0.0, |p| px(&p.inner));
            }
            _ => {}
        }
    }
    let asked = width.max(min_width);
    match sizing {
        LayoutBoxSizing::ContentBox if asked > 0.0 => asked + frame,
        LayoutBoxSizing::ContentBox | LayoutBoxSizing::BorderBox => asked,
    }
}

/// The panel's style with room for content of `asked` px: a theme's widest panel is a limit for
/// text, not for content that names a width of its own - that would stand out of the panel.
fn with_room_for(
    panel: CssPropertyWithConditionsVec,
    asked: f32,
) -> CssPropertyWithConditionsVec {
    let limit = panel
        .as_ref()
        .iter()
        .filter(|p| p.apply_if.as_ref().is_empty())
        .filter_map(|p| match &p.property {
            CssProperty::MaxWidth(v) => v.get_property()?.inner.to_pixels_absolute().into_option(),
            _ => None,
        })
        .last();
    if limit.is_none_or(|limit| asked <= limit) {
        return panel;
    }
    let mut style = panel.into_library_owned_vec();
    style.push(CssPropertyWithConditions::simple(CssProperty::const_max_width(LayoutMaxWidth {
        inner: PixelValue::px(asked),
    })));
    style.into()
}

/// What `style` paints behind a box, in every state and theme it names.
fn background_of(style: &CssPropertyWithConditionsVec) -> Vec<CssPropertyWithConditions> {
    style
        .as_ref()
        .iter()
        .filter(|p| matches!(p.property, CssProperty::BackgroundContent(_)))
        .cloned()
        .collect()
}

const SYSTEM_UI_STR: AzString = AzString::from_const_str("system:ui");
static SYSTEM_UI_FAMILIES: &[StyleFontFamily] = &[StyleFontFamily::System(SYSTEM_UI_STR)];
const SYSTEM_UI_FAMILY: StyleFontFamilyVec =
    StyleFontFamilyVec::from_const_slice(SYSTEM_UI_FAMILIES);

// ---- layout (logical px) ----
const PANEL_MIN_WIDTH: isize = 280;
const PANEL_MAX_WIDTH: isize = 520;
const PANEL_RADIUS: isize = 8;
/// Room for the close button when the dialog has no title row.
const CLOSE_ROW_HEIGHT: isize = 24;
/// The room at the sides of the scrolling content for a focus ring.
const CONTENT_RING_ROOM: isize = 6;

// ---- colours ----
/// The `::backdrop`: semi-transparent black (rgba(0,0,0,0.5)).
static BACKDROP_COLOR: ColorU = ColorU {
    r: 0,
    g: 0,
    b: 0,
    a: 128,
};
static PANEL_BG_COLOR: ColorU = ColorU {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};
static PANEL_BORDER_COLOR: ColorU = ColorU {
    r: 204,
    g: 204,
    b: 204,
    a: 255,
}; // #cccccc
static TITLE_COLOR: ColorU = ColorU {
    r: 33,
    g: 37,
    b: 41,
    a: 255,
}; // #212529
static CLOSE_COLOR: ColorU = ColorU {
    r: 108,
    g: 117,
    b: 125,
    a: 255,
}; // #6c757d

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// HTML `closedby`: which user actions close a dialog without the app.
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum DialogClosedBy {
    /// No `closedby`: `CloseRequest` for a modal dialog, `None`
    /// for a non-modal one - the HTML default.
    #[default]
    Auto,
    /// Light dismiss (a press outside a non-modal dialog), a close request
    /// (Escape), or the app.
    Any,
    /// A close request (Escape), or the app.
    CloseRequest,
    /// Only the app: a button inside the dialog, or `open` going false.
    None,
}

impl DialogClosedBy {
    /// `Auto` resolved for a modal (`true`) or a non-modal dialog.
    #[must_use]
    pub const fn resolve(self, modal: bool) -> Self {
        match self {
            Self::Auto => {
                if modal {
                    Self::CloseRequest
                } else {
                    Self::None
                }
            }
            other => other,
        }
    }

    /// Does Escape (a close request) close the dialog?
    #[must_use]
    pub const fn allows_close_request(self, modal: bool) -> bool {
        matches!(self.resolve(modal), Self::Any | Self::CloseRequest)
    }

    /// Does a press outside close it? (Only a non-modal dialog has an outside: a modal one's
    /// parent is inert.)
    #[must_use]
    pub const fn allows_light_dismiss(self, modal: bool) -> bool {
        matches!(self.resolve(modal), Self::Any)
    }

    /// The dismiss policy the dialog's `<transient-window>` gets.
    ///
    /// Escape is never the engine's - the dialog answers it itself, so its
    /// `cancel` can run first. A NON-modal light dismiss is the engine's
    /// (`OutsideOnly`): only it sees a press in the parent. A modal dialog's
    /// window is closed by nothing but the dialog and its close box.
    #[must_use]
    pub const fn transient_dismiss(self, modal: bool) -> TransientDismiss {
        if !modal && self.allows_light_dismiss(false) {
            TransientDismiss::OutsideOnly
        } else {
            TransientDismiss::None
        }
    }
}

/// A dialog's state, as its callbacks see it: HTML's `open`, whether it is
/// shown modally, and `returnValue`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct DialogState {
    /// Whether the dialog is showing. `true` in a `cancel` callback (the
    /// dialog is still up), `false` in a `close` callback.
    pub open: bool,
    /// Shown with `show_modal` (covering its window) rather than `show`.
    pub modal: bool,
    /// Value passed to `Dialog::close_from`, left unchanged on Escape, light dismiss, or close button (`close()` without an argument), and cleared when shown again.
    pub return_value: AzString,
}

/// Callback invoked before a close request (Escape, light dismiss, or `Dialog::request_close_from`) closes the dialog; call `info.prevent_default()` to keep it open.
///
/// Runs in the dialog's window; returning `Update::RefreshDom` promotes to `Update::RefreshDomAllWindows` so the parent application window also updates.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `DialogState` reflecting the latest user interaction.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type DialogOnCancelCallbackType = extern "C" fn(RefAny, CallbackInfo, DialogState) -> Update;
impl_widget_callback!(
    DialogOnCancel,
    OptionDialogOnCancel,
    DialogOnCancelCallback,
    DialogOnCancelCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        DialogOnCancelCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: DIALOG_ON_CANCEL_INVOKER,
    invoker_ty:     AzDialogOnCancelCallbackInvoker,
    thunk_fn:       az_dialog_on_cancel_callback_thunk,
    setter_fn:      AzApp_setDialogOnCancelCallbackInvoker,
    from_handle_fn: AzDialogOnCancelCallback_createFromHostHandle,
    from_handle_byref_fn: AzDialogOnCancelCallback_createFromHostHandleByref,
    extra_args:     [ state: DialogState ],
}

/// Callback invoked in the parent application window after the dialog closes (except when hidden solely by setting `open` to `false`); check `DialogState::return_value` for the close result.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Updated widget state snapshot `DialogState` reflecting the latest user interaction.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type DialogOnCloseCallbackType = extern "C" fn(RefAny, CallbackInfo, DialogState) -> Update;
impl_widget_callback!(
    DialogOnClose,
    OptionDialogOnClose,
    DialogOnCloseCallback,
    DialogOnCloseCallbackType
);

azul_core::impl_managed_callback! {
    wrapper:        DialogOnCloseCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: DIALOG_ON_CLOSE_INVOKER,
    invoker_ty:     AzDialogOnCloseCallbackInvoker,
    thunk_fn:       az_dialog_on_close_callback_thunk,
    setter_fn:      AzApp_setDialogOnCloseCallbackInvoker,
    from_handle_fn: AzDialogOnCloseCallback_createFromHostHandle,
    from_handle_byref_fn: AzDialogOnCloseCallback_createFromHostHandleByref,
    extra_args:     [ state: DialogState ],
}

/// The dialog's declared state plus how it closes and whom it tells.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct DialogStateWrapper {
    /// `open` / `modal` as the app declares them, and the initial return value.
    pub inner: DialogState,
    /// HTML `closedby`.
    pub closed_by: DialogClosedBy,
    /// The `cancel` event.
    pub on_cancel: OptionDialogOnCancel,
    /// The `close` event.
    pub on_close: OptionDialogOnClose,
}

/// HTML `<dialog>` widget rendered either modally in a centered dialog window or as a popup anchored to its invoker.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct Dialog {
    /// Declared state, `closedby` and the callbacks.
    pub dialog_state: DialogStateWrapper,
    /// The title, which also names the dialog for assistive technology.
    /// Empty: no title row, and the dialog is named "Dialog".
    pub title: AzString,
    /// What the dialog shows.
    pub content: Dom,
    /// The element that shows the dialog when clicked (HTML `commandfor`),
    /// or `None`: the app shows it through `open`.
    pub invoker: OptionDom,
    /// Whether the dialog has a "x" close button (top right, last in tab
    /// order).
    pub show_close_button: bool,
    /// Anchor placement relative to the invoker for non-modal dialogs (modal dialogs always open centered over their parent window).
    pub anchor: TransientAnchor,
    /// Style of the dialog panel, or `None` for the default panel.
    pub panel_style: OptionCssPropertyWithConditionsVec,
    /// Style of a modal dialog's window root, behind the panel, or `None` for
    /// none (there is no dimmed backdrop: the dialog is a window of its own).
    pub backdrop_style: OptionCssPropertyWithConditionsVec,
    /// The widget theme, or `None` to follow the app theme (`AppConfig::with_theme`). A
    /// theme is a DOM-level choice: it picks the skin the dialog's parts are
    /// built from, so switching it rebuilds the dialog.
    pub theme: OptionUiTheme,
}

impl Default for Dialog {
    fn default() -> Self {
        Self::create(Dom::default())
    }
}

impl Dialog {
    /// A closed, non-modal dialog holding `content`, with a close button and
    /// no title. `closedby` is `Auto`.
    ///
    /// # Arguments
    ///
    /// * `content` - Content parameter (`Dom`, for example `Dom::create_div()`).
    ///
    /// # Returns
    ///
    /// A newly constructed `Dialog` instance ready for configuration or use.
    #[must_use]
    pub fn create(content: Dom) -> Self {
        Self {
            dialog_state: DialogStateWrapper::default(),
            title: AzString::from_const_str(""),
            content,
            invoker: OptionDom::None,
            show_close_button: true,
            anchor: TransientAnchor::Bottom,
            panel_style: OptionCssPropertyWithConditionsVec::None,
            backdrop_style: OptionCssPropertyWithConditionsVec::None,
            theme: OptionUiTheme::None,
        }
    }

    /// Pick the widget theme. Unset (`None`), the dialog renders in the
    /// default theme (`UiTheme::default()`, flat).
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

    /// Sets the title (and accessible name).
    #[inline]
    pub fn set_title(&mut self, title: AzString) {
        self.title = title;
    }

    /// Builder-style setter for the title.
    #[inline]
    #[must_use]
    pub fn with_title(mut self, title: AzString) -> Self {
        self.set_title(title);
        self
    }

    /// Replaces the content.
    #[inline]
    pub fn set_content(&mut self, content: Dom) {
        self.content = content;
    }

    /// Builder-style setter for the content.
    #[inline]
    #[must_use]
    pub fn with_content(mut self, content: Dom) -> Self {
        self.set_content(content);
        self
    }

    /// Sets the element whose click shows the dialog (modal or not, as
    /// declared), and hides it again when clicked while it is showing.
    #[inline]
    pub fn set_invoker(&mut self, invoker: Dom) {
        self.invoker = OptionDom::Some(invoker);
    }

    /// Builder-style setter for the invoker.
    #[inline]
    #[must_use]
    pub fn with_invoker(mut self, invoker: Dom) -> Self {
        self.set_invoker(invoker);
        self
    }

    /// Sets whether the dialog is open (`open` attribute; re-triggers open on `false` -> `true` transitions).
    #[inline]
    pub const fn set_open(&mut self, open: bool) {
        self.dialog_state.inner.open = open;
    }

    /// Builder-style setter for `open`.
    #[inline]
    #[must_use]
    pub const fn with_open(mut self, open: bool) -> Self {
        self.set_open(open);
        self
    }

    /// Whether the dialog shows modally: covering its window over a dimmed
    /// backdrop, with the rest of the window inert.
    #[inline]
    pub const fn set_modal(&mut self, modal: bool) {
        self.dialog_state.inner.modal = modal;
    }

    /// Builder-style setter for `modal`.
    #[inline]
    #[must_use]
    pub const fn with_modal(mut self, modal: bool) -> Self {
        self.set_modal(modal);
        self
    }

    /// HTML `show()`: open, non-modal.
    #[inline]
    #[must_use]
    pub const fn show(self) -> Self {
        self.with_modal(false).with_open(true)
    }

    /// HTML `showModal()`: open, modal.
    #[inline]
    #[must_use]
    pub const fn show_modal(self) -> Self {
        self.with_modal(true).with_open(true)
    }

    /// HTML `closedby`.
    #[inline]
    pub const fn set_closed_by(&mut self, closed_by: DialogClosedBy) {
        self.dialog_state.closed_by = closed_by;
    }

    /// Builder-style setter for `closedby`.
    #[inline]
    #[must_use]
    pub const fn with_closed_by(mut self, closed_by: DialogClosedBy) -> Self {
        self.set_closed_by(closed_by);
        self
    }

    /// The return value the dialog starts with (HTML: `returnValue` set
    /// before it is shown).
    #[inline]
    pub fn set_return_value(&mut self, return_value: AzString) {
        self.dialog_state.inner.return_value = return_value;
    }

    /// Builder-style setter for the initial return value.
    #[inline]
    #[must_use]
    pub fn with_return_value(mut self, return_value: AzString) -> Self {
        self.set_return_value(return_value);
        self
    }

    /// Whether the "x" close button is shown.
    #[inline]
    pub const fn set_close_button(&mut self, show: bool) {
        self.show_close_button = show;
    }

    /// Builder-style setter for the close button.
    #[inline]
    #[must_use]
    pub const fn with_close_button(mut self, show: bool) -> Self {
        self.set_close_button(show);
        self
    }

    /// Where a non-modal dialog opens relative to its invoker.
    #[inline]
    pub const fn set_anchor(&mut self, anchor: TransientAnchor) {
        self.anchor = anchor;
    }

    /// Builder-style setter for the anchor edge.
    #[inline]
    #[must_use]
    pub const fn with_anchor(mut self, anchor: TransientAnchor) -> Self {
        self.set_anchor(anchor);
        self
    }

    /// Sets the `cancel` callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_cancel` - Callback of type `DialogOnCancelCallback` invoked by `Dialog::set_on_cancel` (`DialogOnCancelCallback` callback wrapper).
    #[inline]
    pub fn set_on_cancel<C: Into<DialogOnCancelCallback>>(&mut self, data: RefAny, on_cancel: C) {
        self.dialog_state.on_cancel = Some(DialogOnCancel {
            callback: on_cancel.into(),
            refany: data,
        })
        .into();
    }

    /// Builder-style setter for the `cancel` callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_cancel` - Callback of type `DialogOnCancelCallback` invoked by `Dialog::with_on_cancel` (`DialogOnCancelCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Dialog` with `on cancel` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_on_cancel<C: Into<DialogOnCancelCallback>>(
        mut self,
        data: RefAny,
        on_cancel: C,
    ) -> Self {
        self.set_on_cancel(data, on_cancel);
        self
    }

    /// Sets the `close` callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_close` - Callback of type `DialogOnCloseCallback` invoked by `Dialog::set_on_close` (`DialogOnCloseCallback` callback wrapper).
    #[inline]
    pub fn set_on_close<C: Into<DialogOnCloseCallback>>(&mut self, data: RefAny, on_close: C) {
        self.dialog_state.on_close = Some(DialogOnClose {
            callback: on_close.into(),
            refany: data,
        })
        .into();
    }

    /// Builder-style setter for the `close` callback.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `on_close` - Callback of type `DialogOnCloseCallback` invoked by `Dialog::with_on_close` (`DialogOnCloseCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `Dialog` with `on close` configured, allowing chained builder calls.
    #[inline]
    #[must_use]
    pub fn with_on_close<C: Into<DialogOnCloseCallback>>(
        mut self,
        data: RefAny,
        on_close: C,
    ) -> Self {
        self.set_on_close(data, on_close);
        self
    }

    /// Replaces the panel style (`None` restores the default panel).
    #[inline]
    pub fn set_panel_style(&mut self, style: OptionCssPropertyWithConditionsVec) {
        self.panel_style = style;
    }

    /// Builder-style setter for the panel style.
    #[inline]
    #[must_use]
    pub fn with_panel_style(mut self, style: CssPropertyWithConditionsVec) -> Self {
        self.set_panel_style(OptionCssPropertyWithConditionsVec::Some(style));
        self
    }

    /// Replaces the `::backdrop` style of a modal dialog (`None` restores
    /// the default dim).
    #[inline]
    pub fn set_backdrop_style(&mut self, style: OptionCssPropertyWithConditionsVec) {
        self.backdrop_style = style;
    }

    /// Builder-style setter for the `::backdrop` style.
    #[inline]
    #[must_use]
    pub fn with_backdrop_style(mut self, style: CssPropertyWithConditionsVec) -> Self {
        self.set_backdrop_style(OptionCssPropertyWithConditionsVec::Some(style));
        self
    }

    /// Replaces `self` with a default dialog and returns the original.
    #[inline]
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut s = Self::default();
        core::mem::swap(&mut s, self);
        s
    }

    /// Renders the dialog wrapper containing any invoker and `<transient-window>`, using the pinned theme or following the application theme when `theme` is `None`.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `Dialog::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        crate::widgets::ua_layout::defaults_below_the_apps_css(match crate::widgets::themes::theme_blocks::live_theme(self.theme) {
            UiTheme::Flora => crate::widgets::themes::flora::dialog(self),
            UiTheme::Flat => crate::widgets::themes::flat::dialog(self),
        })
    }

    /// Renders the dialog with `skin` supplying every part it does not
    /// style itself - what `themes::flat::dialog` / `themes::flora::dialog`
    /// call.
    #[must_use]
    pub(crate) fn build(self, skin: DialogSkin) -> Dom {
        let inner = self.dialog_state.inner;
        build_dialog(DialogParts {
            declared_open: inner.open,
            modal: inner.modal,
            return_value: inner.return_value,
            closed_by: self.dialog_state.closed_by,
            on_cancel: self.dialog_state.on_cancel,
            on_close: self.dialog_state.on_close,
            compat: DialogCompat::None,
            title: self.title,
            content: self.content,
            invoker: self.invoker.into_option(),
            show_close_button: self.show_close_button,
            anchor: self.anchor,
            wrapper_style: None,
            panel_style: self.panel_style.into_option(),
            backdrop_style: self.backdrop_style.into_option(),
            classes: DialogClasses::NONE,
            skin,
        })
    }

    /// Closes the enclosing `<dialog>` containing `node` with `return_value` without firing `cancel` (returns `false` if `node` is not inside a dialog).
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `return_value` - Return value string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// `true` if `close_from` succeeded or matched, or `false` otherwise.
    pub fn close_from(info: &mut CallbackInfo, node: DomNodeId, return_value: AzString) -> bool {
        let Some((root, mut data)) = find_dialog(info, node) else {
            return false;
        };
        if let Some(mut d) = data.downcast_mut::<DialogData>() {
            d.return_value = return_value;
        }
        info.set_transient_window_open(root, false);
        true
    }

    /// Fires `cancel` on the enclosing `<dialog>` containing `node`, closing it with `return_value` unless `prevent_default` was called.
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `return_value` - Return value string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Resulting `Update` value from `Dialog::request_close_from`.
    pub fn request_close_from(
        info: &mut CallbackInfo,
        node: DomNodeId,
        return_value: AzString,
    ) -> Update {
        let Some((root, mut data)) = find_dialog(info, node) else {
            return Update::DoNothing;
        };
        everywhere(request_close(&mut data, info, root, Some(return_value)))
    }
}

impl From<Dialog> for Dom {
    fn from(d: Dialog) -> Self {
        d.dom()
    }
}

// ---------------------------------------------------------------------------
// The persistent state
// ---------------------------------------------------------------------------

/// What a dialog keeps across the app's rebuilds: the wrapper's dataset,
/// kept by a merge callback, and shared (as one allocation) by the invoker,
/// the window and every control inside the dialog, in the app's window and
/// in the dialog's own.
#[derive(Debug)]
pub struct DialogData {
    modal: bool,
    return_value: AzString,
    closed_by: DialogClosedBy,
    /// The app's `open` as last built: its false -> true edge is a fresh
    /// showing, which forgets the last return value.
    declared_open: bool,
    on_cancel: OptionDialogOnCancel,
    on_close: OptionDialogOnClose,
    compat: DialogCompat,
}

impl DialogData {
    /// The return value the dialog holds (tests / diagnostics).
    #[must_use]
    pub const fn return_value(&self) -> &AzString {
        &self.return_value
    }

    /// Whether it was built modal (tests / diagnostics).
    #[must_use]
    pub const fn is_modal(&self) -> bool {
        self.modal
    }

    /// Its `closedby` (tests / diagnostics).
    #[must_use]
    pub const fn closed_by(&self) -> DialogClosedBy {
        self.closed_by
    }

    fn state(&self, open: bool) -> DialogState {
        DialogState {
            open,
            modal: self.modal,
            return_value: self.return_value.clone(),
        }
    }
}

/// The callbacks of the older front-ends, which predate `cancel` / `close`:
/// told after the dialog's own.
#[derive(Debug, Clone, Default)]
pub(crate) enum DialogCompat {
    #[default]
    None,
    /// `Popover::on_toggle`: every show and close, with the new state.
    Popover(OptionPopoverOnToggle),
    /// `Modal::on_close`: every close.
    Modal(OptionModalOnClose),
}

// ---------------------------------------------------------------------------
// The core: one builder for Dialog, Popover and Modal
// ---------------------------------------------------------------------------

/// Extra classes a front-end puts on the dialog's parts next to the
/// dialog's own (the popover's and the modal's historical class names).
#[derive(Debug, Clone, Copy)]
pub(crate) struct DialogClasses {
    pub wrapper: &'static [IdOrClass],
    pub invoker: &'static [IdOrClass],
    pub window: &'static [IdOrClass],
    pub panel: &'static [IdOrClass],
    pub title: &'static [IdOrClass],
    pub content: &'static [IdOrClass],
    pub close: &'static [IdOrClass],
}

impl DialogClasses {
    pub(crate) const NONE: Self = Self {
        wrapper: &[],
        invoker: &[],
        window: &[],
        panel: &[],
        title: &[],
        content: &[],
        close: &[],
    };
}

/// What a theme supplies for a dialog: the style of every part the
/// front-end does not style itself, and the theme it belongs to (whose
/// marker class goes on the wrapper). Built by `themes::flat::dialog_skin` /
/// `themes::flora::dialog_skin`; the popover swaps in its smaller panel.
pub(crate) struct DialogSkin {
    pub theme: UiTheme,
    /// The panel, unless the front-end brings a panel style.
    pub panel: CssPropertyWithConditionsVec,
    /// The title row.
    pub title: CssPropertyWithConditionsVec,
    /// The spacer row that keeps the close button clear of the content
    /// when there is no title.
    pub close_row: CssPropertyWithConditionsVec,
    /// The "x" close button - focusable, so it owes a focus ring.
    pub close: CssPropertyWithConditionsVec,
    /// The content wrapper.
    pub content: CssPropertyWithConditionsVec,
    /// A modal dialog's `::backdrop`, unless the front-end brings one.
    pub backdrop: CssPropertyWithConditionsVec,
}

/// The skin `theme` draws dialogs with - what the front-ends' style
/// resolvers (`Modal::resolved_backdrop_style`) answer from, so they give
/// the same answer the render does.
#[must_use]
pub(crate) fn skin_for(theme: UiTheme) -> DialogSkin {
    match theme {
        UiTheme::Flat => crate::widgets::themes::flat::dialog_skin(),
        UiTheme::Flora => crate::widgets::themes::flora::dialog_skin(),
    }
}

/// The skin a dialog or modal carrying `theme` renders with: the pinned
/// theme's, or - unpinned - the one of the theme the DOM is built for. What
/// the renders and the style resolvers (`Modal::resolved_backdrop_style`)
/// both ask, so they cannot drift.
#[must_use]
pub(crate) fn skin_of(theme: OptionUiTheme) -> DialogSkin {
    skin_for(crate::widgets::themes::theme_blocks::live_theme(theme))
}

/// Everything [`build_dialog`] needs; `Dialog`, `Popover` and `Modal` fill
/// it in.
pub(crate) struct DialogParts {
    pub declared_open: bool,
    pub modal: bool,
    pub return_value: AzString,
    pub closed_by: DialogClosedBy,
    pub on_cancel: OptionDialogOnCancel,
    pub on_close: OptionDialogOnClose,
    pub compat: DialogCompat,
    pub title: AzString,
    pub content: Dom,
    pub invoker: Option<Dom>,
    pub show_close_button: bool,
    pub anchor: TransientAnchor,
    /// `None`: the default wrapper (an inline-block around the invoker).
    pub wrapper_style: Option<CssPropertyWithConditionsVec>,
    /// `None`: the default panel.
    pub panel_style: Option<CssPropertyWithConditionsVec>,
    /// `None`: the default `::backdrop` (modal only).
    pub backdrop_style: Option<CssPropertyWithConditionsVec>,
    pub classes: DialogClasses,
    /// The theme's styles for every part the fields above leave `None`.
    pub skin: DialogSkin,
}

/// The dialog's own class plus a front-end's.
fn classes(own: &'static str, extra: &'static [IdOrClass]) -> IdOrClassVec {
    let mut v = Vec::with_capacity(1 + extra.len());
    v.push(Class(AzString::from_const_str(own)));
    v.extend(extra.iter().cloned());
    IdOrClassVec::from_vec(v)
}

/// [`classes`] plus the marker of the theme that drew the dialog.
fn classes_marked(
    own: &'static str,
    extra: &'static [IdOrClass],
    theme: UiTheme,
) -> IdOrClassVec {
    let mut v = Vec::with_capacity(2 + extra.len());
    v.push(Class(AzString::from_const_str(own)));
    v.extend(extra.iter().cloned());
    v.push(style_kit::marker(theme));
    IdOrClassVec::from_vec(v)
}

/// Builds a dialog:
///
/// ```text
/// wrapper                      dataset = DialogData (+ merge callback)
///  ├─ invoker (optional)       Click -> show / close
///  └─ <transient-window>       Dismissed -> close event; KeyDown -> Escape;
///      │                       (modal) LeftMouseDown -> backdrop light dismiss
///      └─ panel                role Dialog, named by the title; dataset = DialogData
///          ├─ title row        (title, or a spacer for the close button)
///          ├─ content
///          └─ close "×"        Click -> close()
/// ```
///
/// In the dialog's own window the `<transient-window>` node is the root, so
/// every key bubbles to it and, modal, it is the `::backdrop`.
pub(crate) fn build_dialog(parts: DialogParts) -> Dom {
    let DialogParts {
        declared_open,
        modal,
        return_value,
        closed_by,
        on_cancel,
        on_close,
        compat,
        title,
        content,
        invoker,
        show_close_button,
        anchor,
        wrapper_style,
        panel_style,
        backdrop_style,
        classes: extra,
        skin,
    } = parts;
    let DialogSkin {
        theme,
        panel: skin_panel,
        title: skin_title,
        close_row: skin_close_row,
        close: skin_close,
        content: skin_content,
        backdrop: _,
    } = skin;

    // A popover, and a panel the front-end styles itself, keep to their own size; any other panel
    // gives way to the window's, and its content scrolls.
    let fits_the_window = panel_style.is_none() && !matches!(compat, DialogCompat::Popover(_));

    let data = RefAny::new(DialogData {
        modal,
        return_value,
        closed_by,
        declared_open,
        on_cancel,
        on_close,
        compat,
    });

    // ---- the panel ----
    let name = if title.as_str().is_empty() {
        AzString::tr("azul-dialog-label")
    } else {
        title.clone()
    };
    // The panel is the whole of its window: the system draws no title bar, so the title and the
    // close box are the panel's, whether the dialog is modal or not.
    let width_asked_by_content = width_asked_by(&content);
    let mut content = content;
    let title_row = match own_heading(&mut content, title.as_str()) {
        OwnHeading::Missing => !title.as_str().is_empty(),
        OwnHeading::Stands => false,
    };
    let mut content = content_without_edge_margins(content);
    if fits_the_window {
        keep_buttons_in_sight(&mut content, &background_of(&skin_panel));
    }
    let mut panel_children = Vec::new();
    if title_row {
        panel_children.push(
            crate::widgets::widget_p_with_text(title.clone())
                .with_ids_and_classes(classes(DIALOG_TITLE_CLASS, extra.title))
                .with_css_props(skin_title),
        );
    } else if show_close_button {
        // No title row: keep the close button's corner clear of the content.
        panel_children.push(
            Dom::create_div()
                .with_ids_and_classes(classes(DIALOG_CLOSE_ROW_CLASS, &[]))
                .with_css_props(skin_close_row),
        );
    }
    let mut content_style = skin_content.into_library_owned_vec();
    if fits_the_window {
        content_style.extend_from_slice(DIALOG_CONTENT_SCROLLS);
    }
    panel_children.push(
        Dom::create_div()
            .with_ids_and_classes(classes(DIALOG_CONTENT_CLASS, extra.content))
            .with_css_props(CssPropertyWithConditionsVec::from_vec(content_style))
            .with_children(DomVec::from_vec(alloc::vec![content])),
    );
    if show_close_button {
        // LAST in tree order: the dialog autofocuses its first tab stop, and
        // that should be the content's first control, not "close".
        panel_children.push(
            crate::widgets::widget_p_with_text(AzString::from_const_str("\u{00D7}"))
                .with_ids_and_classes(classes(DIALOG_CLOSE_CLASS, extra.close))
                .with_css_props(skin_close)
                .with_tab_index(TabIndex::Auto)
                // The label is a multiplication sign - a picture of an X, not
                // a name.
                .with_accessibility_info(AccessibilityInfo {
                    role: AccessibilityRole::PushButton,
                    accessibility_name: Some(AzString::tr("azul-action-close")).into(),
                    ..Default::default()
                })
                .with_callback(
                    EventFilter::Hover(HoverEventFilter::Click),
                    data.clone(),
                    Callback::from_ptr(on_dialog_close_button).to_core(),
                ),
        );
    }
    let panel = Dom::create_div()
        .with_ids_and_classes(classes(DIALOG_PANEL_CLASS, extra.panel))
        .with_css_props(
            panel_style.unwrap_or_else(|| with_room_for(skin_panel, width_asked_by_content)),
        )
        // `Dialog::close_from` finds the dialog's state here, from a control
        // inside it, in the dialog's own window.
        .with_dataset(OptionRefAny::Some(data.clone()))
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::Dialog,
            accessibility_name: Some(name).into(),
            ..Default::default()
        })
        .with_children(DomVec::from_vec(panel_children));

    // ---- the window ----
    let config = if declared_open {
        TransientWindowConfig::opened()
    } else {
        TransientWindowConfig::closed()
    }
    .with_anchor(if modal {
        TransientAnchor::Dialog
    } else {
        anchor
    })
    .with_dismiss(closed_by.transient_dismiss(modal))
    // Per-pixel alpha, so the panel's rounded corners are the window's corners.
    .with_material(azul_core::window::WindowBackgroundMaterial::Transparent);
    let mut window = NodeData::create_node(NodeType::TransientWindow(config));
    // HTML `<dialog>` is focusable (its focusing steps fall back to the dialog
    // itself) but never a SEQUENTIAL stop: tabindex=-1. Without it the
    // Escape handler below - a focus-event callback - made the popup's root
    // its first tab stop, so the dialog autofocused itself instead of its
    // first control.
    window.set_tab_index(TabIndex::NoKeyboardFocus);
    // The window's name (the OS window's title, assistive technology) is an
    // aria-label: a `title` is a hover tooltip, and on this node - the whole
    // window, a modal's backdrop - it would pop up wherever the pointer rests.
    if !title.as_str().is_empty() {
        window.set_attributes(alloc::vec![AttributeType::AriaLabel(title)].into());
    }
    window.add_callback(
        EventFilter::Component(ComponentEventFilter::Dismissed),
        data.clone(),
        Callback::from_ptr(on_dialog_dismissed).to_core(),
    );
    // Escape is a CLOSE REQUEST for the dialog whatever is focused inside it
    // (HTML: the topmost dialog's close watcher, not a keydown listener on
    // the focused control). A focus-scoped handler here only ever heard keys
    // aimed at the root itself: azul's `Focus(..)` filters fire on the
    // focused node, never on its ancestors. Inside its own window the root is
    // the whole window, so a WINDOW key handler is exactly "an Escape in the
    // dialog". The parent's copy of this node never hears the parent's keys
    // while the dialog is up: a popup that holds the keyboard has them
    // forwarded to it. While it is not up the copy hears them all, and lets
    // them go (`on_dialog_key`).
    window.add_callback(
        EventFilter::Window(WindowEventFilter::VirtualKeyDown),
        data.clone(),
        Callback::from_ptr(on_dialog_key).to_core(),
    );
    let mut window =
        Dom::create_from_data(window).with_ids_and_classes(classes(DIALOG_WINDOW_CLASS, extra.window));
    // The dialog window's root, behind the panel: what an app asked for, else nothing - there
    // is no backdrop, the parent stays as it is beside the dialog's window.
    let mut window_style = if fits_the_window {
        DIALOG_WINDOW_BASE.to_vec()
    } else {
        Vec::new()
    };
    if let Some(style) = backdrop_style.filter(|_| modal) {
        window_style.extend(style.into_library_owned_vec());
    }
    if !window_style.is_empty() {
        window = window.with_css_props(CssPropertyWithConditionsVec::from_vec(window_style));
    }
    let window = window.with_child(panel);

    // ---- the wrapper ----
    let mut wrapper_children = Vec::new();
    if let Some(invoker) = invoker {
        // The wrapper takes the click, so it is a control and owes a name: the one its
        // invoker has. An invoker without a name is a text, which names itself.
        let wrapper_name = invoker
            .root
            .get_accessibility_info()
            .and_then(|info| info.accessibility_name.as_ref().cloned());
        let mut wrapper = Dom::create_div()
            .with_ids_and_classes(classes(DIALOG_INVOKER_CLASS, extra.invoker))
            .with_css_props(CssPropertyWithConditionsVec::from_const_slice(
                DIALOG_INVOKER_STYLE,
            ))
            .with_callback(
                EventFilter::Hover(HoverEventFilter::Click),
                data.clone(),
                Callback::from_ptr(on_dialog_invoker_click).to_core(),
            );
        if let Some(name) = wrapper_name {
            wrapper = wrapper.with_accessibility_info(AccessibilityInfo {
                role: AccessibilityRole::Grouping,
                accessibility_name: Some(name).into(),
                ..Default::default()
            });
        }
        wrapper_children.push(wrapper.with_children(DomVec::from_vec(alloc::vec![invoker])));
    }
    wrapper_children.push(window);

    Dom::create_div()
        .with_ids_and_classes(classes_marked(DIALOG_CLASS, extra.wrapper, theme))
        .with_css_props(wrapper_style.unwrap_or_else(|| {
            CssPropertyWithConditionsVec::from_const_slice(DIALOG_WRAPPER_STYLE)
        }))
        .with_dataset(OptionRefAny::Some(data))
        .with_merge_callback(DatasetMergeCallback::from_ptr(merge_dialog_data))
        .with_children(DomVec::from_vec(wrapper_children))
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// A rebuild the app asked for from the dialog's own window must reach the
/// app's window too.
const fn everywhere(update: Update) -> Update {
    match update {
        Update::RefreshDom => Update::RefreshDomAllWindows,
        other => other,
    }
}

/// The dialog `node` sits in: its window root (what closes it) and its
/// state. Walks up to the panel, which carries the state as its dataset.
fn find_dialog(info: &mut CallbackInfo, node: DomNodeId) -> Option<(DomNodeId, RefAny)> {
    let mut current = Some(node);
    for _ in 0..256 {
        let n = current?;
        if let Some(mut dataset) = info.get_dataset(n) {
            let is_dialog = dataset.downcast_ref::<DialogData>().is_some();
            if is_dialog {
                let root = info.get_parent(n)?;
                return Some((root, dataset));
            }
        }
        current = info.get_parent(n);
    }
    None
}

/// The `close` event.
fn fire_on_close(on_close: OptionDialogOnClose, info: CallbackInfo, state: DialogState) -> Update {
    match on_close.into_option() {
        Some(DialogOnClose { callback, refany }) => callback.invoke(refany, info, state),
        None => Update::DoNothing,
    }
}

impl DialogCompat {
    /// Tell an older front-end's callback that the dialog opened / closed.
    fn notify(&self, info: CallbackInfo, open: bool) -> Update {
        match self {
            Self::None => Update::DoNothing,
            Self::Popover(on_toggle) => match on_toggle.as_ref() {
                Some(PopoverOnToggle { callback, refany }) => {
                    callback.invoke(refany.clone(), info, PopoverState { open })
                }
                None => Update::DoNothing,
            },
            Self::Modal(on_close) => match on_close.as_ref() {
                Some(ModalOnClose { callback, refany }) if !open => {
                    callback.invoke(refany.clone(), info, ModalState { open: false })
                }
                _ => Update::DoNothing,
            },
        }
    }
}

/// A close request (Escape, a backdrop press, `request_close_from`): run
/// `cancel`, and close the dialog - its window root `root` - unless the app
/// prevented the default there.
fn request_close(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    root: DomNodeId,
    return_value: Option<AzString>,
) -> Update {
    let (on_cancel, state) = {
        let Some(d) = data.downcast_ref::<DialogData>() else {
            return Update::DoNothing;
        };
        (d.on_cancel.clone(), d.state(true))
    };
    let update = match on_cancel.into_option() {
        Some(DialogOnCancel { callback, refany }) => callback.invoke(refany, *info, state),
        None => Update::DoNothing,
    };
    if info.is_default_prevented() {
        return update; // the app keeps it open
    }
    if let Some(value) = return_value {
        if let Some(mut d) = data.downcast_mut::<DialogData>() {
            d.return_value = value;
        }
    }
    info.set_transient_window_open(root, false);
    update
}

/// The invoker was clicked (app window): show the dialog, or close it if it
/// is showing (the invoker of a modal one is covered, so that is a popup).
pub(crate) extern "C" fn on_dialog_invoker_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let invoker = info.get_hit_node();
    let Some(window) = info.get_next_sibling(invoker) else {
        return Update::DoNothing;
    };
    let open = !info.is_transient_window_open(window);
    let (on_close, compat, state) = {
        let Some(mut d) = data.downcast_mut::<DialogData>() else {
            return Update::DoNothing;
        };
        if open {
            // A fresh showing: the last showing's value is not this one's.
            d.return_value = AzString::from_const_str("");
        }
        (d.on_close.clone(), d.compat.clone(), d.state(open))
    };
    info.set_transient_window_open(window, open);
    let mut update = compat.notify(info, open);
    if !open {
        // Closed through the API, which fires no `Dismissed`: this is the
        // close event.
        update = update.max(fire_on_close(on_close, info, state));
    }
    update
}

/// Escape (the dialog's window root, where every key bubbles): a close
/// request, unless `closedby="none"`.
pub(crate) extern "C" fn on_dialog_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let key = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option();
    if key != Some(VirtualKeyCode::Escape) {
        return Update::DoNothing;
    }
    // The page a dialog belongs to holds it too, and a dialog that is not open there hears every Escape of
    // the page: it is not its own.
    let root = info.get_hit_node();
    if info.get_parent(root).is_some() && !info.is_transient_window_open(root) {
        return Update::DoNothing;
    }
    let closes = {
        let Some(d) = data.downcast_ref::<DialogData>() else {
            return Update::DoNothing;
        };
        d.closed_by.allows_close_request(d.modal)
    };
    if !closes {
        return Update::DoNothing;
    }
    let update = request_close(&mut data, &mut info, root, None);
    // The Escape was the dialog's: no default action (ClearFocus) on it.
    info.prevent_default();
    everywhere(update)
}

/// The "×" button: HTML `close()` - no `cancel`, the return value unchanged.
pub(crate) extern "C" fn on_dialog_close_button(_data: RefAny, mut info: CallbackInfo) -> Update {
    let close = info.get_hit_node();
    if let Some((root, _)) = find_dialog(&mut info, close) {
        info.set_transient_window_open(root, false);
    }
    Update::DoNothing
}

/// The engine closed the dialog (its own close request, the close button,
/// `close_from`, a light dismiss): the `close` event, in the app's window.
pub(crate) extern "C" fn on_dialog_dismissed(mut data: RefAny, info: CallbackInfo) -> Update {
    let (on_close, compat, state) = {
        let Some(d) = data.downcast_ref::<DialogData>() else {
            return Update::DoNothing;
        };
        (d.on_close.clone(), d.compat.clone(), d.state(false))
    };
    let update = fire_on_close(on_close, info, state);
    update.max(compat.notify(info, false))
}

/// Reconcile: the old allocation survives (its return value), adopting the
/// app's configuration and callbacks from the new build. The app's `open`
/// going false -> true is a fresh showing: the old return value goes.
extern "C" fn merge_dialog_data(mut new_data: RefAny, mut old_data: RefAny) -> RefAny {
    let merged = {
        let new_guard = new_data.downcast_ref::<DialogData>();
        let old_guard = old_data.downcast_mut::<DialogData>();
        if let (Some(new_g), Some(mut old_g)) = (new_guard, old_guard) {
            old_g.modal = new_g.modal;
            old_g.closed_by = new_g.closed_by;
            old_g.on_cancel = new_g.on_cancel.clone();
            old_g.on_close = new_g.on_close.clone();
            old_g.compat = new_g.compat.clone();
            if new_g.declared_open && !old_g.declared_open {
                old_g.return_value = AzString::from_const_str("");
            }
            old_g.declared_open = new_g.declared_open;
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
// Styles
// ---------------------------------------------------------------------------

/// The wrapper: an inline-block around the invoker, the anchor a non-modal
/// dialog opens from.
static DIALOG_WRAPPER_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::InlineBlock)),
    CssPropertyWithConditions::simple(CssProperty::const_position(LayoutPosition::Relative)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
];

/// The clickable invoker.
static DIALOG_INVOKER_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::InlineBlock)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Pointer)),
];

/// The default `::backdrop`: the modal dialog's whole window, dimmed, with
/// the panel centred on it. The flat theme's.
pub(crate) fn default_backdrop_style() -> CssPropertyWithConditionsVec {
    backdrop_style(BACKDROP_COLOR)
}

/// A `::backdrop` that covers the modal dialog's window in `color` and
/// centres the panel on it - the shape every theme's backdrop takes.
pub(crate) fn backdrop_style(color: ColorU) -> CssPropertyWithConditionsVec {
    let bg_vec =
        StyleBackgroundContentVec::from_vec(alloc::vec![StyleBackgroundContent::Color(color)]);
    CssPropertyWithConditionsVec::from_vec(alloc::vec![
        CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
        CssPropertyWithConditions::simple(CssProperty::const_position(LayoutPosition::Absolute)),
        CssPropertyWithConditions::simple(CssProperty::const_top(LayoutTop::const_px(0))),
        CssPropertyWithConditions::simple(CssProperty::const_left(LayoutLeft::const_px(0))),
        CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::Px(
            PixelValue::const_percent(100),
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_height(LayoutHeight::Px(
            PixelValue::const_percent(100),
        ))),
        CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
            LayoutFlexDirection::Row,
        )),
        CssPropertyWithConditions::simple(CssProperty::const_justify_content(
            LayoutJustifyContent::Center,
        )),
        CssPropertyWithConditions::simple(CssProperty::const_align_items(LayoutAlignItems::Center)),
        CssPropertyWithConditions::simple(CssProperty::const_background_content(bg_vec)),
    ])
}

// ---- the structure: the same in every theme (R5) ----
//
// A part's layout - position, display, flex, cursor, user-select - is the
// dialog's, not a theme's: every theme's skin (`themes::flat::dialog_skin`,
// `themes::flora::dialog_skin`) comes AFTER its base. The close row, the content and the backdrop are one
// style for every theme already (below, and `backdrop_style`).

/// The window's structure: a column the panel gives way in. It does not scroll itself, so it is
/// held to the room the screen has (`azul_core::transient::fit_root_to`) and the panel's content
/// scrolls.
static DIALOG_WINDOW_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
        LayoutFlexDirection::Column,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Hidden)),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Hidden)),
];

/// The content between the title row and the panel's edge scrolls what does not fit. The side
/// paddings (taken back by the margins) are the room for the focus ring of a field at its edge.
static DIALOG_CONTENT_SCROLLS: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(0))),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_x(LayoutOverflow::Auto)),
    CssPropertyWithConditions::simple(CssProperty::const_overflow_y(LayoutOverflow::Auto)),
    CssPropertyWithConditions::simple(CssProperty::const_padding_left(
        LayoutPaddingLeft::const_px(CONTENT_RING_ROOM),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_padding_right(
        LayoutPaddingRight::const_px(CONTENT_RING_ROOM),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_margin_left(LayoutMarginLeft::const_px(
        -CONTENT_RING_ROOM,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_margin_right(
        LayoutMarginRight::const_px(-CONTENT_RING_ROOM),
    )),
];

/// The panel's structure: a column that never grows but gives way to the window, and the
/// containing block the "×" is placed in.
pub(crate) static DIALOG_PANEL_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_position(LayoutPosition::Relative)),
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Flex)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_direction(
        LayoutFlexDirection::Column,
    )),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink::const_new(
        1,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(0))),
];

/// The title row's structure: it keeps its height, and its text is not
/// selectable.
pub(crate) static DIALOG_TITLE_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink::const_new(
        0,
    ))),
    CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)),
];

/// The "×" close button's structure: taken out of the flow (a skin places
/// it in the panel's top-right corner), a pointer target, a glyph that is
/// not selectable.
pub(crate) static DIALOG_CLOSE_BASE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_position(LayoutPosition::Absolute)),
    CssPropertyWithConditions::simple(CssProperty::const_cursor(StyleCursor::Pointer)),
    CssPropertyWithConditions::simple(CssProperty::user_select(StyleUserSelect::None)),
];

/// The dialog panel: flat's skin of it (after [`DIALOG_PANEL_BASE`]) - a
/// bordered, rounded surface in the window's own colours.
pub(crate) static DIALOG_PANEL_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_min_width(LayoutMinWidth::const_px(
        PANEL_MIN_WIDTH,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_max_width(LayoutMaxWidth::const_px(
        PANEL_MAX_WIDTH,
    ))),
    // padding: 20px
    CssPropertyWithConditions::simple(CssProperty::const_padding_top(LayoutPaddingTop::const_px(
        20,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_padding_bottom(
        LayoutPaddingBottom::const_px(20),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_padding_left(
        LayoutPaddingLeft::const_px(20),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_padding_right(
        LayoutPaddingRight::const_px(20),
    )),
    // border: 1px solid #cccccc
    CssPropertyWithConditions::simple(CssProperty::const_border_top_width(
        LayoutBorderTopWidth::const_px(1),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_bottom_width(
        LayoutBorderBottomWidth::const_px(1),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_left_width(
        LayoutBorderLeftWidth::const_px(1),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_right_width(
        LayoutBorderRightWidth::const_px(1),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_top_style(StyleBorderTopStyle {
        inner: BorderStyle::Solid,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_border_bottom_style(
        StyleBorderBottomStyle {
            inner: BorderStyle::Solid,
        },
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_left_style(StyleBorderLeftStyle {
        inner: BorderStyle::Solid,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_border_right_style(
        StyleBorderRightStyle {
            inner: BorderStyle::Solid,
        },
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_top_color(StyleBorderTopColor {
        inner: PANEL_BORDER_COLOR,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_border_bottom_color(
        StyleBorderBottomColor {
            inner: PANEL_BORDER_COLOR,
        },
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_left_color(StyleBorderLeftColor {
        inner: PANEL_BORDER_COLOR,
    })),
    CssPropertyWithConditions::simple(CssProperty::const_border_right_color(
        StyleBorderRightColor {
            inner: PANEL_BORDER_COLOR,
        },
    )),
    // Dark theme: the dialog is a panel on the desktop's window surface,
    // outlined with its separator.
    system_palette::DARK_SEPARATOR_BORDER_TOP,
    system_palette::DARK_SEPARATOR_BORDER_BOTTOM,
    system_palette::DARK_SEPARATOR_BORDER_LEFT,
    system_palette::DARK_SEPARATOR_BORDER_RIGHT,
    // border-radius: 8px
    CssPropertyWithConditions::simple(CssProperty::const_border_top_left_radius(
        StyleBorderTopLeftRadius::const_px(PANEL_RADIUS),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_top_right_radius(
        StyleBorderTopRightRadius::const_px(PANEL_RADIUS),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_bottom_left_radius(
        StyleBorderBottomLeftRadius::const_px(PANEL_RADIUS),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_border_bottom_right_radius(
        StyleBorderBottomRightRadius::const_px(PANEL_RADIUS),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(14))),
    CssPropertyWithConditions::simple(CssProperty::const_font_family(SYSTEM_UI_FAMILY)),
    CssPropertyWithConditions::simple(CssProperty::const_background_content(
        StyleBackgroundContentVec::from_const_slice(&[StyleBackgroundContent::Color(
            PANEL_BG_COLOR,
        )]),
    )),
    system_palette::DARK_WINDOW_BACKGROUND,
];

/// The title row: flat's skin of it (after [`DIALOG_TITLE_BASE`]) - larger,
/// dark text; the right padding keeps it clear of the absolutely-positioned
/// "×".
pub(crate) static DIALOG_TITLE_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(18))),
    CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
        inner: TITLE_COLOR,
    })),
    system_palette::DARK_TEXT,
    CssPropertyWithConditions::simple(CssProperty::const_text_align(StyleTextAlign::Left)),
    CssPropertyWithConditions::simple(CssProperty::const_padding_right(
        LayoutPaddingRight::const_px(24),
    )),
    CssPropertyWithConditions::simple(CssProperty::const_padding_bottom(
        LayoutPaddingBottom::const_px(12),
    )),
];

/// With no title: an empty row as tall as the close button, so the button
/// never covers the content.
pub(crate) static DIALOG_CLOSE_ROW_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(0))),
    CssPropertyWithConditions::simple(CssProperty::const_flex_shrink(LayoutFlexShrink::const_new(
        0,
    ))),
    CssPropertyWithConditions::simple(CssProperty::const_min_height(LayoutMinHeight::const_px(
        CLOSE_ROW_HEIGHT,
    ))),
];

/// The "×" close button: flat's skin of it (after [`DIALOG_CLOSE_BASE`]) -
/// placed in the panel's top-right corner.
pub(crate) static DIALOG_CLOSE_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_top(LayoutTop::const_px(8))),
    CssPropertyWithConditions::simple(CssProperty::const_right(LayoutRight::const_px(12))),
    CssPropertyWithConditions::simple(CssProperty::const_font_size(StyleFontSize::const_px(22))),
    CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
        inner: CLOSE_COLOR,
    })),
    system_palette::DARK_SECONDARY_TEXT,
];

/// The content wrapper: takes the remaining height.
pub(crate) static DIALOG_CONTENT_STYLE: &[CssPropertyWithConditions] = &[
    CssPropertyWithConditions::simple(CssProperty::const_display(LayoutDisplay::Block)),
    CssPropertyWithConditions::simple(CssProperty::const_flex_grow(LayoutFlexGrow::const_new(1))),
];

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, HashMap},
        sync::{Arc, Mutex},
    };

    use azul_core::{
        dom::{DomId, NodeId},
        geom::{LogicalRect, OptionLogicalPosition},
        gl::OptionGlContextPtr,
        hit_test::ScrollPosition,
        resources::RendererResources,
        styled_dom::{NodeHierarchyItemId, StyledDom},
        window::{KeyboardState, MonitorVec, RawWindowHandle},
    };
    use azul_css::system::SystemStyle;
    use rust_fontconfig::FcFontCache;

    use super::*;
    use crate::widgets::themes::theme_checks as tc;
    #[cfg(feature = "icu")]
    use crate::icu::IcuLocalizerHandle;
    use crate::{
        callbacks::{CallbackChange, CallbackInfoRefData, ExternalSystemCallbacks},
        solver3::{display_list::DisplayList, layout_tree::LayoutTree},
        window::{DomLayoutResult, LayoutWindow},
        window_state::FullWindowState,
    };

    // ------------------------------------------------------------------
    // Harness
    // ------------------------------------------------------------------

    fn node(i: usize) -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(i))),
        }
    }

    /// A `DomLayoutResult` with an EMPTY layout tree: the handlers only walk
    /// the node hierarchy and read datasets, so no real layout is needed.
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

    /// Runs `f` on a `CallbackInfo` whose window holds `styled` (hit node
    /// `hit`, keyboard `keys`), after `prepare` ran on the `LayoutWindow`.
    /// Returns `f`'s result and every change the callback queued.
    fn with_info<R>(
        styled: StyledDom,
        hit: usize,
        keys: KeyboardState,
        prepare: impl FnOnce(&mut LayoutWindow),
        f: impl FnOnce(CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        let mut layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        layout_window
            .layout_results
            .insert(DomId::ROOT_ID, layout_result(styled));
        prepare(&mut layout_window);

        let renderer_resources = RendererResources::default();
        let previous_window_state: Option<FullWindowState> = None;
        let current_window_state = FullWindowState {
            keyboard_state: keys,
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
            node(hit),
            OptionLogicalPosition::None,
            OptionLogicalPosition::None,
        );
        let r = f(info);
        let recorded = core::mem::take(&mut *changes.lock().expect("change log poisoned"));
        (r, recorded)
    }

    fn no_keys() -> KeyboardState {
        KeyboardState::default()
    }

    /// The dialog of `window` is up.
    fn is_open(window: usize) -> impl FnOnce(&mut LayoutWindow) {
        move |lw| {
            let _ = lw.transient_windows.set_forced_open(NodeId::new(window), true);
        }
    }

    fn escape() -> KeyboardState {
        KeyboardState {
            pressed_virtual_keycodes: vec![VirtualKeyCode::Escape].into(),
            current_virtual_keycode: Some(VirtualKeyCode::Escape).into(),
            ..Default::default()
        }
    }

    /// Index of the first node carrying `class` in `styled`.
    fn index_of(styled: &StyledDom, class: &str) -> usize {
        styled
            .node_data
            .as_ref()
            .iter()
            .position(|nd| {
                nd.get_ids_and_classes()
                    .as_ref()
                    .iter()
                    .any(|c| matches!(c, Class(s) if s.as_str() == class))
            })
            .unwrap_or_else(|| panic!("no node with class {class}"))
    }

    /// The dialog rendered, its flattened DOM, and the state `RefAny` its
    /// handlers share (the wrapper's dataset).
    fn rendered(dialog: Dialog) -> (StyledDom, RefAny) {
        let dom = dialog.dom();
        let data = dom
            .root
            .get_dataset()
            .cloned()
            .expect("the wrapper carries the dialog's state");
        (StyledDom::create_from_dom(dom), data)
    }

    /// Every `SetTransientWindowOpen` in `changes`, as `(node index, open)`.
    fn opens(changes: &[CallbackChange]) -> Vec<(usize, bool)> {
        changes
            .iter()
            .filter_map(|c| match c {
                CallbackChange::SetTransientWindowOpen { node, open } => {
                    node.node.into_crate_internal().map(|n| (n.index(), *open))
                }
                _ => None,
            })
            .collect()
    }

    fn prevented(changes: &[CallbackChange]) -> bool {
        changes
            .iter()
            .any(|c| matches!(c, CallbackChange::PreventDefault))
    }

    /// What the app's `cancel` / `close` callbacks saw.
    /// No asserts in here: a panic cannot unwind out of an `extern "C" fn`,
    /// it would abort the whole test binary. The tests assert on the log.
    #[derive(Default)]
    struct Log {
        cancels: usize,
        /// `DialogState::open` as each `cancel` saw it.
        cancel_saw_open: Vec<bool>,
        closes: Vec<String>,
        /// `DialogState::open` as each `close` saw it.
        close_saw_open: Vec<bool>,
        /// Make `cancel` call `prevent_default`.
        keep_open: bool,
    }

    extern "C" fn log_cancel(mut data: RefAny, mut info: CallbackInfo, state: DialogState) -> Update {
        let keep_open = match data.downcast_mut::<Log>() {
            Some(mut log) => {
                log.cancels += 1;
                log.cancel_saw_open.push(state.open);
                log.keep_open
            }
            None => false,
        };
        if keep_open {
            info.prevent_default();
        }
        Update::RefreshDom
    }

    extern "C" fn log_close(mut data: RefAny, _info: CallbackInfo, state: DialogState) -> Update {
        if let Some(mut log) = data.downcast_mut::<Log>() {
            log.closes.push(state.return_value.as_str().to_string());
            log.close_saw_open.push(state.open);
        }
        Update::RefreshDom
    }

    fn saw_open(log: &RefAny) -> (Vec<bool>, Vec<bool>) {
        let mut log = log.clone();
        let v = log
            .downcast_ref::<Log>()
            .map(|l| (l.cancel_saw_open.clone(), l.close_saw_open.clone()))
            .unwrap_or_default();
        v
    }

    /// A dialog whose `cancel` / `close` report into `log`.
    fn logged(dialog: Dialog, log: &RefAny) -> Dialog {
        let on_cancel: DialogOnCancelCallbackType = log_cancel;
        let on_close: DialogOnCloseCallbackType = log_close;
        dialog
            .with_on_cancel(log.clone(), on_cancel)
            .with_on_close(log.clone(), on_close)
    }

    fn cancels(log: &RefAny) -> usize {
        let mut log = log.clone();
        let n = log.downcast_ref::<Log>().map_or(usize::MAX, |l| l.cancels);
        n
    }

    fn closes(log: &RefAny) -> Vec<String> {
        let mut log = log.clone();
        let v = log
            .downcast_ref::<Log>()
            .map(|l| l.closes.clone())
            .unwrap_or_default();
        v
    }

    fn return_value(data: &RefAny) -> String {
        let mut data = data.clone();
        let v = data
            .downcast_ref::<DialogData>()
            .map(|d| d.return_value().as_str().to_string())
            .expect("the state is a DialogData");
        v
    }

    fn body() -> Dom {
        Dom::create_div()
            .with_ids_and_classes(IdOrClassVec::from_vec(vec![Class("body".into())]))
            .with_child(Dom::create_p_with_text("Really delete?"))
    }

    // ------------------------------------------------------------------
    // closedby
    // ------------------------------------------------------------------

    /// HTML: no `closedby` means "closerequest" for a modal dialog and "none"
    /// for a non-modal one. Escape is always the dialog's own (its `cancel`
    /// runs first); only a non-modal light dismiss is the engine's.
    #[test]
    fn closed_by_resolves_like_the_html_attribute() {
        use DialogClosedBy::{Any, Auto, CloseRequest, None as Never};
        assert_eq!(Auto.resolve(true), CloseRequest);
        assert_eq!(Auto.resolve(false), Never);
        for modal in [false, true] {
            assert_eq!(Any.resolve(modal), Any);
            assert!(Any.allows_close_request(modal) && Any.allows_light_dismiss(modal));
            assert!(CloseRequest.allows_close_request(modal));
            assert!(!CloseRequest.allows_light_dismiss(modal));
            assert!(!Never.allows_close_request(modal) && !Never.allows_light_dismiss(modal));
        }
        assert_eq!(Any.transient_dismiss(false), TransientDismiss::OutsideOnly);
        for c in [Auto, CloseRequest, Never] {
            assert_eq!(c.transient_dismiss(false), TransientDismiss::None, "{c:?}");
        }
        for c in [Auto, Any, CloseRequest, Never] {
            assert_eq!(
                c.transient_dismiss(true),
                TransientDismiss::None,
                "a modal dialog's window is closed by the dialog alone ({c:?})"
            );
        }
    }

    // ------------------------------------------------------------------
    // Structure
    // ------------------------------------------------------------------

    /// `show_modal()`: the `<transient-window>` is a dialog window of its own
    /// (`anchor="dialog"`), open, leaving Escape to the dialog. Its root
    /// answers Escape and reports the close; there is no backdrop, and the
    /// panel is the whole of it: it draws the title row and the "x", and the
    /// window is transparent round its corners.
    #[test]
    fn a_modal_dialog_is_a_dialog_window_of_its_own_without_a_backdrop() {
        let dom = Dialog::create(body())
            .with_title("Delete file".into())
            .show_modal()
            .dom();
        let window = &dom.children.as_ref()[0];
        let NodeType::TransientWindow(cfg) = window.root.get_node_type() else {
            panic!("the wrapper's only child (no invoker) is the dialog's window");
        };
        assert!(cfg.open);
        assert_eq!(cfg.anchor, TransientAnchor::Dialog);
        assert_eq!(cfg.dismiss, TransientDismiss::None);
        assert_eq!(
            cfg.material,
            azul_core::window::WindowBackgroundMaterial::Transparent
        );
        let events: Vec<EventFilter> = window
            .root
            .get_callbacks()
            .as_ref()
            .iter()
            .map(|c| c.event)
            .collect();
        for e in [
            EventFilter::Component(ComponentEventFilter::Dismissed),
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
        ] {
            assert!(events.contains(&e), "{e:?} missing from {events:?}");
        }
        assert!(
            !window.root.style.iter_inline_properties().any(|(p, _)| matches!(
                p,
                CssProperty::BackgroundContent(_)
            )),
            "no backdrop: the parent stays as it is beside the dialog's window"
        );
        let panel = &window.children.as_ref()[0];
        let kids = panel.children.as_ref();
        assert_eq!(kids.len(), 3, "the title, the content and the close box");
        for (kid, class) in kids.iter().zip([
            DIALOG_TITLE_CLASS,
            DIALOG_CONTENT_CLASS,
            DIALOG_CLOSE_CLASS,
        ]) {
            assert!(tc::has_class(kid, class), "{class}");
        }
    }

    /// A message says what it is about itself: the panel draws no title over
    /// its heading, only the row the close box stands in.
    #[test]
    fn a_message_is_not_titled_twice() {
        use crate::widgets::standard_dialogs::{MessageBox, MessageBoxKind};
        let message = MessageBox::create(
            MessageBoxKind::Question,
            "Delete the file?".into(),
            "It is gone then.".into(),
        );
        let dom = Dialog::create(message.dom())
            .with_title("AzNotes".into())
            .show_modal()
            .dom();
        let panel = &dom.children.as_ref()[0].children.as_ref()[0];
        assert!(tc::find(panel, DIALOG_TITLE_CLASS).is_none());
        assert!(tc::find(panel, DIALOG_CLOSE_ROW_CLASS).is_some());
        assert!(tc::find(panel, DIALOG_CLOSE_CLASS).is_some());
    }

    /// Content that begins with the title as its heading is not titled twice:
    /// the title row says it. A heading with something beside it stays, and
    /// the title row goes.
    #[test]
    fn a_heading_that_repeats_the_title_is_said_once() {
        let said = |content: Dom| {
            let dom = Dialog::create(content)
                .with_title("Add server".into())
                .show_modal()
                .dom();
            let panel = &dom.children.as_ref()[0].children.as_ref()[0];
            (
                crate::form_controls::text_content(panel).matches("Add server").count(),
                tc::find(panel, DIALOG_TITLE_CLASS).is_some(),
            )
        };
        let heading = || Dom::create_div().with_child(Dom::create_span_with_text("Add server"));
        let text = || Dom::create_p_with_text("A sentence.");
        let column = |first: Dom| Dom::create_div().with_child(first).with_child(text());
        assert_eq!(said(column(heading())), (1, true));
        assert_eq!(said(Dom::create_div().with_child(column(heading()))), (1, true), "deeper down");
        assert_eq!(said(column(text()).with_child(heading())), (2, true), "not the first words");
        let line = Dom::create_div()
            .with_css("display: flex; flex-direction: row;")
            .with_child(heading())
            .with_child(Dom::create_span_with_text("?"));
        assert_eq!(said(column(line)), (1, false), "the line is the heading");
        let button = crate::widgets::button::Button::create("Add server".into()).dom();
        assert_eq!(said(Dom::create_div().with_child(button)), (2, true), "a button is no heading");
    }

    /// The last thing of the content that holds buttons and nothing else is
    /// the row that stays in sight; content that ends in a text keeps its
    /// own order and scrolls as a whole.
    #[test]
    fn the_last_row_of_buttons_is_the_one_that_stays_in_sight() {
        use crate::widgets::button::Button;
        let buttons = || {
            Dom::create_div()
                .with_child(Button::create("Cancel".into()).dom())
                .with_child(Dom::create_div())
                .with_child(Button::create("Connect".into()).dom())
        };
        let text = || Dom::create_p_with_text("A sentence.");
        let sticky = |content: Dom| {
            let dom = Dialog::create(content).show_modal().dom();
            tc::find(&dom, DIALOG_BUTTONS_CLASS).map(|b| b.children.as_ref().len())
        };
        let column = Dom::create_div().with_child(text()).with_child(buttons());
        assert_eq!(sticky(column.clone()), Some(1));
        assert_eq!(sticky(Dom::create_div().with_child(column)), Some(1), "deeper down");
        assert_eq!(
            sticky(Dom::create_div().with_child(buttons()).with_child(text())),
            None,
            "a text comes last"
        );
        assert_eq!(sticky(text()), None);
        assert_eq!(sticky(buttons()), None, "nothing over them that could scroll");
        let line = Dom::create_div()
            .with_css("display: flex; flex-direction: row;")
            .with_child(text())
            .with_child(Button::create("Close".into()).dom());
        assert_eq!(sticky(Dom::create_div().with_child(text()).with_child(line)), None);
    }

    /// `show()` with an invoker: a popup below the invoker, light-dismissed
    /// by the engine only with `closedby="any"`, and no backdrop handler.
    #[test]
    fn a_non_modal_dialog_opens_below_its_invoker() {
        for (closed_by, dismiss) in [
            (DialogClosedBy::Auto, TransientDismiss::None),
            (DialogClosedBy::Any, TransientDismiss::OutsideOnly),
        ] {
            let dom = Dialog::create(body())
                .with_invoker(Dom::create_p_with_text("Open"))
                .with_closed_by(closed_by)
                .dom();
            let kids = dom.children.as_ref();
            assert_eq!(kids.len(), 2, "[invoker, window]");
            assert!(kids[0]
                .root
                .get_callbacks()
                .as_ref()
                .iter()
                .any(|c| c.event == EventFilter::Hover(HoverEventFilter::Click)));
            let NodeType::TransientWindow(cfg) = kids[1].root.get_node_type() else {
                panic!("the invoker's next sibling is the dialog's window");
            };
            assert!(!cfg.open, "closed until shown");
            assert_eq!(cfg.anchor, TransientAnchor::Bottom);
            assert_eq!(cfg.dismiss, dismiss, "{closed_by:?}");
            assert!(!kids[1]
                .root
                .get_callbacks()
                .as_ref()
                .iter()
                .any(|c| c.event == EventFilter::Hover(HoverEventFilter::LeftMouseDown)));
        }
    }

    /// The panel is announced as a dialog, named by its title ("Dialog"
    /// without one), and the close button - a named push button - comes LAST
    /// in tree order, so the dialog's first tab stop is its content's.
    #[test]
    fn the_panel_is_a_named_dialog_and_its_close_button_comes_last() {
        for (title, name) in [("Delete file", "Delete file"), ("", "Dialog")] {
            let dom = Dialog::create(body()).with_title(title.into()).dom();
            let panel = &dom.children.as_ref()[0].children.as_ref()[0];
            let info = panel
                .root
                .get_accessibility_info()
                .expect("the panel declares its role");
            assert_eq!(info.role, AccessibilityRole::Dialog);
            assert_eq!(
                info.accessibility_name.as_ref().map(crate::engine_words::in_english).as_deref(),
                Some(name)
            );
            let last = panel.children.as_ref().last().expect("children");
            let close = last
                .root
                .get_accessibility_info()
                .expect("the close button is named");
            assert_eq!(close.role, AccessibilityRole::PushButton);
            assert_eq!(
                close.accessibility_name.as_ref().map(crate::engine_words::in_english).as_deref(),
                Some("Close")
            );
        }
    }

    // ------------------------------------------------------------------
    // Showing and closing
    // ------------------------------------------------------------------

    /// A click on the invoker of a closed dialog shows it.
    #[test]
    fn a_click_on_the_invoker_shows_the_dialog() {
        let (styled, data) = rendered(
            Dialog::create(body())
                .with_invoker(Dom::create_p_with_text("Open"))
                .with_modal(true),
        );
        let invoker = index_of(&styled, DIALOG_INVOKER_CLASS);
        let window = index_of(&styled, DIALOG_WINDOW_CLASS);
        let (_, changes) = with_info(styled, invoker, no_keys(), |_| {}, |info| {
            on_dialog_invoker_click(data.clone(), info)
        });
        assert_eq!(opens(&changes), vec![(window, true)]);
    }

    /// A click on the invoker of a dialog that is showing closes it, and -
    /// no `Dismissed` follows a close through the API - reports the close
    /// itself.
    #[test]
    fn a_click_on_the_invoker_of_a_showing_dialog_closes_it_and_reports_close() {
        let log = RefAny::new(Log::default());
        let (styled, data) = rendered(logged(
            Dialog::create(body()).with_invoker(Dom::create_p_with_text("Open")),
            &log,
        ));
        let invoker = index_of(&styled, DIALOG_INVOKER_CLASS);
        let window = index_of(&styled, DIALOG_WINDOW_CLASS);
        let (update, changes) = with_info(
            styled,
            invoker,
            no_keys(),
            |lw| {
                let _ = lw
                    .transient_windows
                    .set_forced_open(NodeId::new(window), true);
            },
            |info| on_dialog_invoker_click(data.clone(), info),
        );
        assert_eq!(opens(&changes), vec![(window, false)]);
        assert_eq!(closes(&log), vec![String::new()], "one close event");
        assert_eq!(update, Update::RefreshDom, "the close callback's update");
    }

    /// Escape in a modal dialog is a close request: `cancel` runs, then the
    /// dialog closes its own window, and the Escape is spent (no default
    /// action). The app's `RefreshDom` reaches every window.
    #[test]
    fn escape_runs_cancel_then_closes_the_dialog() {
        let log = RefAny::new(Log::default());
        let (styled, data) = rendered(logged(Dialog::create(body()).show_modal(), &log));
        let window = index_of(&styled, DIALOG_WINDOW_CLASS);
        let (update, changes) = with_info(styled, window, escape(), is_open(window), |info| {
            on_dialog_key(data.clone(), info)
        });
        assert_eq!(cancels(&log), 1, "cancel ran once");
        assert_eq!(saw_open(&log).0, vec![true], "while the dialog was open");
        assert_eq!(opens(&changes), vec![(window, false)], "and the dialog closed");
        assert!(prevented(&changes), "the Escape is the dialog's");
        assert_eq!(update, Update::RefreshDomAllWindows);
    }

    /// `event.preventDefault()` in `cancel` keeps the dialog open.
    #[test]
    fn a_cancel_handler_that_prevents_default_keeps_the_dialog_open() {
        let log = RefAny::new(Log {
            keep_open: true,
            ..Log::default()
        });
        let (styled, data) = rendered(logged(Dialog::create(body()).show_modal(), &log));
        let window = index_of(&styled, DIALOG_WINDOW_CLASS);
        let (_, changes) = with_info(styled, window, escape(), is_open(window), |info| {
            on_dialog_key(data.clone(), info)
        });
        assert_eq!(cancels(&log), 1, "cancel ran");
        assert!(opens(&changes).is_empty(), "and kept the dialog open");
    }

    /// The page holds its dialogs also while they are closed, and they hear its keys: an Escape in the text of the
    /// page is not theirs. It was taken away from every text of a page with a dialog.
    #[test]
    fn a_closed_dialog_leaves_the_escape_of_its_page_alone() {
        let log = RefAny::new(Log::default());
        let (styled, data) = rendered(logged(Dialog::create(body()).show_modal(), &log));
        let window = index_of(&styled, DIALOG_WINDOW_CLASS);
        let (update, changes) = with_info(styled, window, escape(), |_| {}, |info| on_dialog_key(data.clone(), info));
        assert!(changes.is_empty(), "{changes:?}");
        assert_eq!((cancels(&log), update), (0, Update::DoNothing));
    }

    /// `closedby="none"` (a non-modal dialog's default): Escape does nothing
    /// - no cancel, no close, and the key is left alone. Other keys never
    /// close a dialog.
    #[test]
    fn escape_is_ignored_with_closedby_none_and_other_keys_always() {
        let log = RefAny::new(Log::default());
        let (styled, data) = rendered(logged(Dialog::create(body()).show(), &log));
        let window = index_of(&styled, DIALOG_WINDOW_CLASS);
        let (_, changes) = with_info(styled, window, escape(), |_| {}, |info| {
            on_dialog_key(data.clone(), info)
        });
        assert!(changes.is_empty(), "{changes:?}");
        assert_eq!(cancels(&log), 0);

        let (styled, data) = rendered(logged(Dialog::create(body()).show_modal(), &log));
        let window = index_of(&styled, DIALOG_WINDOW_CLASS);
        let enter = KeyboardState {
            current_virtual_keycode: Some(VirtualKeyCode::Return).into(),
            ..Default::default()
        };
        let (_, changes) = with_info(styled, window, enter, |_| {}, |info| {
            on_dialog_key(data.clone(), info)
        });
        assert!(changes.is_empty(), "{changes:?}");
        assert_eq!(cancels(&log), 0);
    }

    /// The "×" is HTML `close()`: no `cancel`, the return value unchanged.
    /// (A non-modal dialog draws it; a modal one has the system's close box.)
    #[test]
    fn the_close_button_closes_without_a_cancel() {
        let log = RefAny::new(Log::default());
        let (styled, data) = rendered(logged(
            Dialog::create(body())
                .show()
                .with_return_value("kept".into()),
            &log,
        ));
        let window = index_of(&styled, DIALOG_WINDOW_CLASS);
        let close = index_of(&styled, DIALOG_CLOSE_CLASS);
        let (_, changes) = with_info(styled, close, no_keys(), |_| {}, |info| {
            on_dialog_close_button(data.clone(), info)
        });
        assert_eq!(opens(&changes), vec![(window, false)]);
        assert_eq!(cancels(&log), 0, "no cancel");
        assert_eq!(return_value(&data), "kept");
    }

    /// `Dialog::close_from` from a control inside the dialog records the
    /// return value and closes the dialog, without a `cancel`.
    #[test]
    fn close_from_a_control_inside_sets_the_return_value_and_closes() {
        let log = RefAny::new(Log::default());
        let (styled, data) = rendered(logged(Dialog::create(body()).show_modal(), &log));
        let window = index_of(&styled, DIALOG_WINDOW_CLASS);
        let inside = index_of(&styled, "body");
        let (found, changes) = with_info(styled, inside, no_keys(), |_| {}, |mut info| {
            Dialog::close_from(&mut info, node(inside), "ok".into())
        });
        assert!(found, "the control is inside a dialog");
        assert_eq!(opens(&changes), vec![(window, false)]);
        assert_eq!(return_value(&data), "ok");
        assert_eq!(cancels(&log), 0);
    }

    /// `Dialog::request_close_from` runs `cancel` first; prevented, nothing
    /// closes and the return value stays.
    #[test]
    fn request_close_from_runs_cancel_first() {
        let log = RefAny::new(Log {
            keep_open: true,
            ..Log::default()
        });
        let (styled, data) = rendered(logged(Dialog::create(body()).show_modal(), &log));
        let inside = index_of(&styled, "body");
        let (_, changes) = with_info(styled, inside, no_keys(), |_| {}, |mut info| {
            Dialog::request_close_from(&mut info, node(inside), "ok".into())
        });
        assert_eq!(cancels(&log), 1);
        assert!(opens(&changes).is_empty());
        assert_eq!(return_value(&data), "", "a prevented close records nothing");
    }

    /// The engine closed the dialog (`Dismissed`, in the app's window): the
    /// `close` event carries the return value `close_from` recorded.
    #[test]
    fn the_close_event_carries_the_return_value() {
        let log = RefAny::new(Log::default());
        let (styled, data) = rendered(logged(Dialog::create(body()).show_modal(), &log));
        let window = index_of(&styled, DIALOG_WINDOW_CLASS);
        let inside = index_of(&styled, "body");
        let _ = with_info(styled.clone(), inside, no_keys(), |_| {}, |mut info| {
            Dialog::close_from(&mut info, node(inside), "ok".into())
        });
        let (update, _) = with_info(styled, window, no_keys(), |_| {}, |info| {
            on_dialog_dismissed(data.clone(), info)
        });
        assert_eq!(closes(&log), vec!["ok".to_string()]);
        assert_eq!(saw_open(&log).1, vec![false], "once it is closed");
        assert_eq!(update, Update::RefreshDom);
    }

    // ------------------------------------------------------------------
    // Across rebuilds
    // ------------------------------------------------------------------

    fn dataset_of(dialog: Dialog) -> RefAny {
        dialog
            .dom()
            .root
            .get_dataset()
            .cloned()
            .expect("dataset")
    }

    /// The app's rebuild keeps the dialog's return value (the old
    /// allocation) and adopts the new build's configuration.
    #[test]
    fn a_rebuild_keeps_the_return_value_and_adopts_the_new_configuration() {
        let mut old = dataset_of(Dialog::create(body()).show_modal());
        if let Some(mut d) = old.downcast_mut::<DialogData>() {
            d.return_value = "ok".into();
        }
        let new = dataset_of(
            Dialog::create(body())
                .show_modal()
                .with_closed_by(DialogClosedBy::Any),
        );
        let merged = merge_dialog_data(new, old.clone());
        assert_eq!(return_value(&merged), "ok", "the return value survives");
        let mut merged = merged;
        let closed_by = merged
            .downcast_ref::<DialogData>()
            .map(|d| d.closed_by())
            .expect("DialogData");
        assert_eq!(closed_by, DialogClosedBy::Any, "the new closedby is adopted");
    }

    /// The app's `open` going false -> true is a fresh showing: the last
    /// return value is forgotten.
    #[test]
    fn showing_again_through_open_forgets_the_last_return_value() {
        let mut old = dataset_of(Dialog::create(body()).show_modal().with_open(false));
        if let Some(mut d) = old.downcast_mut::<DialogData>() {
            d.return_value = "ok".into();
        }
        let merged = merge_dialog_data(dataset_of(Dialog::create(body()).show_modal()), old);
        assert_eq!(return_value(&merged), "");
    }
}

#[cfg(test)]
mod theme_tests {
    //! The theme is a DOM-level choice: `Dialog`, `Modal` and `Popover`
    //! build their parts from the skin of the theme they carry, flat by
    //! default. The builder is shared, so one set of tests covers all three.

    use azul_core::dom::Dom;
    use azul_css::{
        dynamic_selector::{CssPropertyWithConditions, PseudoStateType},
        props::{
            basic::color::ColorU,
            property::{CssProperty, CssPropertyType},
            style::StyleTextColor,
        },
        AzString,
    };

    use super::*;
    use crate::widgets::{
        modal::Modal,
        popover::Popover,
        themes::{flora, system_palette, theme_checks as tc, OptionUiTheme, UiTheme},
    };

    const FLAT: &str = "__azul-theme-flat";
    const FLORA: &str = "__azul-theme-flora";
    const PANEL: &str = "__azul-native-dialog-panel";
    const TITLE: &str = "__azul-native-dialog-title";
    const CLOSE: &str = "__azul-native-dialog-close";
    const WINDOW: &str = "__azul-native-dialog-window";

    fn body() -> Dom {
        Dom::create_div()
    }

    fn titled(theme: Option<UiTheme>) -> Dialog {
        let d = Dialog::create(body())
            .with_title(AzString::from_const_str("Settings"))
            .show_modal();
        match theme {
            Some(t) => d.with_theme(t),
            None => d,
        }
    }

    /// [`titled`] shown NON-modally.
    fn titled_popup(theme: Option<UiTheme>) -> Dialog {
        titled(theme).show()
    }

    fn panel_of(dom: &Dom) -> &Dom {
        tc::find(dom, PANEL).expect("the dialog has a panel")
    }

    fn bg(node: &Dom, dark: bool) -> Option<ColorU> {
        tc::background(node, dark).and_then(|p| tc::bg_color(&p))
    }

    #[test]
    fn a_dialog_without_a_theme_follows_the_app_theme_flat_by_default() {
        let d = Dialog::create(body());
        assert_eq!(d.theme, OptionUiTheme::None, "no opinion until the app picks one");
        let dom = d.clone().dom();
        assert!(tc::has_class(&dom, FLAT), "the default app theme is flat");
        assert!(!tc::has_class(&dom, FLORA));
        let dom = {
            let _app = azul_core::app_theme::ThemeScope::enter(AzString::from_const_str("flora"));
            d.dom()
        };
        assert!(tc::has_class(&dom, FLORA), "built for flora, it is flora's");
        assert!(!tc::has_class(&dom, FLAT));
    }

    #[test]
    fn set_theme_and_with_theme_agree() {
        let mut a = Dialog::create(body());
        a.set_theme(UiTheme::Flora);
        let b = Dialog::create(body()).with_theme(UiTheme::Flora);
        assert_eq!(a.theme, OptionUiTheme::Some(UiTheme::Flora));
        assert_eq!(a, b);
        let mut m = Modal::create(body());
        m.set_theme(UiTheme::Flora);
        assert_eq!(m, Modal::create(body()).with_theme(UiTheme::Flora));
        let mut p = Popover::new(body(), body());
        p.set_theme(UiTheme::Flora);
        assert_eq!(p, Popover::new(body(), body()).with_theme(UiTheme::Flora));
    }

    #[test]
    fn a_flat_dialog_keeps_its_look_and_takes_the_desktop_palette_in_the_dark() {
        let dom = titled(Some(UiTheme::Flat)).dom();
        assert!(tc::has_class(&dom, FLAT));
        let panel = panel_of(&dom);
        assert_eq!(bg(panel, false), Some(ColorU::rgb(255, 255, 255)), "white paper");
        assert_eq!(
            tc::background(panel, true).map(|p| tc::bg_layers(&p)),
            Some(system_palette::WINDOW_BACKGROUND.as_ref().to_vec()),
            "the dark panel is the desktop's window surface"
        );
    }

    #[test]
    fn a_flora_dialog_panel_is_a_leaf_of_flora_paper_in_light_and_dark() {
        let dom = titled(Some(UiTheme::Flora)).dom();
        assert!(tc::has_class(&dom, FLORA), "the wrapper carries the flora marker");
        let panel = panel_of(&dom);
        assert_eq!(bg(panel, false), Some(flora::LIGHT_SUR));
        assert_eq!(bg(panel, true), Some(flora::DARK_SUR));
        assert_eq!(tc::border_top_color(panel, false, None), Some(flora::LIGHT_BD5));
        assert_eq!(tc::border_top_color(panel, true, None), Some(flora::DARK_BD5));
        assert_eq!(tc::text_color(panel, false), Some(flora::LIGHT_INK2));
        assert_eq!(tc::text_color(panel, true), Some(flora::DARK_INK2));
    }

    #[test]
    fn a_flora_dialog_title_is_set_in_capitals_on_the_header_band() {
        let dom = titled_popup(Some(UiTheme::Flora)).dom();
        let title = tc::find(&dom, TITLE).expect("a titled dialog has a title row");
        for dark in [false, true] {
            let band = tc::background(title, dark).map(|p| tc::bg_layers(&p));
            assert!(
                matches!(
                    band.as_deref(),
                    Some([azul_css::props::style::StyleBackgroundContent::LinearGradient(_)])
                ),
                "dark {dark}: the band is the title row's own background: {band:?}"
            );
            assert_eq!(tc::text_color(title, dark), Some(flora::LIGHT_ON_ACC), "dark {dark}");
        }
        assert!(
            matches!(
                tc::resolve(title, CssPropertyType::TextTransform, false, None),
                Some(CssProperty::TextTransform(_))
            ),
            "the title is set in capitals"
        );
    }

    #[test]
    fn a_flora_dialog_close_button_sits_on_the_band_in_the_paper_ink() {
        let dom = titled_popup(Some(UiTheme::Flora)).dom();
        let close = tc::find(&dom, CLOSE).expect("the dialog has a close button");
        assert_eq!(tc::text_color(close, false), Some(flora::LIGHT_ON_ACC));
        assert_eq!(tc::text_color(close, true), Some(flora::LIGHT_ON_ACC));
    }

    #[test]
    fn the_dialog_close_button_shows_a_focus_ring_in_every_theme_and_mode() {
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let dom = titled_popup(Some(theme)).dom();
            let close = tc::find(&dom, CLOSE).expect("the dialog has a close button");
            assert!(tc::has_focus_ring(close, false), "{theme:?}: no light focus ring");
            assert!(tc::has_focus_ring(close, true), "{theme:?}: no dark focus ring");
            tc::assert_theme_invariants(&format!("dialog {theme:?}"), &dom);
        }
    }

    #[test]
    fn a_flora_focus_ring_lifts_to_the_glow_in_the_dark() {
        let dom = titled_popup(Some(UiTheme::Flora)).dom();
        let close = tc::find(&dom, CLOSE).expect("the dialog has a close button");
        let focus = Some(PseudoStateType::Focus);
        // On the band the ring is the stone's glow by day too: the accent
        // itself would not stand off the band.
        assert_eq!(tc::border_top_color(close, false, focus), Some(flora::LIGHT_GLOW));
        assert_eq!(tc::border_top_color(close, true, focus), Some(flora::DARK_GLOW));
    }

    #[test]
    fn a_flora_modal_keeps_flora_s_warm_backdrop_style_and_paints_no_backdrop() {
        let modal = Modal::create(body())
            .with_open(true)
            .with_theme(UiTheme::Flora);
        let warm = ColorU::new(20, 19, 16, 115);
        assert_eq!(
            modal
                .resolved_backdrop_style()
                .as_ref()
                .iter()
                .find_map(|p| tc::bg_color(&p.property)),
            Some(warm)
        );
        let dom = modal.dom();
        assert!(tc::has_class(&dom, FLORA));
        let window = tc::find(&dom, WINDOW).expect("the modal has a window");
        assert_eq!(
            bg(window, false),
            None,
            "a dialog window of its own: no backdrop behind the panel"
        );
        assert_eq!(bg(panel_of(&dom), false), Some(flora::LIGHT_SUR));
        tc::assert_theme_invariants("modal Flora", &dom);
    }

    #[test]
    fn a_flat_modal_keeps_the_default_dim() {
        let modal = Modal::create(body())
            .with_open(true)
            .with_theme(UiTheme::Flat);
        assert_eq!(modal.resolved_backdrop_style(), default_backdrop_style());
    }

    #[test]
    fn a_flora_popover_panel_floats_on_flora_paper() {
        let pop = Popover::new(body(), body()).with_theme(UiTheme::Flora);
        assert_eq!(
            pop.resolved_content_style()
                .as_ref()
                .iter()
                .find_map(|p| tc::bg_color(&p.property)),
            Some(flora::LIGHT_SUR)
        );
        let dom = pop.dom();
        assert!(tc::has_class(&dom, FLORA));
        let panel = tc::find(&dom, "__azul-native-popover-content").expect("popover panel");
        assert_eq!(bg(panel, false), Some(flora::LIGHT_SUR));
        assert_eq!(bg(panel, true), Some(flora::DARK_SUR));
        assert_eq!(tc::border_top_color(panel, true, None), Some(flora::DARK_BD2));
        tc::assert_theme_invariants("popover Flora", &dom);
        tc::assert_theme_invariants(
            "popover Flat",
            &Popover::new(body(), body()).with_theme(UiTheme::Flat).dom(),
        );
    }

    #[test]
    fn the_theme_changes_the_look_not_the_accessibility_tree() {
        let pairs: [(&str, Dom, Dom); 3] = [
            (
                "dialog",
                titled(Some(UiTheme::Flat)).dom(),
                titled(Some(UiTheme::Flora)).dom(),
            ),
            (
                "modal",
                Modal::create(body())
                    .with_open(true)
                    .with_theme(UiTheme::Flat)
                    .dom(),
                Modal::create(body())
                    .with_open(true)
                    .with_theme(UiTheme::Flora)
                    .dom(),
            ),
            (
                "popover",
                Popover::new(body(), body()).with_theme(UiTheme::Flat).dom(),
                Popover::new(body(), body()).with_theme(UiTheme::Flora).dom(),
            ),
        ];
        for (name, flat, flora_dom) in &pairs {
            assert!(!tc::a11y_outline(flat).is_empty(), "{name}: the outline sees the dialog");
            assert_eq!(tc::a11y_outline(flat), tc::a11y_outline(flora_dom), "{name}");
        }
    }

    #[test]
    fn a_caller_panel_style_wins_over_either_theme() {
        let own = CssPropertyWithConditionsVec::from_vec(alloc::vec![
            CssPropertyWithConditions::simple(CssProperty::const_text_color(StyleTextColor {
                inner: ColorU::rgb(1, 2, 3),
            })),
        ]);
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let dom = titled(Some(theme)).with_panel_style(own.clone()).dom();
            let props: alloc::vec::Vec<CssProperty> = panel_of(&dom)
                .root
                .style
                .iter_inline_properties()
                .map(|(p, _)| p.clone())
                .collect();
            assert_eq!(props, alloc::vec![own.as_ref()[0].property.clone()], "{theme:?}");
        }
    }

    /// R5: the widget's structure (display, flex, alignment, cursor, ...) is
    /// the same in every theme, so it is declared ONCE, outside every
    /// `@theme` block - it holds under flat, flora and any theme to come. A
    /// theme's block carries only its skin.
    #[test]
    fn a_dialog_declares_its_structure_once_for_every_theme() {
        use crate::widgets::themes::theme_blocks::checks::{under, BOTH};
        for theme in BOTH {
            for modal in [false, true] {
                for title in ["", "Settings"] {
                    for show_close_button in [false, true] {
                        let dom = under(theme, || {
                            let mut d = Dialog::create(body())
                                .with_title(AzString::from(title))
                                .with_invoker(Dom::create_div())
                                .with_modal(modal)
                                .with_open(true);
                            d.show_close_button = show_close_button;
                            d.dom()
                        });
                        tc::assert_structure_is_shared(
                            &format!(
                                "dialog (modal: {modal}, title: {title:?}, close button: \
                                 {show_close_button}) built for {}",
                                theme.name()
                            ),
                            &dom,
                            &[],
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod invoker_face_tests {
    use super::*;
    use crate::widgets::{
        button::{Button, ButtonType},
        themes::{theme_checks as tc, UiTheme},
    };

    /// A Danger button as a modal dialog's invoker (AzWidgets' "Delete
    /// file...") has a painted face in both modes and both themes, inside
    /// the invoker's wrapper: the CPU and the GPU paint the same display
    /// list, so a capture without the face points at the renderer.
    #[test]
    fn a_danger_invoker_keeps_its_face_in_both_modes() {
        for theme in [UiTheme::Flat, UiTheme::Flora] {
            let dom = Dialog::create(Dom::create_div())
                .with_title(AzString::from("Delete?"))
                .with_invoker(
                    Button::with_type(AzString::from("Delete file\u{2026}"), ButtonType::Danger)
                        .with_theme(theme)
                        .dom(),
                )
                .with_modal(true)
                .with_theme(theme)
                .dom();
            let button = tc::find(&dom, "__azul-btn-danger").expect("the danger button");
            for dark in [false, true] {
                let face = tc::background(button, dark).expect("a face");
                let painted = tc::bg_color(&face).is_some_and(|c| c.a > 0)
                    || tc::bg_layers(&face).iter().any(|layer| {
                        !matches!(layer, azul_css::props::style::StyleBackgroundContent::Color(c) if c.a == 0)
                    });
                assert!(painted, "{theme:?} dark {dark}: {face:?}");
            }
        }
    }
}

#[cfg(test)]
#[path = "dialog_invoker_a11y_test.rs"]
mod invoker_a11y_test;

#[cfg(test)]
#[path = "dialog_content_test.rs"]
mod dialog_content_test;
