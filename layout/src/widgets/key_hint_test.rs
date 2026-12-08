use azul_core::dom::{Dom, NodeType};

use super::key_hint::{key_hint_dom, key_icon, modifier_icon, runs, with_keys, Run};

fn words(w: &str) -> String {
    String::from(w)
}

#[test]
fn the_three_modifier_keys_have_an_icon_and_the_others_have_none() {
    assert_eq!(modifier_icon('\u{2303}'), Some("keyboard_control_key"));
    assert_eq!(modifier_icon('\u{2318}'), Some("keyboard_command_key"));
    assert_eq!(modifier_icon('\u{2325}'), Some("keyboard_option_key"));
    // Shift and tab have no icon in the font: they stay as written.
    assert_eq!(modifier_icon('\u{21E7}'), None);
    assert_eq!(modifier_icon('\u{21E5}'), None);
    assert_eq!(modifier_icon('T'), None);
}

#[test]
fn a_hint_is_split_at_its_key_symbols_and_keeps_its_spaces() {
    assert_eq!(runs("Ctrl+T"), [Run::Words(words("Ctrl+T"))], "no symbol: one run");
    assert_eq!(runs(""), []);
    assert_eq!(runs("\u{2303}T"), [Run::Key("keyboard_control_key"), Run::Words(words("T"))]);
    assert_eq!(
        runs("\u{2318}\u{21E7}M"),
        [Run::Key("keyboard_command_key"), Run::Words(words("\u{21E7}M"))],
        "shift stays text"
    );
    // The spaces beside a key are no-break spaces, so they do not collapse in the box of the run.
    assert_eq!(
        runs("\u{2303}T new tab \u{00B7} \u{2303}W close"),
        [
            Run::Key("keyboard_control_key"),
            Run::Words(words("T new tab \u{00B7}\u{00A0}")),
            Run::Key("keyboard_control_key"),
            Run::Words(words("W close")),
        ]
    );
    // A run of only spaces keeps each one, once.
    assert_eq!(
        runs("\u{2303}  \u{2303}"),
        [
            Run::Key("keyboard_control_key"),
            Run::Words(words("\u{00A0}\u{00A0}")),
            Run::Key("keyboard_control_key"),
        ]
    );
}

#[test]
fn a_hint_with_a_key_is_a_row_of_its_runs_and_one_without_is_left_to_the_caller() {
    let word = |w: String| Dom::create_text_do_not_use_without_block_level_wrapper(w);
    let key = |icon: &'static str| Dom::create_icon(icon);
    assert!(with_keys("Ctrl+T", Vec::new(), &word, &key).is_none());
    let row = with_keys("\u{2318}F", Vec::new(), &word, &key).expect("a row");
    let kinds: Vec<String> = row
        .children
        .as_ref()
        .iter()
        .map(|c| match c.root.get_node_type() {
            NodeType::Icon(name) => format!("icon({})", name.as_str()),
            NodeType::Text(t) => format!("text({})", t.as_ref().as_str()),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(kinds, ["icon(keyboard_command_key)", "text(F)"]);
}

#[test]
fn the_arrows_and_the_caps_of_named_keys_have_an_icon_and_shift_escape_and_delete_have_none() {
    for (symbol, icon) in [
        ('\u{2191}', "arrow_upward"),
        ('\u{2193}', "arrow_downward"),
        ('\u{2190}', "arrow_back"),
        ('\u{2192}', "arrow_forward"),
        ('\u{21A9}', "keyboard_return"),
        ('\u{21E5}', "keyboard_tab"),
        ('\u{232B}', "backspace"),
        ('\u{21DE}', "keyboard_double_arrow_up"),
        ('\u{21DF}', "keyboard_double_arrow_down"),
        ('\u{2196}', "north_west"),
        ('\u{2198}', "south_east"),
        // The modifiers stay what they were.
        ('\u{2303}', "keyboard_control_key"),
        ('\u{2318}', "keyboard_command_key"),
        ('\u{2325}', "keyboard_option_key"),
    ] {
        assert_eq!(key_icon(symbol), Some(icon), "U+{:04X}", u32::from(symbol));
    }
    for symbol in ['\u{21E7}', '\u{238B}', '\u{2326}', 'T', '1'] {
        assert_eq!(key_icon(symbol), None, "U+{:04X}", u32::from(symbol));
    }
}

#[test]
fn a_hint_of_arrows_is_one_icon_for_each_arrow_and_the_counts_between() {
    assert_eq!(
        runs("\u{2191}1 \u{2193}2"),
        [
            Run::Key("arrow_upward"),
            Run::Words(words("1\u{00A0}")),
            Run::Key("arrow_downward"),
            Run::Words(words("2")),
        ]
    );
    assert_eq!(
        runs("ICE 597 \u{2192} M\u{fc}nchen"),
        [
            Run::Words(words("ICE 597\u{00A0}")),
            Run::Key("arrow_forward"),
            Run::Words(words("\u{00A0}M\u{fc}nchen")),
        ]
    );
}

/// The kinds of the children of `dom`: the icon's name or the paragraph's text.
fn parts(dom: &Dom) -> Vec<String> {
    dom.children
        .as_ref()
        .iter()
        .map(|c| match c.root.get_node_type() {
            NodeType::Icon(name) => format!("icon({})", name.as_str()),
            NodeType::P => match c.children.as_ref()[0].root.get_node_type() {
                NodeType::Text(t) => format!("p({})", t.as_ref().as_str()),
                other => format!("p({other:?})"),
            },
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn the_hint_made_for_an_app_is_a_row_of_paragraphs_and_icons_and_holds_no_key_symbol_as_text() {
    let counts = key_hint_dom("\u{2191}2 \u{2193}10");
    assert_eq!(
        parts(&counts),
        ["icon(arrow_upward)", "p(2\u{00A0})", "icon(arrow_downward)", "p(10)"]
    );
    let command = key_hint_dom("\u{2318}\u{21E7}S");
    assert_eq!(
        parts(&command),
        ["icon(keyboard_command_key)", "p(\u{21E7}S)"],
        "shift has no icon and stays the text of its run"
    );
    // A hint with no key symbol is the one paragraph of its text.
    assert_eq!(parts(&key_hint_dom("Ctrl+Shift+S")), ["p(Ctrl+Shift+S)"]);
    assert_eq!(parts(&key_hint_dom("")), Vec::<String>::new());
}
