//! The page as the history, the picture and the autosave see it. No window.

use super::*;

fn stroke(s: &mut PaintState, points: usize) {
    for i in 0..points {
        let p = StrokePoint { x: i as f32, y: 10.0, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, barrel_roll_rad: 0.0 };
        if i == 0 {
            s.begin_stroke(p, false);
        } else {
            s.extend_stroke(p);
        }
    }
    s.end_stroke();
}

fn picture() -> RawImage {
    RawImage::create_rgba8(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255], false)
}

#[test]
fn a_picture_is_a_step_and_clear_takes_it_away_and_undo_brings_it_back() {
    let mut s = PaintState::new();
    s.set_background(picture());
    assert!(!s.unexported(), "a picture just opened is no work to lose");
    stroke(&mut s, 3);
    s.clear_all();
    assert!(s.background.is_none() && s.strokes.is_empty());
    assert!(s.undo());
    assert!(s.background.is_some());
    assert_eq!(s.strokes.len(), 1);
    assert!(s.undo() && s.undo());
    assert!(s.background.is_none(), "the import is undone");
    assert!(s.redo());
    assert!(s.background.is_some());
}

#[test]
fn a_picture_under_strokes_is_unexported_work() {
    let mut s = PaintState::new();
    stroke(&mut s, 2);
    s.exported_edits = s.edits;
    s.set_background(picture());
    assert!(s.unexported());
}

#[test]
fn choosing_an_effect_draws_the_canvas_again() {
    let mut s = PaintState::new();
    let rev = s.rev;
    s.set_metaballs(false);
    assert!(s.rev > rev && !s.metaball_mode);
}

#[test]
fn the_shader_is_not_asked_to_draw_more_points_than_it_holds() {
    let mut s = PaintState::new();
    stroke(&mut s, MAX_GPU_BALLS);
    assert!(metaballs_fit_the_gpu(&s.strokes));
    stroke(&mut s, 1);
    assert!(!metaballs_fit_the_gpu(&s.strokes), "the first stroke would lose its start");
}

#[test]
fn a_drawing_in_work_is_autosaved_every_few_seconds() {
    let mut s = PaintState::new();
    assert!(!s.autosave_due(1_000_000), "nothing drawn");
    stroke(&mut s, 2);
    assert!(s.autosave_due(1_000_000));
    s.autosaving = true;
    assert!(!s.autosave_due(1_000_000), "one is on its way");
    s.autosaving = false;
    s.autosaved_ms = 1_000_000;
    assert!(!s.autosave_due(1_000_000 + AUTOSAVE_EVERY_MS - 1));
    assert!(s.autosave_due(1_000_000 + AUTOSAVE_EVERY_MS));
}

#[test]
fn strokes_over_the_edge_of_the_canvas_are_in_the_export() {
    let mut s = PaintState::new();
    stroke(&mut s, 200);
    assert_eq!(export_size((100, 50), &s.strokes, false), (211, 50));
    assert_eq!(export_size((640, 480), &s.strokes, false), (640, 480));
    assert_eq!(export_size((100, 50), &s.strokes, true), (100, 50), "a picture lies on the canvas");
}

#[test]
fn an_svg_of_a_drawing_over_a_picture_holds_the_picture() {
    let mut s = PaintState::new();
    stroke(&mut s, 2);
    let svg = drawing_to_svg(&s.strokes, false, Some(&picture()), (400, 300)).expect("a PNG of two pixels");
    assert!(svg.contains("<image x=\"0\" y=\"50\" width=\"400\" height=\"200\""), "{svg}");
    assert!(svg.contains("href=\"data:image/png;base64,iVBOR"), "{svg}");
    assert!(svg.contains("<line") && svg.ends_with("</svg>"), "{svg}");
    let plain = drawing_to_svg(&s.strokes, false, None, (400, 300)).expect("strokes only");
    assert_eq!(plain, strokes_to_svg(&s.strokes, false));
}
