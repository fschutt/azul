//! The keys of a shortcut hint ("⌃T", "⌘F", "⌃T new tab · ⌃W close", "↑↓"), drawn without a
//! character that no face an app bundles draws.
//!
//! The symbols of the modifier keys (U+2303 control, U+2318 command, U+2325 option) and the
//! arrows and key caps of a Mac keyboard (U+2191, U+2193, U+2190, U+2192, U+21A9, U+21E5, U+232B,
//! U+21DE, U+21DF, U+2196, U+2198) are in no text face an app bundles. A text that holds one
//! makes the layout wait for the listing of the system's fonts, so a hint with them was set in the
//! system font. The icon font has each of them under its own name, so a hint is a row of runs: the
//! words as they are written and one icon for each key symbol. The words keep the face of the
//! widget.
//!
//! The key symbols of shift (U+21E7), escape (U+238B) and forward delete (U+2326) have no icon in
//! the font. They stay what the app wrote.
//!
//! Apps reach this through `Dom::create_key_hint`.

use alloc::{string::String, vec::Vec};

use azul_core::dom::Dom;
use azul_css::dynamic_selector::CssPropertyWithConditions;

/// The no-break space: the space beside a key icon. A space at the edge of a run of words
/// collapses in its own box, so it is this one.
const NBSP: char = '\u{00A0}';

/// The icon of the modifier key symbol `symbol` (control, command, option), if the icon font has
/// one.
#[must_use]
pub(crate) const fn modifier_icon(symbol: char) -> Option<&'static str> {
    match symbol {
        '\u{2303}' => Some("keyboard_control_key"),
        '\u{2318}' => Some("keyboard_command_key"),
        '\u{2325}' => Some("keyboard_option_key"),
        _ => None,
    }
}

/// The icon of the key symbol `symbol` (a modifier, an arrow or the cap of a named key), if the
/// icon font has one.
#[must_use]
pub(crate) const fn key_icon(symbol: char) -> Option<&'static str> {
    match symbol {
        '\u{2191}' => Some("arrow_upward"),
        '\u{2193}' => Some("arrow_downward"),
        '\u{2190}' => Some("arrow_back"),
        '\u{2192}' => Some("arrow_forward"),
        '\u{21A9}' => Some("keyboard_return"),
        '\u{21E5}' => Some("keyboard_tab"),
        '\u{232B}' => Some("backspace"),
        '\u{21DE}' => Some("keyboard_double_arrow_up"),
        '\u{21DF}' => Some("keyboard_double_arrow_down"),
        '\u{2196}' => Some("north_west"),
        '\u{2198}' => Some("south_east"),
        other => modifier_icon(other),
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
        match key_icon(c) {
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

/// The style of the row of a hint made for an app: the runs side by side, in the middle.
const KEY_ROW_CSS: &str = "display: flex; flex-direction: row; align-items: center;";

/// The style of a key icon of a hint made for an app: a little larger than the words, as the
/// glyph of a key sits in a square.
const KEY_ICON_CSS: &str = "font-size: 1.2em; flex-shrink: 0;";

/// The hint `hint` as a row an app can place and style: its words (each a paragraph) and one icon
/// node for each key symbol that has an icon. The words and the icons take the size and the colour
/// of the row. A hint with no key symbol is the one paragraph of its text.
///
/// This is `Dom::create_key_hint`.
#[must_use]
pub fn key_hint_dom(hint: &str) -> Dom {
    let children: Vec<Dom> = runs(hint)
        .into_iter()
        .map(|run| match run {
            Run::Words(w) => crate::widgets::widget_p_with_text(azul_css::AzString::from(w)),
            Run::Key(icon) => {
                Dom::create_icon(azul_css::AzString::from_const_str(icon)).with_css(KEY_ICON_CSS)
            }
        })
        .collect();
    Dom::create_div()
        .with_css(KEY_ROW_CSS)
        .with_children(azul_core::dom::DomVec::from_vec(children))
}

/// The node of the hint `hint` that carries `style`: the paragraph of its text as it was when it
/// has no key symbol with an icon, and the row of [`key_hint_dom`] when it has one. A style of
/// text (size, colour, face) is inherited by the words and the icons of the row.
#[must_use]
pub(crate) fn node(
    hint: &str,
    style: azul_css::dynamic_selector::CssPropertyWithConditionsVec,
) -> Dom {
    if runs(hint).iter().any(|r| matches!(r, Run::Key(_))) {
        key_hint_dom(hint).with_css_props(style)
    } else {
        crate::widgets::widget_p_with_text(azul_css::AzString::from(hint)).with_css_props(style)
    }
}
