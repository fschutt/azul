//! Tests that declarations in a rule block preserve source order so a later shorthand or longhand
//! overrides an earlier one during cascade.

use azul_css::{
    css::{Css, CssDeclaration},
    props::property::CssPropertyType,
};

/// Every declaration of the stylesheet, in emitted order, as (type, value).
fn declarations(css: &str) -> Vec<(CssPropertyType, String)> {
    let (css, _warnings) = Css::from_string_with_warnings(css.to_string().into());
    css.rules
        .as_ref()
        .iter()
        .flat_map(|rule| rule.declarations.as_ref().iter())
        .filter_map(|decl| match decl {
            CssDeclaration::Static(prop) => Some((prop.get_type(), prop.value())),
            CssDeclaration::Dynamic(_) | CssDeclaration::CustomProperty(_) => None,
        })
        .collect()
}

/// Returns the last `padding-top` value emitted in the block.
fn effective_padding_top(css: &str) -> Option<String> {
    declarations(css)
        .into_iter()
        .filter(|(ty, _)| *ty == CssPropertyType::PaddingTop)
        .map(|(_, value)| value)
        .next_back()
}

#[test]
fn a_shorthand_after_its_longhand_overrides_it() {
    assert_eq!(
        effective_padding_top(".a { padding-top: 5px; padding: 0px; }"),
        effective_padding_top(".a { padding-top: 0px; }"),
        "`padding: 0` comes after `padding-top: 5px`, so the top padding is 0"
    );
}

#[test]
fn a_longhand_after_its_shorthand_overrides_it() {
    assert_eq!(
        effective_padding_top(".a { padding: 0px; padding-top: 5px; }"),
        effective_padding_top(".a { padding-top: 5px; }"),
    );
}

#[test]
fn unrelated_declarations_come_out_in_the_order_they_were_written() {
    let types: Vec<CssPropertyType> = declarations(".a { width: 10px; color: red; height: 5px; }")
        .into_iter()
        .map(|(ty, _)| ty)
        .collect();
    assert_eq!(
        types,
        vec![
            CssPropertyType::Width,
            CssPropertyType::TextColor,
            CssPropertyType::Height,
        ]
    );
}

#[test]
fn a_repeated_shorthand_counts_from_its_last_position() {
    // The second `padding` replaces the first and is ordered after the `padding-top` between them.
    assert_eq!(
        effective_padding_top(".a { padding: 1px; padding-top: 5px; padding: 2px; }"),
        effective_padding_top(".a { padding-top: 2px; }"),
    );
}

#[test]
fn an_invalid_repeat_keeps_the_earlier_value_at_its_earlier_position() {
    // Invalid `padding-top: bogus` is dropped, leaving `padding-top: 5px` ordered before `padding: 0`.
    assert_eq!(
        effective_padding_top(".a { padding-top: 5px; padding: 0px; padding-top: bogus; }"),
        effective_padding_top(".a { padding-top: 0px; }"),
    );
}
