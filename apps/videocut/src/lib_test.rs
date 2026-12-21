use super::*;

#[test]
fn a_film_is_known_by_its_name_in_any_case() {
    assert!(is_video_name("IMG_0412.MOV") && is_video_name("a.b.mp4"));
    assert!(!is_video_name("tone.wav") && !is_video_name("mov"));
}

#[test]
fn an_effect_field_shows_the_number_typed_into_it() {
    for typed in [7.0f32, 12.5, 33.33, 100.0, 0.01] {
        assert_eq!(shown_value(typed / 100.0 * 100.0), typed);
    }
}
