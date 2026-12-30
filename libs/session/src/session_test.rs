use azlin_creds::CredentialClaims;
use azlin_regbase::{
    verify_key_proof, DeviceId, KeyEpoch, LeaderTime, ProofKeys, RefusalWord, Way,
};
use azlin_seams::RestoreEpoch;

use super::*;
use crate::{
    issuers::NotGivenOut,
    keep::KeepFault,
    testkit_test::{
        at, claims, connection, credential, device_key, granted, laptop, nonce, own, place, random,
        signed, Broken, List, Shelf, TakesAll, ACCOUNT, CLIENT, DEVICE, HOUR, KEY_ENDS, LIFE,
        MEMBER, SERVER_NOW,
    },
};

/// A device that has got its first credential.
fn device() -> (Session<Shelf>, Shelf) {
    let shelf = Shelf::default();
    let session = Session::open(laptop(), shelf.clone());
    let answered = gets(&session, granted(claims(0)), at(0));
    assert_eq!(answered, Ok(is_renewed(Saved::Yes)));
    (session, shelf)
}

fn ask(turn: &Turn<Shelf>) -> Question {
    let signs = Signs::Key(device_key());
    turn.question(&connection(1), CLIENT, signs, &mut random())
        .unwrap()
}

/// The device asks once, and this is the answer.
fn gets(
    session: &Session<Shelf>,
    answer: RefreshAnswerWire,
    now: LocalTime,
) -> Result<Answered, NotTaken> {
    checks(session, answer, &TakesAll, now)
}

/// The same for a device that has this list of the servers.
fn checks(
    session: &Session<Shelf>,
    answer: RefreshAnswerWire,
    issuers: &dyn Issuers,
    now: LocalTime,
) -> Result<Answered, NotTaken> {
    let turn = session.begin().unwrap();
    let question = ask(&turn);
    turn.answered(question.number, answer, issuers, now)
}

/// Which credential a question names as the last one, and which number it has.
fn says(question: &Question) -> (Option<CredentialNonce>, u32) {
    match question.request.from {
        RefreshFrom::Device { last, attempt, .. } => (last, attempt),
        RefreshFrom::App { .. } | RefreshFrom::Recovering { .. } => panic!("the laptop asks"),
    }
}

/// Which credential the next question names as the last one.
fn names(session: &Session<Shelf>) -> Option<CredentialNonce> {
    says(&ask(&session.begin().unwrap())).0
}

fn shows(after: u64) -> Arc<[u8]> {
    credential(claims(after)).into()
}

fn is_renewed(saved: Saved) -> Answered {
    Answered::Renewed { own: own(), saved }
}

// ---- an answer is lost ----

/// The laptop asks, and hears nothing. It asks the next server at once, and names the same credential as
/// before, so that this one sees that an answer was lost.
#[test]
fn a_device_asks_again_at_once_and_names_the_same_credential() {
    let (session, _) = device();
    let turn = session.begin().unwrap();
    assert_eq!(says(&ask(&turn)), (Some(nonce(0)), 1));
    assert_eq!(says(&ask(&turn)), (Some(nonce(0)), 2));
    drop(turn);
    let turn = session.begin().unwrap();
    assert_eq!(says(&ask(&turn)), (Some(nonce(0)), 3));
}

/// The laptop asks one server, hears nothing, and asks another one. Then the answer of the first one comes
/// after all. The servers count the credential in it as lost, so the laptop does not take it.
#[test]
fn the_answer_to_a_question_that_was_given_up_is_not_taken() {
    let (session, shelf) = device();
    let written = shelf.written();
    let turn = session.begin().unwrap();
    let (first, second) = (ask(&turn).number, ask(&turn).number);
    let said = turn.answered(first, granted(claims(HOUR)), &TakesAll, at(2));
    assert_eq!(said, Err(NotTaken::GivenUp));
    assert_eq!(session.show(at(2)), Show::This(shows(0)));
    assert_eq!(shelf.written(), written);

    // The second one still waits for its answer, and takes it.
    let said = turn.answered(second, granted(claims(2 * HOUR)), &TakesAll, at(3));
    assert_eq!(said, Ok(is_renewed(Saved::Yes)));
    assert_eq!(session.show(at(3)), Show::This(shows(2 * HOUR)));
    // It is over now. An answer that comes twice counts once.
    let said = turn.answered(second, granted(claims(3 * HOUR)), &TakesAll, at(4));
    assert_eq!(said, Err(NotTaken::GivenUp));
}

/// The same, and this time the program has gone to sleep between the two questions.
#[test]
fn a_question_of_an_earlier_turn_is_given_up_too() {
    let (session, _) = device();
    let first = ask(&session.begin().unwrap()).number;
    let turn = session.begin().unwrap();
    let said = turn.answered(first, granted(claims(HOUR)), &TakesAll, at(2));
    assert_eq!(said, Err(NotTaken::GivenUp));
    let second = ask(&turn).number;
    let said = turn.answered(first, granted(claims(HOUR)), &TakesAll, at(2));
    assert_eq!(said, Err(NotTaken::GivenUp));
    let said = turn.answered(second, granted(claims(HOUR)), &TakesAll, at(2));
    assert_eq!(said, Ok(is_renewed(Saved::Yes)));
}

/// The program was killed after its third question, and has begun to count anew. The servers say where they
/// are, and the next question is a new one for them.
#[test]
fn a_device_goes_on_above_the_number_of_the_servers() {
    let (session, _) = device();
    let turn = session.begin().unwrap();
    let question = ask(&turn);
    assert_eq!(says(&question), (Some(nonce(0)), 1));
    let answer = RefreshAnswerWire::NotTheNewest { attempt: 3 };
    let said = turn.answered(question.number, answer, &TakesAll, at(1));
    assert_eq!(said, Ok(Answered::AskAgain));
    let question = ask(&turn);
    assert_eq!(says(&question), (Some(nonce(0)), 4));
    // A lower number than the one of the device changes nothing.
    let answer = RefreshAnswerWire::NotTheNewest { attempt: 1 };
    let said = turn.answered(question.number, answer, &TakesAll, at(1));
    assert_eq!(said, Ok(Answered::AskAgain));
    assert_eq!(says(&ask(&turn)), (Some(nonce(0)), 5));
    assert_eq!(session.show(at(1)), Show::This(shows(0)));
}

/// With the next credential the count begins at 1 again.
#[test]
fn each_credential_has_its_own_count() {
    let (session, _) = device();
    let turn = session.begin().unwrap();
    let _given_up = ask(&turn);
    let question = ask(&turn);
    let said = turn.answered(question.number, granted(claims(HOUR)), &TakesAll, at(1));
    assert_eq!(said, Ok(is_renewed(Saved::Yes)));
    assert_eq!(says(&ask(&turn)), (Some(nonce(HOUR)), 1));
}

/// Nobody signs the number that a server names. One that lies says the highest one there is, and the device
/// asks the next server all the same.
#[test]
fn the_highest_number_ends_no_count() {
    let (session, _) = device();
    let turn = session.begin().unwrap();
    let answer = RefreshAnswerWire::NotTheNewest { attempt: u32::MAX };
    let said = turn.answered(ask(&turn).number, answer, &TakesAll, at(1));
    assert_eq!(said, Ok(Answered::AskAgain));
    let _given_up = ask(&turn);
    let question = ask(&turn);
    assert_eq!(says(&question), (Some(nonce(0)), u32::MAX));
    let said = turn.answered(question.number, granted(claims(HOUR)), &TakesAll, at(1));
    assert_eq!(said, Ok(is_renewed(Saved::Yes)));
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
        let _ = gets(&session, granted(claims(hours * HOUR)), at(hours * HOUR)).unwrap();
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
    let answered = turn.answered(ask(&turn).number, granted(claims(HOUR)), &TakesAll, at(3));
    assert_eq!(answered, Ok(is_renewed(Saved::Yes)));
    assert_eq!(line.begin().err(), Some(NotNow::OnItsWay));
    drop(turn);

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
    let _ = gets(&session, granted(claims(HOUR)), at(3)).unwrap();
    shelf.has(&of_before);
    assert_eq!(names(&session), Some(nonce(HOUR)));
    assert_eq!(session.show(at(4)), Show::This(shows(HOUR)));
}

// ---- the place for the record does not work ----

#[test]
fn a_full_disk_costs_one_question_more() {
    let (session, shelf) = device();
    shelf.is_full(true);
    let answered = gets(&session, granted(claims(HOUR)), at(2)).unwrap();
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
    let answered = gets(&session, granted(claims(0)), at(2)).unwrap();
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
    let answered = gets(&session, granted(claims(0)), at(0)).unwrap();
    assert_eq!(answered, is_renewed(Saved::Yes));
}

// ---- the servers ----

/// Each question is signed for the connection to its own server.
#[test]
fn the_question_of_one_connection_is_worth_nothing_on_another() {
    let (session, _) = device();
    let from = ask(&session.begin().unwrap()).request.from;
    let says = from.says();
    let RefreshFrom::Device { device, proof, .. } = from else {
        panic!("the question of a device");
    };
    let check = |exporter| {
        let keys = ProofKeys {
            public: device_key().public(),
            hardware: None,
        };
        verify_key_proof(&says, &ACCOUNT, &exporter, &keys, &proof)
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
        let (from, signature) = match ask(&session.begin().unwrap()).request.from {
            RefreshFrom::App { member, proof } => (AsksFrom::App(member), proof.signature),
            RefreshFrom::Recovering {
                member, signatures, ..
            } => (AsksFrom::Recovery(member), signatures),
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
        let checked = verify_key_proof(&from, &ACCOUNT, &connection(1), &keys, &proof);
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
        let answered = gets(&session, answer, at(2)).unwrap();
        assert!(matches!(answered, Answered::Refused(_)), "{word:?}");
        assert_eq!(session.show(at(2)), Show::This(shows(0)), "{word:?}");
        let again = Session::open(laptop(), shelf);
        assert_eq!(names(&again), Some(nonce(0)), "{word:?}");
    }
}

#[test]
fn a_credential_for_somebody_else_changes_nothing() {
    let other = CredentialClaims {
        device: Some(DeviceId::from_bytes([99; 16])),
        ..claims(HOUR)
    };
    let (session, shelf) = device();
    let written = shelf.written();
    let said = gets(&session, granted(other), at(2));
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
    let said = gets(&session, granted(forged), at(2));
    assert_eq!(said, Err(NotTaken::OtherHistory));
    assert_eq!(session.place(), Said::This(place(5)));
    assert_eq!(shelf.written(), written);
}

/// Somebody has taken over one server. It has kept a good credential of the laptop back, and gives it out
/// when the laptop has a newer one already. Each server would take it, and the laptop would go back to what
/// was true then.
#[test]
fn a_credential_that_a_server_kept_back_is_not_taken() {
    let (session, shelf) = device();
    let _ = gets(&session, granted(claims(2 * HOUR)), at(2 * HOUR)).unwrap();
    let written = shelf.written();
    for kept_back in [0, HOUR, 2 * HOUR - 1] {
        let said = gets(&session, granted(claims(kept_back)), at(3 * HOUR));
        assert_eq!(said, Err(NotTaken::Older), "{kept_back}");
    }
    assert_eq!(names(&session), Some(nonce(2 * HOUR)));
    assert_eq!(shelf.written(), written);
    // The clock of the servers may stand still for a while. The same second is no step back.
    let same_second = CredentialClaims {
        nonce: nonce(7),
        ..claims(2 * HOUR)
    };
    let said = gets(&session, granted(same_second), at(3 * HOUR));
    assert_eq!(said, Ok(is_renewed(Saved::Yes)));
}

/// The servers of the laptop are at entry 5 of the team log. One that is at entry 4 still has a member in its
/// list who was taken out with entry 5.
#[test]
fn a_credential_from_an_older_list_is_not_taken() {
    let (session, shelf) = device();
    let written = shelf.written();
    let from = |place| CredentialClaims {
        place,
        ..claims(HOUR)
    };
    let said = gets(&session, granted(from(place(4))), at(2));
    assert_eq!(said, Err(NotTaken::OlderList));
    assert_eq!(session.place(), Said::This(place(5)));
    assert_eq!(shelf.written(), written);
    let said = gets(&session, granted(from(place(6))), at(2));
    assert_eq!(said, Ok(is_renewed(Saved::Yes)));
    assert_eq!(session.place(), Said::This(place(6)));
}

/// The servers came back from a backup. They have fewer entries now, and their clock may be a little
/// behind. The number of the restore says that this is the later list all the same.
#[test]
fn after_a_restore_the_device_takes_the_list_that_came_back() {
    let (session, _) = device();
    let _ = gets(&session, granted(claims(HOUR)), at(HOUR)).unwrap();
    let restored = Place {
        restores: RestoreEpoch::new(1),
        ..place(3)
    };
    let from = |place, after| CredentialClaims {
        place,
        ..claims(after)
    };
    let said = gets(&session, granted(from(restored, HOUR - 2)), at(HOUR));
    assert_eq!(said, Ok(is_renewed(Saved::Yes)));
    assert_eq!(session.place(), Said::This(restored));
    // From now on the list from before the restore is the older one, however long it is.
    let said = gets(&session, granted(from(place(9), 2 * HOUR)), at(HOUR));
    assert_eq!(said, Err(NotTaken::OlderList));
}

/// The list of the servers, by which this key and all later ones count.
fn list_from(number: u32) -> List {
    let signs_from = KeyEpoch::new(number);
    List { signs_from }
}

fn sent(claims: CredentialClaims) -> RefreshAnswerWire {
    RefreshAnswerWire::granted(signed(claims), None, own())
}

/// Somebody has taken over one server. It makes up a credential for the laptop, from a time or a restore that
/// is far away, or with another entry of the team log under the number that the laptop knows. If the laptop took
/// it, each true one would be an older one from then on, or one of another history.
#[test]
fn a_forged_credential_from_the_future_is_not_kept() {
    let servers = list_from(1);
    let shelf = Shelf::default();
    let session = Session::open(laptop(), shelf.clone());
    let said = checks(&session, sent(claims(0)), &servers, at(0));
    assert_eq!(said, Ok(is_renewed(Saved::Yes)));

    let in_2100 = LeaderTime::from_secs(4_102_444_800);
    let forged = [
        CredentialClaims {
            issued_at: in_2100,
            expires_at: in_2100.checked_add(Span::hours(12)).unwrap(),
            ..claims(0)
        },
        CredentialClaims {
            place: Place {
                restores: RestoreEpoch::new(u64::MAX),
                ..place(5)
            },
            ..claims(HOUR)
        },
        CredentialClaims {
            place: place(u64::MAX),
            ..claims(HOUR)
        },
    ];
    let written = shelf.written();
    for false_one in forged {
        // the certificate in it is a true one, and nobody has signed these claims
        let said = checks(&session, granted(false_one), &servers, at(1));
        assert_eq!(said, Err(NotTaken::NotGivenOut(NotGivenOut)));
        assert_eq!(names(&session), Some(nonce(0)));
    }
    assert_eq!(shelf.written(), written);
    let said = checks(&session, sent(claims(HOUR)), &servers, at(HOUR));
    assert_eq!(said, Ok(is_renewed(Saved::Yes)));
}

/// Somebody has stolen the key of the servers, and gives the laptop a credential that lies as far ahead as that
/// key reaches. The laptop takes it, because it cannot know. Then the operator puts out a list in which that key
/// counts no more, and the next true credential takes its place, also after the program was started again.
#[test]
fn a_credential_of_an_ended_key_holds_nothing_back() {
    let (before, after) = (list_from(1), list_from(2));
    let shelf = Shelf::default();
    let session = Session::open(laptop(), shelf.clone());
    let of_the_thief = CredentialClaims {
        place: Place {
            restores: RestoreEpoch::new(9),
            ..place(900)
        },
        ..claims(KEY_ENDS - LIFE)
    };
    let said = checks(&session, sent(of_the_thief.clone()), &before, at(0));
    assert_eq!(said, Ok(is_renewed(Saved::Yes)));

    let true_one = CredentialClaims {
        key_epoch: KeyEpoch::new(2),
        ..claims(HOUR)
    };
    // with the old list the false one still counts, and holds the true one back
    let said = checks(&session, sent(true_one.clone()), &before, at(1));
    assert_eq!(said, Err(NotTaken::OlderList));
    let again = Session::open(laptop(), shelf);
    assert_eq!(again.place(), Said::This(of_the_thief.place));
    for session in [again, session] {
        let said = checks(&session, sent(of_the_thief.clone()), &after, at(1));
        assert_eq!(said, Err(NotTaken::NotGivenOut(NotGivenOut)));
        let said = checks(&session, sent(true_one.clone()), &after, at(1));
        assert_eq!(said, Ok(is_renewed(Saved::Yes)));
        assert_eq!(session.place(), Said::This(place(5)));
    }
}

/// The list of the servers on this device is so old that it does not know their present identity key. The device
/// takes no credential then, and loses none.
#[test]
fn without_a_list_that_knows_the_key_nothing_is_taken() {
    struct NoList;
    impl Issuers for NoList {
        fn gave_out(&self, _: &azlin_creds::Credential) -> Result<(), NotGivenOut> {
            Err(NotGivenOut)
        }
    }
    let (session, shelf) = device();
    let written = shelf.written();
    let said = checks(&session, sent(claims(HOUR)), &NoList, at(1));
    assert_eq!(said, Err(NotTaken::NotGivenOut(NotGivenOut)));
    assert_eq!(session.show(at(1)), Show::This(shows(0)));
    assert_eq!(shelf.written(), written);
}

// ---- what the person hears ----

/// The server says that two computers seem to have the key of this device. The program gets that beside the
/// new credential, and it takes nothing away.
#[test]
fn a_copied_key_is_said_and_locks_nobody_out() {
    let (session, _) = device();
    let mut own = own();
    own[0].twice_on = Some(own[0].last_seen);
    let answer = RefreshAnswerWire::granted(credential(claims(HOUR)), None, own.clone());
    let answered = gets(&session, answer, at(1)).unwrap();
    let saved = Saved::Yes;
    let expected = Answered::Renewed { own, saved };
    assert_eq!(answered, expected);
    assert_eq!(session.show(at(1)), Show::This(shows(HOUR)));
}

/// A new credential, and with it the word that the paid time of the account ends.
fn ends_soon(claims: CredentialClaims) -> (RefreshAnswerWire, AccountNotice) {
    let notice = AccountNotice::EndsSoon {
        ends_on: own()[0].last_seen,
    };
    let answer = RefreshAnswerWire::granted(credential(claims), Some(notice), own());
    (answer, notice)
}

/// The mail program gets the next credential, and the servers say that the paid time ends. AzDrive is started an hour later
/// and asks nobody, because the credential is good. It says the same. Then somebody has paid, and the line goes away.
#[test]
fn every_program_of_the_device_says_that_the_paid_time_ends() {
    let (mail, shelf) = device();
    assert_eq!(mail.notice(), None);
    let (answer, notice) = ends_soon(claims(HOUR));
    assert_eq!(gets(&mail, answer, at(1)), Ok(is_renewed(Saved::Yes)));
    assert_eq!(mail.notice(), Some(notice));

    let drive = Session::open(laptop(), shelf.clone());
    assert_eq!(drive.show(at(HOUR)), Show::This(shows(HOUR)));
    assert_eq!(drive.notice(), Some(notice));

    let paid = gets(&drive, granted(claims(2 * HOUR)), at(HOUR));
    assert_eq!(paid, Ok(is_renewed(Saved::Yes)));
    assert_eq!(drive.notice(), None);
    assert_eq!(mail.begin().err(), Some(NotNow::Renewed));
    assert_eq!(mail.notice(), None);
    assert_eq!(Session::open(laptop(), shelf).notice(), None);
}

/// A server gives an old credential out once more. The device does not take it, and what stood beside it counts as little.
#[test]
fn an_answer_that_is_not_taken_says_nothing_about_the_account() {
    let (session, _) = device();
    let said = gets(&session, granted(claims(2 * HOUR)), at(1));
    assert_eq!(said, Ok(is_renewed(Saved::Yes)));
    let (old, _) = ends_soon(claims(HOUR));
    assert_eq!(gets(&session, old, at(2)), Err(NotTaken::Older));
    assert_eq!(session.notice(), None);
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
