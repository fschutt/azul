//! The grid is laid out on px boxes (rows of a fixed height, columns of a fixed width), so it asks nothing of the system's text size:
//! the view's own node pins the scale (`--azul-text-scale-max: 1`, as CodeView and TerminalView do), in both themes. An app that
//! follows the system's text size multiplies the grid's zoom by it.

use azul_css::css::{Css, CssDeclaration};

use super::*;
use crate::widgets::themes::UiTheme;

/// Whether a node's own style declares the cap of the system's text size (`--azul-text-scale-max: 1`).
fn pins_the_text_scale(style: &Css) -> bool {
    style.rules.as_ref().iter().any(|rule| {
        rule.declarations.as_ref().iter().any(|d| {
            matches!(d, CssDeclaration::CustomProperty(c)
                if c.name.as_str() == "azul-text-scale-max" && c.value.as_str() == "1")
        })
    })
}

#[test]
fn the_grid_pins_the_system_text_size_in_every_theme() {
    for (name, theme) in [("flat", UiTheme::Flat), ("flora", UiTheme::Flora)] {
        let dom = CellGrid::create(10, 10).with_theme(theme).dom();
        assert!(pins_the_text_scale(&dom.root.style), "the grid's node under {name}");
    }
}

#[test]
fn the_grid_follows_the_app_theme_and_pins_there_too() {
    let dom = CellGrid::create(10, 10).dom();
    assert!(pins_the_text_scale(&dom.root.style), "a grid that follows the app's theme");
}

#[test]
fn a_zoom_the_app_made_of_the_text_size_is_what_the_grid_lays_out() {
    // 2.0 of the system's text size on a grid at 100 %: the app asks for zoom 2.0, and the column and the row are twice as big
    let mut grid = CellGrid::create(10, 10);
    grid.set_zoom(2.0);
    let resolved = resolve(grid);
    assert!((resolved.geo.header_width - 2.0 * resolved.grid.header_width).abs() < 0.01, "the header column follows the zoom");
}
