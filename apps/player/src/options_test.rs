use super::*;

#[test]
fn the_volume_is_kept_and_a_damaged_one_is_full_volume() {
    let kept = |text: &str| saved_volume(&BTreeMap::from([(VOLUME.to_string(), text.to_string())]));
    for volume in [0.0f32, 0.3, 0.55, 1.0] {
        assert!((kept(&volume_text(volume)) - volume).abs() < 0.006, "{volume}");
    }
    assert_eq!(kept("250"), 1.0);
    assert_eq!(kept("loud"), 1.0);
    assert_eq!(saved_volume(&BTreeMap::new()), 1.0);
}
