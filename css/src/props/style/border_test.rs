//! Tests for `currentcolor` in the border shorthand.
//!
//! The keyword names no colour: the side is drawn in the text colour as it is when painted. Before it
//! was read as an unknown token and the whole declaration was dropped, so a box with
//! `border: 4px solid currentColor` had no border at all.

#[cfg(feature = "parser")]
use super::*;

#[cfg(feature = "parser")]
#[test]
fn currentcolor_in_the_shorthand_names_no_colour_of_its_own() {
    let side = parse_border_side("4px solid currentColor").unwrap();
    assert_eq!(side.border_width, PixelValue::px(4.0));
    assert_eq!(side.border_style, BorderStyle::Solid);
    assert!(!side.color_given, "the side follows the text colour");
}

#[cfg(feature = "parser")]
#[test]
fn currentcolor_is_a_keyword_in_any_case_and_at_any_place() {
    for input in ["currentcolor solid 2px", "solid CURRENTCOLOR 2px", "2px CurrentColor solid"] {
        let side = parse_border_side(input).unwrap();
        assert_eq!(side.border_width, PixelValue::px(2.0), "{input}");
        assert_eq!(side.border_style, BorderStyle::Solid, "{input}");
        assert!(!side.color_given, "{input}");
    }
}

#[cfg(feature = "parser")]
#[test]
fn currentcolor_and_a_colour_together_are_no_declaration() {
    for input in ["1px solid currentcolor red", "1px solid red currentcolor", "currentcolor currentcolor"] {
        assert!(parse_border_side(input).is_err(), "{input}");
    }
}

#[cfg(feature = "parser")]
#[test]
fn a_named_colour_in_the_shorthand_is_still_a_given_colour() {
    let side = parse_border_side("1px solid blue").unwrap();
    assert!(side.color_given);
    assert_eq!(side.border_color, ColorU::BLUE);
}

#[cfg(feature = "parser")]
#[test]
fn currentcolor_in_the_border_color_shorthand_is_a_side_without_a_colour() {
    let sides = parse_style_border_color("CurrentColor").unwrap();
    assert_eq!(
        sides,
        StyleBorderColors { top: None, right: None, bottom: None, left: None }
    );
    let sides = parse_style_border_color("red currentcolor blue").unwrap();
    assert_eq!(sides.top, Some(ColorU::RED));
    assert_eq!(sides.right, None);
    assert_eq!(sides.left, None);
    assert_eq!(sides.bottom, Some(ColorU::BLUE));
    assert!(parse_style_border_color("currentcolor nope").is_err());
}

#[cfg(feature = "parser")]
#[test]
fn border_color_currentcolor_resets_the_sides_it_names_to_the_initial_value() {
    use crate::{
        css::CssPropertyValue,
        props::property::{parse_combined_css_property, CombinedCssPropertyType, CssProperty},
    };
    let props =
        parse_combined_css_property(CombinedCssPropertyType::BorderColor, "currentcolor blue")
            .unwrap();
    assert_eq!(props.len(), 4);
    assert!(matches!(props[0], CssProperty::BorderTopColor(CssPropertyValue::Initial)));
    assert!(matches!(props[1], CssProperty::BorderRightColor(CssPropertyValue::Exact(_))));
    assert!(matches!(props[2], CssProperty::BorderBottomColor(CssPropertyValue::Initial)));
    assert!(matches!(props[3], CssProperty::BorderLeftColor(CssPropertyValue::Exact(_))));
}

#[cfg(feature = "parser")]
#[test]
fn a_border_side_colour_property_takes_currentcolor_in_any_case() {
    use crate::{
        css::CssPropertyValue,
        props::property::{parse_css_property, CssProperty, CssPropertyType},
    };
    for (ty, input) in [
        (CssPropertyType::BorderTopColor, "currentcolor"),
        (CssPropertyType::BorderRightColor, "currentColor"),
        (CssPropertyType::BorderBottomColor, " CURRENTCOLOR "),
        (CssPropertyType::BorderLeftColor, "CurrentColor"),
    ] {
        let property = parse_css_property(ty, input).unwrap();
        assert!(
            matches!(
                property,
                CssProperty::BorderTopColor(CssPropertyValue::Initial)
                    | CssProperty::BorderRightColor(CssPropertyValue::Initial)
                    | CssProperty::BorderBottomColor(CssPropertyValue::Initial)
                    | CssProperty::BorderLeftColor(CssPropertyValue::Initial)
            ),
            "{input:?}: {property:?}"
        );
        assert_eq!(property.get_type(), ty);
    }
    // another property does not take the word as a colour of its own
    assert!(parse_css_property(CssPropertyType::BorderTopWidth, "currentcolor").is_err());
}

#[cfg(feature = "parser")]
#[test]
fn background_color_currentcolor_is_the_token_the_painter_resolves() {
    use crate::props::{
        basic::color::CURRENT_COLOR_TOKEN,
        property::{parse_combined_css_property, CombinedCssPropertyType, CssProperty},
        style::StyleBackgroundContent,
    };
    for input in ["currentcolor", "CurrentColor", "  CURRENTCOLOR"] {
        let props =
            parse_combined_css_property(CombinedCssPropertyType::BackgroundColor, input).unwrap();
        let [CssProperty::BackgroundColor(value)] = props.as_slice() else {
            panic!("one background-color property: {props:?}");
        };
        assert_eq!(
            value.get_property(),
            Some(&StyleBackgroundContent::Color(CURRENT_COLOR_TOKEN)),
            "{input:?}"
        );
    }
}

#[cfg(feature = "parser")]
#[test]
fn the_background_shorthand_takes_currentcolor_as_its_colour() {
    use crate::props::{
        basic::color::CURRENT_COLOR_TOKEN,
        property::{parse_combined_css_property, CombinedCssPropertyType, CssProperty},
        style::StyleBackgroundContent,
    };
    let props =
        parse_combined_css_property(CombinedCssPropertyType::Background, "currentcolor").unwrap();
    let colour = props.iter().find_map(|p| match p {
        CssProperty::BackgroundColor(v) => v.get_property().cloned(),
        _ => None,
    });
    assert_eq!(colour, Some(StyleBackgroundContent::Color(CURRENT_COLOR_TOKEN)));
}
