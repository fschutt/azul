//! RF2 (ARCH27, classes K5 and K6): the outcome types keep "failed" apart from "absent" and
//! "refused" apart from "may have applied".

use crate::hrana::HranaError;
use crate::outcome::{
    Classified, Evidence, Failure, Judged, MayHaveApplied, Outcome, Read, ReadFailed, Undoable,
};

#[test]
fn k5_a_failed_lookup_is_failed_never_absent() {
    let failed: Read<u64> = Read::lookup(Err::<Option<u64>, _>("disk I/O error"));
    assert_eq!(failed, Read::Failed("disk I/O error".into()));
    assert!(failed.is_failed());
    assert_eq!(failed.failure(), Some("disk I/O error"));
    let absent: Read<u64> = Read::lookup(Ok::<_, String>(None));
    assert_eq!(absent, Read::Absent);
    assert!(!absent.is_failed());
    assert_eq!(Read::lookup(Ok::<_, String>(Some(7u64))), Read::Found(7));
}

#[test]
fn k5_a_total_is_found_or_failed() {
    assert_eq!(Read::total(Ok::<_, String>(0u64)), Read::Found(0));
    assert_eq!(
        Read::total(Err::<u64, _>("no such table: objects")),
        Read::Failed("no such table: objects".into())
    );
}

#[test]
fn k5_absent_is_keeps_a_failure_an_error() {
    // the K5-1 shape: "no rows" may read as 0, a failed read may not
    assert_eq!(Read::<u64>::Absent.absent_is(0), Ok(0));
    assert_eq!(Read::Found(5u64).absent_is(0), Ok(5));
    assert_eq!(
        Read::<u64>::Failed("database is locked".into()).absent_is(0),
        Err(ReadFailed("database is locked".into()))
    );
}

#[test]
fn k5_required_refuses_absent_and_failed() {
    assert_eq!(Read::Found(3u8).required("x"), Ok(3));
    let absent = Read::<u8>::Absent.required("chunk 00");
    assert_eq!(absent, Err(ReadFailed("chunk 00: absent".into())));
    let failed = Read::<u8>::Failed("EIO".into()).required("chunk 00");
    assert_eq!(failed, Err(ReadFailed("chunk 00: EIO".into())));
}

#[test]
fn k5_failed_is_names_the_failure_value_and_keeps_absent_apart() {
    assert_eq!(
        Read::<u64>::Failed("x".into()).failed_is(u64::MAX),
        Some(u64::MAX)
    );
    assert_eq!(Read::<u64>::Absent.failed_is(u64::MAX), None);
    assert_eq!(Read::Found(1u64).failed_is(u64::MAX), Some(1));
}

#[test]
fn k5_map_and_and_then_carry_absent_and_failed_through() {
    let f: Read<u64> = Read::Failed("bad".into());
    assert_eq!(f.clone().map(|v| v + 1), Read::Failed("bad".into()));
    assert_eq!(Read::<u64>::Absent.map(|v| v + 1), Read::Absent);
    assert_eq!(Read::Found(1u64).map(|v| v + 1), Read::Found(2));
    // a value that does not decode is a failure, not an absence
    let decoded = Read::Found(vec![0xffu8]).and_then(|b| match String::from_utf8(b) {
        Ok(s) => Read::Found(s),
        Err(e) => Read::Failed(e.to_string()),
    });
    assert!(decoded.is_failed());
    assert_eq!(f.as_ref().failure(), Some("bad"));
}

#[test]
fn k6_a_hrana_statement_failure_is_refused_a_transport_error_unknown() {
    let refused: Outcome<(), HranaError> = Outcome::of(Err(HranaError::Stmt(
        "UNIQUE constraint failed".into(),
        "insert".into(),
    )));
    assert!(matches!(refused, Outcome::Refused(_)));
    assert!(refused.may_compensate());
    let lost: Outcome<(), HranaError> =
        Outcome::of(Err(HranaError::Transport("operation timed out".into())));
    assert!(matches!(lost, Outcome::Unknown(_)));
    assert!(
        !lost.may_compensate(),
        "a write that may have committed is never undone"
    );
    let undecodable: Outcome<(), HranaError> =
        Outcome::of(Err(HranaError::Protocol("expected value".into())));
    assert!(!undecodable.may_compensate());
    assert!(!Outcome::<(), HranaError>::of(Ok(())).may_compensate());
    assert!(Outcome::<(), HranaError>::of(Ok(())).is_done());
}

#[test]
fn k6_hrana_http_5xx_may_have_applied_4xx_did_not() {
    for s in [500u16, 502, 503, 504] {
        assert!(HranaError::Http(s, String::new()).may_have_applied(), "{s}");
    }
    for s in [400u16, 401, 403, 404, 408, 429] {
        assert!(
            !HranaError::Http(s, String::new()).may_have_applied(),
            "{s}"
        );
    }
}

/// RF2 + RF5: a transaction's failure is sorted by the one trait too: a check that did not hold
/// wrote nothing, a request whose answer was lost may have.
#[test]
fn k6_a_transaction_is_sorted_by_the_one_outcome_type() {
    use crate::hrana::TxError;
    let refused: Outcome<(), TxError> = Outcome::of(Err(TxError::Refused("changed".into())));
    assert!(refused.may_compensate());
    let lost: Outcome<(), TxError> =
        Outcome::of(Err(TxError::Failed(HranaError::Transport("reset".into()))));
    assert!(matches!(lost, Outcome::Unknown(_)));
    let rolled_back: Outcome<(), TxError> = Outcome::of(Err(TxError::Failed(HranaError::Stmt(
        "UNIQUE".into(),
        "insert".into(),
    ))));
    assert!(rolled_back.may_compensate());
}

#[test]
fn k6_into_result_keeps_the_error_of_either_kind() {
    let u: Outcome<u8, HranaError> = Outcome::of(Err(HranaError::Transport("t".into())));
    assert!(u.into_result().is_err());
    let d: Outcome<u8, HranaError> = Outcome::of(Ok(4));
    assert_eq!(d.into_result().ok(), Some(4));
}

// ---- RF13 (ARCH28, class K18): one failure vocabulary --------------------------------------------

/// The five failures and what each says: only "no answer" may have applied, only "rejected" may
/// drop a payload, only "denied" needs a person. `ALL` lists each once, in this order.
#[test]
fn rf13_the_failure_table() {
    // (failure, may_have_applied, drops_payload, needs_operator, name)
    let table = [
        (Failure::Rejected, false, true, false, "rejected"),
        (Failure::Denied, false, false, true, "denied"),
        (Failure::Busy, false, false, false, "busy"),
        (Failure::NotSent, false, false, false, "not_sent"),
        (Failure::NoAnswer, true, false, false, "no_answer"),
    ];
    assert_eq!(Failure::ALL.len(), table.len());
    for (i, (f, applied, drops, operator, name)) in table.into_iter().enumerate() {
        assert_eq!(Failure::ALL[i], f, "ALL lists them in the table's order");
        assert_eq!(f.may_have_applied(), applied, "{f:?}");
        assert_eq!(f.drops_payload(), drops, "{f:?}");
        assert_eq!(f.needs_operator(), operator, "{f:?}");
        assert_eq!(f.name(), name);
    }
    // an exhaustive match: a sixth failure does not compile until this table has its row
    for f in Failure::ALL {
        let row = match f {
            Failure::Rejected | Failure::Denied | Failure::Busy | Failure::NotSent => 0,
            Failure::NoAnswer => 1,
        };
        assert_eq!(row == 1, f.may_have_applied());
    }
}

/// A made-up error type that classifies itself by one exhaustive `match`, as the real ones will.
#[derive(Debug)]
enum Probe {
    Bad,
    Locked,
    Unauthorised,
    Unreachable,
    Lost,
}

impl Classified for Probe {
    fn failure(&self) -> Failure {
        match self {
            Probe::Bad => Failure::Rejected,
            Probe::Locked => Failure::Busy,
            Probe::Unauthorised => Failure::Denied,
            Probe::Unreachable => Failure::NotSent,
            Probe::Lost => Failure::NoAnswer,
        }
    }
}

/// The witnesses: a compensation's licence exists for every failure that surely had no effect and
/// for no other; the licence to drop a payload for the rejected one alone.
#[test]
fn rf13_witnesses_are_minted_by_the_classification_alone() {
    for (e, undo, judged) in [
        (Probe::Bad, true, true),
        (Probe::Locked, true, false),
        (Probe::Unauthorised, true, false),
        (Probe::Unreachable, true, false),
        (Probe::Lost, false, false),
    ] {
        assert_eq!(Undoable::of(&e).is_some(), undo, "{e:?}");
        assert_eq!(Judged::of(&e).is_some(), judged, "{e:?}");
    }
}

/// `Outcome::classified` sorts a result as `Outcome::of` does for a `MayHaveApplied` type: done,
/// surely refused (a compensation may run) or unknown (it may not); and a refused call gives the
/// licence, an unknown one does not.
#[test]
fn rf13_a_classified_result_is_sorted_and_only_a_refused_call_licenses_a_compensation() {
    let done: Outcome<u8, Probe> = Outcome::classified(Ok(4));
    assert!(done.is_done() && done.undoable().is_none());
    for e in [
        Probe::Bad,
        Probe::Locked,
        Probe::Unauthorised,
        Probe::Unreachable,
    ] {
        let r: Outcome<u8, Probe> = Outcome::classified(Err(e));
        assert!(matches!(r, Outcome::Refused(_)), "{r:?}");
        assert!(r.may_compensate() && r.undoable().is_some());
    }
    let lost: Outcome<u8, Probe> = Outcome::classified(Err(Probe::Lost));
    assert!(matches!(lost, Outcome::Unknown(_)));
    assert!(!lost.may_compensate() && lost.undoable().is_none());
}

/// RF13 step 2: `HranaError` and `TxError` are `Classified` (hrana.rs) and the bool they answered
/// before (`MayHaveApplied`) is that classification: for every variant and every status code the
/// failure's own answer and `MayHaveApplied` agree, so the move changed no behaviour. (The table
/// that stood here as `planned` is the trait impl now; hrana.rs's own test pins the failure of each
/// variant, this one walks every status code.)
#[test]
fn rf13_hrana_answers_what_its_classification_says_for_every_status() {
    use crate::hrana::{HranaError, TxError};
    let mut errors = vec![
        HranaError::Transport("reset".into()),
        HranaError::Protocol("expected value".into()),
        HranaError::Stmt("UNIQUE constraint failed".into(), "insert".into()),
        HranaError::Stmt("database is locked".into(), "insert".into()),
        HranaError::Partial {
            at: 1,
            of: 3,
            cause: Box::new(HranaError::Stmt(
                "UNIQUE constraint failed".into(),
                "insert".into(),
            )),
        },
    ];
    errors.extend((100u16..600).map(|s| HranaError::Http(s, String::new())));
    for e in &errors {
        assert_eq!(
            e.failure().may_have_applied(),
            e.may_have_applied(),
            "{e:?}: the classification disagrees with MayHaveApplied"
        );
        // the statuses a front answers with when it did not run the statement are never "maybe"
        if let HranaError::Http(s, _) = e {
            assert_eq!(e.may_have_applied(), *s >= 500, "{e:?}");
        }
    }
    // the transaction adds one more case: a check that did not hold wrote nothing and was judged
    let refused = TxError::Refused("changed".into());
    assert!(!refused.may_have_applied());
    assert_eq!(refused.failure(), Failure::Rejected);
    // the classes each occur in the table: none is dead, but NotSent, which comes with PostError
    for f in Failure::ALL {
        assert!(
            errors.iter().any(|e| e.failure() == f) || f == Failure::NotSent,
            "{f:?} is never produced by hrana's errors (NotSent comes with PostError)"
        );
    }
}

// ---- RF15 (ARCH28, class K30): a pass needs an observation -----------------------------------------

/// A check that looked at nothing has no evidence: `looked(0, ..)` is the refusal "nothing
/// observed", worded with what it should have looked at.
#[test]
fn rf15_a_check_that_looked_at_nothing_has_no_evidence() {
    assert_eq!(
        Evidence::looked(0, "disks", "all healthy"),
        Err("nothing observed: no disks".to_string())
    );
    let e = Evidence::looked(12, "disks", "all healthy").unwrap();
    assert_eq!((e.seen(), e.of(), e.detail()), (12, "disks", "all healthy"));
    assert!(!e.is_vacuous());
    assert_eq!(e.to_string(), "all healthy (12 disks looked at)");
}

/// The one exit that observes nothing is named, and says why in the summary's line.
#[test]
fn rf15_a_vacuous_pass_is_named_and_counted_apart() {
    let v = Evidence::vacuous("no load is needed to see the refusal");
    assert!(v.is_vacuous());
    assert_eq!(v.seen(), 0);
    assert_eq!(
        v.to_string(),
        "vacuous: no load is needed to see the refusal"
    );
    assert_ne!(v, Evidence::looked(1, "x", "y").unwrap());
}
