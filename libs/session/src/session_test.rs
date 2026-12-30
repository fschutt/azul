use azlin_regbase::{verify_key_proof, ProofKeys, RefusalWord, SmallText};

use super::*;
use crate::{
    answer::Ended,
    testkit_test::{
        at, claims, connection, credential, device_key, granted, place, random, with_key,
        with_token, Broken, Shelf, ACCOUNT, CLIENT, DEVICE, HOUR, LIFE, MEMBER,
    },
};

/// A device that has got its first credential, and token number 1.
fn device(me: Me) -> (Session<Shelf>, Shelf) {
    let shelf = Shelf::default();
    let first = Session::first(me, shelf.clone(), granted(claims(0), 1), at(0));
    (first.unwrap().0, shelf)
}

fn ask(turn: Turn<Shelf>, now: LocalTime) -> (RefreshRequest, Sent<Shelf>) {
    let signs = Signs::Key(device_key());
    turn.question(&connection(1), CLIENT, signs, &mut random(), now)
        .unwrap()
}

/// The number of the token in a question.
fn token_in(request: &RefreshRequest) -> u8 {
    match &request.from {
        RefreshFrom::WithoutKey { token, .. } => token.secret().expose()[0],
        RefreshFrom::Device { .. } | RefreshFrom::App { .. } | RefreshFrom::Recovering { .. } => {
            panic!("a question without a token")
        }
    }
}

/// Which token the next question has.
fn next_token(session: &Session<Shelf>, now: LocalTime) -> u8 {
    let (request, sent) = ask(session.begin(now).unwrap(), now);
    drop(sent.nothing_done());
    token_in(&request)
}

fn shows(after: u64) -> Arc<[u8]> {
    credential(claims(after)).into()
}

fn is_renewed(saved: Saved) -> Answered {
    Answered::Renewed {
        notices: Vec::new(),
        saved,
    }
}

// ---- an answer is lost ----

/// The laptop asks, and hears nothing for 30 seconds. The server may still be working on it. A second
/// question at the same time would look like a thief with a copy of the token.
#[test]
fn a_token_does_not_go_out_again_while_a_server_may_still_have_it() {
    let (session, _) = device(with_token());
    let (first, sent) = ask(session.begin(at(100)).unwrap(), at(100));
    assert_eq!(sent.lost(at(130)), AskAgain::At(at(190)));
    for early in [130, 150, 189] {
        let said = session.begin(at(early)).err();
        assert_eq!(said, Some(NotNow::Until(at(190))), "{early}");
    }
    // The same token: the server takes it for the repeat that it is.
    assert_eq!(next_token(&session, at(190)), token_in(&first));
}

/// The lid was closed while the question lay in the system. It goes out an hour later, when the lid is
/// opened, and only then the program notices that nobody answers.
#[test]
fn the_wait_begins_when_the_program_gives_up_and_not_when_it_asked() {
    let (session, _) = device(with_token());
    let (_, sent) = ask(session.begin(at(0)).unwrap(), at(0));
    assert_eq!(sent.lost(at(HOUR)), AskAgain::At(at(HOUR + 60)));
    let said = session.begin(at(HOUR + 1)).err();
    assert_eq!(said, Some(NotNow::Until(at(HOUR + 60))));
}

/// The program is killed with a question on its way, and is started again at once.
#[test]
fn a_program_that_starts_again_waits_for_the_question_of_before() {
    let (session, shelf) = device(with_token());
    let (first, sent) = ask(session.begin(at(100)).unwrap(), at(100));
    // Its end takes the lock away, and nothing else.
    drop(sent);
    drop(session);
    let again = Session::open(with_token(), shelf).unwrap();
    assert_eq!(
        again.begin(at(103)).err(),
        Some(NotNow::Until(at(160))),
        "the record says that a question is on its way"
    );
    assert_eq!(next_token(&again, at(160)), token_in(&first));
}

/// It signs each question for its own connection, so it loses nothing by asking twice.
#[test]
fn a_device_with_a_key_asks_again_at_once() {
    let (session, _) = device(with_key());
    let (_, sent) = ask(session.begin(at(100)).unwrap(), at(100));
    assert_eq!(sent.lost(at(130)), AskAgain::Now);
    assert!(session.begin(at(130)).is_ok());
}

/// Somebody sets the clock back to last year while an answer is lost. Nobody knows then how long ago the
/// question was, and a wait until next year would lock the device out.
#[test]
fn a_clock_that_was_set_back_makes_the_wait_new_and_not_endless() {
    let (session, _) = device(with_token());
    let (_, sent) = ask(session.begin(at(10_000)).unwrap(), at(10_000));
    let _ = sent.lost(at(10_030));
    assert_eq!(session.begin(at(50)).err(), Some(NotNow::Until(at(110))));
    assert!(session.begin(at(110)).is_ok());
}

// ---- one asks, and the others take what it got ----

#[test]
fn two_parts_of_a_program_do_not_ask_at_once() {
    for me in [with_key(), with_token()] {
        let (session, _) = device(me);
        let turn = session.begin(at(1)).unwrap();
        let other = session.clone();
        assert_eq!(other.begin(at(1)).err(), Some(NotNow::OnItsWay));
        drop(turn);
        assert!(other.begin(at(1)).is_ok());
    }
}

/// The window of the drive and its command line are two programs with one record.
#[test]
fn two_programs_of_one_device_share_one_answer() {
    for me in [with_key(), with_token()] {
        let (window, shelf) = device(me);
        let line = Session::open(me, shelf).unwrap();
        let (_, sent) = ask(window.begin(at(1)).unwrap(), at(1));
        assert_eq!(line.begin(at(2)).err(), Some(NotNow::OnItsWay));
        let answered = sent.answered(granted(claims(HOUR), 2), at(3)).unwrap();
        assert_eq!(answered, is_renewed(Saved::Yes));

        assert_eq!(line.show(at(3)), Show::This(shows(0)));
        assert_eq!(line.begin(at(3)).err(), Some(NotNow::Renewed));
        assert_eq!(line.show(at(3)), Show::This(shows(HOUR)));
    }
}

/// After that the second program has the new token too, and never shows the old one.
#[test]
fn the_token_of_the_other_program_is_the_one_that_counts() {
    let (window, shelf) = device(with_token());
    let line = Session::open(with_token(), shelf).unwrap();
    let (_, sent) = ask(window.begin(at(1)).unwrap(), at(1));
    let _ = sent.answered(granted(claims(HOUR), 2), at(3)).unwrap();
    assert_eq!(line.begin(at(4)).err(), Some(NotNow::Renewed));
    assert_eq!(next_token(&line, at(4)), 2);
}

/// Somebody brings back the folder of the program from a backup while it runs. The token in it is spent.
#[test]
fn an_older_record_does_not_take_the_place_of_a_newer_one() {
    let (session, shelf) = device(with_token());
    let of_before = shelf.record().unwrap();
    let (_, sent) = ask(session.begin(at(1)).unwrap(), at(1));
    let _ = sent.answered(granted(claims(HOUR), 2), at(3)).unwrap();
    shelf.has(&of_before);
    assert_eq!(next_token(&session, at(4)), 2);
    assert_eq!(session.show(at(4)), Show::This(shows(HOUR)));
}

// ---- it is written down first ----

/// The new token is only good when the program finds it after the next start. If it cannot be written down,
/// the old one is asked with once more, and the server takes that for a lost answer.
#[test]
fn a_token_that_cannot_be_kept_is_not_used() {
    let (session, shelf) = device(with_token());
    let (_, sent) = ask(session.begin(at(1)).unwrap(), at(1));
    shelf.is_full(true);
    let said = sent.answered(granted(claims(HOUR), 2), at(2));
    assert_eq!(said, Err(NotTaken::NotKept(KeepFault::NotWritten)));
    assert_eq!(session.show(at(2)), Show::This(shows(0)));
    shelf.is_full(false);
    assert_eq!(session.begin(at(2)).err(), Some(NotNow::Until(at(61))));
    assert_eq!(next_token(&session, at(61)), 1);
}

/// A token whose question was not written down could go out twice after a crash.
#[test]
fn a_token_does_not_go_out_before_that_is_written_down() {
    let (session, shelf) = device(with_token());
    shelf.is_full(true);
    let turn = session.begin(at(1)).unwrap();
    let signs = Signs::Nothing;
    let said = turn.question(&connection(1), CLIENT, signs, &mut random(), at(1));
    assert_eq!(said.err(), Some(NoQuestion::Keep(KeepFault::NotWritten)));
    shelf.is_full(false);
    assert_eq!(next_token(&session, at(2)), 1);
}

/// A full disk does not lock anybody with a key out.
#[test]
fn a_full_disk_costs_a_device_with_a_key_one_question_more() {
    let (session, shelf) = device(with_key());
    shelf.is_full(true);
    let (_, sent) = ask(session.begin(at(1)).unwrap(), at(1));
    let answered = sent.answered(granted(claims(HOUR), 2), at(2)).unwrap();
    assert_eq!(answered, is_renewed(Saved::No(KeepFault::NotWritten)));
    assert_eq!(session.show(at(2)), Show::This(shows(HOUR)));
    // The next question does not go back to the older record on the disk.
    assert!(session.begin(at(3)).is_ok());
    assert_eq!(session.show(at(3)), Show::This(shows(HOUR)));
}

#[test]
fn a_locked_keychain_stops_a_token_and_not_a_key() {
    let shelf = Shelf::default();
    shelf.is_locked(true);
    let said = Session::open(with_token(), shelf.clone()).err();
    assert_eq!(said, Some(KeepFault::NotRead));

    let session = Session::open(with_key(), shelf).unwrap();
    assert_eq!(session.show(at(0)), Show::RenewFirst);
    let (_, sent) = ask(session.begin(at(1)).unwrap(), at(1));
    let answered = sent.answered(granted(claims(0), 1), at(2)).unwrap();
    assert_eq!(answered, is_renewed(Saved::No(KeepFault::NotRead)));
    assert_eq!(session.show(at(2)), Show::This(shows(0)));
}

#[test]
fn a_damaged_record_is_said_when_it_had_the_only_token() {
    let shelf = Shelf::default();
    shelf.has(b"half a file");
    let said = Session::open(with_token(), shelf.clone()).err();
    assert_eq!(said, Some(KeepFault::Damaged));
    assert_eq!(shelf.record().unwrap(), b"half a file", "it is not deleted");
    let session = Session::open(with_key(), shelf).unwrap();
    assert!(session.begin(at(1)).is_ok());
}

// ---- the servers ----

/// The first server is behind and says so. The second one gets the same token at once.
#[test]
fn a_server_that_has_done_nothing_costs_no_time() {
    let (session, _) = device(with_token());
    let (first, sent) = ask(session.begin(at(1)).unwrap(), at(1));
    let (second, sent) = ask(sent.nothing_done(), at(2));
    assert_eq!(token_in(&first), token_in(&second));
    let answered = sent.answered(granted(claims(HOUR), 2), at(3)).unwrap();
    assert_eq!(answered, is_renewed(Saved::Yes));
}

/// Each question is signed for the connection to its own server.
#[test]
fn the_question_of_one_connection_is_worth_nothing_on_another() {
    let (session, _) = device(with_key());
    let (request, _sent) = ask(session.begin(at(1)).unwrap(), at(1));
    let RefreshFrom::Device { device, proof } = request.from else {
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
    let way = azlin_regbase::Way::Code;
    let member = MEMBER;
    for who in [
        Who::App { member, key },
        Who::Recovering { member, way, key },
    ] {
        let me = Me {
            account: ACCOUNT,
            who,
        };
        let session = Session::open(me, Shelf::default()).unwrap();
        let (request, _sent) = ask(session.begin(at(1)).unwrap(), at(1));
        let (purpose, signature) = match request.from {
            RefreshFrom::App { proof, .. } => (ProofPurpose::AppRefresh, proof.signature),
            RefreshFrom::Recovering { signatures, .. } => (ProofPurpose::Recovery, signatures),
            RefreshFrom::Device { .. } | RefreshFrom::WithoutKey { .. } => {
                panic!("somebody with a device")
            }
        };
        let keys = ProofKeys {
            public: device_key().public(),
            hardware: None,
        };
        let proof = azlin_regbase::KeyProof {
            signature,
            hardware: None,
        };
        let exporter = connection(1);
        verify_key_proof(
            purpose,
            &ACCOUNT,
            member.as_bytes(),
            &exporter,
            &keys,
            &proof,
        )
        .unwrap();
    }
}

/// The servers may refuse for many reasons, and one of them may lie. The old credential is good until its
/// end, and the token is still there.
#[test]
fn a_refusal_takes_nothing_away() {
    for word in RefusalWord::ALL {
        let (session, shelf) = device(with_token());
        let (_, sent) = ask(session.begin(at(1)).unwrap(), at(1));
        let answer = RefreshAnswerWire::refused(*word, true, None, None);
        let answered = sent.answered(answer, at(2)).unwrap();
        assert!(matches!(answered, Answered::Refused(_)), "{word:?}");
        assert_eq!(session.show(at(2)), Show::This(shows(0)), "{word:?}");
        let again = Session::open(with_token(), shelf).unwrap();
        assert_eq!(next_token(&again, at(2)), 1, "{word:?}");
    }
}

#[test]
fn a_credential_for_somebody_else_changes_nothing() {
    let other = azlin_creds::CredentialClaims {
        device: Some(azlin_regbase::DeviceId::from_bytes([99; 16])),
        ..claims(HOUR)
    };
    let (session, shelf) = device(with_token());
    let written = shelf.written();
    let (_, sent) = ask(session.begin(at(1)).unwrap(), at(1));
    let said = sent.answered(granted(other, 2), at(2));
    assert_eq!(said, Err(NotTaken::ForSomebodyElse));
    assert_eq!(session.show(at(2)), Show::This(shows(0)));
    assert_eq!(
        shelf.written(),
        written + 1,
        "only the mark of the question"
    );
    // The server may have spent the token, so this counts as a lost answer.
    assert_eq!(session.begin(at(2)).err(), Some(NotNow::Until(at(61))));
}

/// Entry 5 is another one now. One of the two histories is false, and the person has to hear that.
#[test]
fn a_credential_from_another_history_is_not_taken() {
    let (session, _) = device(with_key());
    assert_eq!(session.place(), Said::This(place(5)));
    let forged = azlin_creds::CredentialClaims {
        place: Place {
            hash: place(6).hash,
            ..place(5)
        },
        ..claims(HOUR)
    };
    let (_, sent) = ask(session.begin(at(1)).unwrap(), at(1));
    let said = sent.answered(granted(forged, 2), at(2));
    assert_eq!(said, Err(NotTaken::OtherHistory));
    assert_eq!(session.place(), Said::This(place(5)));
}

// ---- when to ask ----

/// The clock of this device is four years behind the one of the servers, and that changes nothing.
#[test]
fn a_credential_is_renewed_at_half_of_its_life() {
    let (session, _) = device(with_key());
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
    let (session, _) = device(with_key());
    let before = LocalTime::from_secs(at(0).as_secs() - 1);
    assert_eq!(session.show(before), Show::ThisAndRenew(shows(0)));
}

#[test]
fn how_old_it_is_outlives_the_program() {
    let (_, shelf) = device(with_key());
    let again = Session::open(with_key(), shelf).unwrap();
    assert_eq!(again.show(at(LIFE / 2)), Show::ThisAndRenew(shows(0)));
}

// ---- the first day ----

#[test]
fn the_first_answer_brings_what_the_server_wants_to_say() {
    let mut answer = granted(claims(0), 1);
    answer.notices = vec![SmallText::new("period_ends_soon").unwrap()];
    let notices = answer.notices.clone();
    let (session, answered) =
        Session::first(with_token(), Shelf::default(), answer, at(0)).unwrap();
    let saved = Saved::Yes;
    assert_eq!(answered, Answered::Renewed { notices, saved });
    assert_eq!(session.show(at(0)), Show::This(shows(0)));
}

#[test]
fn a_device_that_was_not_let_in_has_nothing_to_ask_with() {
    let answer = RefreshAnswerWire::refused(RefusalWord::Unauthorized, true, None, None);
    let shelf = Shelf::default();
    let (session, answered) = Session::first(with_token(), shelf.clone(), answer, at(0)).unwrap();
    let ended = Refused::SignInAgain(Ended::NotKnown);
    assert_eq!(answered, Answered::Refused(ended));
    assert_eq!(session.show(at(0)), Show::RenewFirst);
    assert_eq!(session.begin(at(0)).err(), Some(NotNow::SignInFirst));
    assert_eq!(shelf.record(), None);
}

#[test]
fn a_first_token_that_cannot_be_kept_is_said() {
    let shelf = Shelf::default();
    shelf.is_full(true);
    let said = Session::first(with_token(), shelf, granted(claims(0), 1), at(0)).err();
    assert_eq!(said, Some(NotTaken::NotKept(KeepFault::NotWritten)));
}

/// Without a signature there is no question, and nobody has to wait for one that was never sent.
#[test]
fn a_question_that_was_not_made_costs_nothing() {
    let (session, _) = device(with_key());
    let turn = session.begin(at(1)).unwrap();
    let signs = Signs::Key(device_key());
    let said = turn.question(&connection(1), CLIENT, signs, &mut Broken, at(1));
    assert!(matches!(said.err(), Some(NoQuestion::NotSigned(_))));
    assert!(session.begin(at(1)).is_ok());
}

/// A client asks on other threads than the one of the window.
#[test]
fn a_question_can_go_to_another_thread() {
    fn goes<T: Send + 'static>() {}
    goes::<Session<Shelf>>();
    goes::<Turn<Shelf>>();
    goes::<Sent<Shelf>>();
}
