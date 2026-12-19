//! The bullet of a list: four petals, the owner's glyph (a 10 by 10 drawing: in each quarter of a circle of radius 5, the room between
//! the outer arc and a curve bowed in to the centre). The editor draws it as a block of the text color clipped to this shape, beside
//! the item, where a disc would stand.

use alloc::vec::Vec;

use azul_core::{
    dom::{AttributeType, Dom, SvgNodeData},
    svg::{SvgMultiPolygon, SvgPathVec},
};
use azul_css::{props::basic::animation::SvgPoint, AzString};

use crate::widgets::spinner::closed;

/// The class of a bullet's petal (an island of the editor: not text, not editable).
pub const PETAL_CLASS: &str = "__azul-rich-petal";

/// How many points one outer arc and one inner curve each take.
const STEPS: usize = 12;

/// One petal of a glyph `size` px wide, in the quarter that runs from 12 o'clock to 3 o'clock, turned by `quarter` quarters clockwise.
fn petal(size: f32, quarter: u8) -> Vec<SvgPoint> {
    let unit = size / 10.0;
    let turn = |x: f32, y: f32| -> SvgPoint {
        // the drawing's centre is (5, 5): turn about it, then scale
        let (dx, dy) = (x - 5.0, y - 5.0);
        let (dx, dy) = match quarter % 4 {
            0 => (dx, dy),
            1 => (-dy, dx),
            2 => (-dx, -dy),
            _ => (dy, -dx),
        };
        SvgPoint { x: (5.0 + dx) * unit, y: (5.0 + dy) * unit }
    };
    let mut points = Vec::with_capacity(2 * STEPS + 2);
    // the outer arc, from 3 o'clock (10, 5) back up to 12 o'clock (5, 0)
    for i in 0..=STEPS {
        #[allow(clippy::cast_precision_loss)] // at most 12 steps
        let a = -core::f32::consts::FRAC_PI_2 * i as f32 / STEPS as f32;
        let (s, c) = a.sin_cos();
        points.push(turn(5.0 + 5.0 * c, 5.0 + 5.0 * s));
    }
    // the inner curve, from (5, 0) to (10, 5): a cubic whose two handles both stand at (6, 4)
    for i in 1..STEPS {
        #[allow(clippy::cast_precision_loss)] // at most 12 steps
        let t = i as f32 / STEPS as f32;
        let u = 1.0 - t;
        let handle = 3.0 * u * u * t + 3.0 * u * t * t;
        let x = u * u * u * 5.0 + handle * 6.0 + t * t * t * 10.0;
        let y = u * u * u * 0.0 + handle * 4.0 + t * t * t * 5.0;
        points.push(turn(x, y));
    }
    points
}

/// The four petals of a glyph `size` px wide, in the user space of a box `size` px wide (one unit per px).
#[must_use]
pub fn petal_shape(size: f32) -> SvgMultiPolygon {
    SvgMultiPolygon::create(SvgPathVec::from_vec((0..4).map(|q| closed(&petal(size, q))).collect()))
}

/// The bullet as DOM: a box `size` px wide at `left`, `top` (px, in its item), filled with the text color and clipped to the petals.
#[must_use]
pub fn petal_dom(size: f32, left: f32, top: f32) -> Dom {
    let fill = Dom::create_div()
        .with_css(&alloc::format!(
            "position: absolute; left: 0px; top: 0px; width: {size}px; height: {size}px; background: system:text;"
        ))
        .with_svg_clip_path(petal_shape(size));
    Dom::create_div()
        .with_class(AzString::from_const_str(PETAL_CLASS))
        .with_attribute(AttributeType::ContentEditable(false))
        .with_css(&alloc::format!(
            "position: absolute; left: {left}px; top: {top}px; width: {size}px; height: {size}px;"
        ))
        .with_svg_data(SvgNodeData::ViewBox { min_x: 0.0, min_y: 0.0, width: size, height: size })
        .with_child(fill)
}

#[cfg(test)]
#[path = "petal_test.rs"]
mod petal_test;
