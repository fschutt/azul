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
    // the owner set the database back and says so
    seen.take_back(3, 10);
    assert_eq!(seen.row(3, 10), Ok(()));
    assert_eq!(seen.row(3, 9), Err(NotOurs::Older));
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

#[test]
fn the_newest_map_of_a_cluster_is_remembered_until_a_backup_is_restored() {
    let dir = tempfile::tempdir().expect("a folder");
    run(async {
        let first = on_disk(dir.path());
        first
            .change(|s| {
                s.map("eu1", 7);
                s.map("eu1", 5);
                s.map("eu2", 1);
            })
            .await
            .expect("kept");
        let next = on_disk(dir.path());
        let maps = next.read(Seen::maps).expect("read");
        let newest = BTreeMap::from([("eu1".to_string(), 7), ("eu2".to_string(), 1)]);
        assert_eq!(maps, newest);
        next.change(Seen::maps_restored).await.expect("kept");
        assert!(next.read(Seen::maps).expect("read").is_empty());
    });
}
