use crate::vm::paste_places::{place, PASTE_PLACES};

#[test]
fn every_row_has_steps_a_source_and_a_day() {
    for row in &PASTE_PLACES {
        assert!(!row.steps.is_empty(), "{}", row.id);
        assert!(row.url.starts_with("https://") && row.source.starts_with("https://"), "{}", row.id);
        let day: Vec<&str> = row.checked.split('-').collect();
        assert!(day.len() == 3 && day[0].len() == 4 && day.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit())), "{}", row.id);
        assert!(row.steps.iter().chain(row.note.iter()).all(|k| k.starts_with(&format!("azworkspace-paste-{}-", row.id))), "{}", row.id);
    }
    let mut ids: Vec<&str> = PASTE_PLACES.iter().map(|p| p.id).collect();
    ids.dedup();
    assert_eq!(ids.len(), PASTE_PLACES.len());
}

#[test]
fn a_row_is_found_by_its_id() {
    assert_eq!(place("worldstream").map(|p| p.name), Some("Worldstream"));
    assert!(place("nobody").is_none());
}
