//! The find bar's arrows are icons of the icon font, not the characters U+2191 and U+2193: no face
//! an app bundles draws them, and a text that holds one makes the layout wait for the system's
//! fonts. The buttons keep their names for a screen reader.

use azul::{callbacks::RefAny, dom::Dom};

use super::{find_bar, FindState};

/// What each node of `dom` is, as the debug text of its type, in drawing order.
fn kinds(dom: &Dom, out: &mut Vec<String>) {
    out.push(format!("{:?}", dom.root.node_type));
    for child in dom.children.as_slice() {
        kinds(child, out);
    }
}

#[test]
fn the_older_and_newer_buttons_of_the_find_bar_draw_arrow_icons_and_no_arrow_character() {
    let _words = crate::l10n::in_english();
    let bar = find_bar(&RefAny::new(()), &FindState::default());
    let mut all = Vec::new();
    kinds(&bar, &mut all);
    let icons: Vec<&String> = all.iter().filter(|k| k.starts_with("Icon")).collect();
    assert_eq!(icons.len(), 2, "one icon for each arrow: {all:?}");
    assert!(icons[0].contains("arrow_upward"), "{:?}", icons[0]);
    assert!(icons[1].contains("arrow_downward"), "{:?}", icons[1]);
    for kind in &all {
        assert!(
            !kind.contains('\u{2191}') && !kind.contains('\u{2193}'),
            "an arrow is drawn as the character: {kind:?}"
        );
    }
}
