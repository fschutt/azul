use super::*;
use crate::{check::Finding, flow::tests::Folder};

fn journal() -> Journal {
    let mut before = Findings::default();
    before.note("job", Finding::Works);
    before.note("page", Finding::Page { status: 200, bytes: 7 });
    Journal { stage: Stage::PuttingIn, times: vec![(Stage::Known, 5)], before, copy: Some("/x".into()), ..Journal::new("azci@here", "1", "2", 5) }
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
    std::fs::write(&file, serde_json::to_string(&journal()).unwrap().replace("\"format\":2", "\"format\":3")).unwrap();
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

#[test]
fn every_stage_has_its_own_word_and_the_file_says_the_same_one() {
    let all: Vec<Stage> = std::iter::successors(Some(Stage::FIRST), |stage| stage.next()).take(50).collect();
    assert_eq!(all.last(), Some(&Stage::OldInPlace));
    let words: std::collections::BTreeSet<&str> = all.iter().map(|stage| stage.word()).collect();
    assert_eq!(words.len(), all.len());
    for stage in all {
        assert_eq!(serde_json::to_string(&stage).unwrap(), format!("\"{}\"", stage.word()));
    }
}
