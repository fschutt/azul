//! What a server starts from its disk when the ISO is in the drive.

use azlin_proto::admin_doc::StartedBy;

use super::*;

/// The boot menu of an image, with this slot as the one that starts.
fn menu(starts: u8) -> String {
    let menu = include_str!("../../../../../image/limine.conf");
    let changed = menu.replace("default_entry: 1", &format!("default_entry: {starts}"));
    assert_eq!(changed == menu, starts == 1, "the menu has another form");
    changed
}

/// A boot partition with a release in each slot. `None`: the slot has a kernel and does not say which.
fn partition(starts: u8, versions: [Option<&str>; 2], floor: Option<&str>) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let put = |path: &str, text: &str| {
        let path = root.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    put(MENU, &menu(starts));
    for (slot, version) in ["a", "b"].into_iter().zip(versions) {
        put(&format!("azlin/slot-{slot}/kernel"), "a kernel");
        if let Some(version) = version {
            put(
                &format!("azlin/slot-{slot}/version"),
                &format!("{version}\n"),
            );
        }
    }
    if let Some(floor) = floor {
        put("azlin/image-floor", &format!("{floor}\n"));
    }
    root
}

/// The slot that starts.
fn starts(root: &Path) -> Result<&'static str, NoStart> {
    release(root).unwrap().map(|release| {
        let words: Vec<&str> = release.line.split_whitespace().collect();
        assert!(words.contains(&format!("azlin.slot={}", release.slot).as_str()));
        assert!(words.contains(&"init=/init"));
        // the node knows that the ISO is in the drive, and does not take itself for the ISO
        assert_eq!(upgrade::started_by_line(&release.line), StartedBy::Iso);
        assert!(!words.contains(&azlin_proto::iso_start::MARK));
        release.slot
    })
}

/// The disk goes on with its newest release, whatever the ISO is. And a disk that somebody turned back below the oldest release that the node may run
/// does not start, not by its other slot either.
#[test]
fn an_iso_left_in_the_drive_never_runs_below_the_floor() {
    let older = |found: Option<&str>| {
        Err(NoStart::Older {
            floor: "v0.3.0".into(),
            found: found.map(str::to_string),
        })
    };
    let (old, new) = (Some("v0.2.9"), Some("v0.3.1"));
    for (slot, versions, floor, wanted) in [
        // the disk as an image makes it: nobody has set a floor yet
        (1, [None, None], None, Ok("a")),
        // the update was written to the second slot, and it is the one that starts
        (2, [old, new], Some("v0.3.0"), Ok("b")),
        (2, [None, Some("v0.3.0")], Some("v0.3.0"), Ok("b")),
        (1, [old, new], Some("v0.3.0"), older(Some("v0.2.9"))),
        (2, [new, old], Some("v0.3.0"), older(Some("v0.2.9"))),
        (1, [None, new], Some("v0.3.0"), older(None)),
        (
            1,
            [Some("newest"), new],
            Some("v0.3.0"),
            older(Some("newest")),
        ),
    ] {
        let root = partition(slot, versions, floor);
        assert_eq!(
            starts(root.path()),
            wanted,
            "slot {slot} of {versions:?} above {floor:?}"
        );
    }

    // a floor that nobody can read is no missing floor
    let root = partition(2, [old, new], Some("a floor"));
    assert!(release(root.path()).is_err());
    let root = partition(2, [old, new], Some("v0.3.0"));
    std::fs::remove_file(root.path().join("azlin/slot-b/kernel")).unwrap();
    assert_eq!(starts(root.path()), Err(NoStart::NoRelease));
    std::fs::write(root.path().join(MENU), "timeout: 2\n").unwrap();
    assert_eq!(starts(root.path()), Err(NoStart::NoRelease));
}

/// The mark is read as it was written, and a disk from another way has none.
#[test]
fn a_disk_says_from_which_iso_it_was_written() {
    let root = partition(1, [None, None], None);
    let mark_of = |root: &Path| read("/dev/sda2", root).unwrap().unwrap().mark;
    assert_eq!(mark_of(root.path()), None);
    let mark = azlin_proto::iso_start::mark_of(&azlin_proto::iso_start::a_node('a').join_code);
    std::fs::write(root.path().join(MARK), format!("{mark}\n")).unwrap();
    assert_eq!(mark_of(root.path()), Some(mark.clone()));
    // half a file: nobody knows which ISO it was, so the disk is not taken for one of another way
    std::fs::write(root.path().join(MARK), mark.repeat(5)).unwrap();
    assert!(read("/dev/sda2", root.path()).is_err());
}

/// A stick with the settings of a server has the same label as the boot partition of a node, and nothing starts from it.
#[test]
fn a_volume_with_settings_alone_is_no_node() {
    let root = partition(1, [None, None], None);
    let is_a_node = || read("/dev/sda2", root.path()).unwrap().is_some();
    assert!(is_a_node());
    std::fs::remove_file(root.path().join(MENU)).unwrap();
    assert!(!is_a_node());
}

/// The new node is on the last disk that an order had and that has a boot partition now.
#[test]
fn the_new_node_is_on_the_disk_that_was_written_last() {
    let disk_of = |part: &str| part.trim_end_matches(char::is_numeric).to_string();
    let paths = |names: &[&str]| -> Vec<String> {
        names.iter().map(|name| format!("/dev/{name}")).collect()
    };
    let volumes = paths(&["sda2", "sdb2"]);
    for (had, wanted) in [
        (vec!["sdb"], Some("/dev/sdb2")),
        // the image, then its settings
        (vec!["sda", "sda"], Some("/dev/sda2")),
        // an old system on a third disk was cleared away after the image was written
        (vec!["sdb", "sdc"], Some("/dev/sdb2")),
        // the first image went to a disk that the person did not mean
        (vec!["sda", "sdb"], Some("/dev/sdb2")),
        (vec!["sdc"], None),
        (vec![], None),
    ] {
        assert_eq!(
            written(&paths(&had), &volumes, disk_of).as_deref(),
            wanted,
            "{had:?}"
        );
    }
}
