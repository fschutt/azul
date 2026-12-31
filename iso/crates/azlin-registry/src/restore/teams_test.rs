//! After a restore Anna's people and their guests hear how much of each other's team logs is left, and of no other log.
//!
//! The space is the one of the bed: Alice's company has it. The other companies have a first entry in their logs and no more.

use azlin_regbase::{AccountKind, LeaderTime};
use azlin_seams::ChainSeq;
use azlin_spaces::{Deletes, Grant, GrantRole, GrantState, Payer, Source};
use azlin_wire::values::List;
use azlin_wire::verbs::SignedRestore;

use super::*;
use crate::dispatch::spaces::bed::{account, OTHER_SPACE, SPACE};
use crate::restore::bed::{believes, comes_back, number, storage};
use crate::restore::{paper, ReadBy};
use crate::space_rows::SpaceRowOf;
use crate::store::{Change, MemRegistry};
use crate::sync_rows::SyncRow;
use crate::testkit::{first_entry, Fixture};

const FRIDAY: u64 = 1_900_000_000;
/// Carol belongs to this company and is a guest in the space.
const CAROLS: AccountId = AccountId::from_bytes([0xc; 16]);
/// Dora was a guest there until Monday.
const DORAS: AccountId = AccountId::from_bytes([0xd; 16]);
/// Nobody of this company was ever in the space. Its number lies between the ones of two others that are named.
const EVES: AccountId = AccountId::from_bytes([0xe; 16]);
/// This one was opened after the copy was made, and Fred of it is a guest since.
const FREDS: AccountId = AccountId::from_bytes([0xf; 16]);

fn opens(company: AccountId) -> [Change; 2] {
    let row = Fixture::new().account_row(company, AccountKind::Team);
    [
        Change::PutAccount(row),
        Change::AddEntry(first_entry(company)),
    ]
}

fn guest_of(company: AccountId, state: GrantState) -> Change {
    let now = LeaderTime::from_secs(FRIDAY - 1_000);
    let grant = Grant {
        grantee: Grantee::External {
            account: company,
            member: MemberId::from_bytes([7; 16]),
        },
        role: GrantRole::Editor,
        cap_bytes: None,
        payer: Payer::Owner,
        deletes: Deletes::WithinTheLimits,
        source: Source::Chain(ChainSeq::new(2)),
        state,
        added_at: now,
        removed_at: match state {
            GrantState::Active => None,
            GrantState::Revoked => Some(now),
        },
    };
    Change::PutSpaceRow(SpaceRowOf {
        account: account(),
        fact: SpaceFact::Grant(SPACE, grant),
    })
}

/// The storage came back on Friday out of a copy of Thursday, and Fred's company was opened on Saturday.
fn after_the_restore() -> (MemRegistry, RestoreEpoch) {
    let mut copy = storage();
    for company in [CAROLS, DORAS, EVES] {
        copy.seed(&opens(company));
    }
    copy.seed(&[
        guest_of(CAROLS, GrantState::Active),
        guest_of(DORAS, GrantState::Revoked),
    ]);
    let (mut store, restore) = comes_back(&copy, FRIDAY);
    store.seed(&opens(FREDS));
    store.seed(&[guest_of(FREDS, GrantState::Active)]);
    (store, restore)
}

fn asks(store: &MemRegistry, team: AccountId, number: RestoreEpoch) -> TeamInSpace {
    team_in_space(store, &account(), &SPACE, &team, number).expect("a registry that answers")
}

/// The device puts the row beside the record that it has, and believes it because of the operator's signature.
fn is_signed(store: &MemRegistry, restore: RestoreEpoch, row: RestoredRow) {
    let record = paper(store, &account(), &SPACE, restore, ReadBy::Guest);
    let record = record
        .expect("a registry that answers")
        .expect("the record of Friday");
    let shown = List::new(vec![row]).expect("one row");
    believes(SignedRestore { shown, ..record }).expect("a row in the signed tree");
}

/// RED when a guest hears nothing of her host, or the other way round: each of them then sees the files of the other as from somebody unknown. It is
/// the same with somebody who is out, because her entries are still there.
#[test]
fn a_guest_and_her_host_hear_of_each_other() {
    let (store, restore) = after_the_restore();
    for team in [account(), CAROLS, DORAS] {
        let TeamInSpace::Row(row) = asks(&store, team, restore) else {
            panic!("no row about {team:?}");
        };
        let Survived::TeamLog { account, .. } = row.row else {
            panic!("a row about something else: {row:?}");
        };
        assert_eq!(account, team);
        is_signed(&store, restore, *row);
    }
}

/// RED when the look finds the next company instead of the one that was asked for, or when anybody hears how far the log of a stranger goes.
#[test]
fn nobody_hears_of_a_company_that_is_not_in_the_list() {
    let (store, restore) = after_the_restore();
    assert_eq!(asks(&store, EVES, restore), TeamInSpace::NotNamed);
    let elsewhere = team_in_space(&store, &account(), &OTHER_SPACE, &CAROLS, restore);
    assert_eq!(elsewhere, Ok(TeamInSpace::NotNamed));
}

#[test]
fn a_restore_says_nothing_about_a_younger_company() {
    let (store, restore) = after_the_restore();
    assert_eq!(asks(&store, FREDS, restore), TeamInSpace::NoRow);
    // and there was no restore with this number
    assert_eq!(asks(&store, CAROLS, number(3)), TeamInSpace::NoRow);
}

/// The row is there and cannot be read. RED when that is "there is none": the device would take Carol's company for a new one and drop her files.
#[test]
fn a_damaged_row_is_not_a_missing_one() {
    let (mut store, restore) = after_the_restore();
    let key = SyncRowKey::OfTeam(restore);
    let row = store
        .sync_row(&CAROLS, &key)
        .expect("a registry that answers");
    let Some(SyncFact::OfTeam(mut row)) = row.map(|row| row.fact) else {
        panic!("no record for Carol's company");
    };
    row.document.truncate(40);
    store.seed(&[Change::PutSyncRow(SyncRow {
        account: CAROLS,
        fact: SyncFact::OfTeam(row),
    })]);
    let said = team_in_space(&store, &account(), &SPACE, &CAROLS, restore);
    assert!(matches!(said, Err(StoreError::Corrupt(_))), "{said:?}");
}
