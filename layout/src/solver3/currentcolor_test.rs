//! `currentcolor` in the colour properties of a box (`getters.rs`): a border side, a background colour.
//!
//! The keyword names no colour of its own. It is the text colour of the box as it is when the box is
//! painted. Until it was understood, the declaration was dropped (`border-color: currentcolor`,
//! `border-top-color: currentcolor`, `background-color: currentcolor`), and a lower rule or the
//! initial value painted instead.

use azul_core::{
    dom::Dom,
    id::NodeId,
    styled_dom::{StyledDom, StyledNodeState},
};
use azul_css::{
    css::{Css, CssPropertyValue},
    props::{basic::color::ColorU, style::StyleBackgroundContent},
};

use super::*;

const RED: ColorU = ColorU { r: 255, g: 0, b: 0, a: 255 };
const BLUE: ColorU = ColorU { r: 0, g: 0, b: 255, a: 255 };
const GREEN: ColorU = ColorU { r: 0, g: 128, b: 0, a: 255 };

fn parse(css: &str) -> Css {
    azul_css::parser2::new_from_str(css).0
}

/// A body with one box in it (node 1), cascaded against `css`; the box has the class `b`.
fn styled(css: &str) -> StyledDom {
    let mut dom = Dom::create_body().with_child(Dom::create_div().with_class("b".into()));
    StyledDom::create(&mut dom, parse(css))
}

fn sides(sd: &StyledDom) -> [Option<ColorU>; 4] {
    let colors = get_border_info(sd, NodeId::new(1), &StyledNodeState::default()).colors;
    [
        colors.top.and_then(|c| c.get_property().copied()).map(|c| c.inner),
        colors.right.and_then(|c| c.get_property().copied()).map(|c| c.inner),
        colors.bottom.and_then(|c| c.get_property().copied()).map(|c| c.inner),
        colors.left.and_then(|c| c.get_property().copied()).map(|c| c.inner),
    ]
}

fn background(sd: &StyledDom) -> Vec<StyleBackgroundContent> {
    get_background_contents(sd, NodeId::new(1), &StyledNodeState::default())
}

/// `border-color: currentcolor` draws the four sides in the text colour of the box.
#[test]
fn border_color_currentcolor_paints_in_the_text_colour() {
    let sd = styled(".b { color: red; border: 2px solid; border-color: currentcolor; }");
    assert_eq!(sides(&sd), [Some(RED); 4]);
}

/// `border-top-color: currentcolor` takes the top side to the text colour, and no other side.
#[test]
fn border_top_color_currentcolor_is_the_top_side_only() {
    let sd = styled(
        ".b { color: red; border: 2px solid blue; } .b { border-top-color: currentcolor; }",
    );
    assert_eq!(sides(&sd), [Some(RED), Some(BLUE), Some(BLUE), Some(BLUE)]);
}

/// A side named `currentcolor` after one that named a colour is the text colour: the keyword is the
/// initial value, which takes the colour away from the rule before it.
#[test]
fn currentcolor_takes_the_colour_of_an_earlier_rule_away() {
    let sd = styled(
        ".b { color: green; border: 2px solid; border-color: red blue; } \
         .b { border-color: currentcolor blue; }",
    );
    assert_eq!(sides(&sd), [Some(GREEN), Some(BLUE), Some(GREEN), Some(BLUE)]);
}

/// The keyword is the text colour AS IT IS WHEN PAINTED: a text colour the box inherits, and one a
/// transition writes as an override on an ancestor, both reach the side.
#[test]
fn a_currentcolor_side_follows_the_inherited_and_the_overridden_text_colour() {
    use azul_css::props::{property::CssProperty, style::text::StyleTextColor};
    let mut dom = Dom::create_body().with_child(
        Dom::create_div()
            .with_class("p".into())
            .with_child(Dom::create_div().with_class("b".into())),
    );
    let mut sd = StyledDom::create(
        &mut dom,
        parse(".p { color: red; } .b { border: 2px solid; border-left-color: currentcolor; }"),
    );
    let left = |sd: &StyledDom| {
        get_border_info(sd, NodeId::new(2), &StyledNodeState::default())
            .colors
            .left
            .and_then(|c| c.get_property().copied())
            .map(|c| c.inner)
    };
    assert_eq!(left(&sd), Some(RED));
    sd.set_user_property_override_fast(
        &NodeId::new(1),
        &[CssProperty::TextColor(CssPropertyValue::Exact(StyleTextColor { inner: BLUE }))],
    );
    assert_eq!(left(&sd), Some(BLUE));
}

/// `background-color: currentcolor` fills the box with its text colour.
#[test]
fn background_color_currentcolor_paints_in_the_text_colour() {
    let sd = styled(".b { color: red; background-color: currentcolor; }");
    assert_eq!(background(&sd), vec![StyleBackgroundContent::Color(RED)]);
}

/// The `background` shorthand takes the keyword as its colour, in any case.
#[test]
fn the_background_shorthand_takes_currentcolor() {
    let sd = styled(".b { color: green; background: CurrentColor; }");
    assert_eq!(background(&sd), vec![StyleBackgroundContent::Color(GREEN)]);
}

/// A box that does not name `currentcolor` keeps the colour it names.
#[test]
fn a_named_background_colour_is_not_the_text_colour() {
    let sd = styled(".b { color: red; background-color: blue; }");
    assert_eq!(background(&sd), vec![StyleBackgroundContent::Color(BLUE)]);
}
