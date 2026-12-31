use azlin_proto::keys::Seed;
use azlin_proto::units::UnixSecs;

use super::*;
use crate::s3d::health::LabeledDisk;

fn labels(disks: &[(&str, &str, u8, LabelState)]) -> Option<LabelsAnswer> {
    let disks = disks.iter().map(|(dev, label, id, state)| LabeledDisk {
        dev: dev.to_string(),
        label: label.to_string(),
        id: FsId::new([*id; 16]),
        state: *state,
    });
    Some(LabelsAnswer {
        at: UnixSecs::new(1_790_000_000),
        disks: disks.collect(),
    })
}

fn data(dev: &str, label: &str, answer: Option<LabelsAnswer>) -> Option<ToldBy> {
    ToldBy::of_data(None, dev, &Path::new("/data").join(label), || answer)
}

/// A rented virtual machine with two data disks and no serial numbers. At the first start `azlin-data0` is `sdb` and `azlin-data1` is `sdc`, at the second one
/// it is the other way round. With the kernel's names, each disk would be the other one in the map, and its shards would count as lost.
#[test]
fn two_disks_without_a_serial_number_change_places_and_keep_their_tags() {
    use LabelState::Mounted;
    let seed = Seed::generate();
    let tags = |first: &str, second: &str| {
        let answer = labels(&[
            (first, "azlin-data0", 1, Mounted),
            (second, "azlin-data1", 2, Mounted),
        ]);
        [
            data(first, "azlin-data0", answer.clone())
                .unwrap()
                .tag(&seed),
            data(second, "azlin-data1", answer).unwrap().tag(&seed),
        ]
    };
    let before = tags("sdb", "sdc");
    assert_ne!(before[0], before[1]);
    assert_eq!(tags("sdc", "sdb"), before);
}

#[test]
fn a_serial_number_comes_before_everything_else() {
    let serial = || Some("ZL0001".to_string());
    let told = ToldBy::of_data(serial(), "sdb", Path::new("/data/azlin-data0"), || {
        panic!("nobody has to look at the file system")
    });
    assert_eq!(told, Some(ToldBy::Serial("ZL0001".into())));
    assert_eq!(told, Some(ToldBy::of_empty(serial(), "sdb")));
}

/// Without an answer about the file system there is no tag, and never one from the kernel's name.
#[test]
fn a_disk_that_nobody_can_tell_has_no_tag() {
    use LabelState::{Doubled, Mounted, Unmounted};
    assert_eq!(data("sdb", "azlin-data0", None), None);
    assert_eq!(data("sdb", "azlin-data0", labels(&[])), None);
    // the answer is from before two disks changed places
    let old = labels(&[("sdc", "azlin-data0", 1, Mounted)]);
    assert_eq!(data("sdb", "azlin-data0", old), None);
    let two = |second| {
        labels(&[
            ("sda3", "azlin-data0", 1, Doubled),
            ("sda4", "azlin-data0", 2, second),
        ])
    };
    assert_eq!(data("sda", "azlin-data0", two(Doubled)), None);
    assert_eq!(
        data("sda", "azlin-data0", two(Mounted)),
        Some(ToldBy::FileSystem(FsId::new([2; 16])))
    );
    // init looked just before it mounted the disk
    let early = labels(&[("sdb", "azlin-data0", 3, Unmounted)]);
    assert_eq!(
        data("sdb", "azlin-data0", early),
        Some(ToldBy::FileSystem(FsId::new([3; 16])))
    );
}

/// What a disk is told by does not change its meaning: a disk whose maker printed the name of another one on it is still not that one.
#[test]
fn the_kinds_do_not_meet() {
    let seed = Seed::generate();
    let id = FsId::new([7; 16]);
    let all = [
        ToldBy::Serial("sdb".into()),
        ToldBy::Name("sdb".into()),
        ToldBy::Serial(id.to_string()),
        ToldBy::FileSystem(id),
    ];
    for (at, one) in all.iter().enumerate() {
        for other in &all[at + 1..] {
            assert_ne!(one.tag(&seed), other.tag(&seed), "{one:?} {other:?}");
        }
    }
    assert_eq!(
        all.each_ref().map(|one| one.serial().is_some()),
        [true, false, true, false]
    );
    assert_eq!(all[3].number(), "xfs-07070707070707070707070707070707");
}

#[test]
fn the_number_of_a_file_system_goes_through_a_file() {
    let id = FsId::new([0xab; 16]);
    let text = serde_json::to_string(&id).unwrap();
    assert_eq!(text, "\"abababababababababababababababab\"");
    assert_eq!(serde_json::from_str::<FsId>(&text).unwrap(), id);
    for wrong in [
        "\"\"",
        "\"abab\"",
        "\"zzababababababababababababababab\"",
        "7",
    ] {
        assert!(serde_json::from_str::<FsId>(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn the_disk_of_a_partition() {
    for (name, disk) in [
        ("sda", "sda"),
        ("sda3", "sda"),
        ("vdb12", "vdb"),
        ("nvme0n1", "nvme0n1"),
        ("nvme0n1p3", "nvme0n1"),
    ] {
        assert_eq!(whole_disk(name), disk);
    }
}
