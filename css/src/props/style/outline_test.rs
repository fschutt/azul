//! Tests for the outline properties: `outline-width`, `outline-style`, `outline-color`,
//! `outline-offset` and the `outline` shorthand.
//!
//! The engine had no outline at all: every one of these declarations was dropped. The shorthand
//! takes the grammar of one side of `border`, and a colour of no value of its own
//! (`currentcolor`, or none) is the text colour as it is when painted, as for a border side.

#[cfg(feature = "parser")]
use super::*;

#[cfg(feature = "parser")]
use crate::{
    css::CssPropertyValue,
    props::property::{
        parse_combined_css_property, parse_css_property, CombinedCssPropertyType, CssProperty,
        CssPropertyType,
    },
};

#[cfg(feature = "parser")]
#[test]
fn outline_width_takes_a_length_and_the_three_keywords() {
    assert_eq!(parse_outline_width("2px").unwrap().inner, PixelValue::px(2.0));
    assert_eq!(parse_outline_width(" 0.5em ").unwrap().inner, PixelValue::em(0.5));
    assert_eq!(parse_outline_width("thin").unwrap().inner, PixelValue::px(1.0));
    assert_eq!(parse_outline_width("medium").unwrap().inner, PixelValue::px(3.0));
    assert_eq!(parse_outline_width("thick").unwrap().inner, PixelValue::px(5.0));
    assert!(parse_outline_width("wide").is_err());
    assert!(parse_outline_width("solid").is_err());
}

#[cfg(feature = "parser")]
#[test]
fn outline_style_has_the_border_styles_and_auto_which_is_drawn_solid() {
    for (word, style) in [
        ("none", BorderStyle::None),
        ("solid", BorderStyle::Solid),
        ("dotted", BorderStyle::Dotted),
        ("dashed", BorderStyle::Dashed),
        ("double", BorderStyle::Double),
        ("groove", BorderStyle::Groove),
        ("ridge", BorderStyle::Ridge),
        ("inset", BorderStyle::Inset),
        ("outset", BorderStyle::Outset),
        ("auto", BorderStyle::Solid),
        ("  AUTO ", BorderStyle::Solid),
    ] {
        assert_eq!(parse_outline_style(word).unwrap().inner, style, "{word:?}");
    }
    assert!(parse_outline_style("wavy").is_err());
    // `hidden` is a style of borders only
    assert!(parse_outline_style("hidden").is_err());
    assert!(parse_combined_css_property(CombinedCssPropertyType::Outline, "2px hidden red").is_err());
    assert!(parse_outline_style("2px").is_err());
}

#[cfg(feature = "parser")]
#[test]
fn outline_color_takes_a_colour_and_a_system_colour_token() {
    assert_eq!(parse_outline_color("red").unwrap().inner, ColorU::RED);
    assert_eq!(
        parse_outline_color("#0000ff").unwrap().inner,
        ColorU::new_rgb(0, 0, 255)
    );
    assert!(parse_outline_color("system:accent").is_ok());
    assert!(parse_outline_color("not-a-colour").is_err());
}

#[cfg(feature = "parser")]
#[test]
fn outline_offset_takes_a_length_and_a_negative_one() {
    assert_eq!(parse_outline_offset("4px").unwrap().inner, PixelValue::px(4.0));
    assert_eq!(parse_outline_offset("-2px").unwrap().inner, PixelValue::px(-2.0));
    assert_eq!(parse_outline_offset("0").unwrap().inner, PixelValue::px(0.0));
    assert!(parse_outline_offset("auto").is_err());
}

#[cfg(feature = "parser")]
#[test]
fn the_four_properties_are_parsed_by_name_and_typed() {
    let map = crate::props::property::get_css_key_map();
    for (name, ty) in [
        ("outline-width", CssPropertyType::OutlineWidth),
        ("outline-style", CssPropertyType::OutlineStyle),
        ("outline-color", CssPropertyType::OutlineColor),
        ("outline-offset", CssPropertyType::OutlineOffset),
    ] {
        assert_eq!(CssPropertyType::from_str(name, &map), Some(ty), "{name}");
        assert_eq!(ty.to_str(), name);
    }
    assert_eq!(
        CombinedCssPropertyType::from_str("outline", &map),
        Some(CombinedCssPropertyType::Outline)
    );
    let p = parse_css_property(CssPropertyType::OutlineWidth, "2px").unwrap();
    assert!(matches!(p, CssProperty::OutlineWidth(CssPropertyValue::Exact(_))));
    assert_eq!(p.get_type(), CssPropertyType::OutlineWidth);
    let p = parse_css_property(CssPropertyType::OutlineStyle, "dashed").unwrap();
    assert!(matches!(p, CssProperty::OutlineStyle(CssPropertyValue::Exact(_))));
    let p = parse_css_property(CssPropertyType::OutlineOffset, "-3px").unwrap();
    assert!(matches!(p, CssProperty::OutlineOffset(CssPropertyValue::Exact(_))));
    assert!(parse_css_property(CssPropertyType::OutlineWidth, "dashed").is_err());
    assert!(parse_css_property(CssPropertyType::OutlineStyle, "2px").is_err());
}

#[cfg(feature = "parser")]
#[test]
fn outline_color_currentcolor_is_the_initial_value_in_any_case() {
    for input in ["currentcolor", "currentColor", " CURRENTCOLOR "] {
        let p = parse_css_property(CssPropertyType::OutlineColor, input).unwrap();
        assert!(
            matches!(p, CssProperty::OutlineColor(CssPropertyValue::Initial)),
            "{input:?}: {p:?}"
        );
    }
    let p = parse_css_property(CssPropertyType::OutlineColor, "#ff0000").unwrap();
    assert!(matches!(p, CssProperty::OutlineColor(CssPropertyValue::Exact(_))));
}

#[cfg(feature = "parser")]
#[test]
fn the_shorthand_sets_width_style_and_colour() {
    let props =
        parse_combined_css_property(CombinedCssPropertyType::Outline, "2px dashed #ff0000")
            .unwrap();
    assert_eq!(props.len(), 3);
    assert_eq!(
        props[0],
        CssProperty::OutlineWidth(OutlineWidth { inner: PixelValue::px(2.0) }.into())
    );
    assert_eq!(
        props[1],
        CssProperty::OutlineStyle(OutlineStyle { inner: BorderStyle::Dashed }.into())
    );
    assert_eq!(
        props[2],
        CssProperty::OutlineColor(OutlineColor { inner: ColorU::RED }.into())
    );
}

#[cfg(feature = "parser")]
#[test]
fn the_shorthand_takes_its_parts_in_any_order_and_the_style_auto() {
    for input in ["solid 3px blue", "blue solid 3px", "3px blue solid", "auto 3px blue"] {
        let props = parse_combined_css_property(CombinedCssPropertyType::Outline, input).unwrap();
        assert_eq!(
            props[0],
            CssProperty::OutlineWidth(OutlineWidth { inner: PixelValue::px(3.0) }.into()),
            "{input}"
        );
        assert_eq!(
            props[1],
            CssProperty::OutlineStyle(OutlineStyle { inner: BorderStyle::Solid }.into()),
            "{input}"
        );
        assert_eq!(
            props[2],
            CssProperty::OutlineColor(OutlineColor { inner: ColorU::new_rgb(0, 0, 255) }.into()),
            "{input}"
        );
    }
}

#[cfg(feature = "parser")]
#[test]
fn the_shorthand_without_a_colour_or_with_currentcolor_resets_the_colour_to_initial() {
    for input in ["2px solid", "2px solid currentcolor", "currentColor solid 2px"] {
        let props = parse_combined_css_property(CombinedCssPropertyType::Outline, input).unwrap();
        assert!(
            matches!(props[2], CssProperty::OutlineColor(CssPropertyValue::Initial)),
            "{input}: {:?}",
            props[2]
        );
    }
}

#[cfg(feature = "parser")]
#[test]
fn the_shorthand_without_a_style_is_the_initial_style_none() {
    // `outline: 2px red` names no style, so it draws nothing (CSS UI 4 s4.1). `none` is a typed
    // keyword of its own for this property, as it is for `border-style`.
    for input in ["2px red", "none"] {
        let props = parse_combined_css_property(CombinedCssPropertyType::Outline, input).unwrap();
        assert!(
            matches!(
                &props[1],
                CssProperty::OutlineStyle(CssPropertyValue::None)
                    | CssProperty::OutlineStyle(CssPropertyValue::Exact(OutlineStyle {
                        inner: BorderStyle::None
                    }))
            ),
            "{input}: {:?}",
            props[1]
        );
    }
}

#[cfg(feature = "parser")]
#[test]
fn the_shorthand_refuses_a_part_it_does_not_know_and_a_part_given_twice() {
    for input in ["", "2px wavy red", "2px 3px solid", "solid dashed", "red blue solid"] {
        assert!(
            parse_combined_css_property(CombinedCssPropertyType::Outline, input).is_err(),
            "{input:?}"
        );
    }
}

#[cfg(feature = "parser")]
#[test]
fn the_shorthand_does_not_set_the_offset() {
    let props = parse_combined_css_property(CombinedCssPropertyType::Outline, "2px solid red")
        .unwrap();
    assert!(props.iter().all(|p| p.get_type() != CssPropertyType::OutlineOffset));
}

#[test]
fn the_defaults_are_medium_none_and_no_offset() {
    assert_eq!(OutlineWidth::default().inner, PixelValue::px(3.0));
    assert_eq!(OutlineStyle::default().inner, BorderStyle::None);
    assert_eq!(OutlineOffset::default().inner, PixelValue::px(0.0));
}

#[cfg(feature = "parser")]
#[test]
fn what_is_printed_parses_back_to_the_same_value() {
    let width = OutlineWidth { inner: PixelValue::px(7.0) };
    assert_eq!(parse_outline_width(&width.print_as_css_value()).unwrap(), width);
    let style = OutlineStyle { inner: BorderStyle::Ridge };
    assert_eq!(parse_outline_style(&style.print_as_css_value()).unwrap(), style);
    let color = OutlineColor { inner: ColorU::new_rgb(10, 20, 30) };
    assert_eq!(parse_outline_color(&color.print_as_css_value()).unwrap(), color);
    let offset = OutlineOffset { inner: PixelValue::px(-4.0) };
    assert_eq!(parse_outline_offset(&offset.print_as_css_value()).unwrap(), offset);
}

#[cfg(feature = "parser")]
#[test]
fn an_error_survives_the_owned_form_and_back() {
    let e = parse_outline_width("wide").unwrap_err();
    assert_eq!(e.to_contained().to_shared(), e);
    let e = parse_outline_style("wavy").unwrap_err();
    assert_eq!(e.to_contained().to_shared(), e);
    let e = parse_outline_color("not-a-colour").unwrap_err();
    assert_eq!(e.to_contained().to_shared(), e);
    let e = parse_outline_offset("auto").unwrap_err();
    assert_eq!(e.to_contained().to_shared(), e);
}

#[cfg(feature = "parser")]
#[test]
fn the_outline_never_asks_for_layout() {
    for ty in [
        CssPropertyType::OutlineWidth,
        CssPropertyType::OutlineStyle,
        CssPropertyType::OutlineColor,
        CssPropertyType::OutlineOffset,
    ] {
        assert!(!ty.can_trigger_relayout(), "{ty:?}");
        assert_eq!(
            ty.relayout_scope(false),
            crate::props::property::RelayoutScope::None,
            "{ty:?}"
        );
    }
}
