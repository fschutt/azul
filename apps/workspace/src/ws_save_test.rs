use azul_storage::testing::TempDir;

use super::*;

#[test]
fn the_text_is_written_where_the_person_said() {
    let dir = TempDir::new("workspace-save");
    let path = dir.path().join("example.org.zone");
    let words = answer(Place::File(path.clone()), "example.org. IN A 192.0.2.1\n").expect("words");
    assert_eq!(words.key, "azworkspace-adv-saved");
    assert_eq!(std::fs::read_to_string(&path).expect("the file"), "example.org. IN A 192.0.2.1\n");
}

#[test]
fn a_cancel_says_nothing_and_everything_that_went_wrong_is_said() {
    let dir = TempDir::new("workspace-save-not");
    let key = |place: Place| answer(place, "text").map(|words| words.key);
    assert_eq!(key(Place::Cancelled), None);
    assert_eq!(key(Place::NoDialog("no portal".to_string())).as_deref(), Some("azworkspace-save-no-dialog"));
    assert_eq!(key(Place::Elsewhere).as_deref(), Some("azworkspace-save-elsewhere"));
    // a folder of that name is in the way
    assert_eq!(key(Place::File(dir.path().to_path_buf())).as_deref(), Some("azworkspace-save-failed"));
}
