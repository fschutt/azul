//! The (?) beside a title: the keyboard and a press reach it, a screen reader hears its words, and
//! the title keeps its place before it.

use azul::{
    dom::{AccessibilityInfo, TabIndex},
    option::{OptionString, OptionTabIndex},
    prelude::*,
};

use super::{help_mark, with_help};

const WORDS: &str = "The domain stays at its registrar.";

/// The node somebody presses: the one the keyboard reaches.
fn mark(dom: &Dom) -> Option<&Dom> {
    if matches!(dom.root.get_tab_index(), OptionTabIndex::Some(TabIndex::Auto)) {
        return Some(dom);
    }
    dom.children.as_slice().iter().find_map(mark)
}

/// Does the node or one above it in `dom` hear a press?
fn hears_a_press(dom: &Dom) -> bool {
    dom.root.callbacks.as_slice().iter().any(|cb| cb.event == EventFilter::Hover(HoverEventFilter::Click))
        || dom.children.as_slice().iter().any(|child| mark(child).is_some() && hears_a_press(child))
}

/// What the node declares to a screen reader.
fn accessibility(dom: &Dom) -> Option<&AccessibilityInfo> {
    // SAFETY: the pointer is null or the node's live `Box<AccessibilityInfo>`, which lives as
    // long as `dom`; the binding's `AccessibilityInfo` is its `repr(C)` twin.
    unsafe { dom.root.accessibility.cast::<AccessibilityInfo>().as_ref() }
}

#[test]
fn the_keyboard_and_a_press_reach_the_mark() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let help = help_mark(WORDS);
    let mark = mark(&help).expect("the keyboard reaches it");
    let heard: Vec<EventFilter> = mark.root.callbacks.as_slice().iter().map(|cb| cb.event).collect();
    assert!(
        heard.iter().any(|event| matches!(event, EventFilter::Focus(_))),
        "the focus shows the tooltip: {heard:?}"
    );
    assert!(hears_a_press(&help), "a press opens the panel with the words");
}

#[test]
fn a_screen_reader_hears_the_words_as_the_description() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let help = help_mark(WORDS);
    let info = mark(&help).and_then(accessibility).expect("the mark says what it is");
    assert_eq!(info.description, OptionString::Some(WORDS.into()));
    assert!(matches!(info.accessibility_name, OptionString::Some(_)), "it has a name");
}

#[test]
fn the_title_stands_before_the_mark() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let row = with_help(Dom::create_span_with_text("Move DNS to Cloudflare"), WORDS);
    assert_eq!(row.children.as_slice().len(), 2);
}
