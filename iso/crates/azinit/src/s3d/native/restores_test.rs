use azlin_chain::{RestoreSig, RestoreSigner};
use azlin_creds::AppPerms;
use azlin_regbase::{AccountKind, MemberId};
use azlin_registry::restore::Plan;
use azlin_registry::space_rows::{SpaceFact, SpaceRowOf};
use azlin_registry::sync_rows::SyncRow;
use azlin_registry::testkit::{first_entry, Fixture};
use azlin_registry::{Change, MemRegistry};
use azlin_seams::{ChainSeq, Hash48};
use azlin_spaces::{Deletes, Grant, GrantRole, GrantState, Grantee, Payer, Source};
use azlin_wire::refuse::{Forbidden, Refusal, WhyForbidden, WhyWait};
use azlin_wire::verbs::Survived;

use super::super::test_bed::{Bed, Fault, Got, ALICE, BOB, HERS, NOW};
use super::*;
use crate::s3d::meta::registry::bed_tests::{opened_by, Opened};
use crate::s3d::meta::registry::checks::Checker;

const ANNA: MemberId = MemberId::from_bytes([0xa; 16]);
const NUMBER: RestoreEpoch = RestoreEpoch::new(7);

/// Carol belongs to this company.
const CAROLS: AccountId = AccountId::from_bytes([0xc; 16]);

/// The rows of a storage that came back from a copy, which had the accounts of Anna and of Carol's company.
fn came_back(anna: &Opened) -> MemRegistry {
    let mut rows = MemRegistry::new();
    rows.seed(&anna.rows);
    let carols = Fixture::new().account_row(CAROLS, AccountKind::Team);
    rows.seed(&[
        Change::PutAccount(carols),
        Change::AddEntry(first_entry(CAROLS)),
    ]);
    let plan = Plan::read(&rows, NUMBER, LeaderTime::from_secs(NOW)).unwrap();
    let signed = RestoreSig {
        by: RestoreSigner::MapKey,
        key: Hash48::ZERO,
        sig: vec![1; 48],
    };
    plan.write(&mut rows, vec![signed]).unwrap();
    rows
}

/// Somebody of this company is a guest in the folder of `owner`.
fn guest_of(company: AccountId, owner: AccountId) -> Change {
    let grant = Grant {
        grantee: Grantee::External {
            account: company,
            member: MemberId::from_bytes([7; 16]),
        },
        role: GrantRole::Viewer,
        cap_bytes: None,
        payer: Payer::Owner,
        deletes: Deletes::WithinTheLimits,
        source: Source::Chain(ChainSeq::new(2)),
        state: GrantState::Active,
        added_at: LeaderTime::from_secs(NOW),
        removed_at: None,
    };
    Change::PutSpaceRow(SpaceRowOf {
        account: owner,
        fact: SpaceFact::Grant(HERS, grant),
    })
}

fn given(
    rows: &MemRegistry,
    asker: &Asker,
    number: Setting<RestoreEpoch>,
    now: u64,
) -> Option<SignedRestore> {
    let checker = Checker::new();
    let now = LeaderTime::from_secs(now);
    let record = record_for(rows, checker.checks().teams, asker, number, now).unwrap();
    if let Some(record) = &record {
        let account = match asker {
            Asker::Known(known) => Some(known.who.account),
            Asker::Stranger | Asker::OtherNode => None,
        };
        let of = WhoseRow::Own;
        let checked = RestoreGet { number, of }.check_record(record, account);
        assert_eq!(checked, Ok(()));
    }
    record
}

fn logs_in(record: &SignedRestore) -> Vec<AccountId> {
    let rows = record.shown.as_slice().iter();
    let rows = rows.filter_map(|row| match row.row {
        Survived::TeamLog { account, .. } => Some(account),
        Survived::SpaceChain { .. } | Survived::SpaceLog { .. } | Survived::EmptyLog { .. } => None,
    });
    rows.collect()
}

/// How many entries the log of Anna's team had in the copy is for its people. RED when a stranger gets that row, or a guest of another account does,
/// or somebody whose credential is over.
#[test]
fn a_stranger_sees_no_row_of_a_team() {
    let anna = opened_by(ANNA);
    let rows = came_back(&anna);
    let account = anna.owner.who.account;
    let her = Asker::Known(Box::new(anna.owner.clone()));

    let record = given(&rows, &her, Setting::Unset, NOW + 1).unwrap();
    assert_eq!((record.number, logs_in(&record)), (NUMBER, vec![account]));

    let mut elsewhere = anna.owner.clone();
    elsewhere.who.account = ALICE;
    let elsewhere = Asker::Known(Box::new(elsewhere));
    let mut is_out = anna.owner.clone();
    is_out.who.member = MemberId::from_bytes([0xc; 16]);
    let is_out = Asker::Known(Box::new(is_out));
    let over = anna.owner.until.as_secs();
    let others = [
        (&Asker::Stranger, NOW + 1),
        (&Asker::OtherNode, NOW + 1),
        (&elsewhere, NOW + 1),
        (&is_out, NOW + 1),
        (&her, over),
    ];
    for (asker, now) in others {
        let record = given(&rows, asker, Setting::Is(NUMBER), now).unwrap();
        assert_eq!(record.number, NUMBER);
        assert!(record.shown.as_slice().is_empty(), "{asker:?} {now}");
        assert!(!record.signed.as_slice().is_empty());
    }
}

/// Carol is a guest in Anna's folder, so each of the two devices needs the row of the other's account. RED when one of them gets no row, or the row of
/// whoever asks and not of the account that he asks about. RED too when somebody gets the row of an account that has nothing to do with the folder.
#[test]
fn a_guest_and_her_host_get_the_row_of_each_other() {
    let anna = opened_by(ANNA);
    let mut rows = came_back(&anna);
    let owner = anna.owner.who.account;
    let asks = |rows: &MemRegistry, account, number| {
        record_in_space(rows, &owner, &HERS, &account, number).unwrap()
    };
    let before = asks(&rows, CAROLS, Setting::Unset);
    assert!(matches!(before, InSpace::NotNamed), "{before:?}");
    rows.seed(&[guest_of(CAROLS, owner)]);
    for number in [Setting::Unset, Setting::Is(NUMBER)] {
        for account in [owner, CAROLS] {
            let InSpace::Record(record) = asks(&rows, account, number) else {
                panic!("the storage came back, and the folder names {account:?}");
            };
            assert_eq!(logs_in(&record), [account]);
            let of = WhoseRow::InSpace {
                space: HERS,
                account,
            };
            let checked = RestoreGet { number, of }.check_record(&record, None);
            assert_eq!(checked, Ok(()));
        }
        // it is the same whether there is such an account
        assert!(matches!(asks(&rows, BOB, number), InSpace::NotNamed));
    }
    let eight = Setting::Is(RestoreEpoch::new(8));
    assert!(matches!(asks(&rows, owner, eight), InSpace::NoRestore));
}

/// Bob's company opened its account after the storage came back, and Bob is a guest in Anna's folder now. RED when her device hears that the folder
/// does not name him: it would take his entries for those of a stranger. The record without a row says that his log began after the restore.
#[test]
fn a_guest_whose_account_is_younger_than_the_copy_has_no_row() {
    let anna = opened_by(ANNA);
    let mut rows = came_back(&anna);
    let owner = anna.owner.who.account;
    let bobs = Fixture::new().account_row(BOB, AccountKind::Team);
    rows.seed(&[
        Change::PutAccount(bobs),
        Change::AddEntry(first_entry(BOB)),
        guest_of(BOB, owner),
    ]);
    let there = record_in_space(&rows, &owner, &HERS, &BOB, Setting::Unset).unwrap();
    let InSpace::Record(record) = there else {
        panic!("the folder names Bob: {there:?}");
    };
    assert_eq!((record.number, logs_in(&record)), (NUMBER, vec![]));
    let of = WhoseRow::InSpace {
        space: HERS,
        account: BOB,
    };
    let number = Setting::Unset;
    assert_eq!(
        RestoreGet { number, of }.check_record(&record, None),
        Ok(())
    );
}

/// The operator has set back the files of one space with the restore 9. RED when anybody gets its record: it names the space.
#[test]
fn the_record_of_one_space_is_not_given_to_anybody() {
    let anna = opened_by(ANNA);
    let mut rows = came_back(&anna);
    let nine = RestoreEpoch::new(9);
    let record = given(&rows, &Asker::Stranger, Setting::Unset, NOW).unwrap();
    let document = SignedRestore {
        number: nine,
        of: RestoreOf::Space { space: HERS },
        ..record
    };
    let row = SignedRow {
        number: nine,
        document: document.encode().unwrap(),
    };
    rows.seed(&[Change::PutSyncRow(SyncRow {
        account: CLUSTER,
        fact: SyncFact::Signed(row),
    })]);
    let her = Asker::Known(Box::new(anna.owner.clone()));
    for asker in [&Asker::Stranger, &her] {
        assert_eq!(given(&rows, asker, Setting::Is(nine), NOW + 1), None);
        let owner = anna.owner.who.account;
        let there = record_in_space(&rows, &owner, &HERS, &owner, Setting::Is(nine));
        assert!(matches!(there.unwrap(), InSpace::NoRestore));
        let newest = given(&rows, asker, Setting::Unset, NOW + 1).unwrap();
        assert_eq!(newest.number, NUMBER);
    }
}

fn found(got: &Got) -> RestoreFound {
    got.done::<RestoreGetAnswer>().found
}

/// Somebody without a credential asks before he opens an account. RED when a server that cannot read, or cannot hear from the leader, says "there is
/// none": his first entry carries the number 0 then and is refused.
#[tokio::test]
async fn whoever_opens_an_account_gets_the_record_first() {
    let bed = Bed::new();
    let (stranger, _) = bed.stranger();
    let newest = || RestoreGet {
        number: Setting::Unset,
        of: WhoseRow::Own,
    };
    let got = bed.ask(&stranger, newest(), b"").await;
    assert_eq!(found(&got), RestoreFound::NotThere);
    assert!(got.body.is_empty());

    bed.desk.around().comes_back();
    let app = bed.authority.app(ALICE, &[(HERS, AppPerms::READ)]);
    let app = bed.guest(&app).await;
    for guest in [&stranger, &app] {
        let got = bed.ask(guest, newest(), b"").await;
        assert_eq!(found(&got), RestoreFound::Here);
        let record = SignedRestore::decode(&got.body).unwrap();
        assert_eq!(newest().check_record(&record, None), Ok(()));
        assert!(record.shown.as_slice().is_empty());
    }
    let number = Setting::Is(RestoreEpoch::new(3));
    let of = WhoseRow::Own;
    let got = bed.ask(&stranger, RestoreGet { number, of }, b"").await;
    assert_eq!(found(&got), RestoreFound::NotThere);

    for (fault, why) in [
        (Fault::NoLeader, WhyWait::TooFew),
        (Fault::NoRows, WhyWait::Node),
    ] {
        bed.desk.around().fault = Some(fault);
        let got = bed.ask(&stranger, newest(), b"").await;
        assert_eq!(got.waits(), why, "{fault:?}");
    }
}

/// Somebody who reads the folder of Alice asks for the row of an account. RED when he gets it for one that the folder does not name: the length of a
/// log says how often a company changes its people. RED too when whoever may not read the folder hears more than that it is not there.
#[tokio::test]
async fn whoever_reads_a_space_hears_nothing_of_an_account_outside_it() {
    let bed = Bed::new();
    bed.desk.around().comes_back();
    let asks = |account| RestoreGet {
        number: Setting::Unset,
        of: WhoseRow::InSpace {
            space: HERS,
            account,
        },
    };
    let reader = bed.authority.app(ALICE, &[(HERS, AppPerms::READ)]);
    let reader = bed.guest(&reader).await;
    let got = bed.ask(&reader, asks(ALICE), b"").await;
    assert_eq!(found(&got), RestoreFound::Here);
    let record = SignedRestore::decode(&got.body).unwrap();
    assert_eq!(asks(ALICE).check_record(&record, None), Ok(()));

    let why = WhyForbidden::Role;
    let no: Refusal = Forbidden { why }.into();
    let got = bed.ask(&reader, asks(BOB), b"").await;
    assert_eq!((got.refused(), got.body.len()), (no, 0));
    let (stranger, _) = bed.stranger();
    let got = bed.ask(&stranger, asks(ALICE), b"").await;
    assert!(got.body.is_empty());
    assert!(matches!(got.refused(), Refusal::Forbidden(_)), "{got:?}");
}
