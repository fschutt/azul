//! The small (?) beside a title or a field (feature `look`, in `azul`): what somebody may want to
//! read once, and nobody needs to go on, stands behind it and not under the title.
//!
//! The pointer on it or the keyboard focus shows the words as the window's tooltip
//! ([`azul::widgets::Tooltip`]). A press opens them in a small panel under the mark
//! ([`azul::widgets::Popover`]): a phone has no pointer that rests and shows no tooltips, and its
//! panels lie inside the window. A screen reader reads the words as the description of the mark.
//! A wrong password, a server that does not answer and what a click deletes are never behind it:
//! they stand on the page (`apps/DESLOP.md`).

use azul::{
    callbacks::PopoverOnToggleCallbackType,
    dom::{AccessibilityInfo, AccessibilityRole, TabIndex},
    option::OptionString,
    prelude::*,
    str::String as AzString,
    widgets::{Popover, PopoverState, Tooltip},
};

/// The icon of the mark, a Material name.
pub const HELP_ICON: &str = "help_outline";

/// The mark: small and quiet, and never pressed together by a long title beside it. A finger needs more room than a pointer.
const MARK_CSS: &str = if cfg!(any(target_os = "android", target_os = "ios")) {
    "font-size: 18px; width: 44px; height: 44px; display: flex; align-items: center; justify-content: center; flex-shrink: 0; opacity: 0.6;"
} else {
    "font-size: 16px; width: 16px; flex-shrink: 0; opacity: 0.6; cursor: help;"
};

/// The words in their panel: as wide as a phone allows, and lines short enough to read.
const WORDS_CSS: &str = "font-size: 14px; max-width: 300px; font-weight: normal;";

/// A title and its mark side by side.
const ROW_CSS: &str =
    "display: flex; flex-direction: row; align-items: center; gap: 6px; min-width: 0px;";

/// The press is the mark's own: a row or a card that holds the mark does not hear it.
extern "C" fn on_toggle(_: RefAny, mut info: CallbackInfo, _: PopoverState) -> Update {
    info.stop_propagation();
    Update::DoNothing
}

/// The mark that shows `words`: a key of the resources, or words as they are.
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
        .with_accessibility_assign(info);
    let panel = Dom::create_p_with_text(words.clone()).with_css(WORDS_CSS);
    Popover::create(Tooltip::create(mark, words).dom(), panel)
        .with_on_toggle(RefAny::new(()), on_toggle as PopoverOnToggleCallbackType)
        .dom()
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
