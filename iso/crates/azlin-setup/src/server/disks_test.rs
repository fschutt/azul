use super::*;
use crate::server::bed::{raid, xfs, Bed, LONG, MIB, NODE};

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
            serial: Serial::WorldWide("eui.0025385b21404321".into()),
            bytes: 10 * MIB,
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
            serial: Serial::Number("S1".into()),
            bytes: LONG,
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
    assert_eq!(bed.list()[0].id.serial, Serial::None);
    fs::write(
        bed.at("sys/block/sda/device/vpd_pg80"),
        b"\x00\x80\x00\x08  WD-42 \0\0",
    )
    .unwrap();
    assert_eq!(bed.list()[0].id.serial, Serial::Number("WD-42".into()));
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
            Use::Swap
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
        disks: vec![Serial::Number("S1".into()), Serial::Number("S2".into())],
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
