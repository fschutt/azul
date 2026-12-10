//! The outline of a box as it is used (`get_outline_info` in `getters.rs`, CSS UI 4 s4).
//!
//! The engine had no outline: `outline` and its four longhands were dropped as unknown
//! declarations. The width and the colour of a ring have initial values that need a box to be
//! known (`medium`, the text colour), and its lengths need the box's font size, zoom and
//! viewport. These tests pin what a box paints from what its rules say.

use azul_core::{
    dom::Dom,
    id::NodeId,
    styled_dom::{StyledDom, StyledNodeState},
};
use azul_css::{
    compact_cache::DOM_HAS_OUTLINE,
    css::Css,
    props::{basic::color::ColorU, style::border::BorderStyle},
};

use super::*;

const RED: ColorU = ColorU { r: 255, g: 0, b: 0, a: 255 };
const BLUE: ColorU = ColorU { r: 0, g: 0, b: 255, a: 255 };
const GREEN: ColorU = ColorU { r: 0, g: 128, b: 0, a: 255 };

fn viewport() -> PhysicalSize {
    PhysicalSize::new(800.0, 600.0)
}

fn parse(css: &str) -> Css {
    azul_css::parser2::new_from_str(css).0
}

/// A body with one box in it (node 1), cascaded against `css`; the box has the class `b`.
fn styled(css: &str) -> StyledDom {
    let mut dom = Dom::create_body().with_child(Dom::create_div().with_class("b".into()));
    StyledDom::create(&mut dom, parse(css))
}

/// The outline of the box `.b` at rest.
fn outline(css: &str) -> Option<OutlineInfo> {
    let sd = styled(css);
    get_outline_info(&sd, NodeId::new(1), &StyledNodeState::default(), viewport())
}

fn solid(width: f32, offset: f32, color: ColorU) -> Option<OutlineInfo> {
    Some(OutlineInfo { width, offset, style: BorderStyle::Solid, color })
}

/// A box that says nothing about outlines paints none, and neither does one that names a width
/// or a colour but no style: the initial style is `none`.
#[test]
fn a_box_has_no_outline_unless_it_names_a_style() {
    assert_eq!(outline(".b { }"), None);
    assert_eq!(outline(".b { outline-width: 5px; outline-color: red; outline-offset: 2px; }"), None);
    assert_eq!(outline(".b { outline: 5px red; }"), None);
    assert_eq!(outline(".b { outline: none; }"), None);
}

/// The shorthand sets the width, the style and the colour, and leaves the offset at 0.
#[test]
fn the_shorthand_paints_a_ring_of_its_width_style_and_colour() {
    assert_eq!(outline(".b { outline: 2px solid red; }"), solid(2.0, 0.0, RED));
    let dashed = outline(".b { outline: 4px dashed blue; }").unwrap();
    assert_eq!((dashed.width, dashed.style, dashed.color), (4.0, BorderStyle::Dashed, BLUE));
}

/// The four longhands do the same one by one.
#[test]
fn the_longhands_set_each_part() {
    let o = outline(
        ".b { outline-style: dotted; outline-width: 6px; outline-color: green; outline-offset: 3px; }",
    )
    .unwrap();
    assert_eq!(
        o,
        OutlineInfo { width: 6.0, offset: 3.0, style: BorderStyle::Dotted, color: GREEN }
    );
}

/// A width without a declaration is `medium`, 3px; the keywords are 1, 3 and 5px.
#[test]
fn a_ring_without_a_width_is_medium_and_the_keywords_have_their_widths() {
    assert_eq!(outline(".b { outline-style: solid; outline-color: red; }"), solid(3.0, 0.0, RED));
    for (word, px) in [("thin", 1.0), ("medium", 3.0), ("thick", 5.0)] {
        assert_eq!(
            outline(&format!(".b {{ outline: {word} solid red; }}")),
            solid(px, 0.0, RED),
            "{word}"
        );
    }
}

/// A ring without a colour is `currentcolor`: the text colour of the box as it is, inherited or
/// declared. The keyword says the same.
#[test]
fn a_ring_without_a_colour_is_the_text_colour() {
    assert_eq!(outline(".b { color: blue; outline: 2px solid; }"), solid(2.0, 0.0, BLUE));
    assert_eq!(
        outline(".b { color: green; outline: 2px solid red; outline-color: currentcolor; }"),
        solid(2.0, 0.0, GREEN)
    );
    let mut dom = Dom::create_body().with_child(
        Dom::create_div()
            .with_class("p".into())
            .with_child(Dom::create_div().with_class("b".into())),
    );
    let sd = StyledDom::create(&mut dom, parse(".p { color: red; } .b { outline: 2px solid; }"));
    assert_eq!(
        get_outline_info(&sd, NodeId::new(2), &StyledNodeState::default(), viewport()),
        solid(2.0, 0.0, RED)
    );
}

/// `auto` is drawn as a solid line.
#[test]
fn the_style_auto_is_drawn_solid() {
    assert_eq!(outline(".b { outline: auto 2px red; }"), solid(2.0, 0.0, RED));
    assert_eq!(outline(".b { outline-style: auto; outline-color: red; }"), solid(3.0, 0.0, RED));
}

/// Every line style a border has is a style of the ring.
#[test]
fn every_border_line_style_is_a_style_of_the_ring() {
    for (word, style) in [
        ("solid", BorderStyle::Solid),
        ("dotted", BorderStyle::Dotted),
        ("dashed", BorderStyle::Dashed),
        ("double", BorderStyle::Double),
        ("groove", BorderStyle::Groove),
        ("ridge", BorderStyle::Ridge),
        ("inset", BorderStyle::Inset),
        ("outset", BorderStyle::Outset),
    ] {
        let o = outline(&format!(".b {{ outline: 3px {word} red; }}")).unwrap();
        assert_eq!(o.style, style, "{word}");
    }
}

/// Nothing is painted for a ring of no width, a transparent one, or one with no style.
#[test]
fn a_ring_that_paints_nothing_is_none() {
    assert_eq!(outline(".b { outline: 0 solid red; }"), None);
    assert_eq!(outline(".b { outline: 3px solid transparent; }"), None);
    assert_eq!(outline(".b { outline: 3px solid red; outline-style: none; }"), None);
}

/// The offset is a length of either sign.
#[test]
fn the_offset_moves_the_ring_away_from_or_into_the_border_edge() {
    assert_eq!(outline(".b { outline: 2px solid red; outline-offset: 4px; }"), solid(2.0, 4.0, RED));
    assert_eq!(
        outline(".b { outline: 2px solid red; outline-offset: -2px; }"),
        solid(2.0, -2.0, RED)
    );
}

/// An `em` is the font size of the box itself, a `rem` the root's.
#[test]
fn em_and_rem_lengths_follow_the_font_size() {
    assert_eq!(
        outline(".b { font-size: 20px; outline: 0.5em solid red; outline-offset: 0.25em; }"),
        solid(10.0, 5.0, RED)
    );
    let o = outline("body { font-size: 10px; } .b { font-size: 30px; outline: 2rem solid red; }")
        .unwrap();
    assert_eq!(o.width, 20.0);
}

/// A zoomed box scales the ring with it (CSS `zoom`, as it does a border or a radius).
#[test]
fn the_zoom_of_the_box_scales_the_ring() {
    assert_eq!(
        outline(".b { zoom: 2; outline: 2px solid red; outline-offset: 1px; }"),
        solid(4.0, 2.0, RED)
    );
}

/// A length no window can show is read as the greatest there is, and the ring still paints.
#[test]
fn a_length_beyond_the_greatest_is_capped() {
    let o = outline(".b { outline: 100000px solid red; outline-offset: -100000px; }").unwrap();
    assert_eq!(o.width, MAX_OUTLINE_LENGTH_PX);
    assert_eq!(o.offset, -MAX_OUTLINE_LENGTH_PX);
}

/// A rule of a state applies in that state only: the ring of `:hover` is not at rest.
#[test]
fn a_hover_rule_gives_the_ring_while_hovered_only() {
    let sd = styled(".b:hover { outline: 3px solid red; }");
    let hovered = StyledNodeState { hover: true, ..StyledNodeState::default() };
    assert_eq!(get_outline_info(&sd, NodeId::new(1), &StyledNodeState::default(), viewport()), None);
    assert_eq!(get_outline_info(&sd, NodeId::new(1), &hovered, viewport()), solid(3.0, 0.0, RED));
}

/// `inherit` takes the value of the parent, which an outline does not do by itself.
#[test]
fn inherit_takes_the_ring_of_the_parent() {
    let mut dom = Dom::create_body().with_child(
        Dom::create_div()
            .with_class("p".into())
            .with_child(Dom::create_div().with_class("b".into())),
    );
    let sd = StyledDom::create(
        &mut dom,
        parse(
            ".p { outline: 5px dashed blue; } \
             .b { outline-style: inherit; outline-width: inherit; outline-color: inherit; }",
        ),
    );
    let at = |id| get_outline_info(&sd, NodeId::new(id), &StyledNodeState::default(), viewport());
    assert_eq!(at(1).map(|o| (o.width, o.style, o.color)), Some((5.0, BorderStyle::Dashed, BLUE)));
    assert_eq!(at(2), at(1));
    // Without the `inherit` the child has none of it.
    let mut dom = Dom::create_body().with_child(
        Dom::create_div()
            .with_class("p".into())
            .with_child(Dom::create_div().with_class("b".into())),
    );
    let sd = StyledDom::create(&mut dom, parse(".p { outline: 5px dashed blue; }"));
    assert_eq!(
        get_outline_info(&sd, NodeId::new(2), &StyledNodeState::default(), viewport()),
        None
    );
}

/// A document that declares no style other than `none` is never asked: its flag stays clear, and
/// a style that can paint sets it.
#[test]
fn only_a_document_with_a_visible_style_is_asked() {
    let flag = |css: &str| {
        let sd = styled(css);
        sd.css_property_cache
            .ptr
            .compact_cache
            .as_ref()
            .is_some_and(|cc| cc.dom_declared(DOM_HAS_OUTLINE))
    };
    assert!(!flag(".b { color: red; }"));
    assert!(!flag(".b { outline: none; }"));
    assert!(!flag(".b { outline-width: 4px; outline-color: red; }"));
    assert!(flag(".b { outline: 2px solid red; }"));
    assert!(flag(".b:hover { outline-style: dashed; }"));
    assert!(flag(".b { outline-style: inherit; }"));
}
