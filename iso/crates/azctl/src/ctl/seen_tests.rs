//! Tests of the memory of the servers' rows.

use super::*;

fn on_disk(dir: &Path) -> Memory {
    Memory::at(Place::File {
        dir: dir.to_path_buf(),
        env: "trial".into(),
    })
}

fn run<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime")
        .block_on(f)
}

#[test]
fn a_version_only_rises() {
    let mut seen = Seen::default();
    assert_eq!(seen.row(3, 10), Ok(()));
    assert_eq!(seen.row(3, 10), Ok(()), "the same row read again");
    assert_eq!(seen.row(3, 12), Ok(()));
    assert_eq!(seen.row(3, 11), Err(NotOurs::Older));
    assert_eq!(
        seen.row(4, 1),
        Ok(()),
        "another server has its own versions"
    );
}

#[test]
fn a_removed_server_stays_away_at_any_version() {
    let mut seen = Seen::default();
    assert_eq!(seen.row(3, 10), Ok(()));
    seen.remove(3);
    assert_eq!(seen.row(3, 10), Err(NotOurs::Removed));
    assert_eq!(seen.row(3, 99), Err(NotOurs::Removed));
}

/// Server 3 was removed, and later the owner sets the database back to a day before that. The row of server 3 is there again with a
/// good signature, and azctl would hand it the keys of the cluster once more.
#[test]
fn a_removed_server_stays_removed_when_the_owner_sets_the_database_back() {
    let mut seen = Seen::default();
    assert_eq!((seen.row(3, 10), seen.row(4, 10)), (Ok(()), Ok(())));
    seen.remove(3);
    for id in [3, 4] {
        seen.restored(id, 5);
        seen.take_back(id, 5);
    }
    assert_eq!(seen.row(3, 5), Err(NotOurs::Removed));
    assert_eq!(seen.row(4, 5), Ok(()));
    assert_eq!(seen.row(4, 4), Err(NotOurs::Older));
}

#[test]
fn the_next_run_remembers_what_this_one_saw() {
    let dir = tempfile::tempdir().expect("a folder");
    run(async {
        let first = on_disk(dir.path());
        first
            .change(|s| s.row(3, 10))
            .await
            .expect("kept")
            .expect("new");
        first.change(|s| s.remove(4)).await.expect("kept");
        let next = on_disk(dir.path());
        let old = next
            .change(|s| (s.row(3, 9), s.row(4, 50)))
            .await
            .expect("read");
        assert_eq!(old, (Err(NotOurs::Older), Err(NotOurs::Removed)));
        assert!(next.read(|s| s.knows(3)).expect("read"));
    });
}

#[test]
fn a_spoiled_file_is_an_error_and_no_empty_memory() {
    let dir = tempfile::tempdir().expect("a folder");
    std::fs::write(dir.path().join("trial.json"), "{ \"versions\": ").expect("written");
    run(async {
        let e = on_disk(dir.path())
            .change(|s| s.row(3, 9))
            .await
            .expect_err("it does not read");
        assert!(e.to_string().contains("trial.json"), "{e}");
    });
}

#[test]
fn a_line_is_new_once_in_a_run() {
    let memory = Memory::this_run();
    assert!(memory.is_new("the row n9"));
    assert!(!memory.is_new("the row n9"));
}

fn memory_of(cluster: &str, epoch: u64) -> MapMemory {
    use azlin_proto::placement::fixture;
    let mut map = fixture::first(cluster, azlin_proto::placement::Rule::ONE_SERVER, 1);
    map.epoch = epoch;
    let row = fixture::map_key(0).sign(&map).expect("signed");
    MapMemory::of(&row, &map)
}

/// A backup that is restored brings older maps. The servers kept the newer ones, and so does this computer.
#[test]
fn a_restored_backup_does_not_lower_the_newest_map() {
    let dir = tempfile::tempdir().expect("a folder");
    run(async {
        let first = on_disk(dir.path());
        let maps = [("eu1", 7), ("eu1", 5), ("eu2", 1)].map(|(c, epoch)| memory_of(c, epoch));
        for map in &maps {
            first.change(|s| s.map(map)).await.expect("kept");
        }
        let next = on_disk(dir.path());
        next.change(|s| {
            s.restored(3, 1);
            s.map(&maps[1]);
        })
        .await
        .expect("kept");
        let newest = next.read(Seen::maps).expect("read");
        let epochs: Vec<(&str, u64)> = newest.iter().map(|(c, m)| (c.as_str(), m.epoch)).collect();
        assert_eq!(epochs, [("eu1", 7), ("eu2", 1)]);
        assert_eq!(newest.get("eu1"), Some(&maps[0]));
    });
}
