use azlin_proto::contract4::native::Status;
use azlin_seams::RestoreEpoch;

use super::*;
use crate::s3d::store::StoreError;

fn status(refused: Refused) -> Status {
    match refused.told() {
        Told::Refusal(refusal, _) => refusal.status(),
        Told::Nothing => panic!("nobody hears it"),
    }
}

/// A read that fails is "ask again", whatever failed. RED when one of these becomes `not_found`: a device
/// takes that for "somebody deleted it" and deletes its own copy.
#[test]
fn a_read_that_fails_is_not_not_found() {
    for error in [
        NodeError::Unavailable("no leader".to_string()),
        NodeError::MaybeApplied("no answer".to_string()),
        NodeError::Integrity,
        NodeError::Store(StoreError::NoDisk),
        NodeError::Internal("database disk image is malformed".to_string()),
        NodeError::PieceMissing,
        NodeError::PieceCorrupt,
        NodeError::TooLarge,
        NodeError::Body(String::new()),
        NodeError::BodyTimeout,
        NodeError::BodyTooSlow,
        NodeError::QuotaExceeded,
    ] {
        let refused = Refused::by_store(&error, "reading an object");
        assert_eq!(status(refused), Status::RetryAfter, "{error}");
    }
}

/// Every refusal can be written: no field is outside of its limits, and a body is there only where the
/// protocol has one.
#[test]
fn every_refusal_can_be_written() {
    let version = ObjectVersion::new(7).unwrap();
    let all = [
        (Refused::Stranger, Status::Forbidden),
        (Refused::NotProven, Status::Forbidden),
        (Refused::Expired, Status::Forbidden),
        (Refused::OutOfScope, Status::Forbidden),
        (Refused::Ended, Status::Forbidden),
        (
            Refused::Behind {
                leader: Leader::Electing,
            },
            Status::Lagging,
        ),
        (Refused::Unpaid, Status::Forbidden),
        (Refused::ReadOnly, Status::Forbidden),
        (Refused::SecondCaller, Status::BadRequest),
        (Refused::Shut, Status::Revoked),
        (Refused::Missing(Missing::Object), Status::NotFound),
        (Refused::NotReadable, Status::RetryAfter),
        (Refused::NotNow, Status::RetryAfter),
        (Refused::TooFew, Status::RetryAfter),
        (Refused::TooFast { seconds: 0 }, Status::RetryAfter),
        (Refused::TooFast { seconds: 3 }, Status::RetryAfter),
        (Refused::TooFast { seconds: u64::MAX }, Status::RetryAfter),
        (Refused::TooManyUploads, Status::RetryAfter),
        (Refused::Busy, Status::Overloaded),
        (
            Refused::OldMap {
                newest: MapEpoch::FIRST,
            },
            Status::MapStale,
        ),
        (Refused::NoMap, Status::NotReady),
        (Refused::NotSealed(WhyNot::NotRandom), Status::NotSealed),
        (Refused::Bad(Bad::Body), Status::BadRequest),
        (Refused::OtherHash, Status::BadRequest),
        (
            Refused::OtherHead {
                now: HeadNow::Never {
                    restores: RestoreEpoch::ZERO,
                },
                value: Bytes::new(),
            },
            Status::Conflict,
        ),
        (Refused::OtherVersion { now: version }, Status::Conflict),
        (Refused::NothingToReplace, Status::Conflict),
        (
            Refused::Full {
                used: u64::MAX,
                limit: 0,
            },
            Status::QuotaExceeded,
        ),
        (Refused::NotBuilt, Status::UnsupportedVerb),
        (
            Refused::TooOld {
                smallest: ClientVersion::new(1, 2, 3),
            },
            Status::ClientTooOld,
        ),
    ];
    for (refused, wanted) in all {
        let shown = format!("{refused:?}");
        let Told::Refusal(refusal, body) = refused.told() else {
            panic!("{shown}: nobody hears it");
        };
        assert_eq!(refusal.status(), wanted, "{shown}");
        assert!(refusal.body().fits(body.len() as u64).is_ok(), "{shown}");
        let header = refusal.encode().unwrap();
        assert_eq!(Refusal::decode(wanted, &header), Ok(refusal), "{shown}");
    }
    assert_eq!(Refused::Left.told(), Told::Nothing);
}

/// How long a client waits is what the node asks for, within the limits of the protocol.
#[test]
fn the_wait_is_the_one_that_was_asked_for() {
    let wait = |seconds| match (Refused::TooFast { seconds }).told() {
        Told::Refusal(Refusal::RetryAfter(header), _) => header.wait.get(),
        other => panic!("{other:?}"),
    };
    assert_eq!(wait(3), 3_000);
    assert_eq!(wait(0), Wait::LEAST);
    assert_eq!(wait(u64::MAX), Wait::MOST);
}

/// Two different answers: "nothing was done, too few are there" and "it may have been done". RED when they are one
/// word again: a client then tells its user of a read that "whether it was done is not known".
#[test]
fn too_few_servers_and_a_lost_answer_are_two_answers() {
    let why = |refused: Refused| match refused.told() {
        Told::Refusal(Refusal::RetryAfter(told), _) => told.why,
        other => panic!("{other:?}"),
    };
    let few = NodeError::Unavailable("3 of 6 shards readable".to_string());
    let lost = NodeError::MaybeApplied("no answer".to_string());
    let few = Refused::by_store(&few, "reading a head");
    let lost = Refused::by_store(&lost, "committing an object");
    assert_eq!(why(few.clone()), WhyWait::TooFew);
    assert_eq!(why(lost.clone()), WhyWait::Node);
    // behind a step that may have counted, nobody may promise that nothing was done
    assert_eq!(why(few.after_a_step()), WhyWait::Node);
    assert_eq!(why(lost.after_a_step()), WhyWait::Node);
    assert_eq!(Refused::NotReadable.after_a_step(), Refused::NotReadable);
}
