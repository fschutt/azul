//! The raised faces of Flora are flat: a face that stands a little off its ground, not a cushion.
//! The lit lip, the shaded foot and the cast shadow are about half of flora.css's, the stone's gem
//! and its rig keep only a hint of light, and the shade of the left edge and the far corner, which
//! rounded the face, are not laid on.

use azul_css::props::{
    basic::color::{ColorOrSystem, ColorU},
    style::StyleBackgroundContent,
};

use super::*;

/// The colour of a gradient's stop, when it is a colour.
fn stop_colors(layer: &StyleBackgroundContent) -> Vec<ColorU> {
    let stops = match layer {
        StyleBackgroundContent::RadialGradient(g) => g.stops.as_ref(),
        StyleBackgroundContent::LinearGradient(g) => g.stops.as_ref(),
        _ => return Vec::new(),
    };
    stops
        .iter()
        .filter_map(|s| match s.color {
            ColorOrSystem::Color(c) => Some(c),
            ColorOrSystem::System(_) => None,
        })
        .collect()
}

/// How far `c` is from `from` toward `to`, as a share of the distance (red channel).
fn share(from: ColorU, to: ColorU, c: ColorU) -> f32 {
    let (a, b, v) = (f32::from(from.r), f32::from(to.r), f32::from(c.r));
    if (b - a).abs() < 1.0 {
        0.0
    } else {
        (v - a) / (b - a)
    }
}

#[test]
fn the_gem_keeps_a_hint_of_light_not_the_whole_glow_and_shade() {
    let stone = STONE_ACCENT;
    let colors = stop_colors(&gem(stone));
    assert_eq!(colors.len(), 3, "the lit end, the stone, the shaded end");
    assert_eq!(colors[1], stone.stone, "the middle is the stone's own colour");
    let lit = share(stone.stone, stone.glow, colors[0]);
    let shaded = share(stone.stone, stone.deep, colors[2]);
    assert!(lit > 0.2 && lit < 0.6, "the lit end is part of the way to the glow: {lit}");
    assert!(shaded > 0.2 && shaded < 0.6, "the shaded end is part of the way to the deep tone: {shaded}");
}

#[test]
fn a_raised_stone_has_no_shade_on_its_left_edge_or_its_far_corner() {
    for hover in [false, true] {
        let layers = raised_stone(STONE_ACCENT, hover);
        assert!(!layers.contains(&STONE_RIG_LEFT), "hover {hover}: the left edge is not shaded");
        assert!(!layers.contains(&STONE_FAR_CORNER), "hover {hover}: the far corner does not fall away");
        assert!(layers.contains(&STONE_RIG_TOP), "hover {hover}: the top edge keeps its light shade");
        assert_eq!(layers.len(), 4, "hover {hover}: the gem, the bloom, the top shade and the streak");
    }
}

#[test]
fn the_raised_depth_is_about_half_of_what_flora_css_draws() {
    // flora.css: lip .70, foot .10, cast .14 by day; the stone's lip .30 and foot .30.
    assert!(u32::from(RAISED_LIP_DAY) * 10 <= 179 * 7, "the lit lip: {RAISED_LIP_DAY} of 179");
    assert!(u32::from(RAISED_CAST_DAY) * 10 <= 36 * 7, "the cast shadow: {RAISED_CAST_DAY} of 36");
    assert!(u32::from(STONE_LIP) * 10 <= 77 * 7, "the stone's lit lip: {STONE_LIP} of 77");
    assert!(u32::from(STONE_FOOT) * 10 <= 77 * 6, "the stone's foot: {STONE_FOOT} of 77");
    // The three shadows of a raised face, and the three of a stone: the slots are the same ones the
    // pressed state clears.
    assert_eq!(raised_depth().len(), 6, "a lip, a foot and a cast shadow with their night twins");
    assert_eq!(stone_depth().len(), 4, "a lip and a foot, a cast shadow with its night twin");
}
