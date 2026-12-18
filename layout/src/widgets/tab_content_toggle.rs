//! The tab strip's chevron: ONE per window, the last element of a desktop's tab row (the first of a
//! phone's), folds the content of the tabs away (`^` while the content shows, `v` while it is folded).
//!
//! The state is the WINDOW's ([`azul_core::window::WindowFlags::tab_content_hidden`]), not a widget's: a
//! click on the chevron flips the flag through the window's state and asks for a new `layout()`; every
//! `TabContent` and every ribbon band built for the window with `with_content_toggle(true)` reads it while
//! it is built ([`azul_core::callbacks::build_tab_content_hidden`]) and shows nothing, so the list under the
//! strip gets the room. An app may start a window with the flag set, read it back from the window's state,
//! or flip it with the e2e op `toggle_tab_content`.
//!
//! A window has exactly one chevron whatever its page holds: a strip that asks for it
//! (`TabHeader::with_content_toggle`, `Ribbon::with_content_toggle`) takes it from the build
//! ([`azul_core::callbacks::build_take_tab_content_toggle`]), and the strips after the first are told no.

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole, AccessibilityState, AccessibilityStateVec},
    callbacks::{CoreCallback, CoreCallbackData, Update},
    dom::{Dom, IdOrClass, IdOrClassVec, TabIndex},
    events::{EventFilter, FocusEventFilter, HoverEventFilter},
    refany::{OptionRefAny, RefAny},
};
use azul_css::{dynamic_selector::CssPropertyWithConditionsVec, AzString, OptionString};

use crate::callbacks::CallbackInfo;

/// The class of the chevron.
pub const CONTENT_TOGGLE_CLASS: &str = "__azul-tab-content-toggle";

static CONTENT_TOGGLE_CLASSES: &[IdOrClass] = &[IdOrClass::Class(AzString::from_const_str(CONTENT_TOGGLE_CLASS))];

/// The side of a desktop's chevron, px: as tall as a tab pill, and as wide.
pub const CONTENT_TOGGLE_PX: f32 = 22.0;

/// The chevron's width on a phone, px: the 48 dp a finger needs, as wide as the rail beside it.
pub const CONTENT_TOGGLE_PHONE_PX: f32 = 48.0;

/// The room a touch tab row keeps at its left end for the chevron, which leads it: [`CONTENT_TOGGLE_PHONE_PX`].
/// The one number a touch strip takes its first pill's place from.
#[must_use]
pub(crate) const fn toggle_px() -> f32 {
    CONTENT_TOGGLE_PHONE_PX
}

/// The room beside a desktop chevron, px: the gap to the pill or button before it, and the gap to the row's edge.
const END_GAP_BEFORE_PX: f32 = 4.0;
const END_GAP_AFTER_PX: f32 = 8.0;

/// The room a desktop tab row keeps at its right end for the chevron, which closes it: its side and the gaps beside it.
#[must_use]
pub(crate) const fn end_room_px() -> f32 {
    CONTENT_TOGGLE_PX + END_GAP_BEFORE_PX + END_GAP_AFTER_PX
}

/// The keys of the chevron's name, words of the engine's table (`crate::engine_words`): what a press does.
pub(crate) const KEY_SHOW: &str = "azul-tabs-content-show";
/// See [`KEY_SHOW`].
pub(crate) const KEY_HIDE: &str = "azul-tabs-content-hide";

/// The chevron for a tab row `row` px tall, if this strip of the build may draw it: the window's one
/// chevron goes to the first strip that asks ([`azul_core::callbacks::build_take_tab_content_toggle`]).
/// `face` is the style of a tab pill that is not selected (the strip button's); `touch` says the row
/// is a phone's, where the chevron leads the row.
#[must_use]
pub(crate) fn chevron_for_row(row: f32, face: CssPropertyWithConditionsVec, touch: bool) -> Option<Dom> {
    azul_core::callbacks::build_take_tab_content_toggle()
        .then(|| chevron(azul_core::callbacks::build_tab_content_hidden(), row, face, touch))
}

/// The chevron in `row` px of a tab row, drawn as `hidden` says (`v` while the content is folded,
/// `^` while it shows): an icon button with the button role, the name and the expanded / collapsed
/// state, in the face of a pill that is not selected (`face`). On a desktop it is a square as tall as
/// a pill with a 20 px glyph; on a phone (`touch`) it is [`toggle_px`] wide, as tall as a touch pill,
/// with a 24 px glyph, and a touch strip puts a stretch of leather under it ([`tabs`'s
/// `chevron_over_leather`]) so a pill that slides under it is covered.
#[must_use]
pub(crate) fn chevron(hidden: bool, row: f32, face: CssPropertyWithConditionsVec, touch: bool) -> Dom {
    // The name is a KEY of the engine's words (`engine_words`): the accessibility tree says it in the window's language.
    let name = if hidden { KEY_SHOW } else { KEY_HIDE };
    let glyph = Dom::create_icon(AzString::from_const_str(if hidden {
        "expand_more"
    } else {
        "expand_less"
    }));
    // The pill's face on the box that takes the press, the glyph centred in it.
    #[allow(clippy::cast_precision_loss)] // a few px
    let (width, height, glyph_px) = if touch {
        (toggle_px(), crate::widgets::tabs::TOUCH_PILL_HEIGHT as f32, 24)
    } else {
        (CONTENT_TOGGLE_PX, CONTENT_TOGGLE_PX, 20)
    };
    let pad = ((row - height) / 2.0).max(0.0);
    let mut node = Dom::create_div()
        .with_css_props(face)
        .with_ids_and_classes(IdOrClassVec::from_const_slice(CONTENT_TOGGLE_CLASSES))
        .with_child(glyph)
        .with_tab_index(TabIndex::Auto)
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::PushButton,
            accessibility_name: OptionString::Some(AzString::tr(name)),
            states: AccessibilityStateVec::from_vec(vec![if hidden {
                AccessibilityState::Collapsed
            } else {
                AccessibilityState::Expanded
            }]),
            ..Default::default()
        })
        .with_callbacks(
            vec![
                CoreCallbackData {
                    event: EventFilter::Hover(HoverEventFilter::Click),
                    callback: CoreCallback {
                        cb: on_chevron_click as usize,
                        ctx: OptionRefAny::None,
                    },
                    refany: RefAny::new(()),
                },
                CoreCallbackData {
                    event: EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
                    callback: CoreCallback {
                        cb: on_chevron_key as usize,
                        ctx: OptionRefAny::None,
                    },
                    refany: RefAny::new(()),
                },
            ]
            .into(),
        );
    let (before, after) = if touch { (0.0, 0.0) } else { (END_GAP_BEFORE_PX, END_GAP_AFTER_PX) };
    node.root.set_css(&format!(
        "position: relative; box-sizing: border-box; width: {width}px; height: {height}px; font-size: {glyph_px}px; \
         margin: {pad}px {after}px {pad}px {before}px; cursor: pointer;"
    ));
    node
}

/// Fold the window's tab content away, or show it again: the flag flips in the window's state, and the
/// strip, the panels and the bands are built anew.
pub fn toggle(info: &mut CallbackInfo) -> Update {
    let mut window = info.get_current_window_state().clone();
    window.flags.tab_content_hidden = !window.flags.tab_content_hidden;
    info.modify_window_state(window);
    Update::RefreshDom
}

/// A click on the chevron.
extern "C" fn on_chevron_click(_data: RefAny, mut info: CallbackInfo) -> Update {
    toggle(&mut info)
}

/// Enter or Space on the focused chevron.
extern "C" fn on_chevron_key(_data: RefAny, mut info: CallbackInfo) -> Update {
    use azul_core::window::VirtualKeyCode as K;
    match crate::widgets::roving::plain_key(&info.get_current_keyboard_state()) {
        Some(K::Return | K::Space) => {
            info.prevent_default();
            toggle(&mut info)
        }
        _ => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "tab_content_toggle_test.rs"]
mod tab_content_toggle_test;
