use azul_storage::testing::TempDir;

use super::*;

fn store(dir: &TempDir) -> Store {
    let store = Store::new(dir.path());
    store.ensure().unwrap();
    store
}

#[test]
fn a_status_round_trips_and_a_note_is_one_line() {
    let status = Status { checked: 1_800_000_000, state: State::Refused, version: 4, root: Some([9; 32]), note: "refused\nthe signature\tis not valid".to_string() };
    let text = status.to_text();
    assert_eq!(text.lines().count(), 6, "{text}");
    let back = Status::parse(&text).unwrap();
    assert_eq!(back.note, "refused the signature is not valid");
    assert_eq!(Status { note: back.note.clone(), ..status }, back);
    let none = Status { checked: 5, state: State::Waiting, version: 0, root: None, note: String::new() };
    assert_eq!(Status::parse(&none.to_text()).unwrap().root, None);
}

#[test]
fn every_state_has_its_word() {
    for state in [State::Serving, State::Waiting, State::Refused, State::Down] {
        assert_eq!(State::from_word(state.word()), Some(state));
    }
    assert_eq!(State::from_word("fine"), None);
    assert_eq!(Status::parse("azproxy-status 1\nchecked 1\nstate fine\nversion 0\nroot -\nnote x\n").unwrap_err().exit, 78);
}

#[test]
fn the_files_live_in_the_store_and_a_missing_one_is_none() {
    let dir = TempDir::new("azproxy-status");
    let store = store(&dir);
    assert_eq!(Status::load(&store).unwrap(), None);
    assert_eq!(Seen::load(&store), None);
    assert_eq!(load_publisher(&store).unwrap(), None);
    let status = Status { checked: 7, state: State::Serving, version: 2, root: Some([1; 32]), note: "version 2".to_string() };
    status.save(&store).unwrap();
    assert_eq!(Status::load(&store).unwrap(), Some(status));
    let seen = Seen { size: 4096, etag: Some("abc\"def".to_string()), modified: Some(9) };
    seen.save(&store).unwrap();
    assert_eq!(Seen::load(&store), Some(seen));
    save_publisher(&store, &[3; 32]).unwrap();
    assert_eq!(load_publisher(&store).unwrap(), Some([3; 32]));
}

#[test]
fn a_seen_object_without_a_tag_or_a_date_round_trips() {
    let seen = Seen { size: 0, etag: None, modified: None };
    assert_eq!(Seen::parse(&seen.to_text()).unwrap(), seen);
}

#[test]
fn a_damaged_seen_file_is_a_look_made_again_and_a_damaged_status_file_is_refused() {
    let dir = TempDir::new("azproxy-status");
    let store = store(&dir);
    std::fs::write(store.seen_file(), "azproxy-seen 1\nsize many\netag -\nmodified -\n").unwrap();
    assert_eq!(Seen::load(&store), None);
    std::fs::write(store.status_file(), "azproxy-status 1\nchecked x\n").unwrap();
    assert!(Status::load(&store).is_err());
    std::fs::write(store.publisher_file(), "azproxy-publisher 1\nkey abc\n").unwrap();
    assert!(load_publisher(&store).is_err());
}
