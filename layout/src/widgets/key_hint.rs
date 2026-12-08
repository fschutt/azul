//! The keys of a shortcut hint ("⌃T", "⌘F", "⌃T new tab · ⌃W close"), drawn without a character
//! that no face an app bundles draws.
//!
//! The symbols of the modifier keys (U+2303 control, U+2318 command, U+2325 option) are in no
//! text face an app bundles. A text that holds one makes the layout wait for the listing of the
//! system's fonts, so a hint with them was set in the system font. The icon font has the three
//! keys under their own names, so a hint is a row of runs: the words as they are written and one
//! icon for each key symbol. The words keep the face of the widget.
//!
//! The key symbol of shift (U+21E7) and of tab (U+21E5) have no icon in the font. They stay what
//! the app wrote.

use alloc::{string::String, vec::Vec};

use azul_core::dom::Dom;
use azul_css::dynamic_selector::CssPropertyWithConditions;

/// The no-break space: the space beside a key icon. A space at the edge of a run of words
/// collapses in its own box, so it is this one.
const NBSP: char = '\u{00A0}';

/// The icon of the modifier key symbol `symbol`, if the icon font has one.
#[must_use]
pub(crate) const fn modifier_icon(symbol: char) -> Option<&'static str> {
    match symbol {
        '\u{2303}' => Some("keyboard_control_key"),
        '\u{2318}' => Some("keyboard_command_key"),
        '\u{2325}' => Some("keyboard_option_key"),
        _ => None,
    }
}

/// One run of a hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Run {
    /// Words, as written (a space at the edge is a no-break space, so it stays).
    Words(String),
    /// A key symbol, as the name of its icon.
    Key(&'static str),
}

/// The runs of `hint`: the words between the key symbols, and one `Key` for each symbol that has an
/// icon. A hint with no such symbol is one run of words.
#[must_use]
pub(crate) fn runs(hint: &str) -> Vec<Run> {
    let mut out = Vec::new();
    let mut words = String::new();
    for c in hint.chars() {
        match modifier_icon(c) {
            Some(icon) => {
                if !words.is_empty() {
                    out.push(Run::Words(core::mem::take(&mut words)));
                }
                out.push(Run::Key(icon));
            }
            None => words.push(c),
        }
    }
    if !words.is_empty() {
        out.push(Run::Words(words));
    }
    // The spaces at the edges of a run stay only as no-break spaces.
    if out.iter().any(|r| matches!(r, Run::Key(_))) {
        for run in &mut out {
            if let Run::Words(w) = run {
                let kept = w.trim_matches(' ');
                let mut spaced = String::new();
                if kept.is_empty() {
                    spaced.extend(core::iter::repeat_n(NBSP, w.len()));
                } else {
                    let before = w.len() - w.trim_start_matches(' ').len();
                    let after = w.len() - w.trim_end_matches(' ').len();
                    spaced.extend(core::iter::repeat_n(NBSP, before));
                    spaced.push_str(kept);
                    spaced.extend(core::iter::repeat_n(NBSP, after));
                }
                *w = spaced;
            }
        }
    }
    out
}

/// The row of `hint` when it has a key symbol with an icon: one node for each run, `words` for the
/// words and `key` for a key icon, in a box styled by `row`. `None` when it has none: the caller
/// draws the text as it did.
#[must_use]
pub(crate) fn with_keys(
    hint: &str,
    row: Vec<CssPropertyWithConditions>,
    words: &dyn Fn(String) -> Dom,
    key: &dyn Fn(&'static str) -> Dom,
) -> Option<Dom> {
    let parts = runs(hint);
    if !parts.iter().any(|r| matches!(r, Run::Key(_))) {
        return None;
    }
    let children: Vec<Dom> = parts
        .into_iter()
        .map(|run| match run {
            Run::Words(w) => words(w),
            Run::Key(icon) => key(icon),
        })
        .collect();
    Some(
        Dom::create_div()
            .with_css_props(azul_css::dynamic_selector::CssPropertyWithConditionsVec::from_vec(row))
            .with_children(azul_core::dom::DomVec::from_vec(children)),
    )
}
