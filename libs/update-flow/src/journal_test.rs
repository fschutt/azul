use super::*;
use crate::{check::Finding, flow::tests::Folder};

fn journal() -> Journal {
    let mut before = Findings::default();
    before.note("job", Finding::Works);
    before.note("page", Finding::Page { status: 200, bytes: 7 });
    Journal {
        format: FORMAT,
        part: "azci@here".into(),
        from: "1".into(),
        to: "2".into(),
        stage: Stage::PuttingIn,
        began_ms: 5,
        times: vec![(Stage::Known, 5)],
        before,
        copy: Some("/x".into()),
        why: None,
    }
}

#[test]
fn it_comes_back_as_it_was_written() {
    let folder = Folder::new("journal");
    let place = Place::new(&folder.path().join("deep").join("deeper"));
    assert_eq!(place.read().unwrap(), None);
    place.write(&journal()).unwrap();
    assert_eq!(place.read().unwrap(), Some(journal()));
    place.clear().unwrap();
    place.clear().unwrap();
    assert_eq!(place.read().unwrap(), None);
}

#[test]
fn what_cannot_be_read_is_never_no_update() {
    let folder = Folder::new("journal-bad");
    let place = Place::new(folder.path());
    let file = folder.path().join("update.json");
    std::fs::write(&file, "").unwrap();
    assert!(place.read().is_err());
    std::fs::write(&file, serde_json::to_string(&journal()).unwrap().replace("\"format\":1", "\"format\":2")).unwrap();
    assert!(place.read().unwrap_err().contains("another version"));
    std::fs::write(&file, serde_json::to_string(&journal()).unwrap().replace("putting-in", "sleeping")).unwrap();
    assert!(place.read().is_err());
    std::fs::File::create(&file).unwrap().set_len(MOST_BYTES + 1).unwrap();
    assert!(place.read().unwrap_err().contains("longer"));
}

#[test]
fn half_a_file_beside_it_changes_nothing() {
    let folder = Folder::new("journal-half");
    let place = Place::new(folder.path());
    place.write(&journal()).unwrap();
    std::fs::write(folder.path().join("update.json.part"), "{\"form").unwrap();
    assert_eq!(place.read().unwrap(), Some(journal()));
}
