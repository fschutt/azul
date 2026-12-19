//! A grid with small crosses instead of lines (`CellGrid::grid_dots`): a cell draws one thin cross in its bottom-right corner
//! where the grid lines are off, a cell with a fill of its own and a selected cell show their colour and no cross, the grid
//! lines win over the crosses, and the cross is one small tile of two background layers (a line each) in both themes and both
//! modes.

use azul_css::{
    css::CssPropertyValue,
    dynamic_selector::CssPropertyWithConditions,
    props::{
        basic::{Direction, DirectionCorner},
        property::CssProperty,
        style::{
            BackgroundPositionHorizontal, BackgroundPositionVertical, StyleBackgroundContent,
            StyleBackgroundRepeat, StyleBackgroundSize,
        },
    },
};

use super::*;
use crate::widgets::themes::{
    decl::{CORNER_CROSS_MID_PX, CORNER_CROSS_PX},
    flat, flora,
};

/// Whether `props` paint the two line layers of the cross.
fn paints_a_dot(props: &[CssPropertyWithConditions]) -> bool {
    props.iter().any(|p| match &p.property {
        CssProperty::BackgroundContent(CssPropertyValue::Exact(layers)) => {
            layers.as_ref().iter().filter(|layer| matches!(layer, StyleBackgroundContent::LinearGradient(_))).count() == 2
        }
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
fn a_grid_draws_its_lines_and_no_crosses_until_they_are_asked_for() {
    let grid = CellGrid::create(10, 10);
    assert!(grid.show_grid_lines);
    assert!(!grid.grid_dots, "the lines are the default");
    assert!(grid.clone().with_grid_dots(true).grid_dots);
    assert!(!grid.with_grid_dots(true).with_grid_dots(false).grid_dots);
}

#[test]
fn with_the_lines_off_and_crosses_on_a_plain_cell_gets_the_cross() {
    for (name, look) in looks() {
        let plain = CellGridCellStyle::default();
        assert!(paints_a_dot(&props(&look, &plain, false, true, false)), "{name}: a plain cell has its dot");
    }
}

#[test]
fn the_grid_lines_win_over_the_crosses() {
    for (name, look) in looks() {
        let plain = CellGridCellStyle::default();
        assert!(!paints_a_dot(&props(&look, &plain, true, true, false)), "{name}: lines on, no dots");
        assert!(!paints_a_dot(&props(&look, &plain, true, false, false)), "{name}: lines on, dots off");
    }
}

#[test]
fn with_the_lines_off_and_no_crosses_a_cell_is_bare() {
    for (name, look) in looks() {
        let plain = CellGridCellStyle::default();
        assert!(!paints_a_dot(&props(&look, &plain, false, false, false)), "{name}");
    }
}

#[test]
fn a_cell_with_a_fill_of_its_own_and_a_selected_cell_show_their_colour_and_no_cross() {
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
fn a_cells_own_border_does_not_take_its_cross_away() {
    // the cross is a background layer, a border is a border: they share no layer
    for (name, look) in looks() {
        let bordered = CellGridCellStyle {
            border_right: OptionColorU::Some(ColorU::new(0, 0, 0, 255)),
            ..CellGridCellStyle::default()
        };
        assert!(paints_a_dot(&props(&look, &bordered, false, true, false)), "{name}");
    }
}

#[test]
fn the_cross_is_a_light_pair_of_layers_and_its_dark_twin_right_after_it() {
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
fn the_cross_stands_on_one_small_tile_in_the_corner_that_does_not_repeat() {
    for (name, look) in looks() {
        let mut tiles = Vec::new();
        let mut corners = Vec::new();
        let mut repeats = Vec::new();
        for p in &look.dot {
            match &p.property {
                CssProperty::BackgroundSize(CssPropertyValue::Exact(v)) => tiles = v.as_ref().to_vec(),
                CssProperty::BackgroundPosition(CssPropertyValue::Exact(v)) => corners = v.as_ref().to_vec(),
                CssProperty::BackgroundRepeat(CssPropertyValue::Exact(v)) => repeats = v.as_ref().to_vec(),
                _ => {}
            }
        }
        assert_eq!(tiles.len(), 2, "{name}: a tile for each line");
        for tile in tiles {
            match tile {
                StyleBackgroundSize::ExactSize(size) => {
                    assert_eq!(size.width.to_pixels_internal(0.0, 16.0, 16.0), CORNER_CROSS_PX, "{name}");
                    assert_eq!(size.height.to_pixels_internal(0.0, 16.0, 16.0), CORNER_CROSS_PX, "{name}");
                }
                other => panic!("{name}: the tile is {other:?}"),
            }
        }
        assert_eq!(corners.len(), 2, "{name}");
        for corner in corners {
            assert!(matches!(corner.horizontal, BackgroundPositionHorizontal::Right), "{name}");
            assert!(matches!(corner.vertical, BackgroundPositionVertical::Bottom), "{name}");
        }
        assert_eq!(repeats, vec![StyleBackgroundRepeat::NoRepeat; 2], "{name}");
    }
}

#[test]
fn the_cross_is_one_vertical_and_one_horizontal_line_of_one_px_on_the_middle_of_its_tile() {
    assert_eq!((CORNER_CROSS_PX, CORNER_CROSS_MID_PX), (5.0, 2.0), "a small mark: arms of 2 px around the middle px");
    for (name, look) in looks() {
        let layers = look
            .dot
            .iter()
            .find_map(|p| match &p.property {
                CssProperty::BackgroundContent(CssPropertyValue::Exact(layers)) => Some(layers.as_ref().to_vec()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{name}: no layers"));
        assert_eq!(layers.len(), 2, "{name}");
        for (layer, from, to) in [(&layers[0], DirectionCorner::Top, DirectionCorner::Bottom), (&layers[1], DirectionCorner::Left, DirectionCorner::Right)] {
            let StyleBackgroundContent::LinearGradient(gradient) = layer else {
                panic!("{name}: the layer is no linear gradient");
            };
            match &gradient.direction {
                Direction::FromTo(corners) => {
                    assert_eq!((corners.dir_from, corners.dir_to), (from, to), "{name}");
                }
                other => panic!("{name}: direction {other:?}"),
            }
            let stops = gradient.stops.as_ref();
            assert_eq!(stops.len(), 6, "{name}: clear, clear, line, line, clear, clear");
            let alpha = |i: usize| stops[i].color.to_color_u_default().a;
            assert_eq!([alpha(0), alpha(1), alpha(4), alpha(5)], [0; 4], "{name}: only the line");
            assert!(alpha(2) > 0 && alpha(3) > 0, "{name}: the line is visible");
            let at = |i: usize| stops[i].offset.normalized() * CORNER_CROSS_PX;
            let mid = CORNER_CROSS_MID_PX;
            assert!((at(2) - mid).abs() < 0.01 && (at(3) - mid - 1.0).abs() < 0.01, "{name}: the line is the middle px: {} to {}", at(2), at(3));
        }
    }
}

#[test]
fn a_grid_without_crosses_builds_the_same_cells_as_before() {
    // the option adds declarations to a cell only where it asks for them
    let g = fixtures::small().with_show_grid_lines(false);
    let plain = g.clone().dom();
    let marked = g.with_grid_dots(true).dom();
    assert_eq!(
        plain.children.as_ref().len(),
        marked.children.as_ref().len(),
        "a cross is two background layers: no node more"
    );
}
