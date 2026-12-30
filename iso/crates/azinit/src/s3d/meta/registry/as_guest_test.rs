//! The spaces of a guest in SQLite and in memory: after each step both name the same ones, in the same order and page by page.

use azlin_registry::space_rows::{SpaceFact, SpaceRowOf};
use azlin_registry::{Change, MemRegistry, RegistryRead, RegistryStore};
use azlin_seams::{ChainSeq, Hash48};
use azlin_spaces::{
    Deletes, Grant, GrantRole, GrantState, Grantee, HistoryDays, HistoryMode, LockRule, Payer,
    Source, SpaceKind, SpaceRow,
};

use super::super::super::db::MetaDb;
use super::*;

const ANNA: AccountId = AccountId::from_bytes([0xa0; 16]);
/// The accounts of the guests are the lowest and the highest number, so the rows of the one could run into the rows of the other.
const LOWEST: AccountId = AccountId::from_bytes([0; 16]);
const HIGHEST: AccountId = AccountId::from_bytes([0xff; 16]);
const DORA: MemberId = MemberId::from_bytes([0xd0; 16]);
const FRED: MemberId = MemberId::from_bytes([0xf0; 16]);

/// The numbers go over the end of a byte: 255 has to come before 256.
fn folder(n: u16) -> SpaceId {
    let mut id = [0; 16];
    id[14..].copy_from_slice(&n.to_be_bytes());
    SpaceId::from_bytes(id)
}

fn begin(account: AccountId, space: SpaceId) -> Change {
    Change::PutSpaceRow(SpaceRowOf {
        account,
        fact: SpaceFact::Now(SpaceRow {
            space,
            account,
            kind: SpaceKind::Shared,
            key_epoch: azlin_keys::Epoch::FIRST,
            history: HistoryMode::Full,
            chain_head: azlin_chain::Head {
                chain: azlin_chain::ChainId::space(space),
                seq: ChainSeq::new(3),
                hash: Hash48::from_bytes([7; 48]),
            },
            created_by: MemberId::from_bytes([1; 16]),
            archived_at: None,
            history_days: HistoryDays::new(90),
            new_objects: LockRule::None,
        }),
    })
}

/// The grant of a space of `account`, as the entry that gives or ends it leaves it behind.
pub(in super::super) fn grant(
    account: AccountId,
    space: SpaceId,
    grantee: Grantee,
    state: GrantState,
) -> Change {
    let time = azlin_regbase::LeaderTime::from_secs(1_800_057_600);
    let grant = Grant {
        grantee,
        role: GrantRole::Editor,
        cap_bytes: None,
        payer: Payer::Owner,
        deletes: Deletes::WithinTheLimits,
        source: Source::Chain(ChainSeq::new(2)),
        state,
        added_at: time,
        removed_at: match state {
            GrantState::Active => None,
            GrantState::Revoked => Some(time),
        },
    };
    Change::PutSpaceRow(SpaceRowOf {
        account,
        fact: SpaceFact::Grant(space, grant),
    })
}

fn as_guest(account: AccountId, member: MemberId) -> Grantee {
    Grantee::External { account, member }
}

/// All spaces of a guest, asked for in pages of this size.
fn whole(
    rows: &impl RegistryRead,
    (account, member): (AccountId, MemberId),
    most: usize,
) -> Vec<SpaceId> {
    let limit = PageLimit::new(most).unwrap();
    let mut found: Vec<SpaceId> = Vec::new();
    loop {
        let page = rows
            .spaces_as_guest(&account, &member, found.last(), limit)
            .unwrap();
        assert!(page.len() <= most);
        if page.is_empty() {
            return found;
        }
        found.extend(page);
    }
}

/// Dora is let into some folders, is taken out of some and let in again. People with the same number in another account, a colleague of hers
/// and a member of the company that has the folders are never mistaken for her.
#[test]
fn both_stores_name_the_same_spaces_of_a_guest() {
    let db = MetaDb::open_memory().unwrap();
    let mut sql = SqlRegistry::new(&db.conn);
    let mut mem = MemRegistry::new();
    let numbers = [256, 9, 255, 10, 1, u16::MAX, 0];
    let mut commit = |changes: &[Change]| {
        sql.commit(changes).unwrap();
        mem.commit(changes).unwrap();
        for account in [LOWEST, HIGHEST, ANNA] {
            for member in [DORA, FRED] {
                for most in [1, 2, 3, 100] {
                    let who = (account, member);
                    assert_eq!(whole(&sql, who, most), whole(&mem, who, most));
                }
            }
        }
        whole(&sql, (HIGHEST, DORA), 2)
    };
    let let_in = |n, who| grant(ANNA, folder(n), who, GrantState::Active);
    let taken_out = |n, who| grant(ANNA, folder(n), who, GrantState::Revoked);
    let dora = as_guest(HIGHEST, DORA);

    commit(&numbers.map(|n| begin(ANNA, folder(n))));
    let found = commit(&numbers.map(|n| let_in(n, dora)));
    assert_eq!(found, [0, 1, 9, 10, 255, 256, u16::MAX].map(folder));

    let others = [
        let_in(1, as_guest(LOWEST, DORA)),
        let_in(9, as_guest(HIGHEST, FRED)),
        let_in(10, Grantee::Member(DORA)),
        taken_out(9, dora),
        taken_out(256, dora),
        // Fred was never let into this one
        taken_out(255, as_guest(HIGHEST, FRED)),
    ];
    let found = commit(&others);
    assert_eq!(found, [0, 1, 10, 255, u16::MAX].map(folder));

    let found = commit(&[let_in(9, dora), let_in(1, dora)]);
    assert_eq!(found, [0, 1, 9, 10, 255, u16::MAX].map(folder));
}

/// A commit that is refused leaves the list as it was, also when the grant in it was good.
#[test]
fn a_refused_step_lets_nobody_in() {
    let db = MetaDb::open_memory().unwrap();
    let mut sql = SqlRegistry::new(&db.conn);
    sql.commit(&[begin(ANNA, folder(1))]).unwrap();
    let dora = as_guest(HIGHEST, DORA);
    let good = grant(ANNA, folder(1), dora, GrantState::Active);
    // This folder has not begun.
    let bad = grant(ANNA, folder(2), dora, GrantState::Active);
    assert_eq!(sql.commit(&[good, bad]), Err(StoreError::NotItsSpace));
    assert_eq!(whole(&sql, (HIGHEST, DORA), 10), []);
}
