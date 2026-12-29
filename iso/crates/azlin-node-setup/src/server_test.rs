//! The orders, each with what could make it destroy the wrong thing.

use azlin_orders::{Ended, Part, Refusal, Unsure};

use super::{
    bed::{esp, image, pack, raid, settings, xfs, Bed, CODE, LONG, MIB, NODE, START},
    *,
};
use crate::{Array, SettingsNo, Unfit, Volume};

fn image_id() -> Digest {
    Digest::of(&pack(&image()))
}

fn start() -> u64 {
    DATA_START_SECTOR * SECTOR
}

fn restart(bed: &Bed) -> Ended<Done, No> {
    bed.owned.own(Order::Restart { image: image_id() })
}

fn clear(bed: &Bed, disk: &DiskId, old_node: OldNode, stop: &[Use]) -> Ended<Done, No> {
    bed.owned.own(Order::ClearDisk {
        disk: disk.clone(),
        old_node,
        stop: stop.to_vec(),
    })
}

fn written() -> Ended<Done, No> {
    Ended::Done(Done::Written {
        bytes: 5 * MIB,
        others: vec![],
    })
}

fn give(bed: &Bed) -> Ended<Done, No> {
    bed.owned.own(bed.settings_for(image_id()))
}

fn nothing_written() -> Ended<Done, No> {
    Ended::No(No::NothingWritten)
}

/// Two disks of one size, and the first one has an old system on it.
fn two(name: &str) -> Bed {
    let bed = Bed::new(name);
    bed.disk("sda", 8, "S1", LONG);
    bed.disk("sdb", 9, "S2", LONG);
    bed.partition("sda", 1, 2048, 8192, "root");
    bed.put("sda", 0, b"the old table");
    bed.put("sda", MIB, &xfs("old"));
    bed
}

fn old(bed: &Bed) -> Vec<u8> {
    bed.bytes("sda", 0, 6 << 20)
}

#[test]
fn an_image_is_written_and_compared_and_then_the_server_starts() {
    let bed = two("write-good");
    let (disk, before) = (bed.id("S2"), old(&bed));
    assert_eq!(restart(&bed), nothing_written());
    assert_eq!(bed.write_image(&disk, Rest::Fresh), written());
    let written = bed.bytes("sdb", 0, 5 << 20);
    // the table is the one for this disk, and all behind it is the image
    assert!(written[34 * 512..] == image()[34 * 512..]);
    assert_eq!(old(&bed), before, "the other disk is as it was");
    let Holds::Partitions(now) = bed.id("S2").holds else {
        panic!()
    };
    let names: Vec<_> = now
        .iter()
        .map(|partition| (partition.number, partition.name.as_str(), partition.start))
        .collect();
    assert_eq!(
        names,
        [
            (1, "BIOSBOOT", MIB),
            (2, "AZLINESP", 2 * MIB),
            (3, "azlin-data0", 1 << 30)
        ]
    );
    assert_eq!(now[2].holds, Content::Blank);
    let other = Digest::of(b"another image");
    for order in [Order::Restart { image: other }, bed.settings_for(other)] {
        assert_eq!(bed.owned.own(order), Ended::No(No::OtherImage));
    }
    assert_eq!(restart(&bed), Ended::No(No::Restart(RestartNo::NoSettings)));
    assert_eq!(give(&bed), Ended::Done(Done::Settings));
    assert_eq!(old(&bed), before, "the other disk is as it was");
    assert_eq!(restart(&bed), Ended::Done(Done::Restarts));
    bed.kernel.no_restart.set(true);
    assert_eq!(restart(&bed), Ended::No(No::Restart(RestartNo::NotStarted)));
}

#[test]
fn a_disk_is_written_only_when_it_is_the_one_that_the_person_saw() {
    let bed = two("write-other");
    let (disk, before) = (bed.id("S1"), old(&bed));
    let with = |change: &dyn Fn(&mut DiskId)| {
        let mut other = disk.clone();
        change(&mut other);
        let answers = [
            bed.write_image(&other, Rest::Unused),
            clear(&bed, &other, OldNode::MayGo, &[]),
        ];
        bed.is_untouched("sda", &before);
        assert_eq!(answers[0], answers[1]);
        answers[0].clone()
    };
    assert_eq!(
        with(&|disk| disk.identity = Identity::Serial("S3".into())),
        Ended::No(No::NoSuchDisk)
    );
    assert_eq!(
        with(&|disk| disk.identity = Identity::WorldWide("S1".into())),
        Ended::No(No::NoSuchDisk)
    );
    assert_eq!(
        with(&|disk| disk.identity = Identity::NotRead),
        Ended::No(No::NotRead)
    );
    // the second disk has the same size. Its number with what the first one holds is no disk
    let now = bed.id("S2");
    assert_eq!(
        with(&|disk| disk.identity = Identity::Serial("S2".into())),
        Ended::No(No::Changed { now })
    );
    let changed = Ended::No(No::Changed { now: disk.clone() });
    assert_eq!(with(&|disk| disk.bytes += 512), changed);
    let other_table = Seen::Known(Digest::of(b"another table"));
    assert_eq!(with(&|disk| disk.table = other_table.clone()), changed);
    assert_eq!(
        with(&|disk| disk.table = Seen::NotKnown),
        Ended::No(No::NotRead)
    );
    assert_eq!(
        with(&|disk| disk.holds = Holds::Whole(Content::Blank)),
        changed
    );
    let part = |disk: &mut DiskId, change: &dyn Fn(&mut crate::Partition)| match &mut disk.holds {
        Holds::Partitions(partitions) => change(&mut partitions[0]),
        Holds::Whole(_) => panic!(),
    };
    assert_eq!(with(&|disk| part(disk, &|part| part.bytes += 512)), changed);
    assert_eq!(
        with(&|disk| part(disk, &|part| part.name = "data".into())),
        changed
    );
    assert_eq!(
        with(&|disk| part(disk, &|part| part.holds = Content::Blank)),
        changed
    );
    assert_eq!(
        with(&|disk| part(disk, &|part| part.holds = Content::NotRead)),
        Ended::No(No::NotRead)
    );
    assert!(
        bed.kernel.calls.borrow().is_empty(),
        "no disk was opened for writing"
    );
}

/// The number alone could mean the disk with the data of a customer.
#[test]
fn two_disks_with_one_number_are_named_with_their_places() {
    let bed = two("write-twins");
    let (disk, before) = (bed.id("S2"), old(&bed));
    bed.write("sys/block/sda/serial", "S2");
    let both = |disk: &DiskId, why: No| {
        assert_eq!(bed.write_image(disk, Rest::Unused), Ended::No(why.clone()));
        assert_eq!(clear(&bed, disk, OldNode::None, &[]), Ended::No(why));
    };
    both(&disk, No::NoSuchDisk);
    let disk = bed.list().remove(1).id;
    assert!(matches!(disk.identity, Identity::Shared { .. }));
    let start = std::fs::read_to_string(bed.at(START)).unwrap();
    bed.write(START, "another-start");
    both(&disk, No::OtherStart);
    bed.write(START, start.trim());
    assert_eq!(bed.write_image(&disk, Rest::Unused), written());
    assert_eq!(old(&bed), before, "the other disk is as it was");
}

/// The person was told that the disk may be broken, and chose it.
#[test]
fn a_disk_whose_number_cannot_be_read_can_still_be_chosen() {
    let bed = two("write-unread");
    let before = old(&bed);
    // a file that is there and does not open: here it is a folder
    std::fs::remove_file(bed.at("sys/block/sdb/serial")).unwrap();
    std::fs::create_dir(bed.at("sys/block/sdb/serial")).unwrap();
    let disk = bed.list().remove(1).id;
    assert!(matches!(disk.identity, Identity::Unread(_)));
    // it reads now, and the person was shown something else
    std::fs::remove_dir(bed.at("sys/block/sdb/serial")).unwrap();
    bed.write("sys/block/sdb/serial", "S2");
    let ended = bed.write_image(&disk, Rest::Unused);
    assert_eq!(ended, Ended::No(No::NoSuchDisk));
    std::fs::remove_file(bed.at("sys/block/sdb/serial")).unwrap();
    std::fs::create_dir(bed.at("sys/block/sdb/serial")).unwrap();
    assert_eq!(bed.write_image(&disk, Rest::Unused), written());
    assert_eq!(old(&bed), before, "the other disk is as it was");
}

/// Most disks of rented virtual servers have no serial number.
#[test]
fn a_disk_without_a_serial_number_becomes_a_server_too() {
    let bed = Bed::new("place-good");
    bed.disk("vda", 254, "", LONG);
    let disk = bed.id_without_serial();
    assert!(matches!(
        bed.write_image(&disk, Rest::Fresh),
        Ended::Done(_)
    ));
    let disk = bed.id_without_serial();
    assert!(matches!(
        clear(&bed, &disk, OldNode::None, &[]),
        Ended::Done(Done::Cleared(_))
    ));
    assert!(matches!(
        bed.write_image(&bed.id_without_serial(), Rest::Fresh),
        Ended::Done(_)
    ));
    assert_eq!(give(&bed), Ended::Done(Done::Settings));
    assert_eq!(restart(&bed), Ended::Done(Done::Restarts));
}

#[test]
fn a_place_counts_only_for_one_disk_and_one_start_of_the_system() {
    let bed = Bed::new("place-refused");
    bed.disk("vda", 254, "", LONG);
    let disk = bed.id_without_serial();
    let both = |why: No| {
        assert_eq!(bed.write_image(&disk, Rest::Unused), Ended::No(why.clone()));
        assert_eq!(clear(&bed, &disk, OldNode::MayGo, &[]), Ended::No(why));
    };
    let start = std::fs::read_to_string(bed.at(START)).unwrap();
    bed.write(START, "another-start");
    both(No::OtherStart);
    std::fs::remove_file(bed.at(START)).unwrap();
    both(No::NotRead);
    bed.write(START, start.trim());
    // another disk of the same size came to the same place
    bed.write("sys/block/vda/diskseq", "255");
    both(No::NoSuchDisk);
    bed.write("sys/block/vda/diskseq", "254");
    // the kernel shows two disks at one place
    bed.disk("vdb", 253, "", 20 * MIB);
    bed.write("sys/block/vdb/diskseq", "254");
    std::fs::remove_file(bed.at("sys/block/vdb/device")).unwrap();
    std::os::unix::fs::symlink(
        bed.at("sys/devices/slot-254"),
        bed.at("sys/block/vdb/device"),
    )
    .unwrap();
    both(No::TwoDisks);
    std::fs::remove_dir_all(bed.at("sys/block/vdb")).unwrap();
    assert!(
        bed.kernel.calls.borrow().is_empty(),
        "no disk was opened for writing"
    );
    assert!(matches!(
        bed.write_image(&disk, Rest::Unused),
        Ended::Done(_)
    ));
}

/// Between the look at the list and the opening, somebody pulls the disk out and puts another one in.
#[test]
fn a_disk_that_is_swapped_in_the_last_moment_is_not_written() {
    let write = |bed: &Bed, disk: &DiskId| bed.write_image(disk, Rest::Unused);
    let clear = |bed: &Bed, disk: &DiskId| clear(bed, disk, OldNode::MayGo, &[]);
    let orders: [(&str, &dyn Fn(&Bed, &DiskId) -> Ended<Done, No>); 2] =
        [("write", &write), ("clear", &clear)];
    for (name, order) in orders {
        let bed = two(&format!("swap-{name}"));
        let (disk, before) = (bed.id("S2"), old(&bed));
        // the name of the second disk leads to the first one now, with all that the kernel says about it
        let folders = [bed.at("sys/block"), bed.at("dev")];
        *bed.kernel.before.borrow_mut() = Some(Box::new(move || {
            for folder in folders {
                std::fs::rename(folder.join("sdb"), folder.join("gone")).unwrap();
                std::fs::rename(folder.join("sda"), folder.join("sdb")).unwrap();
            }
        }));
        let ended = order(&bed, &disk);
        assert!(
            matches!(ended, Ended::No(No::Changed { .. })),
            "{name}: {ended:?}"
        );
        assert_eq!(bed.bytes("sdb", 0, 6 << 20), before);
        assert_eq!(restart(&bed), nothing_written());
    }
}

#[test]
fn a_disk_in_use_is_refused_by_the_list_and_by_the_kernel() {
    let bed = two("write-in-use");
    let (disk, before) = (bed.id("S1"), old(&bed));
    let both = || {
        let answers = [
            bed.write_image(&disk, Rest::Unused),
            clear(&bed, &disk, OldNode::MayGo, &[]),
        ];
        bed.is_untouched("sda", &before);
        assert_eq!(answers[0], answers[1]);
        answers[0].clone()
    };
    let mounted = |at: &str| Use::Mounted { at: at.into() };
    bed.mounts(&["8:01 / /mnt rw - xfs /dev/sda1 rw"]);
    assert_eq!(both(), Ended::No(No::InUse(vec![mounted("/mnt")])));
    // the disk of the running system has no order that could overwrite it
    bed.mounts(&["8:01 / / rw - xfs /dev/sda1 rw"]);
    assert_eq!(both(), Ended::No(No::RunningSystem));
    std::fs::remove_file(bed.at("proc/self/mountinfo")).unwrap();
    assert_eq!(both(), Ended::No(No::UseNotKnown));
    bed.mounts(&[]);
    bed.kernel.busy.borrow_mut().insert("sda".into());
    assert_eq!(
        both(),
        Ended::No(No::InUse(vec![])),
        "no list knows it, and the kernel does"
    );
}

#[test]
fn a_connection_that_breaks_in_the_middle_writes_nothing() {
    let bed = two("write-cut");
    let (disk, before, packed) = (bed.id("S1"), old(&bed), pack(&image()));
    let order = |bytes: u64| Order::WriteImage {
        disk: disk.clone(),
        image: bed.signed(&packed),
        sha384: image_id(),
        bytes,
        rest: Rest::Unused,
    };
    let length = packed.len() as u64;
    assert_eq!(
        bed.send(order(length), &packed[..packed.len() / 2]),
        Ended::Refused(Refusal::Unreadable(Part::Cut))
    );
    assert_eq!(
        bed.send(order(length), &[]),
        Ended::Refused(Refusal::Unreadable(Part::Cut))
    );
    assert_eq!(
        bed.send(order((1 << 30) + 1), &packed),
        Ended::Refused(Refusal::NoRoom)
    );
    let mut changed = packed.clone();
    changed[100] ^= 1;
    assert_eq!(
        bed.send(order(length), &changed),
        Ended::Refused(Refusal::OtherFile {
            found: Digest::of(&changed)
        })
    );
    bed.is_untouched("sda", &before);
    let left: Vec<_> = std::fs::read_dir(bed.at("var/lib/azlin-node-setup"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(!left.iter().any(|name| name == "attached"), "{left:?}");
}

#[test]
fn a_disk_that_does_not_keep_what_was_written_starts_no_server() {
    let bed = two("write-unusable");
    let disk = bed.id("S2");
    let unusable = |why| Ended::Stopped {
        why: No::Unusable(why),
        left: Left::Changed,
    };
    assert!(matches!(
        bed.write_image(&disk, Rest::Unused),
        Ended::Done(_)
    ));
    // what was good before counts no more once the next try has begun
    let disk = bed.id("S2");
    bed.kernel.loses.set(Some(3 * MIB));
    assert_eq!(
        bed.write_image(&disk, Rest::Unused),
        unusable(Unusable::Differs)
    );
    assert_eq!(restart(&bed), nothing_written());
    bed.kernel.is_read_only.set(true);
    assert_eq!(
        bed.write_image(&bed.id("S2"), Rest::Unused),
        unusable(Unusable::NotWritten)
    );
    assert_eq!(restart(&bed), nothing_written());
    bed.kernel.is_read_only.set(false);
    assert!(
        matches!(bed.write_image(&bed.id("S2"), Rest::Unused), Ended::Done(_)),
        "the order can be given again"
    );
    assert_eq!(give(&bed), Ended::Done(Done::Settings));
    assert_eq!(restart(&bed), Ended::Done(Done::Restarts));
}

/// The bytes of a file on the boot partition of the second disk.
fn on_the_disk(bed: &Bed, clusters: &[u32]) -> Vec<u8> {
    let start = 2 * MIB;
    clusters
        .iter()
        .flat_map(|cluster| bed.bytes("sdb", start + esp::Esp::at(*cluster) as u64, 512))
        .collect()
}

#[test]
fn the_settings_come_over_their_file_and_change_nothing_else() {
    let bed = two("settings-good");
    assert_eq!(give(&bed), nothing_written());
    assert!(matches!(
        bed.write_image(&bed.id("S2"), Rest::Unused),
        Ended::Done(_)
    ));
    let before = bed.bytes("sdb", 0, 5 << 20);
    assert_eq!(give(&bed), Ended::Done(Done::Settings));
    assert_eq!(
        azlin_proto::node_json::read(&on_the_disk(&bed, &esp::NODE)),
        Ok(azlin_proto::node_json::Given::Here(settings()))
    );
    let file: Vec<usize> = esp::NODE
        .iter()
        .map(|cluster| (2 << 20) + esp::Esp::at(*cluster))
        .collect();
    let after = bed.bytes("sdb", 0, 5 << 20);
    let changed = (0..before.len())
        .step_by(512)
        .filter(|at| before[*at..at + 512] != after[*at..at + 512])
        .find(|at| !file.contains(at));
    assert_eq!(changed, None);
}

/// The settings hold a code with which anybody can ask to join.
#[test]
fn the_join_code_is_in_no_answer_and_in_no_file_of_the_rescue_system() {
    fn all(folder: &Path, into: &mut Vec<u8>) {
        for entry in std::fs::read_dir(folder).unwrap().map(Result::unwrap) {
            if entry.file_type().unwrap().is_dir() {
                all(&entry.path(), into);
            } else {
                into.extend(std::fs::read(entry.path()).unwrap());
            }
        }
    }
    let bed = two("settings-secret");
    let has_it = |bytes: &[u8]| {
        bytes
            .windows(CODE.len())
            .any(|bytes| bytes == CODE.as_bytes())
    };
    let order = || bed.settings_for(image_id());
    assert!(!format!("{:?}", order()).contains(CODE));
    let send = || {
        let bytes = bed.owned.bytes(&azlin_orders::Act::Own(order()));
        assert!(has_it(&bytes), "the order itself has it");
        bed.owned.take(&bytes).line().unwrap()
    };
    let refused = send();
    assert!(matches!(
        bed.write_image(&bed.id("S2"), Rest::Unused),
        Ended::Done(_)
    ));
    let done = send();
    assert_eq!(restart(&bed), Ended::Done(Done::Restarts));
    assert!(!has_it(refused.as_bytes()) && !has_it(done.as_bytes()));
    let mut files = Vec::new();
    all(&bed.at("var"), &mut files);
    assert!(!files.is_empty() && !has_it(&files));
}

#[test]
fn settings_that_did_not_reach_the_disk_start_no_server() {
    let bed = two("settings-unusable");
    assert!(matches!(
        bed.write_image(&bed.id("S2"), Rest::Unused),
        Ended::Done(_)
    ));
    let no_settings = Ended::No(No::Restart(RestartNo::NoSettings));
    let unusable = |why| Ended::Stopped {
        why: No::Unusable(why),
        left: Left::Changed,
    };
    assert_eq!(give(&bed), Ended::Done(Done::Settings));
    // what was good before counts no more once the next try has begun
    let node_at = 2 * MIB + esp::Esp::at(esp::NODE[0]) as u64;
    bed.kernel.loses.set(Some(node_at + 9));
    assert_eq!(give(&bed), unusable(Unusable::Differs));
    assert_eq!(restart(&bed), no_settings);
    bed.kernel.is_read_only.set(true);
    assert_eq!(give(&bed), unusable(Unusable::NotWritten));
    assert_eq!(restart(&bed), no_settings);
    bed.kernel.is_read_only.set(false);

    // from here on each is refused before the first byte
    let before = bed.bytes("sdb", 0, 5 << 20);
    let mut long = settings();
    long.dns = vec!["2001:db8:1:2:3:4:5:6".parse().unwrap(); 200];
    let order = Order::FirstSettings {
        image: image_id(),
        node: long,
    };
    assert_eq!(
        bed.owned.own(order),
        Ended::No(No::Settings(SettingsNo::TooLong))
    );
    bed.mounts(&["9:02 / /mnt rw - vfat /dev/sdb2 rw"]);
    assert!(matches!(give(&bed), Ended::No(No::InUse(_))));
    bed.mounts(&[]);
    bed.kernel.busy.borrow_mut().insert("sdb".into());
    assert_eq!(give(&bed), Ended::No(No::InUse(vec![])));
    bed.kernel.busy.borrow_mut().clear();
    // the disk is not the one that was written: somebody put another table there
    bed.put("sdb", 512, &[0; 512]);
    assert_eq!(give(&bed), Ended::No(No::Settings(SettingsNo::NoPlace)));
    bed.put("sdb", 512, &before[512..1024]);
    bed.is_untouched("sdb", &before);
    bed.write("sys/block/sdb/serial", "S3");
    assert_eq!(give(&bed), Ended::No(No::NoSuchDisk));
    bed.write("sys/block/sdb/serial", "S2");
    assert_eq!(give(&bed), Ended::Done(Done::Settings));
    assert_eq!(restart(&bed), Ended::Done(Done::Restarts));
}

/// The disk of a node: the partitions of an image, and data from the first GiB on.
fn node(name: &str) -> Bed {
    let bed = Bed::new(name);
    bed.disk("sda", 8, "S1", LONG);
    bed.partition("sda", 1, 2048, 2048, "BIOSBOOT");
    bed.partition("sda", 2, 4096, 6111, "AZLINESP");
    bed.partition("sda", 3, DATA_START_SECTOR, 100_000, "azlin-data0");
    bed.put("sda", start(), &xfs("azlin-data0"));
    bed.put("sda", start() + 4 * MIB, b"the files of a customer");
    bed
}

#[test]
fn the_data_of_a_node_stays_when_the_order_says_so_and_is_refused_otherwise() {
    let bed = node("node-keep");
    let (disk, data) = (bed.id("S1"), bed.bytes("sda", start(), 6 << 20));
    let refused = |rest: Rest| {
        let ended = bed.write_image(&disk, rest);
        bed.is_untouched("sda", &vec![0; 5 << 20]);
        ended
    };
    assert_eq!(refused(Rest::Unused), Ended::No(No::HasOldNode));
    assert_eq!(refused(Rest::Fresh), Ended::No(No::HasOldNode));
    let other = NODE.replace('1', "2");
    assert_eq!(
        refused(Rest::Keep { id: other }),
        Ended::No(No::Rest(RestNo::NotThere))
    );
    let keep = || Rest::Keep { id: NODE.into() };
    // the index of a node lies in a partition of its own on another place
    bed.put("sda", 2 * MIB, &xfs("azlin-meta"));
    assert_eq!(
        bed.write_image(&bed.id("S1"), keep()),
        Ended::No(No::HasOldNode)
    );
    bed.put("sda", 2 * MIB, &[0; 512]);

    assert!(matches!(bed.write_image(&disk, keep()), Ended::Done(_)));
    assert_eq!(bed.bytes("sda", start(), 6 << 20), data);
    let Holds::Partitions(now) = bed.id("S1").holds else {
        panic!()
    };
    assert_eq!(
        (now.len(), now[2].start, &now[2].holds),
        (
            3,
            start(),
            &Content::FileSystem {
                kind: Kind::Xfs,
                label: "azlin-data0".into(),
                id: NODE.into()
            }
        )
    );
}

/// A try that was cut after the image and before the table leaves the data without a partition that names it.
#[test]
fn data_that_no_partition_names_is_found_too() {
    let bed = Bed::new("node-orphan");
    bed.disk("sda", 8, "S1", LONG);
    bed.put("sda", start(), &xfs("azlin-data0"));
    let disk = bed.id("S1");
    assert_eq!(disk.holds, Holds::Whole(Content::Blank));
    assert_eq!(
        bed.write_image(&disk, Rest::Fresh),
        Ended::No(No::HasOldNode)
    );
    assert_eq!(
        clear(&bed, &disk, OldNode::None, &[]),
        Ended::No(No::HasOldNode)
    );
    assert_eq!(bed.bytes("sda", start(), 512), xfs("azlin-data0"));
    assert_eq!(
        clear(&bed, &disk, OldNode::MayGo, &[]),
        Ended::Done(Done::Cleared(disk.clone()))
    );
    assert_eq!(bed.bytes("sda", start(), 512), [0; 512]);
    assert!(matches!(
        bed.write_image(&disk, Rest::Fresh),
        Ended::Done(_)
    ));
}

#[test]
fn a_disk_too_short_for_data_takes_an_image_alone() {
    let bed = Bed::new("node-short");
    bed.disk("sda", 8, "S1", 20 * MIB);
    bed.disk("sdb", 9, "S2", 4 * MIB);
    let disk = bed.id("S1");
    assert_eq!(
        bed.write_image(&disk, Rest::Fresh),
        Ended::No(No::Rest(RestNo::NoRoom))
    );
    assert_eq!(
        bed.write_image(&disk, Rest::Keep { id: NODE.into() }),
        Ended::No(No::Rest(RestNo::NotThere))
    );
    assert_eq!(
        bed.write_image(&bed.id("S2"), Rest::Unused),
        Ended::No(No::Image(crate::ImageNo::LongerThanDisk))
    );
    bed.write("sys/block/sda/queue/logical_block_size", "4096");
    let unfit = |why: Unfit| Ended::No(No::Unfit([why].into()));
    assert_eq!(
        bed.write_image(&disk, Rest::Unused),
        unfit(Unfit::LongSectors { bytes: 4096 })
    );
    bed.write("sys/block/sda/queue/logical_block_size", "512");
    bed.write("sys/block/sda/ro", "1");
    assert_eq!(bed.write_image(&disk, Rest::Unused), unfit(Unfit::ReadOnly));
    bed.write("sys/block/sda/ro", "0");
    bed.is_untouched("sda", &vec![0; 20 << 20]);
    assert!(matches!(
        bed.write_image(&disk, Rest::Unused),
        Ended::Done(_)
    ));
}

#[test]
fn a_used_disk_is_blank_after_it_was_cleared() {
    let bed = two("clear-good");
    bed.put("sda", LONG - 512, b"the copy of the old table");
    // the other disk was never written to
    let blank = bed.id("S2").table;
    let cleared = |disk: &DiskId| {
        Ended::Done(Done::Cleared(DiskId {
            table: blank.clone(),
            holds: Holds::Whole(Content::Blank),
            ..disk.clone()
        }))
    };
    let disk = bed.id("S1");
    assert_eq!(clear(&bed, &disk, OldNode::None, &[]), cleared(&disk));
    assert_eq!(bed.id("S1").holds, Holds::Whole(Content::Blank));
    assert_eq!(
        bed.bytes("sda", MIB, 512),
        [0; 512],
        "and an old file system does not come back with a new partition"
    );

    let bed = node("clear-node");
    let disk = bed.id("S1");
    assert_eq!(
        clear(&bed, &disk, OldNode::None, &[]),
        Ended::No(No::HasOldNode)
    );
    assert_eq!(clear(&bed, &disk, OldNode::MayGo, &[]), cleared(&disk));
}

#[test]
fn a_disk_that_cannot_be_read_is_not_blank() {
    let bed = two("clear-broken");
    std::fs::File::options()
        .write(true)
        .open(bed.at("dev/sdb"))
        .unwrap()
        .set_len(MIB)
        .unwrap();
    let disk = bed.id("S2");
    assert_eq!(
        clear(&bed, &disk, OldNode::MayGo, &[]),
        Ended::No(No::NotRead)
    );
    assert_eq!(bed.write_image(&disk, Rest::Unused), Ended::No(No::NotRead));
}

/// Two disks of an old server whose system lies on a RAID, which the rescue system has started.
fn raided(name: &str) -> (Bed, Use) {
    let bed = Bed::new(name);
    for (disk, number, serial) in [("sda", 8, "S1"), ("sdb", 9, "S2")] {
        bed.disk(disk, number, serial, LONG);
        bed.partition(disk, 1, 2048, 16_384, "");
        bed.put(disk, MIB, &raid("old:0"));
    }
    bed.array("md127", &["sda1", "sdb1"]);
    let disks = ["S1", "S2"]
        .map(|serial| Identity::Serial(serial.into()))
        .to_vec();
    let array = Array {
        id: "11111111-1111-1111-1111-111111111111".into(),
        disks,
    };
    (bed, Use::Array(array))
}

#[test]
fn a_raid_ends_only_when_the_order_names_it() {
    let (bed, array) = raided("clear-raid");
    let disk = bed.id("S1");
    let runs = || Ended::No(No::OtherUses(vec![array.clone()]));
    assert_eq!(clear(&bed, &disk, OldNode::None, &[]), runs());
    let Use::Array(its) = array.clone() else {
        panic!()
    };
    let one_disk = Use::Array(Array {
        disks: vec![Identity::Serial("S1".into())],
        ..its.clone()
    });
    let another = Use::Array(Array {
        id: NODE.into(),
        ..its
    });
    for wrong in [one_disk, another.clone()] {
        assert_eq!(clear(&bed, &disk, OldNode::None, &[wrong]), runs());
    }
    assert_eq!(
        clear(&bed, &disk, OldNode::None, &[array.clone(), another]),
        runs()
    );
    assert_eq!(
        bed.write_image(&disk, Rest::Unused),
        Ended::No(No::InUse(vec![array.clone()]))
    );
    bed.kernel.stays.borrow_mut().insert("md127".into());
    assert_eq!(
        clear(&bed, &disk, OldNode::None, &[array.clone()]),
        Ended::No(No::StillUsed(array.clone()))
    );
    bed.kernel.stays.borrow_mut().clear();
    bed.mounts(&["9:127 / /mnt rw - ext4 /dev/md127 rw"]);
    assert!(matches!(
        clear(&bed, &disk, OldNode::None, &[array.clone()]),
        Ended::No(No::InUse(_))
    ));
    bed.mounts(&[]);
    assert_eq!(
        bed.bytes("sda", MIB, 8192),
        raid("old:0"),
        "until here nothing was written"
    );

    assert!(matches!(
        clear(&bed, &disk, OldNode::None, &[array]),
        Ended::Done(Done::Cleared(_))
    ));
    assert_eq!(
        bed.used("S2"),
        Seen::Known(vec![]),
        "the other disk is free, and still has its half"
    );
    assert_eq!(bed.bytes("sdb", MIB, 8192), raid("old:0"));
}

/// An array has ended, and then the disk is refused: the answer does not say that nothing was changed.
#[test]
fn a_refusal_after_a_raid_has_ended_says_so() {
    let (bed, array) = raided("clear-raid-stops");
    let disk = bed.id("S1");
    bed.kernel.busy.borrow_mut().insert("sda".into());
    assert_eq!(
        clear(&bed, &disk, OldNode::None, &[array]),
        Ended::Stopped {
            why: No::InUse(vec![]),
            left: Left::Changed
        }
    );
    assert_eq!(bed.bytes("sda", MIB, 8192), raid("old:0"));
}

/// An old server whose rescue system has started all that it found: on `sda` lies a part of a RAID with a volume, and memory of the running system.
fn everything_runs(name: &str) -> (Bed, Vec<Use>) {
    let (bed, array) = raided(name);
    bed.partition("sda", 2, 20_480, 2048, "");
    bed.write("dev/sda2", "");
    bed.write(
        "proc/swaps",
        "Filename Type Size Used Priority\n/dev/sda2 partition 1 0 -2",
    );
    bed.volume("dm-0", "vg0-root", &["md127"]);
    let volume = Volume {
        name: "vg0-root".into(),
        id: "LVM-vg0-root".into(),
        disks: ["S1", "S2"]
            .map(|serial| Identity::Serial(serial.into()))
            .to_vec(),
    };
    let device = "sda2".into();
    (bed, vec![Use::Swap { device }, array, Use::Volume(volume)])
}

#[test]
fn all_that_uses_a_disk_ends_when_the_order_names_all_of_it() {
    let (bed, uses) = everything_runs("clear-uses");
    let (disk, before) = (bed.id("S1"), bed.bytes("sda", 0, 12 << 20));
    assert_eq!(bed.used("S1"), Seen::Known(uses.clone()));
    let refused = |stop: &[Use]| {
        assert_eq!(
            clear(&bed, &disk, OldNode::None, stop),
            Ended::No(No::OtherUses(uses.clone()))
        );
    };
    for missing in 0..uses.len() {
        let mut stop = uses.clone();
        stop.remove(missing);
        refused(&stop);
    }
    let Use::Volume(volume) = uses[2].clone() else {
        panic!()
    };
    // somebody else's volume of the same name
    let id = "LVM-another".into();
    let other = Use::Volume(Volume { id, ..volume });
    refused(&[uses[0].clone(), uses[1].clone(), other]);
    // what is mounted can only be ended by a person who knows what it is
    bed.mounts(&["253:0 / /mnt rw - ext4 /dev/dm-0 rw"]);
    let mounted = Use::Mounted { at: "/mnt".into() };
    let mut stop = uses.clone();
    stop.push(mounted.clone());
    assert!(matches!(
        clear(&bed, &disk, OldNode::None, &stop),
        Ended::No(No::InUse(used)) if used.contains(&mounted)
    ));
    bed.mounts(&[]);
    assert!(bed.kernel.calls.borrow().is_empty(), "nothing was ended");
    assert_eq!(bed.bytes("sda", 0, before.len()), before);

    assert!(matches!(
        clear(&bed, &disk, OldNode::None, &uses),
        Ended::Done(Done::Cleared(_))
    ));
    let calls = bed.kernel.calls.borrow().clone();
    let at = |call: &str| calls.iter().position(|one| one == call).unwrap();
    assert!(at("end vg0-root") < at("end md127"), "{calls:?}");
    assert!(at("end sda2") < at("open sda"), "{calls:?}");
    assert_eq!(bed.used("S1"), Seen::Known(vec![]));
}

/// The volume has ended and the RAID below it has not: the answer names both facts.
#[test]
fn something_that_does_not_end_keeps_the_disk_as_it_is() {
    let (bed, uses) = everything_runs("clear-stays");
    let disk = bed.id("S1");
    bed.kernel.stays.borrow_mut().insert("md127".into());
    assert_eq!(
        clear(&bed, &disk, OldNode::None, &uses),
        Ended::Stopped {
            why: No::StillUsed(uses[1].clone()),
            left: Left::Changed
        }
    );
    assert_eq!(bed.bytes("sda", MIB, 8192), raid("old:0"));
    assert!(!bed.kernel.calls.borrow().contains(&"open sda".to_string()));
}

/// The services of the rescue system look at each partition, and hold it for a moment.
#[test]
fn a_partition_that_is_held_for_a_moment_does_not_stop_an_order() {
    let bed = two("clear-held");
    bed.kernel.held.set(TRIES - 1);
    let disk = bed.id("S1");
    assert!(matches!(
        clear(&bed, &disk, OldNode::None, &[]),
        Ended::Done(Done::Cleared(_))
    ));
    bed.kernel.held.set(TRIES);
    let disk = bed.id("S1");
    assert_eq!(
        clear(&bed, &disk, OldNode::None, &[]),
        Ended::NotKnown(Unsure::NotSeen)
    );
}

/// The disk is not even opened: nothing that is on it is lost for an image that could never start.
#[test]
fn no_image_goes_to_a_server_that_it_cannot_run_on() {
    let bed = two("write-server");
    let (disk, before) = (bed.id("S1"), old(&bed));
    let write = || bed.write_image(&disk, Rest::Unused);
    let stops = |why: &[Problem]| Ended::No(No::Server(why.to_vec()));
    bed.switch(1);
    assert_eq!(write(), stops(&[Problem::SecureBoot]));
    bed.write("proc/meminfo", "MemTotal: 1000 kB");
    let memory = Problem::Memory { bytes: 1_024_000 };
    assert_eq!(write(), stops(&[Problem::SecureBoot, memory]));
    bed.write("proc/meminfo", "MemTotal: 4000000 kB");
    bed.switch(0);
    bed.driver(3, "vmxnet3");
    assert_eq!(write(), stops(&[Problem::NoCard]));
    bed.driver(3, "virtio-pci");
    let driver = "vmw_pvscsi".to_string();
    bed.driver(8, &driver);
    assert_eq!(
        write(),
        Ended::No(No::Unfit([Unfit::NoDriver { driver }].into()))
    );
    bed.driver(8, "ahci");
    assert!(bed.kernel.calls.borrow().is_empty());
    bed.is_untouched("sda", &before);
    // a part that cannot be read is said before, and does not stop a person who has seen it
    bed.write("proc/meminfo", "?");
    assert_eq!(write(), written());
}

/// The firmware may start the old system from the second disk, again and again.
#[test]
fn another_disk_that_can_start_is_named_and_can_be_cleared_afterwards() {
    let bed = two("write-others");
    bed.put("sda", 510, &[0x55, 0xaa]);
    let others = vec![Identity::Serial("S1".into())];
    assert_eq!(
        bed.write_image(&bed.id("S2"), Rest::Unused),
        Ended::Done(Done::Written {
            bytes: 5 * MIB,
            others
        })
    );
    assert_eq!(give(&bed), Ended::Done(Done::Settings));
    assert!(matches!(
        clear(&bed, &bed.id("S1"), OldNode::None, &[]),
        Ended::Done(_)
    ));
    assert_eq!(restart(&bed), Ended::Done(Done::Restarts));
    // the same order for the disk with the image takes the image away
    assert!(matches!(
        clear(&bed, &bed.id("S2"), OldNode::None, &[]),
        Ended::Done(_)
    ));
    assert_eq!(restart(&bed), nothing_written());
}

/// The same disk can have two names: a number, and a number with a place once a second disk shows the same one.
#[test]
fn only_two_disks_that_are_surely_two_are_two() {
    let place = |bus: &str, start: &str| crate::Place {
        bus: bus.into(),
        start: start.into(),
        count: Seen::NotKnown,
    };
    let at = |bus, start| Identity::Place(place(bus, start));
    let shared = |bus| Identity::Shared {
        number: "S1".into(),
        place: place(bus, "1"),
    };
    let serial = |number: &str| Identity::Serial(number.into());
    let two = [
        (serial("S1"), serial("S2")),
        (at("a", "1"), at("b", "1")),
        (shared("a"), shared("b")),
        (Identity::Unread(place("a", "1")), at("b", "1")),
    ];
    let perhaps_one = [
        (serial("S1"), serial("S1")),
        (serial("S1"), shared("a")),
        (serial("S1"), at("a", "1")),
        (at("a", "1"), at("a", "1")),
        (at("a", "1"), at("b", "2")),
        (Identity::NotRead, serial("S1")),
        (Identity::Unread(place("a", "1")), at("a", "1")),
        (Identity::Unread(place("a", "1")), serial("S1")),
    ];
    for (one, other) in two {
        assert!(is_other(&one, &other), "{one:?} {other:?}");
    }
    for (one, other) in perhaps_one {
        assert!(!is_other(&one, &other), "{one:?} {other:?}");
        assert!(!is_other(&other, &one), "{one:?} {other:?}");
    }
}
