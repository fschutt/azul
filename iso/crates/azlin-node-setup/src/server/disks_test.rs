use super::*;
use crate::{
    server::bed::{esp::Esp, raid, xfs, Bed, LONG, MIB, NODE, START},
    Listed,
};

fn system(kind: Kind, label: &str, id: &str) -> Content {
    Content::FileSystem {
        kind,
        label: label.into(),
        id: id.into(),
    }
}

fn known(used: &[Use]) -> Seen<Vec<Use>> {
    Seen::Known(used.to_vec())
}

fn mounted(at: &str) -> Use {
    Use::Mounted { at: at.into() }
}

#[test]
fn a_disk_is_what_it_is_and_not_its_name() {
    let bed = Bed::new("disks-list");
    bed.disk("sda", 8, "S1", LONG);
    bed.disk("nvme0n1", 259, "", 10 * MIB);
    bed.write("sys/block/nvme0n1/wwid", "eui.0025385b21404321");
    bed.partition("sda", 1, 2048, 2048, "BIOSBOOT");
    bed.partition("sda", 10, 1 << 21, 8192, "azlin-data0");
    bed.put("sda", 1 << 30, &xfs("azlin-data0"));
    // none of these is a disk that an image can go to
    bed.write("sys/block/loop0/size", "2048");
    bed.disk("sr0", 11, "DVD", MIB);
    bed.write("sys/block/sr0/device/type", "5");
    bed.disk("sdz", 9, "card reader", 0);
    let [nvme, sda] = &bed.list()[..] else {
        panic!("{:?}", bed.list())
    };
    assert_eq!(
        nvme.id,
        DiskId {
            identity: Identity::WorldWide("eui.0025385b21404321".into()),
            bytes: 10 * MIB,
            table: blank_table(),
            holds: Holds::Whole(Content::Blank)
        }
    );
    let partitions = vec![
        Partition {
            number: 1,
            start: MIB,
            bytes: MIB,
            name: "BIOSBOOT".into(),
            holds: Content::Blank,
        },
        Partition {
            number: 10,
            start: 1 << 30,
            bytes: 4 * MIB,
            name: "azlin-data0".into(),
            holds: system(Kind::Xfs, "azlin-data0", NODE),
        },
    ];
    assert_eq!(
        sda.id,
        DiskId {
            identity: Identity::Serial("S1".into()),
            bytes: LONG,
            table: blank_table(),
            holds: Holds::Partitions(partitions)
        }
    );
    assert_eq!(
        (&sda.model, &sda.used),
        (&Seen::Known("QEMU HARDDISK".into()), &known(&[]))
    );
}

#[test]
fn a_serial_number_also_comes_from_the_page_of_a_sata_disk() {
    let bed = Bed::new("disks-page");
    bed.disk("sda", 8, "", MIB);
    assert!(matches!(bed.list()[0].id.identity, Identity::Place(_)));
    fs::write(
        bed.at("sys/block/sda/device/vpd_pg80"),
        b"\x00\x80\x00\x08  WD-42 \0\0",
    )
    .unwrap();
    assert_eq!(bed.list()[0].id.identity, Identity::Serial("WD-42".into()));
}

/// "It has none" and "nobody could read it" are two answers.
#[test]
fn a_disk_without_a_serial_number_is_named_by_its_place() {
    let bed = Bed::new("disks-place");
    bed.disk("vda", 254, "", MIB);
    let identity = || bed.list()[0].id.identity.clone();
    let place = |count| Place {
        bus: "devices/slot-254".into(),
        start: "691535fe-b8e1-4267-a3d3-4f5b1e62461e".into(),
        count,
    };
    assert_eq!(identity(), Identity::Place(place(Seen::Known(254))));
    fs::remove_file(bed.at("sys/block/vda/diskseq")).unwrap();
    let older_kernel = place(Seen::NotKnown);
    assert_eq!(identity(), Identity::Place(older_kernel.clone()));
    let start = fs::read_to_string(bed.at(START)).unwrap();
    fs::remove_file(bed.at(START)).unwrap();
    assert_eq!(identity(), Identity::NotRead);
    bed.write(START, start.trim());
    // a file that is there and does not open: here it is a folder
    fs::remove_file(bed.at("sys/block/vda/serial")).unwrap();
    fs::create_dir(bed.at("sys/block/vda/serial")).unwrap();
    assert_eq!(identity(), Identity::Unread(older_kernel));
    fs::remove_file(bed.at(START)).unwrap();
    assert_eq!(identity(), Identity::NotRead);
}

#[test]
fn both_ends_of_the_disk_are_in_the_digest_of_its_table() {
    let bed = Bed::new("disks-table");
    bed.disk("sda", 8, "S1", 10 * MIB);
    let table = || bed.id("S1").table;
    assert_eq!(table(), blank_table());
    let mut seen = vec![table()];
    for at in [0, 33 * 512, 10 * MIB - 34 * 512, 10 * MIB - 1] {
        bed.put("sda", at, &[1]);
        assert!(!seen.contains(&table()), "{at}");
        seen.push(table());
    }
    bed.put("sda", 34 * 512, &[1]);
    assert_eq!(seen.last(), Some(&table()), "what lies behind it is not");
}

#[test]
fn the_list_says_what_uses_a_disk() {
    let bed = Bed::new("disks-used");
    bed.disk("sda", 8, "S1", 100 * MIB);
    bed.disk("sdb", 9, "S2", 100 * MIB);
    for (number, start) in [(1, 2048), (2, 4096), (3, 6144)] {
        bed.partition("sda", number, start, 2048, "");
    }
    bed.write("dev/sda2", "");
    bed.write(
        "proc/swaps",
        "Filename Type Size Used Priority\n/dev/sda2 partition 1 0 -2\n/var/swap file 1 0 -3",
    );
    // the last one is a file system that shows no number of a device
    bed.mounts(&[
        "8:01 / / rw - ext4 /dev/sda1 rw",
        "8:01 /home /home rw shared:1 - ext4 /dev/sda1 rw",
        "0:44 / /old rw - btrfs /dev/sda3 rw",
        "0:5 / /dev rw - devtmpfs none rw",
    ]);
    bed.write("dev/sda3", "");
    assert_eq!(
        bed.used("S1"),
        known(&[
            Use::System,
            mounted("/"),
            mounted("/home"),
            mounted("/old"),
            Use::Swap {
                device: "sda2".into()
            }
        ])
    );
    assert_eq!(bed.used("S2"), known(&[]));
    fs::remove_file(bed.at("proc/self/mountinfo")).unwrap();
    assert_eq!(
        bed.used("S2"),
        Seen::NotKnown,
        "nobody says what is mounted"
    );
}

#[test]
fn what_lies_on_a_raid_uses_all_of_its_disks() {
    let bed = Bed::new("disks-raid");
    bed.disk("sda", 8, "S1", 100 * MIB);
    bed.disk("sdb", 9, "S2", 100 * MIB);
    for disk in ["sda", "sdb"] {
        bed.partition(disk, 1, 2048, 4096, "");
        bed.put(disk, MIB, &raid("old:1"));
    }
    bed.array("md127", &["sda1", "sdb1"]);
    let array = Use::Array(Array {
        id: "11111111-1111-1111-1111-111111111111".into(),
        disks: vec![Identity::Serial("S1".into()), Identity::Serial("S2".into())],
    });
    assert_eq!(bed.used("S1"), known(&[array.clone()]));
    bed.mounts(&["9:127 / /mnt/old rw - ext4 /dev/md127 rw"]);
    assert_eq!(bed.used("S2"), known(&[mounted("/mnt/old"), array.clone()]));
    // a volume on the RAID
    bed.write("sys/block/dm-0/dev", "253:0");
    fs::create_dir_all(bed.at("sys/block/md127/holders/dm-0")).unwrap();
    assert_eq!(
        bed.used("S2"),
        known(&[
            mounted("/mnt/old"),
            array,
            Use::PartOf {
                device: "dm-0".into()
            }
        ])
    );
}

#[test]
fn a_disk_that_does_not_answer_is_in_the_list_and_not_blank() {
    let bed = Bed::new("disks-broken");
    bed.disk("sda", 8, "S1", 10 * MIB);
    File::options()
        .write(true)
        .open(bed.at("dev/sda"))
        .unwrap()
        .set_len(5 * MIB)
        .unwrap();
    assert_eq!(bed.id("S1").holds, Holds::Whole(Content::NotRead));
    fs::remove_file(bed.at("dev/sda")).unwrap();
    assert_eq!(bed.id("S1").holds, Holds::Whole(Content::NotRead));
}

/// Some adapters give every disk behind them the same number.
#[test]
fn two_disks_with_one_number_are_told_apart_by_their_places() {
    let bed = Bed::new("disks-twins");
    bed.disk("sda", 8, "S1", 10 * MIB);
    bed.disk("sdb", 9, "S1", 10 * MIB);
    bed.disk("sdc", 10, "S3", 10 * MIB);
    let place = |slot: u64| Place {
        bus: format!("devices/slot-{slot}"),
        start: "691535fe-b8e1-4267-a3d3-4f5b1e62461e".into(),
        count: Seen::Known(slot),
    };
    let shared = |slot| Identity::Shared {
        number: "S1".into(),
        place: place(slot),
    };
    let identities: Vec<_> = bed
        .list()
        .into_iter()
        .map(|disk| disk.id.identity)
        .collect();
    assert_eq!(
        identities,
        [shared(8), shared(9), Identity::Serial("S3".into())]
    );
}

#[test]
fn one_bad_disk_does_not_hide_the_others() {
    let bed = Bed::new("disks-one-bad");
    bed.disk("sda", 8, "S1", 10 * MIB);
    bed.disk("sdb", 9, "S2", 10 * MIB);
    bed.write("sys/block/sda/size", "many");
    let [Listed::NotRead { name }, Listed::Disk(good)] = &bed.listed()[..] else {
        panic!("{:?}", bed.listed())
    };
    assert_eq!(
        (name.as_str(), &good.id.identity),
        ("sda", &Identity::Serial("S2".into()))
    );
}

#[test]
fn the_list_says_what_keeps_an_image_away() {
    let bed = Bed::new("disks-unfit");
    bed.disk("sda", 8, "S1", LONG);
    let disk = || bed.list().remove(0);
    assert_eq!((disk().unfit, disk().room), ([].into(), Room::ImageAndData));
    bed.write("sys/block/sda/ro", "1");
    assert_eq!(disk().unfit, [Unfit::ReadOnly].into());
    bed.write("sys/block/sda/queue/logical_block_size", "4096");
    let both = [Unfit::LongSectors { bytes: 4096 }, Unfit::ReadOnly];
    assert_eq!(disk().unfit, both.into());
    fs::remove_file(bed.at("sys/block/sda/ro")).unwrap();
    bed.write("sys/block/sda/queue/logical_block_size", "512");
    assert_eq!(
        disk().unfit,
        [Unfit::NotKnown].into(),
        "the kernel is silent"
    );
    bed.disk("sdb", 9, "S2", 1050 * MIB);
    assert_eq!(bed.list()[1].room, Room::ImageOnly);
}

#[test]
fn a_disk_that_a_server_could_start_from_is_named() {
    let bed = Bed::new("disks-starts");
    bed.disk("sda", 8, "S1", 10 * MIB);
    let starts = || bed.list()[0].starts.clone();
    assert_eq!(starts(), Seen::Known(Starts::Nothing));
    // a table without a program in front of it, as on a disk with data only
    bed.put("sda", 510, &[0x55, 0xaa]);
    assert_eq!(starts(), Seen::Known(Starts::Nothing));
    bed.put("sda", 0, &[0xeb]);
    assert_eq!(starts(), Seen::Known(Starts::Perhaps));
    // the newer firmware looks for a file system of its own kind
    bed.put("sda", 0, &[0]);
    bed.partition("sda", 1, 2048, 6111, "EFI");
    bed.put("sda", MIB, &Esp::new().0);
    assert_eq!(starts(), Seen::Known(Starts::Perhaps));
    fs::remove_file(bed.at("dev/sda")).unwrap();
    assert_eq!(starts(), Seen::NotKnown);
}
