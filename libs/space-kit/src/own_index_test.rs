use std::sync::{Arc, Mutex};

use azul_storage::{
    meta::{keys::MANIFEST, RestoreSource},
    restore::RestoreNotice,
    Drive, Precondition, ScopedDrive,
};

use super::{NotedDrive, OwnIndex};
use crate::{places::Kept, tests::folder, ServiceFolder};

/// The copies of a device for the space "a space", and the restore of the drive that its server has announced.
fn copies(state: &std::path::Path) -> (OwnIndex, Arc<Mutex<Option<RestoreNotice>>>) {
    let announced = Arc::new(Mutex::new(None));
    let source = Arc::clone(&announced);
    let restore = RestoreSource::new(move || source.lock().unwrap().clone());
    (OwnIndex::new(Kept::at(state.to_path_buf()), String::from("a space"), restore), announced)
}

/// A [`NotedDrive`] is the drive that a space writes its index to.
#[test]
fn a_noted_drive_sends_every_condition_down_and_keeps_the_manifest_that_was_written() {
    let (dir, state) = (folder(), folder());
    let (own, _) = copies(state.path());
    // Each space has a folder of its own on the drive of the service. The names in it begin there: ".azlin/meta/manifest" is its index.
    let of_the_space = ScopedDrive::new(ServiceFolder::new(dir.path()), "s/01/", true).unwrap();
    let drive = NotedDrive::new(Arc::new(of_the_space), own.clone());
    drive.put_if(MANIFEST, b"1", &Precondition::Absent).unwrap();
    let first = Precondition::Matches(drive.head(MANIFEST).unwrap().etag.unwrap());
    assert!(drive.put_if(MANIFEST, b"x", &Precondition::Absent).is_err());
    assert_eq!(own.newest().unwrap(), b"1");
    drive.put_if(MANIFEST, b"22", &first).unwrap();
    assert!(drive.put_if(MANIFEST, b"x", &first).is_err());
    drive.put_if("another file", b"333", &Precondition::Absent).unwrap();
    assert_eq!((drive.get(MANIFEST).unwrap(), own.newest().unwrap()), (b"22".to_vec(), b"22".to_vec()));
}

#[test]
fn a_copy_that_was_set_aside_stays_until_it_is_settled() {
    let state = folder();
    let (own, _) = copies(state.path());
    own.set_aside().unwrap();
    assert_eq!((own.newest(), own.waiting().len()), (None, 0));
    own.note(b"one").unwrap();
    own.set_aside().unwrap();
    own.set_aside().unwrap();
    own.note(b"two").unwrap();
    // The program starts again.
    let (own, _) = copies(state.path());
    let waiting = own.waiting();
    assert_eq!(waiting.iter().map(|(_, manifest)| manifest.as_slice()).collect::<Vec<_>>(), [b"one"]);
    own.settle(&[waiting[0].0.clone()], b"three").unwrap();
    assert_eq!((own.newest().unwrap(), own.waiting().len()), (b"three".to_vec(), 0));
}

/// The server put the whole drive back to an older state and said so. What was written after that state is given up, and a copy from before is not used.
#[test]
fn a_copy_from_before_a_restore_of_the_drive_is_not_used() {
    let state = folder();
    let (own, announced) = copies(state.path());
    own.note(b"one").unwrap();
    own.set_aside().unwrap();
    *announced.lock().unwrap() = Some(RestoreNotice { epoch: 7, ..RestoreNotice::default() });
    assert_eq!((own.newest(), own.waiting().len()), (None, 0));
    own.note(b"two").unwrap();
    assert_eq!(own.newest().unwrap(), b"two");
}
