//! The four petals of the bullet.

use super::*;

#[test]
fn the_petals_touch_the_four_points_of_the_circle_and_stay_inside_the_box() {
    let size = 8.0;
    let quarters: Vec<Vec<SvgPoint>> = (0..4).map(|q| petal(size, q)).collect();
    for points in &quarters {
        assert!(points.iter().all(|p| (-0.01..=size + 0.01).contains(&p.x) && (-0.01..=size + 0.01).contains(&p.y)));
    }
    let near = |p: &SvgPoint, x: f32, y: f32| (p.x - x).abs() < 0.01 && (p.y - y).abs() < 0.01;
    // the first petal runs from 3 o'clock to 12 o'clock
    assert!(near(&quarters[0][0], size, size / 2.0));
    assert!(near(&quarters[0][STEPS], size / 2.0, 0.0));
    // the next one is turned a quarter clockwise: from 6 o'clock to 3 o'clock
    assert!(near(&quarters[1][0], size / 2.0, size));
    assert!(near(&quarters[1][STEPS], size, size / 2.0));
}

#[test]
fn the_centre_of_the_glyph_is_open() {
    // the inner curves bow in to (6, 4) of the drawing, never to its centre (5, 5)
    let size = 10.0;
    for q in 0..4 {
        for p in petal(size, q) {
            let d = ((p.x - 5.0).powi(2) + (p.y - 5.0).powi(2)).sqrt();
            assert!(d > 1.0, "a petal reaches the centre: {p:?}");
        }
    }
}

#[test]
fn the_shape_has_four_petals() {
    assert_eq!(petal_shape(8.0).rings.as_ref().len(), 4);
}
