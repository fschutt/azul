//! The small (?) beside a title or a field (feature `look`, in `azul`): what somebody may want to
//! read once, and nobody needs to go on, stands behind it and not under the title.
//!
//! The pointer on it, the keyboard focus or a tap shows the words as the window's tooltip
//! ([`azul::widgets::Tooltip`]); a screen reader reads them as the description of the mark. A
//! wrong password, a server that does not answer and what a click deletes are never behind it:
//! they stand on the page (`apps/DESLOP.md`).

use azul::{
    dom::{AccessibilityInfo, AccessibilityRole, TabIndex},
    option::OptionString,
    prelude::*,
    str::String as AzString,
    widgets::Tooltip,
};

/// The icon of the mark, a Material name.
pub const HELP_ICON: &str = "help_outline";

/// The mark: small and quiet, and never pressed together by a long title beside it.
const MARK_CSS: &str = "font-size: 16px; width: 16px; flex-shrink: 0; opacity: 0.6; cursor: help;";

/// A title and its mark side by side.
const ROW_CSS: &str =
    "display: flex; flex-direction: row; align-items: center; gap: 6px; min-width: 0px;";

/// What a tap on the mark shows.
struct Said(AzString);

/// A tap says what the pointer's rest and the focus say: a phone has no pointer that rests.
extern "C" fn on_tap(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(words) = data.downcast_ref::<Said>().map(|said| said.0.clone()) {
        info.show_tooltip(words);
    }
    Update::DoNothing
}

/// The mark whose tooltip is `words`: a key of the resources, or words as they are.
#[must_use]
pub fn help_mark(words: &str) -> Dom {
    let words = crate::l10n::label(words);
    let info = AccessibilityInfo {
        description: OptionString::Some(words.clone()),
        ..AccessibilityInfo::named(crate::l10n::label("kit-help"), AccessibilityRole::PushButton)
    };
    let mark = Dom::create_icon(AzString::from(HELP_ICON))
        .with_css(MARK_CSS)
        .with_tab_index(TabIndex::Auto)
        .with_accessibility_assign(info)
        .with_callback(
            EventFilter::Hover(HoverEventFilter::Click),
            RefAny::new(Said(words.clone())),
            on_tap,
        );
    Tooltip::create(mark, words).dom()
}

/// `title` with the mark after it.
#[must_use]
pub fn with_help(title: Dom, words: &str) -> Dom {
    Dom::create_div()
        .with_css(ROW_CSS)
        .with_child(title)
        .with_child(help_mark(words))
}

#[cfg(test)]
#[path = "help_test.rs"]
mod tests;
