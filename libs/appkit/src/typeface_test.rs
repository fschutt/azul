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

#[test]
fn a_bullet_goes_with_the_font_of_the_text() {
    assert_eq!(bullet_of(TextFace::Flora), RichBullet::Petals);
    assert_eq!(bullet_of(TextFace::Family(STACK)), RichBullet::Petals);
    assert_eq!(bullet_of(TextFace::Family("'calmet ui', serif")), RichBullet::Petals);
    assert_eq!(bullet_of(TextFace::Flat), RichBullet::Disc);
    assert_eq!(bullet_of(TextFace::Family("Helvetica Neue, Arial, sans-serif")), RichBullet::Disc);
    assert_eq!(bullet_of(TextFace::Family("EB Garamond, \"Calmet UI\"")), RichBullet::Disc, "the first font counts");
    assert_eq!(bullet_of(TextFace::Family("")), RichBullet::Disc);
}

#[test]
fn the_colours_of_flora_have_floras_text() {
    for name in ["flora", "flora:green"] {
        assert_eq!(TextFace::of_theme_named(name), TextFace::Flora, "{name}");
    }
    for name in ["", "flat", "floral"] {
        assert_eq!(TextFace::of_theme_named(name), TextFace::Flat, "{name}");
    }
}

#[test]
fn the_bold_words_have_garamonds_bold_in_calmet_text_only() {
    let sheets = |face| with_bold_words(Dom::create_div(), face).css.as_slice().len();
    assert_eq!(sheets(TextFace::Flora), 1);
    assert_eq!(sheets(TextFace::Flat), 0);
    assert_eq!(sheets(TextFace::Family("sans-serif")), 0);
    assert!(!BOLD_WORDS_SHEET.contains(FAMILY), "Calmet UI has no bold: {BOLD_WORDS_SHEET}");
}
