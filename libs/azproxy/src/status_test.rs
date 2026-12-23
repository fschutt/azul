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
    for state in [State::Serving, State::Waiting, State::Refused, State::Down, State::Expired] {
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
fn a_status_never_makes_the_folder_of_a_site_that_was_taken_away() {
    let dir = TempDir::new("azproxy-status");
    let proxy = Store::new(dir.path().join("lib"));
    let site = proxy.ensure_site("pages.test").unwrap();
    let status = Status { checked: 7, state: State::Waiting, version: 0, root: None, note: String::new() };
    // the folder of the state alone is made again, and nothing else lies beside the file
    std::fs::remove_dir_all(site.state_dir()).unwrap();
    status.save(&site).unwrap();
    status.save(&site).unwrap();
    assert_eq!(Status::load(&site).unwrap(), Some(status.clone()));
    assert_eq!(std::fs::read_dir(site.state_dir()).unwrap().count(), 1);
    std::fs::rename(site.root(), dir.path().join("gone")).unwrap();
    // what a write in the race meets: the question was answered before the folder went
    let error = write_there(&site.status_file(), b"x").unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    status.save(&site).unwrap();
    assert!(!site.root().exists());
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

#[test]
fn the_count_of_the_connections_round_trips_names_few_addresses_and_goes_stale() {
    let dir = TempDir::new("azproxy-status");
    let store = store(&dir);
    let addresses: Vec<(String, usize)> = (0..12).map(|n| (format!("203.0.113.{n}"), 12 - n)).collect();
    let count = Connections { checked: 1000, open: 78, addresses };
    count.save(&store).unwrap();
    let text = std::fs::read_to_string(store.connections_file()).unwrap();
    assert_eq!(text.lines().count(), 3 + MOST_ADDRESSES, "{text}");
    let back = Connections::load_fresh(&store, 1010).unwrap();
    assert_eq!((back.open, back.addresses.len(), back.addresses[0].clone()), (78, MOST_ADDRESSES, ("203.0.113.0".to_string(), 12)));
    assert_eq!(Connections::parse(&back.to_text()).unwrap(), back);
    assert_eq!(Connections::load_fresh(&store, 1000 + CONNECTIONS_FRESH_SECONDS).map(|count| count.open), Some(78));
    assert_eq!(Connections::load_fresh(&store, 1001 + CONNECTIONS_FRESH_SECONDS), None, "a count of a proxy that is not running is not shown");
    assert_eq!(Connections::load_fresh(&store, 900), None, "a count from the future is not shown");
    let none = Connections { checked: 5, open: 0, addresses: Vec::new() };
    assert_eq!(Connections::parse(&none.to_text()).unwrap(), none);
}

#[test]
fn a_damaged_count_of_the_connections_is_not_shown_and_not_read() {
    let dir = TempDir::new("azproxy-status");
    let store = store(&dir);
    for text in ["azproxy-connections 1\nchecked x\nopen 1\n", "azproxy-connections 1\nchecked 5\nopen 1\naddress 1.2.3.4\n", "azproxy-connections 2\nchecked 5\nopen 1\n", "azproxy-connections 1\nchecked 5\nopen 1\nsurplus 1\n"] {
        assert!(Connections::parse(text).is_err(), "{text}");
        std::fs::write(store.connections_file(), text).unwrap();
        assert_eq!(Connections::load_fresh(&store, 6), None, "{text}");
    }
    let many: String = (0..=MOST_ADDRESSES).map(|n| format!("address 10.0.0.{n} 1\n")).collect();
    assert!(Connections::parse(&format!("azproxy-connections 1\nchecked 5\nopen 1\n{many}")).is_err(), "more addresses than the file holds");
}

#[test]
fn memory_status_round_trips_caps_sites_and_expires() {
    let dir = TempDir::new("azproxy-status");
    let store = store(&dir);
    let sites: Vec<SiteMemory> = (0..MOST_MEMORY_SITES + 5)
        .map(|n| SiteMemory { host: format!("s{n}.test"), pinned: n % 2 == 0, index_bytes: 100, body_bytes: 200, app_cache_bytes: 50 })
        .collect();
    let status = MemoryStatus {
        checked: 2000,
        total_bytes: 1000,
        surge_headroom_bytes: 200,
        pin_budget_bytes: 800,
        pinned_used_bytes: 300,
        app_cache_used_bytes: 50,
        unpinned_used_bytes: 150,
        evictions: 4,
        sites,
    };
    status.save(&store).unwrap();
    assert!(!store.memory_file().starts_with(store.state_dir()), "memory.txt must be sibling to connections.txt, not under state/");
    let back = MemoryStatus::load_fresh(&store, 2000 + MEMORY_FRESH_SECONDS).unwrap();
    assert_eq!(back.sites.len(), MOST_MEMORY_SITES);
    assert_eq!(back.evictions, 4);
    assert_eq!(MemoryStatus::parse(&back.to_text()).unwrap(), back);
    assert_eq!(MemoryStatus::load_fresh(&store, 2001 + MEMORY_FRESH_SECONDS), None);
    assert_eq!(MemoryStatus::load_fresh(&store, 1999 - MEMORY_FRESH_SECONDS), None);
    std::fs::write(store.memory_file(), "azproxy-memory 2\n").unwrap();
    assert_eq!(MemoryStatus::load_fresh(&store, 2000), None);
}
