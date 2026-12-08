use azul_core::dom::{Dom, NodeType};

use super::key_hint::{modifier_icon, runs, with_keys, Run};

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
