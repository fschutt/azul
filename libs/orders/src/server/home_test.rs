use std::fs;

use super::*;
use crate::{
    testing::{keys, Bed},
    PublicKey,
};

fn access() -> Access {
    Access { server: ServerId([3; 32]), keys: Keys::first("Anna".into(), PublicKey::of(&keys().verify_keys())).unwrap() }
}

#[test]
fn a_damaged_record_is_not_a_new_machine() {
    let bed = Bed::new("home-damaged", "toy");
    assert_eq!(bed.home.access().err(), Some(Refusal::NotClaimed));
    bed.home.make().unwrap();
    assert_eq!(bed.home.access().err(), Some(Refusal::NotClaimed));
    let access = access();
    bed.home.set_access(&access).unwrap();
    assert_eq!(bed.home.access().unwrap(), access);
    assert_eq!(bed.home.record().err(), Some(Refusal::State(StatePart::LastOrder)), "a list without a number");
    // it reads, and nobody in it could change it any more
    let nobody = serde_json::to_string(&access).unwrap().replace("\"owner\"", "\"admin\"");
    for bad in ["", "{", "null", "{\"server\":\"00\"}", &nobody] {
        bed.put("/var/lib/toy/keys", bad);
        assert_eq!(bed.home.access().err(), Some(Refusal::State(StatePart::Keys)), "{bad}");
    }
    fs::remove_file(bed.at("/var/lib/toy/keys")).unwrap();
    std::os::unix::fs::symlink("/dev/null", bed.at("/var/lib/toy/keys")).unwrap();
    assert_eq!(bed.home.access().err(), Some(Refusal::State(StatePart::Keys)), "a link");
}

#[test]
fn an_attached_file_is_whole_and_the_right_one_or_it_goes() {
    let bed = Bed::new("home-attached", "toy");
    bed.home.make().unwrap();
    let (good, sha384) = (b"the package", Digest::of(b"the package"));
    let named = || fs::read_dir(bed.at("/var/lib/toy")).unwrap().count();
    let file = bed.home.receive(&mut &good[..], sha384, 11).unwrap();
    assert_eq!(named(), 0, "nobody else can open it, and it goes with this process");
    assert_eq!((file.bytes(), file.whole().unwrap().as_slice()), (11, &good[..]));
    assert_eq!(file.whole().unwrap().as_slice(), good, "a second look begins at the start");
    assert_eq!(bed.home.receive(&mut &good[..5], sha384, 11).err(), Some(Refusal::Unreadable(Part::Cut)));
    assert_eq!(bed.home.receive(&mut &b"the packagE"[..], sha384, 11).err(), Some(Refusal::OtherFile { found: Digest::of(b"the packagE") }));
    assert_eq!(named(), 0);
    // no disk has this room, and nothing is read from the connection before that is known
    assert_eq!(bed.home.receive(&mut std::io::empty(), sha384, u64::MAX).err(), Some(Refusal::NoRoom));
}

/// A person can make room, and cannot do so on a disk that takes no writing. So these are different answers.
#[test]
fn a_file_that_finds_no_place_says_why() {
    let answers = [
        (io::ErrorKind::StorageFull, Refusal::NoRoom),
        (io::ErrorKind::QuotaExceeded, Refusal::NoRoom),
        (io::ErrorKind::ReadOnlyFilesystem, Refusal::ReadOnly),
        (io::ErrorKind::PermissionDenied, Refusal::State(StatePart::Folder)),
        (io::ErrorKind::Other, Refusal::DiskFailed),
    ];
    for (kind, answer) in answers {
        assert_eq!(not_stored(why(&kind.into())), answer, "{kind:?}");
    }
    // somebody put a folder where the file belongs
    let bed = Bed::new("home-no-place", "toy");
    bed.home.make().unwrap();
    fs::create_dir(bed.at("/var/lib/toy/attached")).unwrap();
    let refused = bed.home.receive(&mut &b"a"[..], Digest::of(b"a"), 1).err();
    assert!(matches!(refused, Some(Refusal::DiskFailed | Refusal::State(StatePart::Folder))), "{refused:?}");
}

#[test]
fn one_order_at_a_time() {
    let bed = Bed::new("home-lock", "toy");
    bed.home.make().unwrap();
    let held = bed.home.lock().unwrap();
    assert_eq!(bed.home.lock_within("lock", Duration::from_millis(150)).err(), Some(Refusal::Busy));
    drop(held);
    assert!(bed.home.lock_within("lock", Duration::ZERO).is_ok());
}

#[test]
#[should_panic(expected = "small letters")]
fn a_name_that_leads_elsewhere_is_none() {
    let _ = Home::new(Place::machine(), "../toy");
}
