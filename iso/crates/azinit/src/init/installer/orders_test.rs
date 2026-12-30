//! What is different about an order on the ISO. The disks are files, and the orders go the whole way: signed, checked, carried out.

use std::rc::Rc;

use azlin_node_setup::{
    server::bed::{image, pack, xfs, Bed, Shared, LONG, MIB},
    Done, Identity, No, Rest,
};
use azlin_orders::{Digest, Ended};

use super::*;

/// A server with an owner that was started from the ISO, and the folder of init's notes. The first disk has an old system, the second one is blank.
pub fn server(name: &str) -> (Bed, PathBuf) {
    let bed = Bed::new(name);
    bed.disk("sda", 8, "S1", LONG);
    bed.disk("sdb", 9, "S2", LONG);
    bed.partition("sda", 1, 2048, 8192, "root");
    bed.put("sda", 0, b"the old table");
    bed.put("sda", MIB, &xfs("old"));
    let folder = bed.at("run/azlin/iso");
    std::fs::create_dir_all(&folder).unwrap();
    bed.owned.work.borrow_mut().system = Box::new(IsoSystem {
        system: Shared(Rc::clone(&bed.kernel)),
        folder: folder.clone(),
    });
    (bed, folder)
}

#[test]
fn the_installer_writes_only_after_the_yes_that_names_the_disk() {
    let (bed, folder) = server("iso-yes");
    let now = |disk: &str| bed.bytes(disk, 0, 6 << 20);
    let (old, blank) = (now("sda"), now("sdb"));

    // the person sees the disks. Looking at them writes nothing
    let (first, second) = (bed.id("S1"), bed.id("S2"));
    // a yes for a disk that is not there, and two for one that is not as the person saw it
    let mut gone = second.clone();
    gone.identity = Identity::Serial("S3".into());
    assert_eq!(
        bed.write_image(&gone, Rest::Fresh),
        Ended::No(No::NoSuchDisk)
    );
    let mut seen_blank = first.clone();
    seen_blank.holds = second.holds.clone();
    let mut seen_longer = second.clone();
    seen_longer.bytes += 512;
    for (named, is) in [(&seen_blank, &first), (&seen_longer, &second)] {
        assert_eq!(
            bed.write_image(named, Rest::Fresh),
            Ended::No(No::Changed { now: is.clone() })
        );
    }
    assert!(
        now("sda") == old && now("sdb") == blank,
        "a disk was written"
    );
    assert!(disks_had(&folder).is_empty());
    assert!(!is_set_up(&folder).exists());

    // the yes names the second disk as it is
    let written = bed.write_image(&second, Rest::Fresh);
    assert!(
        matches!(written, Ended::Done(Done::Written { .. })),
        "{written:?}"
    );
    assert!(now("sdb") != blank);
    assert!(now("sda") == old, "the other disk was written");
    let sdb = bed.at("dev/sdb").display().to_string();
    assert_eq!(disks_had(&folder), [sdb]);

    // init hears that the disk is ready only after the settings are on it
    let image = Digest::of(&pack(&image()));
    assert_eq!(
        bed.owned.own(bed.restart_for(image)),
        Ended::No(No::Restart(RestartNo::NoSettings))
    );
    assert!(!is_set_up(&folder).exists());
    assert_eq!(
        bed.owned.own(bed.settings_for(image)),
        Ended::Done(Done::Settings)
    );
    assert_eq!(
        bed.owned.own(bed.restart_for(image)),
        Ended::Done(Done::Restarts)
    );
    assert!(is_set_up(&folder).exists());
    // a restart by the kernel would start the ISO once more
    assert!(!bed
        .kernel
        .calls
        .borrow()
        .iter()
        .any(|call| call == "restart"));
}

/// An order has one word in front of it. What follows belongs to the order, up to the last byte.
#[test]
fn the_first_word_takes_nothing_of_the_order() {
    for asks in Asks::ALL {
        let bytes = format!("{}\nAZORDER1 and the rest", asks.word());
        let mut input = bytes.as_bytes();
        assert_eq!(first_word(&mut input).unwrap(), asks);
        assert_eq!(input, b"AZORDER1 and the rest");
    }
    for other in ["restart\nAZORDER1", "orders\n", "claim", "", "\n"] {
        assert!(first_word(&mut other.as_bytes()).is_err(), "{other:?}");
    }
    // a word without an end is not read for ever
    let mut endless = [b'o'; 1000].as_slice();
    assert!(first_word(&mut endless).is_err());
    assert_eq!(endless.len(), 1000 - WORD_MOST);
}

/// A release that was cut out of its ISO is no program: the claim names the words of the release, and another release has others.
#[test]
fn the_program_is_known_by_the_words_of_its_release() {
    let Read::Known(own) = OnTheIso(server::Real).own_file() else {
        panic!("no words")
    };
    assert_eq!(*own, stands_for_the_program(azlin_proto::version()));
    assert_ne!(*own, stands_for_the_program("v0.0.0-of-another-day"));
}
