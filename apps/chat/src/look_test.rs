use super::*;

#[test]
fn every_colour_the_stylesheet_names_is_in_both_palettes() {
    for dark in [false, true] {
        let text = sheet_text(dark);
        assert!(!text.contains('$'), "a colour was not put in");
        assert!(!text.contains(": ;") && !text.contains("  ;"), "a name no palette has left an empty value");
        assert_eq!(text.matches('{').count(), text.matches('}').count());
    }
    assert_ne!(sheet_text(true), sheet_text(false));
}

#[test]
fn a_person_keeps_their_colour() {
    assert_eq!(tone_of("dev-anna"), tone_of("dev-anna"));
    assert!((0..200).all(|i| tone_of(&format!("device-{i}")) < TONES));
    let used: std::collections::BTreeSet<usize> = (0..200).map(|i| tone_of(&format!("device-{i}"))).collect();
    assert_eq!(used.len(), TONES, "every colour is used");
}
