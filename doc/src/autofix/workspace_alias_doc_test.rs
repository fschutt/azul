//! The doc line a type alias gets when it has none: one code span, no token-stream spacing.

use super::type_alias_doc;

#[test]
fn a_generic_alias_is_one_code_span_without_spaces_around_the_brackets() {
    assert_eq!(type_alias_doc("CssPropertyValue < LayoutZIndex >"), "Type alias for `CssPropertyValue<LayoutZIndex>`");
}

#[test]
fn nested_generics_and_commas_lose_the_token_stream_spacing() {
    assert_eq!(type_alias_doc("Result < Vec < u8 > , Error >"), "Type alias for `Result<Vec<u8>, Error>`");
}

#[test]
fn a_plain_alias_and_a_path_alias_are_only_wrapped() {
    assert_eq!(type_alias_doc("GridTemplate"), "Type alias for `GridTemplate`");
    assert_eq!(type_alias_doc("azul_css :: props :: Foo"), "Type alias for `azul_css::props::Foo`");
}
