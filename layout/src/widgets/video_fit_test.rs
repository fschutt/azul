use super::*;

const FILM: (u32, u32) = (640, 360);

fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
    LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h))
}

#[test]
fn a_box_in_the_films_ratio_is_filled() {
    assert_eq!(picture_rect(FILM, LogicalSize::new(480.0, 270.0)), rect(0.0, 0.0, 480.0, 270.0));
    // 363 / (16 / 9) is 204.19: less than a pixel of difference is no letterbox.
    assert_eq!(picture_rect((726, 408), LogicalSize::new(363.0, 204.19)), rect(0.0, 0.0, 363.0, 204.19));
}

#[test]
fn in_another_box_the_picture_is_whole_and_in_the_middle() {
    assert_eq!(picture_rect(FILM, LogicalSize::new(480.0, 400.0)), rect(0.0, 65.0, 480.0, 270.0));
    assert_eq!(picture_rect(FILM, LogicalSize::new(800.0, 270.0)), rect(160.0, 0.0, 480.0, 270.0));
    assert_eq!(picture_rect((360, 640), LogicalSize::new(480.0, 270.0)).size.height, 270.0);
}

#[test]
fn a_frame_is_scaled_to_the_pixels_it_covers_never_out_of_shape() {
    assert_eq!(frame_pixels(FILM, (960, 540)), (960, 540), "the box at scale 2");
    assert_eq!(frame_pixels(FILM, (960, 300)), (533, 300), "not squashed into a flat box");
    assert_eq!(frame_pixels(FILM, (0, 0)), (1, 1));
    assert_eq!(frame_pixels((0, 0), (960, 540)), (960, 540));
}

#[test]
fn a_scaled_frame_has_the_shape_of_the_film() {
    for bounds in [(960, 540), (726, 408), (333, 999), (47, 31)] {
        assert!(same_shape(frame_pixels(FILM, bounds), FILM), "{bounds:?}");
    }
    assert!(!same_shape(FILM, (640, 480)));
    assert!(!same_shape((640, 480), FILM));
}
