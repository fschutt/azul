//! An icon beside a button's words keeps room from them: the leading icon a margin on its right, the trailing one on its
//! left. An icon alone, and an icon a caller styled, stay as they are.

use azul_css::props::property::CssPropertyType;

use super::*;

fn has(style: &CssPropertyWithConditionsVec, kind: CssPropertyType) -> bool {
    style.as_slice().iter().any(|p| p.property.get_type() == kind)
}

#[test]
fn a_leading_icon_beside_words_has_room_on_its_right() {
    let b = Button::create(AzString::from("Restore this version")).with_icon(AzString::from("restore"));
    let style = b.drawn_icon_style();
    assert!(has(&style, CssPropertyType::MarginRight));
    assert!(!has(&style, CssPropertyType::MarginLeft));
}

#[test]
fn a_trailing_icon_after_words_has_room_on_its_left() {
    let b = Button::create(AzString::from("Sort")).with_trailing_icon(AzString::from("arrow_drop_down"));
    let style = b.drawn_trailing_icon_style();
    assert!(has(&style, CssPropertyType::MarginLeft));
    assert!(!has(&style, CssPropertyType::MarginRight));
}

#[test]
fn an_icon_alone_has_no_margin() {
    let b = Button::create(AzString::from("")).with_icon(AzString::from("close"));
    assert_eq!(b.drawn_icon_style().as_slice(), b.resolved_icon_style().as_slice());
}

#[test]
fn an_icon_the_caller_styled_is_taken_as_it_is() {
    let mut b = Button::create(AzString::from("Copy")).with_icon(AzString::from("content_copy"));
    b.icon_style = OptionCssPropertyWithConditionsVec::Some(CssPropertyWithConditionsVec::from_const_slice(
        BUTTON_ICON_DEFAULT_STYLE,
    ));
    assert!(!has(&b.drawn_icon_style(), CssPropertyType::MarginRight));
}
