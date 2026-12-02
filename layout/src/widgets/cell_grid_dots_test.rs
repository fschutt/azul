//! A grid with dots instead of lines (`CellGrid::grid_dots`): a cell draws one dot in its bottom-right corner where
//! the grid lines are off, a cell with a fill of its own and a selected cell show their colour and no dot, the grid
//! lines win over the dots, and the dot is one small tile of one background layer in both themes and both modes.

use azul_css::{
    css::CssPropertyValue,
    dynamic_selector::CssPropertyWithConditions,
    props::{
        property::CssProperty,
        style::{
            BackgroundPositionHorizontal, BackgroundPositionVertical, StyleBackgroundContent,
            StyleBackgroundRepeat, StyleBackgroundSize,
        },
    },
};

use super::*;
use crate::widgets::themes::{decl::CORNER_DOT_PX, flat, flora};

/// Whether `props` paint a radial-gradient layer (the dot).
fn paints_a_dot(props: &[CssPropertyWithConditions]) -> bool {
    props.iter().any(|p| match &p.property {
        CssProperty::BackgroundContent(CssPropertyValue::Exact(layers)) => layers
            .as_ref()
            .iter()
            .any(|layer| matches!(layer, StyleBackgroundContent::RadialGradient(_))),
        _ => false,
    })
}

/// Both looks of the grid: a rule about the dot holds in each.
fn looks() -> [(&'static str, CellGridLook); 2] {
    [("flat", flat::cell_grid_look()), ("flora", flora::cell_grid_look())]
}

fn props(look: &CellGridLook, style: &CellGridCellStyle, lines: bool, dots: bool, selected: bool) -> Vec<CssPropertyWithConditions> {
    cell_style_props(style, CellGridCellKind::Empty, 1.0, look, lines, dots, selected)
}

#[test]
fn a_grid_draws_its_lines_and_no_dots_until_dots_are_asked_for() {
    let grid = CellGrid::create(10, 10);
    assert!(grid.show_grid_lines);
    assert!(!grid.grid_dots, "the lines are the default");
    assert!(grid.clone().with_grid_dots(true).grid_dots);
    assert!(!grid.with_grid_dots(true).with_grid_dots(false).grid_dots);
}

#[test]
fn with_the_lines_off_and_dots_on_a_plain_cell_gets_the_dot() {
    for (name, look) in looks() {
        let plain = CellGridCellStyle::default();
        assert!(paints_a_dot(&props(&look, &plain, false, true, false)), "{name}: a plain cell has its dot");
    }
}

#[test]
fn the_grid_lines_win_over_the_dots() {
    for (name, look) in looks() {
        let plain = CellGridCellStyle::default();
        assert!(!paints_a_dot(&props(&look, &plain, true, true, false)), "{name}: lines on, no dots");
        assert!(!paints_a_dot(&props(&look, &plain, true, false, false)), "{name}: lines on, dots off");
    }
}

#[test]
fn with_the_lines_off_and_no_dots_a_cell_is_bare() {
    for (name, look) in looks() {
        let plain = CellGridCellStyle::default();
        assert!(!paints_a_dot(&props(&look, &plain, false, false, false)), "{name}");
    }
}

#[test]
fn a_cell_with_a_fill_of_its_own_and_a_selected_cell_show_their_colour_and_no_dot() {
    for (name, look) in looks() {
        let filled = CellGridCellStyle {
            fill: OptionColorU::Some(ColorU::new(255, 255, 0, 255)),
            ..CellGridCellStyle::default()
        };
        assert!(!paints_a_dot(&props(&look, &filled, false, true, false)), "{name}: a filled cell");
        let plain = CellGridCellStyle::default();
        assert!(!paints_a_dot(&props(&look, &plain, false, true, true)), "{name}: a selected cell");
    }
}

#[test]
fn a_cells_own_border_does_not_take_its_dot_away() {
    // the dot is a background layer, a border is a border: they share nothing
    for (name, look) in looks() {
        let bordered = CellGridCellStyle {
            border_right: OptionColorU::Some(ColorU::new(0, 0, 0, 255)),
            ..CellGridCellStyle::default()
        };
        assert!(paints_a_dot(&props(&look, &bordered, false, true, false)), "{name}");
    }
}

#[test]
fn the_dot_is_a_light_layer_and_its_dark_twin_right_after_it() {
    for (name, look) in looks() {
        let first = &look.dot[0];
        let second = &look.dot[1];
        assert!(first.apply_if.is_empty(), "{name}: the light value applies always");
        assert!(!second.apply_if.is_empty(), "{name}: the dark twin is conditional");
        assert_eq!(first.property.get_type(), second.property.get_type(), "{name}: the same property");
        assert!(paints_a_dot(&look.dot[..2]), "{name}");
    }
}

#[test]
fn the_dot_stands_on_one_small_tile_in_the_corner_that_does_not_repeat() {
    for (name, look) in looks() {
        let mut tile = None;
        let mut corner = None;
        let mut repeat = None;
        for p in &look.dot {
            match &p.property {
                CssProperty::BackgroundSize(CssPropertyValue::Exact(v)) => tile = v.as_ref().first().cloned(),
                CssProperty::BackgroundPosition(CssPropertyValue::Exact(v)) => corner = v.as_ref().first().cloned(),
                CssProperty::BackgroundRepeat(CssPropertyValue::Exact(v)) => repeat = v.as_ref().first().cloned(),
                _ => {}
            }
        }
        match tile {
            Some(StyleBackgroundSize::ExactSize(size)) => {
                assert_eq!(size.width.to_pixels_internal(0.0, 16.0, 16.0), CORNER_DOT_PX, "{name}");
                assert_eq!(size.height.to_pixels_internal(0.0, 16.0, 16.0), CORNER_DOT_PX, "{name}");
            }
            other => panic!("{name}: the tile is {other:?}"),
        }
        let corner = corner.unwrap_or_else(|| panic!("{name}: no position"));
        assert!(matches!(corner.horizontal, BackgroundPositionHorizontal::Right), "{name}");
        assert!(matches!(corner.vertical, BackgroundPositionVertical::Bottom), "{name}");
        assert_eq!(repeat, Some(StyleBackgroundRepeat::NoRepeat), "{name}");
    }
}

#[test]
fn the_dot_is_round_solid_in_its_core_and_gone_at_its_edge() {
    for (name, look) in looks() {
        let layer = look
            .dot
            .iter()
            .find_map(|p| match &p.property {
                CssProperty::BackgroundContent(CssPropertyValue::Exact(layers)) => layers.as_ref().first().cloned(),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{name}: no layer"));
        let StyleBackgroundContent::RadialGradient(gradient) = layer else {
            panic!("{name}: the layer is no radial gradient");
        };
        assert!(matches!(gradient.shape, azul_css::props::style::Shape::Circle), "{name}");
        let stops = gradient.stops.as_ref();
        assert_eq!(stops.len(), 3, "{name}");
        let alpha = |i: usize| stops[i].color.to_color_u_default().a;
        assert_eq!(alpha(0), alpha(1), "{name}: solid out to the second stop");
        assert!(alpha(0) > 0, "{name}: the core is visible");
        assert_eq!(alpha(2), 0, "{name}: nothing at the edge");
    }
}

#[test]
fn a_grid_without_dots_builds_the_same_cells_as_before() {
    // the option adds declarations to a cell only where it asks for them
    let g = fixtures::small().with_show_grid_lines(false);
    let plain = g.clone().dom();
    let dotted = g.with_grid_dots(true).dom();
    assert_eq!(
        plain.children.as_ref().len(),
        dotted.children.as_ref().len(),
        "a dot is a background layer: no node more"
    );
}
