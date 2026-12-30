use azlin_creds::CredentialClaims;
use azlin_regbase::{
    verify_key_proof, MemberId, ProofKeys, ProofPurpose, RefusalWord, SmallText, Way,
};

use super::*;
use crate::{
    keep::KeepFault,
    testkit_test::{
        at, claims, connection, credential, device_key, granted, laptop, nonce, own, place, random,
        Broken, Shelf, ACCOUNT, CLIENT, DEVICE, HOUR, LIFE, MEMBER,
    },
};

/// A device that has got its first credential.
fn device() -> (Session<Shelf>, Shelf) {
    let shelf = Shelf::default();
    let session = Session::open(laptop(), shelf.clone());
    let answered = session.begin().unwrap().answered(granted(claims(0)), at(0));
    assert_eq!(answered, Ok(is_renewed(Saved::Yes)));
    (session, shelf)
}

fn ask(turn: &Turn<Shelf>) -> RefreshRequest {
    let signs = Signs::Key(device_key());
    turn.question(&connection(1), CLIENT, signs, &mut random())
        .unwrap()
}

/// Which credential the next question names as the last one.
fn names(session: &Session<Shelf>) -> Option<CredentialNonce> {
    match ask(&session.begin().unwrap()).from {
        RefreshFrom::Device { last, .. } => last,
        RefreshFrom::App { .. } | RefreshFrom::Recovering { .. } => panic!("the laptop asks"),
    }
}

fn shows(after: u64) -> Arc<[u8]> {
    credential(claims(after)).into()
}

fn is_renewed(saved: Saved) -> Answered {
    Answered::Renewed {
        notices: Vec::new(),
        own: own(),
        saved,
    }
}

// ---- an answer is lost ----

/// The laptop asks, and hears nothing. It asks the next server at once, and names the same credential as
/// before, so that this one sees that an answer was lost.
#[test]
fn a_device_asks_again_at_once_and_names_the_same_credential() {
    let (session, _) = device();
    let turn = session.begin().unwrap();
    let _lost = ask(&turn);
    let RefreshFrom::Device { last, .. } = ask(&turn).from else {
        panic!("the laptop asks");
    };
    assert_eq!(last, Some(nonce(0)));
    drop(turn);
    assert_eq!(names(&session), Some(nonce(0)));
}

/// The program is killed with a question on its way, and is started again at once.
#[test]
fn a_program_that_starts_again_goes_on_where_it_was() {
    let (session, shelf) = device();
    drop(session.begin().unwrap());
    drop(session);
    let again = Session::open(laptop(), shelf);
    assert_eq!(again.show(at(3)), Show::This(shows(0)));
    assert_eq!(names(&again), Some(nonce(0)));
}

/// The next question names the credential that came last.
#[test]
fn each_question_names_the_last_credential() {
    let (session, _) = device();
    for hours in 1..4 {
        assert_eq!(names(&session), Some(nonce((hours - 1) * HOUR)));
        let turn = session.begin().unwrap();
        let _ = turn.answered(granted(claims(hours * HOUR)), at(hours * HOUR));
    }
    assert_eq!(names(&session), Some(nonce(3 * HOUR)));
}

// ---- one asks, and the others take what it got ----

#[test]
fn two_parts_of_a_program_do_not_ask_at_once() {
    let (session, _) = device();
    let turn = session.begin().unwrap();
    let other = session.clone();
    assert_eq!(other.begin().err(), Some(NotNow::OnItsWay));
    drop(turn);
    assert!(other.begin().is_ok());
}

/// The window of the drive and its command line are two programs with one record. If both asked with the
/// same last credential, the servers would tell the person that somebody has copied the key.
#[test]
fn two_programs_of_one_device_share_one_answer() {
    let (window, shelf) = device();
    let line = Session::open(laptop(), shelf);
    let turn = window.begin().unwrap();
    assert_eq!(line.begin().err(), Some(NotNow::OnItsWay));
    let answered = turn.answered(granted(claims(HOUR)), at(3)).unwrap();
    assert_eq!(answered, is_renewed(Saved::Yes));

    assert_eq!(line.show(at(3)), Show::This(shows(0)));
    assert_eq!(line.begin().err(), Some(NotNow::Renewed));
    assert_eq!(line.show(at(3)), Show::This(shows(HOUR)));
    assert_eq!(names(&line), Some(nonce(HOUR)));
}

/// Somebody brings back the folder of the program from a backup while it runs.
#[test]
fn an_older_record_does_not_take_the_place_of_a_newer_one() {
    let (session, shelf) = device();
    let of_before = shelf.record().unwrap();
    let turn = session.begin().unwrap();
    let _ = turn.answered(granted(claims(HOUR)), at(3)).unwrap();
    shelf.has(&of_before);
    assert_eq!(names(&session), Some(nonce(HOUR)));
    assert_eq!(session.show(at(4)), Show::This(shows(HOUR)));
}

// ---- the place for the record does not work ----

#[test]
fn a_full_disk_costs_one_question_more() {
    let (session, shelf) = device();
    shelf.is_full(true);
    let turn = session.begin().unwrap();
    let answered = turn.answered(granted(claims(HOUR)), at(2)).unwrap();
    assert_eq!(answered, is_renewed(Saved::No(KeepFault::NotWritten)));
    assert_eq!(session.show(at(2)), Show::This(shows(HOUR)));
    // The next question does not go back to the older record on the disk.
    assert_eq!(names(&session), Some(nonce(HOUR)));
    // After the next start there is only the older one. The servers take that for a lost answer.
    let again = Session::open(laptop(), shelf);
    assert_eq!(names(&again), Some(nonce(0)));
}

#[test]
fn a_locked_keychain_locks_nobody_out() {
    let shelf = Shelf::default();
    shelf.is_locked(true);
    let session = Session::open(laptop(), shelf);
    assert_eq!(session.show(at(0)), Show::RenewFirst);
    let turn = session.begin().unwrap();
    let answered = turn.answered(granted(claims(0)), at(2)).unwrap();
    assert_eq!(answered, is_renewed(Saved::No(KeepFault::NotRead)));
    assert_eq!(session.show(at(2)), Show::This(shows(0)));
}

#[test]
fn a_damaged_record_costs_one_question_more() {
    let shelf = Shelf::default();
    shelf.has(b"half a file");
    let session = Session::open(laptop(), shelf.clone());
    assert_eq!(session.show(at(0)), Show::RenewFirst);
    assert_eq!(names(&session), None);
    assert_eq!(shelf.record().unwrap(), b"half a file", "it is not deleted");
    let turn = session.begin().unwrap();
    let answered = turn.answered(granted(claims(0)), at(0)).unwrap();
    assert_eq!(answered, is_renewed(Saved::Yes));
}

// ---- the servers ----

/// Each question is signed for the connection to its own server.
#[test]
fn the_question_of_one_connection_is_worth_nothing_on_another() {
    let (session, _) = device();
    let request = ask(&session.begin().unwrap());
    let RefreshFrom::Device { device, proof, .. } = request.from else {
        panic!("the question of a device");
    };
    let check = |exporter| {
        let keys = ProofKeys {
            public: device_key().public(),
            hardware: None,
        };
        let purpose = ProofPurpose::Refresh;
        verify_key_proof(
            purpose,
            &ACCOUNT,
            device.as_bytes(),
            &exporter,
            &keys,
            &proof,
        )
    };
    assert_eq!(device, DEVICE);
    assert!(check(connection(1)).is_ok());
    assert!(check(connection(2)).is_err());
}

/// An app and somebody with a paper code sign for another purpose than a device, so nobody can use the
/// signature of one as the one of another.
#[test]
fn an_app_and_a_paper_code_ask_as_themselves() {
    let key = device_key().public().id();
    let way = Way::Code;
    let member = MEMBER;
    for who in [
        Who::App { member, key },
        Who::Recovering { member, way, key },
    ] {
        let me = Me {
            account: ACCOUNT,
            who,
        };
        let session = Session::open(me, Shelf::default());
        let (purpose, signature) = match ask(&session.begin().unwrap()).from {
            RefreshFrom::App { proof, .. } => (ProofPurpose::AppRefresh, proof.signature),
            RefreshFrom::Recovering { signatures, .. } => (ProofPurpose::Recovery, signatures),
            RefreshFrom::Device { .. } => panic!("somebody with a device"),
        };
        let keys = ProofKeys {
            public: device_key().public(),
            hardware: None,
        };
        let proof = KeyProof {
            signature,
            hardware: None,
        };
        let id: &MemberId = &member;
        let checked = verify_key_proof(
            purpose,
            &ACCOUNT,
            id.as_bytes(),
            &connection(1),
            &keys,
            &proof,
        );
        assert_eq!(checked, Ok(()), "{who:?}");
    }
}

/// The servers may refuse for many reasons, and one of them may lie. The old credential is good until its
/// end, and the next question names it.
#[test]
fn a_refusal_takes_nothing_away() {
    for word in RefusalWord::ALL {
        let (session, shelf) = device();
        let answer = RefreshAnswerWire::refused(*word, None, None);
        let answered = session.begin().unwrap().answered(answer, at(2)).unwrap();
        assert!(matches!(answered, Answered::Refused(_)), "{word:?}");
        assert_eq!(session.show(at(2)), Show::This(shows(0)), "{word:?}");
        let again = Session::open(laptop(), shelf);
        assert_eq!(names(&again), Some(nonce(0)), "{word:?}");
    }
}

#[test]
fn a_credential_for_somebody_else_changes_nothing() {
    let other = CredentialClaims {
        device: Some(azlin_regbase::DeviceId::from_bytes([99; 16])),
        ..claims(HOUR)
    };
    let (session, shelf) = device();
    let written = shelf.written();
    let said = session.begin().unwrap().answered(granted(other), at(2));
    assert_eq!(said, Err(NotTaken::ForSomebodyElse));
    assert_eq!(session.show(at(2)), Show::This(shows(0)));
    assert_eq!(shelf.written(), written);
    assert_eq!(names(&session), Some(nonce(0)));
}

/// Entry 5 is another one now. One of the two histories is false, and the person has to hear that.
#[test]
fn a_credential_from_another_history_is_not_taken() {
    let (session, shelf) = device();
    let written = shelf.written();
    assert_eq!(session.place(), Said::This(place(5)));
    let forged = CredentialClaims {
        place: Place {
            hash: place(6).hash,
            ..place(5)
        },
        ..claims(HOUR)
    };
    let said = session.begin().unwrap().answered(granted(forged), at(2));
    assert_eq!(said, Err(NotTaken::OtherHistory));
    assert_eq!(session.place(), Said::This(place(5)));
    assert_eq!(shelf.written(), written);
}

// ---- what the person hears ----

/// The server says that two computers seem to have the key of this device. The program gets that beside the
/// new credential, and it takes nothing away.
#[test]
fn a_copied_key_is_said_and_locks_nobody_out() {
    let (session, _) = device();
    let mut answer = granted(claims(HOUR));
    answer.own[0].twice_on = Some(answer.own[0].last_seen);
    answer.notices = vec![SmallText::new("period_ends_soon").unwrap()];
    let (notices, own) = (answer.notices.clone(), answer.own.clone());
    let answered = session.begin().unwrap().answered(answer, at(1)).unwrap();
    let saved = Saved::Yes;
    let expected = Answered::Renewed {
        notices,
        own,
        saved,
    };
    assert_eq!(answered, expected);
    assert_eq!(session.show(at(1)), Show::This(shows(HOUR)));
}

// ---- when to ask ----

/// The clock of this device is four years behind the one of the servers, and that changes nothing.
#[test]
fn a_credential_is_renewed_at_half_of_its_life() {
    let (session, _) = device();
    for (secs, expected) in [
        (0, Show::This(shows(0))),
        (LIFE / 2 - 1, Show::This(shows(0))),
        (LIFE / 2, Show::ThisAndRenew(shows(0))),
        (LIFE - 1, Show::ThisAndRenew(shows(0))),
        (LIFE, Show::RenewFirst),
        (LIFE * 9, Show::RenewFirst),
    ] {
        assert_eq!(session.show(at(secs)), expected, "{secs}");
    }
}

/// The age is not known then. The credential is shown, because it may be good, and a new one is asked for.
#[test]
fn a_clock_that_was_set_back_does_not_keep_a_credential_for_ever() {
    let (session, _) = device();
    let before = LocalTime::from_secs(at(0).as_secs() - 1);
    assert_eq!(session.show(before), Show::ThisAndRenew(shows(0)));
}

#[test]
fn how_old_it_is_outlives_the_program() {
    let (_, shelf) = device();
    let again = Session::open(laptop(), shelf);
    assert_eq!(again.show(at(LIFE / 2)), Show::ThisAndRenew(shows(0)));
}

// ---- the first day ----

/// A device that was let in a moment ago has its key and nothing else. It begins like every other one.
#[test]
fn a_new_device_asks_with_its_key() {
    let session = Session::open(laptop(), Shelf::default());
    assert_eq!(session.show(at(0)), Show::RenewFirst);
    assert_eq!(session.place(), Said::Nothing);
    assert_eq!(names(&session), None);
}

/// Without a signature there is no question, and the next one can be made at once.
#[test]
fn a_question_that_was_not_made_costs_nothing() {
    let (session, _) = device();
    let turn = session.begin().unwrap();
    let signs = Signs::Key(device_key());
    let said = turn.question(&connection(1), CLIENT, signs, &mut Broken);
    assert!(matches!(said, Err(NotSigned::Key(_))));
    let _ = ask(&turn);
}

/// A client asks on other threads than the one of the window.
#[test]
fn a_question_can_go_to_another_thread() {
    fn goes<T: Send + 'static>() {}
    goes::<Session<Shelf>>();
    goes::<Turn<Shelf>>();
    goes::<crate::QuestionToSign>();
}
