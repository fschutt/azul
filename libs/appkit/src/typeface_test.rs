use super::*;

#[test]
fn the_stack_starts_with_calmet_ui_and_names_garamond_for_what_it_lacks() {
    assert!(STACK.starts_with("\"Calmet UI\", \"EB Garamond\""), "{STACK}");
}

#[test]
fn the_document_declaration_names_the_stack() {
    assert_eq!(DOCUMENT_TEXT_CSS, format!("font-family: {STACK};"));
}

#[test]
fn a_hint_is_italic_and_takes_the_stack_under_flora_only() {
    assert_eq!(HINT_TEXT_CSS, format!("font-style: italic; @theme(flora) {{ font-family: {STACK}; }}"));
}

#[test]
fn the_search_line_sets_its_hint_in_the_same_face_as_every_other_hint() {
    assert_eq!(crate::edit_line_rules::SEARCH_FONT_CSS, HINT_TEXT_CSS);
}

#[test]
fn using_calmet_registers_both_faces_and_sets_the_theme_font() {
    let mut config = AppConfig::create();
    assert!(config.theme_font.as_str().is_empty(), "the engine's own default stays empty");
    use_calmet(&mut config);
    assert_eq!(config.theme_font.as_str(), STACK);
}
