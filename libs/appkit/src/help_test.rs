//! The (?) beside a title: the keyboard and a tap reach it, a screen reader hears its words, and
//! the title keeps its place before it.

use azul::{
    dom::{AccessibilityInfo, TabIndex},
    option::{OptionString, OptionTabIndex},
    prelude::*,
};

use super::{help_mark, with_help};

const WORDS: &str = "The domain stays at its registrar.";

/// The mark is the first child of the tooltip's box.
fn mark(tooltip: &Dom) -> &Dom {
    &tooltip.children.as_slice()[0]
}

/// What the node declares to a screen reader.
fn accessibility(dom: &Dom) -> Option<&AccessibilityInfo> {
    // SAFETY: the pointer is null or the node's live `Box<AccessibilityInfo>`, which lives as
    // long as `dom`; the binding's `AccessibilityInfo` is its `repr(C)` twin.
    unsafe { dom.root.accessibility.cast::<AccessibilityInfo>().as_ref() }
}

#[test]
fn the_keyboard_and_a_tap_reach_the_mark() {
    let tooltip = help_mark(WORDS);
    let mark = mark(&tooltip);
    assert!(matches!(mark.root.get_tab_index(), OptionTabIndex::Some(TabIndex::Auto)));
    let heard: Vec<EventFilter> = mark.root.callbacks.as_slice().iter().map(|cb| cb.event).collect();
    assert!(heard.contains(&EventFilter::Hover(HoverEventFilter::Click)), "a tap: {heard:?}");
    assert!(
        heard.iter().any(|event| matches!(event, EventFilter::Focus(_))),
        "the focus: {heard:?}"
    );
}

#[test]
fn a_screen_reader_hears_the_words_as_the_description() {
    let tooltip = help_mark(WORDS);
    let info = accessibility(mark(&tooltip)).expect("the mark says what it is");
    assert_eq!(info.description, OptionString::Some(WORDS.into()));
    assert!(matches!(info.accessibility_name, OptionString::Some(_)), "it has a name");
}

#[test]
fn the_title_stands_before_the_mark() {
    let row = with_help(Dom::create_span_with_text("Move DNS to Cloudflare"), WORDS);
    assert_eq!(row.children.as_slice().len(), 2);
}
