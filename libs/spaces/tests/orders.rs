//! The orders of a manager about the space itself (planning/architecture.md section 5.12 "Requests" and section
//! 5.13): file requests, the ends of logs, and the tables that travel beside a new key.

mod common;

use std::num::NonZeroU32;

use azlin_policy::RequestPolicy;
use azlin_regbase::{LogName, RecordNumber, RecordPlace, SealPublic};
use azlin_seams::{AccountKind, AccountRole, MemberKind, Span, Stamp};
use azlin_spaces::{
    check_tables, Actor, FileRequest, Grantee, HistoryMode, LogEndRow, RekeyReason, RequestRow,
    RequestWrapNeed, SpaceDelta, SpaceKind, SpaceOp, SpaceOpName, SpaceRefusal, SpaceRole,
    TableName, UpTo,
};
use azul_crypto::registry::SUITE_STRONG_1024;
use common::*;

fn created() -> World {
    World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full)
}

/// The file request `n`: 100 files, 1 GiB, and an end or none.
fn inbox(n: u8, expires: Option<Stamp>) -> FileRequest {
    let key = SealPublic::new(SUITE_STRONG_1024, vec![5; 1_665]);
    FileRequest {
        request: request(n),
        key: key.expect("the length of the suite"),
        writer: None,
        expires,
        most_files: FileRequest::START_FILES,
        most_bytes: FileRequest::START_SIZE,
    }
}

/// The member `n` of the account of the space.
fn actor(n: u8) -> Actor {
    Actor {
        account: account(1),
        member: member(n),
    }
}

fn sets(request: FileRequest) -> SpaceOp {
    SpaceOp::RequestSet(request)
}

fn ends(n: u8) -> SpaceOp {
    SpaceOp::RequestEnd {
        request: request(n),
    }
}

fn files(n: u32) -> NonZeroU32 {
    NonZeroU32::new(n).expect("not 0")
}

const WEEK: u64 = 7 * 86_400;

#[test]
fn the_policy_bounds_a_file_request() {
    let mut w = created();
    let bounded = RequestPolicy {
        allowed: true,
        max_expiry: Some(Span::days(7)),
        max_files: 100,
        max_bytes: FileRequest::START_SIZE,
    };
    w.account.policy.request_policy = bounded.clone();
    let now = w.now().as_secs();
    let until = |time: u64| Some(at(time));
    let good = inbox(1, until(now + WEEK));
    let too_much = [
        inbox(1, None),
        inbox(1, until(now + WEEK + 1)),
        FileRequest {
            most_files: files(101),
            ..good.clone()
        },
        FileRequest {
            most_bytes: bytes(FileRequest::START_SIZE.get() + 1),
            ..good.clone()
        },
    ];
    for request in &too_much {
        let refused = w.refused_by(1, sets(request.clone()));
        assert_eq!(refused, SpaceRefusal::RequestOverThePolicy, "{request:?}");
    }
    let effects = w.do_by(1, sets(good.clone()));
    let row = RequestRow {
        request: good.clone(),
        made_at: at(now),
        by: actor(1),
        set_at: at(now),
        ended_at: None,
    };
    assert_eq!(effects.rows[1..], [SpaceDelta::Request(row)]);

    // The seven days begin when the request is made, and not anew with each change of it.
    w.clock += 3 * 86_400;
    let longer = inbox(1, until(now + WEEK + 1));
    let refused = w.refused_by(1, sets(longer.clone()));
    assert_eq!(refused, SpaceRefusal::RequestOverThePolicy);
    w.do_by(1, sets(inbox(1, until(now + WEEK - 1))));
    w.do_by(1, sets(good.clone()));

    // The account allows none any more. A request that is there is ended all the same.
    w.account.policy.request_policy = RequestPolicy {
        allowed: false,
        ..bounded
    };
    let refused = w.refused_by(1, sets(good));
    assert_eq!(refused, SpaceRefusal::RequestOverThePolicy);
    w.do_by(1, ends(1));

    w.account.policy.request_policy = RequestPolicy::unbounded();
    w.do_by(1, sets(inbox(2, None)));
}

#[test]
fn an_ended_request_stays_ended() {
    let mut w = created();
    assert_eq!(w.refused_by(1, ends(1)), SpaceRefusal::NoSuchRequest);
    w.do_by(1, sets(inbox(1, None)));
    let stamp = w.now();
    let effects = w.do_by(1, ends(1));
    let row = w.state.request(&request(1)).expect("the row stays").clone();
    assert_eq!(row.ended_at, Some(stamp));
    assert_eq!(effects.rows[1..], [SpaceDelta::Request(row)]);
    // Files that were sealed to it can still be on their way, so its id is never used for another one.
    for order in [ends(1), sets(inbox(1, None))] {
        assert_eq!(w.refused_by(1, order), SpaceRefusal::RequestHasEnded);
    }
    w.do_by(1, sets(inbox(2, None)));
    assert_eq!(w.state.requests().count(), 2);
}

#[test]
fn an_open_request_keeps_its_key() {
    let mut w = created();
    let made = w.now();
    w.do_by(1, sets(inbox(1, None)));
    let key = SealPublic::new(SUITE_STRONG_1024, vec![6; 1_665]);
    let another = FileRequest {
        key: key.expect("the length of the suite"),
        ..inbox(1, None)
    };
    let refused = w.refused_by(1, sets(another));
    assert_eq!(refused, SpaceRefusal::AnotherRequestKey);
    let more = FileRequest {
        most_files: files(500),
        ..inbox(1, None)
    };
    w.do_by(1, sets(more.clone()));
    let row = w.state.request(&request(1)).expect("it is open");
    assert_eq!((&row.request, row.made_at), (&more, made));
}

/// Anna (1) makes a request, and Bob (5) changes it later. From then on he stands behind it.
#[test]
fn a_request_names_whoever_set_it_last() {
    let mut w = created();
    w.do_by(1, grant_op(m(5), SpaceRole::Manager));
    let made = w.now();
    w.do_by(1, sets(inbox(1, None)));
    let row = |w: &World| w.state.request(&request(1)).expect("the row stays").clone();
    let first = row(&w);
    assert_eq!((first.by, first.set_at), (actor(1), made));
    w.clock += 500;
    let later = w.now();
    // The same request once more is a change too: somebody says yes to it again.
    w.do_by(5, sets(inbox(1, None)));
    let second = row(&w);
    assert_eq!(second.request, first.request);
    assert_eq!(
        (second.made_at, second.by, second.set_at),
        (made, actor(5), later)
    );
    // Whoever ends it does not stand behind it.
    w.clock += 500;
    w.do_by(1, ends(1));
    let ended = row(&w);
    assert_eq!((ended.by, ended.set_at), (actor(5), later));
}

fn log(n: u8) -> LogName {
    LogName::from_bytes([n; 16])
}

fn record(n: u64, fill: u8) -> RecordPlace {
    RecordPlace {
        number: RecordNumber::new(n).expect("not 0"),
        running: hash_of_fill(fill),
    }
}

fn adds_an_end(key: u32, name: LogName, end: RecordPlace) -> SpaceOp {
    SpaceOp::LogEndAdd {
        epoch: epoch(key),
        log: name,
        end,
    }
}

#[test]
fn only_a_manager_gives_these_orders() {
    let mut w = created();
    w.account
        .add_person(20, AccountRole::Member, MemberKind::App);
    w.do_by(1, grant_op(m(5), SpaceRole::Editor));
    w.do_by(1, grant_op(m(20), SpaceRole::Manager));
    w.do_by(1, sets(inbox(1, None)));
    w.do_by(1, rekey_op(2, 2));
    for (order, op) in [
        (sets(inbox(2, None)), SpaceOpName::RequestSet),
        (ends(1), SpaceOpName::RequestEnd),
        (adds_an_end(2, log(1), record(1, 1)), SpaceOpName::LogEndAdd),
    ] {
        // An editor, and an administrator of the account who has no role in the space.
        for n in [5, 2] {
            let refused = w.refused_by(n, order.clone());
            assert_eq!(refused, SpaceRefusal::NotAManager { op });
        }
        let refused = w.refused_by(20, order.clone());
        assert_eq!(refused, SpaceRefusal::AppMayOnlyRekey { op });
        assert!(w.admit_by(1, order).is_ok(), "{op}");
    }
}

/// Whoever may send files needs the address of the request, and he gets it once.
#[test]
fn an_uploader_gets_the_address_of_his_request() {
    let mut w = created();
    w.do_by(1, sets(inbox(1, None)));
    let effects = w.do_by(1, grant_op(m(8), SpaceRole::Uploader));
    let need = RequestWrapNeed {
        to: m(8),
        request: request(1),
    };
    assert_eq!(effects.request_wraps, [need]);
    assert_eq!(effects.wraps, [], "he reads nothing");
    let effects = w.do_by(
        1,
        grant_full(
            m(8),
            SpaceRole::Uploader,
            Some(10),
            azlin_spaces::Payer::Owner,
        ),
    );
    assert_eq!(effects.request_wraps, []);
}

/// Bob (8) sends files, and leaves the team with entry 61 of its log. A phone that was off since entry 60 makes
/// his file request longer.
#[test]
fn a_request_that_takes_more_is_no_gift_to_somebody_who_left() {
    let mut w = created();
    w.do_by(1, sets(inbox(1, Some(at(90_000)))));
    w.do_by(1, grant_op(m(8), SpaceRole::Uploader));
    w.account.leaves(8, 61);
    w.names(60);
    for more in [
        inbox(1, Some(at(90_001))),
        inbox(1, None),
        FileRequest {
            most_files: files(101),
            ..inbox(1, Some(at(90_000)))
        },
    ] {
        let refused = w.refused_by(1, sets(more));
        assert!(matches!(
            refused,
            SpaceRefusal::TakenOutAfterThePlace { taken_out, .. } if taken_out == seq(61)
        ));
    }
    // Less, a request without him, and the end of his are taken from an old place.
    w.do_by(1, sets(inbox(1, Some(at(80_000)))));
    w.do_by(1, sets(inbox(2, None)));
    w.do_by(1, ends(1));
}

#[test]
fn the_end_of_a_log_is_named_once() {
    let mut w = created();
    let no_key = |key| SpaceRefusal::KeyHasNotEnded { epoch: epoch(key) };
    // The first key of a space ends no log.
    for key in [1, 2] {
        let order = adds_an_end(key, log(1), record(7, 1));
        assert_eq!(w.refused_by(1, order), no_key(key));
    }
    w.do_by(1, rekey_op(2, 2));
    let effects = w.do_by(1, adds_an_end(2, log(1), record(7, 1)));
    let row = LogEndRow {
        epoch: epoch(2),
        log: log(1),
        end: record(7, 1),
    };
    assert_eq!(effects.rows[1..], [SpaceDelta::LogEnd(row)]);
    for another in [record(8, 1), record(7, 2)] {
        let order = adds_an_end(2, log(1), another);
        assert_eq!(w.refused_by(1, order), SpaceRefusal::AnotherEnd);
    }
    // Two devices say the same, one after the other.
    w.do_by(1, adds_an_end(2, log(1), record(7, 1)));
    w.do_by(1, adds_an_end(2, log(2), record(9, 1)));
    w.do_by(1, rekey_op(3, 3));
    w.do_by(1, adds_an_end(3, log(1), record(8, 1)));
    let all: Vec<_> = w.state.log_ends().map(|row| (row.epoch, row.log)).collect();
    assert_eq!(
        all,
        [(epoch(2), log(1)), (epoch(2), log(2)), (epoch(3), log(1))]
    );
}

fn key_with(ends: Option<TableName>, guests: Option<TableName>) -> SpaceOp {
    SpaceOp::Rekey {
        epoch: epoch(2),
        key_id: key(2),
        reason: RekeyReason::Manual,
        after: UpTo::Nothing,
        ends,
        guests,
    }
}

#[test]
fn the_table_beside_a_key_is_the_one_that_it_names() {
    let (logs, guests) = (vec![7u8; 100], vec![8u8; 50]);
    let named = |table: &[u8]| Some(TableName::of(table));
    let both = key_with(named(&logs), named(&guests));
    let another = Err(SpaceRefusal::AnotherTable);
    assert_eq!(check_tables(&both, Some(&logs), Some(&guests)), Ok(()));
    assert_eq!(check_tables(&key_with(None, None), None, None), Ok(()));
    let mut changed = logs.clone();
    changed[50] ^= 1;
    for (ends, places) in [
        (Some(&changed), Some(&guests)),
        (None, Some(&guests)),
        (Some(&logs), None),
        (Some(&guests), Some(&logs)),
    ] {
        let ends = ends.map(Vec::as_slice);
        let places = places.map(Vec::as_slice);
        assert_eq!(check_tables(&both, ends, places), another);
    }
    // One too many, also when it is empty, and beside an order that names none.
    let only_logs = key_with(named(&logs), None);
    assert_eq!(check_tables(&only_logs, Some(&logs), Some(&[])), another);
    let leaves = revoke_op(Grantee::Member(member(5)));
    assert_eq!(check_tables(&leaves, Some(&logs), None), another);
    assert_eq!(check_tables(&leaves, None, None), Ok(()));
    // The hash is right and the length is not.
    let longer = TableName {
        length: bytes(101),
        ..TableName::of(&logs)
    };
    let lies = key_with(Some(longer), None);
    assert_eq!(check_tables(&lies, Some(&logs), None), another);
}

#[test]
fn a_table_has_a_largest_length() {
    let too_big = |what| Err(SpaceRefusal::TooBig(what));
    let named = |table: &[u8]| Some(TableName::of(table));
    let logs = vec![0u8; 4 * 1_024 * 1_024 + 1];
    let most = &logs[1..];
    let key = key_with(named(most), None);
    assert_eq!(check_tables(&key, Some(most), None), Ok(()));
    let key = key_with(named(&logs), None);
    let refused = too_big("the table with the ends");
    assert_eq!(check_tables(&key, Some(&logs), None), refused);
    let guests = &logs[..128 * 1_024 + 1];
    let key = key_with(None, named(guests));
    let refused = too_big("the table with the guests");
    assert_eq!(check_tables(&key, None, Some(guests)), refused);
    let guests = &guests[1..];
    let key = key_with(None, named(guests));
    assert_eq!(check_tables(&key, None, Some(guests)), Ok(()));
}
