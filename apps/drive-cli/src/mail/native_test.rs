use std::time::Duration;

use azlin_client::{Claimed, ClientVersion, Lost};
use azlin_regbase::LeaderTime;
use azlin_session::Ended;
use azlin_wire::{
    refuse::{ClientTooOld, HowEnded, ProofSent, QuotaExceeded, QuotaLine, RetryAfter, Revoked, WhatRevoked, WhyWait},
    values::{Amount, Wait},
};

use azlin_session::NotGivenOut;

use super::*;
use crate::mail::test_storage::Server;

fn refused(why: impl Into<Refusal>) -> Failure {
    not_done(&NotDone::Refused(Claimed::of(why.into())))
}

fn is(failure: Failure) -> (Reach, &'static str) {
    (failure.reach, failure.code)
}

/// The key is missing: nobody is asked, and the code says what to do.
#[test]
fn without_a_key_nobody_is_asked() {
    let server = Server::new("mail-native");
    let link = crate::mail::up::read_link(&server.paths.link).unwrap();
    let why = Native.open(&link, &server.paths.state).err().unwrap();
    assert_eq!(is(why), (Reach::Refused, "key-missing"));
    std::fs::write(&link.key, r#"{"version":1,"access_key_id":"AK","secret_access_key":"SK"}"#).unwrap();
    let why = Native.open(&link, &server.paths.state).err().unwrap();
    assert_eq!(is(why), (Reach::Refused, "key-bad"));
    assert!(!server.paths.state.join(CLIENT_FOLDER).exists());
}

#[test]
fn what_a_storage_refuses_has_a_code_by_what_helps() {
    let used = QuotaExceeded {
        line: QuotaLine::Storage,
        used: Amount::new(10).unwrap(),
        limit: Amount::new(10).unwrap(),
    };
    assert_eq!(is(refused(used)), (Reach::Full, "storage-full"));
    let smallest = ClientVersion::new(9, 0, 0);
    assert_eq!(is(refused(ClientTooOld { smallest })), (Reach::Refused, "program-too-old"));
    let forbidden = |why| refused(Forbidden { why });
    assert_eq!(is(forbidden(WhyForbidden::Unpaid)), (Reach::Refused, "storage-readonly"));
    assert_eq!(is(forbidden(WhyForbidden::ReadOnly)), (Reach::Refused, "storage-readonly"));
    let over = HowEnded::OnDay {
        time: LeaderTime::from_secs(1),
    };
    for why in [WhyForbidden::NotProven, WhyForbidden::Expired, WhyForbidden::Role, WhyForbidden::Ended { how: over }] {
        assert_eq!(is(forbidden(why)), (Reach::Refused, "storage-denied"), "{why:?}");
    }
    assert_eq!(is(refused(Revoked { what: WhatRevoked::Member, proof: ProofSent::NotHere })), (Reach::Refused, "storage-denied"));
    assert_eq!(is(refused(NotFound { what: Missing::Request })), (Reach::Refused, "request-missing"));
    assert_eq!(is(not_done(&NotDone::NoRightAnyMore)), (Reach::Refused, "storage-denied"));
    // the same words when the server closes the connection with them
    let closed = |status| is(not_done(&NotDone::NoNode(NoLink::TurnedAway(status))));
    assert_eq!(closed(Status::Revoked), (Reach::Refused, "storage-denied"));
    assert_eq!(closed(Status::ClientTooOld), (Reach::Refused, "program-too-old"));
    assert_eq!(closed(Status::Overloaded), (Reach::Down, "storage-down"));
}

/// No answer is no refusal: the same file goes again at the next pass, and nobody is told to change anything.
#[test]
fn a_storage_that_is_away_or_busy_is_down() {
    let wait = RetryAfter {
        wait: Wait::new(5).unwrap(),
        why: WhyWait::TooFew,
    };
    let later = NotDone::Later {
        why: Claimed::of(wait.into()),
        after: Duration::from_secs(5),
    };
    for why in [
        later,
        NotDone::NoNode(NoLink::Silent),
        NotDone::NoNode(NoLink::OtherNode),
        NotDone::NoAnswer(Lost::Late),
        NotDone::Unknown(Lost::Ended),
        NotDone::NoMapYet,
        NotDone::Map(NoMap::Older { seen: 4, offered: 3 }),
    ] {
        assert_eq!(not_done(&why), DOWN, "{why:?}");
    }
}

/// Somebody else answers at the address of the storage. No mail goes there, and the admin hears it.
#[test]
fn the_storage_of_somebody_else_is_not_taken_for_ours() {
    for why in [
        NoMap::NotSigned,
        NoMap::OtherCluster {
            named: "eu2".to_string(),
        },
        NoMap::Fork { epoch: 7 },
    ] {
        assert_eq!(is(not_done(&NotDone::Map(why))), (Reach::Refused, "storage-other"));
    }
    assert_eq!(is(not_taken(NotTaken::OtherHistory)), (Reach::Refused, "storage-other"));
    assert_eq!(not_taken(NotTaken::ForSomebodyElse), DOWN, "the next server is asked");
    assert_eq!(not_taken(NotTaken::NotGivenOut(NotGivenOut)), DOWN, "one server made it up, or it knows an older list");
}

#[test]
fn a_server_that_was_taken_out_is_told_so() {
    for why in [Refused::AppEnded, Refused::SignInAgain(Ended::TakenOut), Refused::SignInAgain(Ended::NotKnown)] {
        assert_eq!(is(no_credential(&why)), (Reach::Refused, "storage-denied"), "{why:?}");
    }
    assert_eq!(is(no_credential(&Refused::Closed(Closed::Locked))), (Reach::Refused, "storage-readonly"));
    let update = Refused::Update {
        at_least: azlin_session::Said::Nothing,
    };
    assert_eq!(is(no_credential(&update)), (Reach::Refused, "program-too-old"));
}
