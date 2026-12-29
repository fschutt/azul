use std::fs;

use super::*;
use crate::testing::{keys, Bed};

fn owner() -> Owner {
    Owner { server: ServerId([3; 32]), key: OwnerKey::of(&keys().verify_keys()) }
}

#[test]
fn a_damaged_record_is_not_a_new_machine() {
    let bed = Bed::new("home-damaged", "toy");
    assert_eq!(bed.home.owner().err(), Some(Refusal::NotClaimed));
    bed.home.make().unwrap();
    assert_eq!(bed.home.owner().err(), Some(Refusal::NotClaimed));
    let owner = owner();
    bed.home.set_owner(&owner).unwrap();
    assert_eq!(bed.home.owner().unwrap().0, owner);
    assert_eq!(bed.home.record().err(), Some(Refusal::State(StatePart::LastOrder)), "an owner without a number");
    for bad in ["", "{", "null", "{\"server\":\"00\"}"] {
        bed.put("/var/lib/toy/owner", bad);
        assert_eq!(bed.home.owner().err(), Some(Refusal::State(StatePart::Owner)), "{bad}");
    }
    fs::remove_file(bed.at("/var/lib/toy/owner")).unwrap();
    std::os::unix::fs::symlink("/dev/null", bed.at("/var/lib/toy/owner")).unwrap();
    assert_eq!(bed.home.owner().err(), Some(Refusal::State(StatePart::Owner)), "a link");
}

#[test]
fn an_attached_file_is_whole_and_the_right_one_or_it_goes() {
    let bed = Bed::new("home-attached", "toy");
    bed.home.make().unwrap();
    let (good, sha384) = (b"the package", Digest::of(b"the package"));
    let path = bed.at("/var/lib/toy/attached");
    let file = bed.home.receive(&mut &good[..], sha384, 11).unwrap();
    assert_eq!(fs::read(bed.home.place().at(file.path())).unwrap(), good);
    drop(file);
    assert!(!path.exists());
    assert_eq!(bed.home.receive(&mut &good[..5], sha384, 11).err(), Some(Refusal::Unreadable(Part::Cut)));
    assert_eq!(bed.home.receive(&mut &b"the packagE"[..], sha384, 11).err(), Some(Refusal::OtherFile { found: Digest::of(b"the packagE") }));
    assert!(!path.exists());
}

#[test]
fn one_order_at_a_time() {
    let bed = Bed::new("home-lock", "toy");
    bed.home.make().unwrap();
    let held = bed.home.lock().unwrap();
    assert_eq!(bed.home.lock_within(Duration::from_millis(150)).err(), Some(Refusal::Busy));
    drop(held);
    assert!(bed.home.lock_within(Duration::ZERO).is_ok());
}

#[test]
#[should_panic(expected = "small letters")]
fn a_name_that_leads_elsewhere_is_none() {
    let _ = Home::new(Place::machine(), "../toy");
}
