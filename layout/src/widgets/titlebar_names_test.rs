//! The window controls of the title bar are named buttons for assistive technology: each CSD button declares a push button role
//! and a name that is a KEY of the engine's own words ([`crate::engine_words`]), so a screen reader says "Close", not a glyph,
//! and the launch lint has nothing to say about them.

use azul_core::{
    a11y::AccessibilityRole,
    dom::{Dom, IdOrClass},
    styled_dom::StyledDom,
};

use super::*;

/// The id a control carries.
fn id_of(node: &Dom) -> Option<String> {
    node.root
        .get_ids_and_classes()
        .as_ref()
        .iter()
        .find_map(|c| match c {
            IdOrClass::Id(s) => Some(s.as_str().to_string()),
            IdOrClass::Class(_) => None,
        })
}

/// The three controls of a title bar that has all of them.
fn controls() -> Dom {
    build_button_container(
        &TitlebarButtons::default(),
        OptionColorU::None,
        OptionColorU::None,
        None,
    )
}

#[test]
fn every_window_control_is_a_push_button_named_by_a_key_of_the_engines_words() {
    let container = controls();
    let expected = [
        ("csd-button-minimize", "azul-csd-minimize"),
        // the button's name does not know the frame; the glyph's view inside says Maximize or Restore
        ("csd-button-maximize", "azul-csd-maximize-restore"),
        ("csd-button-close", "azul-csd-close"),
    ];
    let kids = container.children.as_ref();
    assert_eq!(kids.len(), expected.len());
    for (node, (id, key)) in kids.iter().zip(expected) {
        assert_eq!(id_of(node).as_deref(), Some(id));
        let info = node
            .root
            .get_accessibility_info()
            .unwrap_or_else(|| panic!("{id} declares no accessibility info"));
        assert_eq!(info.role, AccessibilityRole::PushButton, "{id}");
        let name = info
            .accessibility_name
            .as_option()
            .unwrap_or_else(|| panic!("{id} has no accessible name"));
        assert!(name.is_localizable(), "{id}: the name is a key, said by the window in its language");
        assert_eq!(name.as_str(), key, "{id}");
        assert!(
            crate::engine_words::engine_word(key, "en-US").is_some()
                && crate::engine_words::engine_word(key, "de-DE").is_some(),
            "{id}: the engine has the words for {key}"
        );
    }
}

#[test]
fn the_launch_lint_has_nothing_to_say_about_the_window_controls_and_does_about_bare_ones() {
    let _guard = azul_core::diagnostics::test_lock().lock();

    azul_core::diagnostics::clear();
    crate::dom_lint::warn_interactive_without_accessibility(&StyledDom::create_from_dom(
        Dom::create_body().with_child(controls()),
    ));
    assert!(
        !azul_core::diagnostics::any_contains("[azul][a11y]"),
        "a named control is not reported: {:?}",
        azul_core::diagnostics::recorded()
    );

    // the control: the same three controls without what this change gives them are what the lint reported on every launch
    azul_core::diagnostics::clear();
    let mut bare = controls();
    for node in bare.children.as_mut() {
        node.root.accessibility = None;
    }
    crate::dom_lint::warn_interactive_without_accessibility(&StyledDom::create_from_dom(
        Dom::create_body().with_child(bare),
    ));
    assert!(
        azul_core::diagnostics::any_contains("[azul][a11y]"),
        "without a name the three controls are reported: {:?}",
        azul_core::diagnostics::recorded()
    );
    azul_core::diagnostics::clear();
}
