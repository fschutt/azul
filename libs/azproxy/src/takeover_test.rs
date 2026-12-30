//! The files of a site come from the network that the server was in before. The runner is a function here; what it does itself is tested in azrun.

use std::cell::{Cell, RefCell};

use super::*;
use crate::{
    fixtures::HOST,
    peers::secrets::mark_made,
    store::served::{
        tests::{bed, Bed, B, UPLOADS},
        OldApp,
    },
};

/// The site runs with uploads and a key that azproxy made, and the server goes to network B, where the owner publishes it again.
pub(crate) fn moved() -> (Bed, Store) {
    let bed = bed();
    bed.publishes_app(7, UPLOADS);
    let before = bed.now();
    std::fs::create_dir_all(before.secrets_dir().join(HOST)).unwrap();
    std::fs::write(before.secrets_dir().join(HOST).join("APP_KEY"), "made").unwrap();
    mark_made(&before, HOST, "APP_KEY", "made");
    let now = bed.goes_to(B);
    bed.publishes_app(1, UPLOADS);
    (bed, now)
}

fn key(store: &Store) -> Option<String> {
    std::fs::read_to_string(store.secrets_dir().join(HOST).join("APP_KEY")).ok()
}

#[test]
fn the_new_site_answers_when_the_files_and_the_made_secrets_are_there() {
    let (bed, now) = moved();
    let asked = Cell::new(0);
    let log = RefCell::new(Vec::new());
    let look = |says: Brings| {
        let ask = || {
            asked.set(asked.get() + 1);
            Ok(says.clone())
        };
        look_with(&bed.old(), &now, AGAIN, &ask, &mut |line| log.borrow_mut().push(line.to_string()))
    };
    assert_eq!((look(Brings::Copying), asked.get()), (Copy::No, 0), "the owner did not answer yet");
    served::note_start(&now, HOST, Start::FromBefore).unwrap();
    assert_eq!(bed.old().app(HOST), OldApp::Runs { jobs: true });
    for _ in 0..2 {
        assert_eq!(look(Brings::Copying), Copy::UnderWay);
        assert!(matches!(bed.old().app(HOST), OldApp::Stopped(_)), "a picture that somebody sends now would be lost");
        assert_eq!((bed.shown(), key(&now)), (Some((7, true)), None));
    }
    assert_eq!(log.borrow().len(), 1, "it is said once");
    assert_eq!(look(Brings::Done { files: 3 }), Copy::No);
    assert_eq!((bed.shown(), key(&now).as_deref()), (Some((1, false)), Some("made")));
    assert_eq!(secrets::made(&now, HOST).unwrap().len(), 1, "the other servers of the network get it as one that azproxy made");
    assert!(log.borrow()[1].contains("3 files, 1 secrets"), "{:?}", log.borrow());
}

/// RED when the old app stays off after the copy failed: visitors have neither the old site nor the new one then.
#[test]
fn a_copy_that_fails_lets_the_old_site_go_on_and_is_tried_again_later() {
    let (bed, now) = moved();
    served::note_start(&now, HOST, Start::FromBefore).unwrap();
    let asked = Cell::new(0);
    let look = |says: &dyn Fn() -> Result<Brings, String>, again: Duration| {
        let ask = || {
            asked.set(asked.get() + 1);
            says()
        };
        look_with(&bed.old(), &now, again, &ask, &mut |_| {})
    };
    assert_eq!(look(&|| Ok(Brings::Copying), AGAIN), Copy::UnderWay);
    assert_eq!(look(&|| Ok(Brings::Failed { why: "the disk is full".to_string() }), AGAIN), Copy::No);
    assert_eq!((bed.old().app(HOST), bed.shown()), (OldApp::Runs { jobs: true }, Some((7, true))));
    assert_eq!((look(&|| Ok(Brings::Copying), AGAIN), asked.get()), (Copy::No, 2), "not in the same minutes");
    assert_eq!(look(&|| Ok(Brings::Refused { why: "it has files of its own".to_string() }), Duration::ZERO), Copy::No);
    assert_eq!((bed.old().app(HOST), key(&now)), (OldApp::Runs { jobs: true }, None));
    // The runner may be copying all the same.
    assert_eq!(look(&|| Err("no answer in time".to_string()), Duration::ZERO), Copy::No);
    assert!(matches!(bed.old().app(HOST), OldApp::Stopped(_)));
    assert_eq!((look(&|| Ok(Brings::Copying), AGAIN), asked.get()), (Copy::UnderWay, 5), "the next look asks again at once");
    assert_eq!(look(&|| Ok(Brings::Done { files: 0 }), Duration::ZERO), Copy::No);
    assert_eq!(bed.shown(), Some((1, false)));
}

/// RED when the old app runs again after its files were copied: what visitors send to it from then on is missing in the network of now, and nobody sees it.
#[test]
fn after_the_copy_the_old_app_stays_stopped_whatever_fails_later() {
    let (bed, now) = moved();
    served::note_start(&now, HOST, Start::FromBefore).unwrap();
    let log = RefCell::new(Vec::new());
    let look = || look_with(&bed.old(), &now, AGAIN, &|| Ok(Brings::Done { files: 3 }), &mut |line| log.borrow_mut().push(line.to_string()));
    // A file where the folder of the secrets has to be: nothing can be written there.
    let secrets = now.secrets_dir().join(HOST);
    std::fs::create_dir_all(now.secrets_dir()).unwrap();
    assert!(!secrets.exists());
    std::fs::write(&secrets, "in the way").unwrap();
    for _ in 0..2 {
        assert_eq!(look(), Copy::No);
        assert!(matches!(bed.old().app(HOST), OldApp::Stopped(_)));
        assert_eq!(bed.shown(), Some((7, true)), "its pages go on");
    }
    assert_eq!(log.borrow().len(), 1, "it is said once: {:?}", log.borrow());
    std::fs::remove_file(&secrets).unwrap();
    assert_eq!(look(), Copy::No);
    assert_eq!((bed.shown(), key(&now).as_deref()), (Some((1, false)), Some("made")));
    assert!(matches!(bed.old().app(HOST), OldApp::Stopped(_)), "also when the site of now waits for something else later");
}
