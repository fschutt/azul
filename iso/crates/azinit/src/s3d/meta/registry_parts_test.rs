//! The rows about spaces, links and requests in SQLite. They answer like the registry in memory, page by page, and
//! nobody gets a space or a link of another account by writing a row with its number.

use azlin_chain::{ChainId, Head};
use azlin_keys::{ChainSeq, Epoch};
use azlin_links::{PublicLinkId, Slug};
use azlin_regbase::MemberId;
use azlin_registry::entries::ENTRIES_PAGE_MOST;
use azlin_registry::share_rows::{NameNow, ShareFact};
use azlin_registry::space_rows::{SpaceFact, SpacePart, Took};
use azlin_registry::{Change, MemRegistry, RegistryRead, RegistryStore};
use azlin_seams::{Hash48, Stamp};
use azlin_spaces::{
    Actor, Authority, HistoryDays, HistoryMode, Judged, LockRule, SpaceKind, SpaceRow,
};
use rusqlite::Connection;

use super::*;
use crate::s3d::meta::db::MetaDb;

/// The lowest and the highest number: the rows of the one must not run into the rows of the other.
const ANNA: AccountId = AccountId::from_bytes([0; 16]);
const MALLORY: AccountId = AccountId::from_bytes([0xff; 16]);
const PHOTOS: SpaceId = SpaceId::from_bytes([5; 16]);
const TAXES: SpaceId = SpaceId::from_bytes([0xff; 16]);

fn begin(account: AccountId, space: SpaceId) -> Change {
    Change::PutSpaceRow(SpaceRowOf {
        account,
        fact: SpaceFact::Now(SpaceRow {
            space,
            account,
            kind: SpaceKind::Shared,
            key_epoch: Epoch::FIRST,
            history: HistoryMode::Full,
            chain_head: Head {
                chain: ChainId::space(space),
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

/// Row number `n` of a space that has begun.
fn took(account: AccountId, space: SpaceId, n: u64) -> Change {
    let judged = Judged {
        by: Actor {
            account,
            member: MemberId::from_bytes([1; 16]),
        },
        authority: Authority::Creator,
        counts_from: Stamp::from_secs(3_600),
        wait: None,
    };
    let took = Took {
        entry: ChainSeq::new(n),
        judged,
    };
    Change::PutSpaceRow(SpaceRowOf {
        account,
        fact: SpaceFact::Took(space, took),
    })
}

fn root(account: AccountId, space: SpaceId) -> Change {
    Change::PutSpaceRow(SpaceRowOf {
        account,
        fact: SpaceFact::Root(space),
    })
}

fn slug(name: &str) -> Slug {
    Slug::parse(name).unwrap()
}

fn name(account: AccountId, name: &str, link: Option<u8>) -> Change {
    Change::PutShareRow(ShareRowOf {
        account,
        fact: ShareFact::Name(NameNow {
            name: slug(name),
            link: link.map(|n| PublicLinkId::from_bytes([n; 8]).unwrap()),
        }),
    })
}

/// The two stores side by side. Every commit goes to both, and both have to say the same to it.
struct Both {
    conn: Connection,
    mem: MemRegistry,
}

impl Both {
    fn new() -> Both {
        let conn = MetaDb::open_memory().unwrap().conn;
        Both {
            conn,
            mem: MemRegistry::new(),
        }
    }

    fn commit(&mut self, changes: &[Change]) -> Result<(), StoreError> {
        let said = SqlRegistry::new(&self.conn).commit(changes);
        assert_eq!(said, self.mem.commit(changes), "{changes:?}");
        self.answers_are_the_same();
        said
    }

    fn answers_are_the_same(&self) {
        let sql = SqlRegistry::new(&self.conn);
        for account in [ANNA, MALLORY] {
            for limit in [1, 3, ENTRIES_PAGE_MOST] {
                assert_eq!(
                    spaces(&sql, account, limit),
                    spaces(&self.mem, account, limit)
                );
                assert_eq!(
                    names(&sql, account, limit),
                    names(&self.mem, account, limit)
                );
            }
        }
        for space in [PHOTOS, TAXES] {
            assert_eq!(sql.space_owner(&space), self.mem.space_owner(&space));
        }
        for name in ["abacus", "holiday", "zoo"] {
            let id = SharedId::Name(slug(name));
            assert_eq!(sql.share_owner(&id), self.mem.share_owner(&id));
        }
    }
}

/// All rows about the spaces of an account, read in pages of `limit`: each page begins with the last row of the one
/// before.
fn spaces(reg: &impl RegistryRead, account: AccountId, limit: usize) -> Vec<SpaceRowOf> {
    let most = EntriesLimit::new(limit + 1).unwrap_or_else(|_| EntriesLimit::new(limit).unwrap());
    let mut rows: Vec<SpaceRowOf> = Vec::new();
    let mut from = SpaceRowKey::Root;
    loop {
        let page = reg.space_rows_page(&account, &from, most).unwrap();
        for row in &page {
            let one = reg.space_row(&account, &row.key()).unwrap();
            assert_eq!(one.as_ref(), Some(row));
        }
        let known = usize::from(rows.last().is_some_and(|last| Some(last) == page.first()));
        let new = page.len() - known;
        rows.extend(page.into_iter().skip(known));
        match rows.last() {
            Some(last) if new > 0 => from = last.key(),
            _ => return rows,
        }
    }
}

/// All rows about the links of an account, read in pages of `limit`: each page begins behind the one before.
fn names(reg: &impl RegistryRead, account: AccountId, limit: usize) -> Vec<ShareRowOf> {
    let most = EntriesLimit::new(limit).unwrap();
    let mut rows: Vec<ShareRowOf> = Vec::new();
    loop {
        let last = rows.last().map(ShareRowOf::key);
        let from = last.as_ref().map_or(Bound::Unbounded, Bound::Excluded);
        let page = reg.share_rows_page(&account, from, most).unwrap();
        if page.is_empty() {
            return rows;
        }
        rows.extend(page);
    }
}

#[test]
fn the_rows_of_an_account_come_in_pages_and_in_order() {
    let mut both = Both::new();
    let mut anna = vec![root(ANNA, PHOTOS), begin(ANNA, PHOTOS)];
    // the numbers go over the end of a byte: 9 has to come before 10, and 255 before 256
    anna.extend([256, 9, 255, 10, 1].map(|n| took(ANNA, PHOTOS, n)));
    anna.extend(["zoo", "abacus", "holiday"].map(|word| name(ANNA, word, Some(3))));
    both.commit(&anna).unwrap();
    both.commit(&[begin(MALLORY, TAXES), took(MALLORY, TAXES, 7)])
        .unwrap();

    let sql = SqlRegistry::new(&both.conn);
    assert_eq!(spaces(&sql, ANNA, 2).len(), 7);
    assert_eq!(spaces(&sql, MALLORY, 2).len(), 2);
    let words: Vec<_> = names(&sql, ANNA, 1).iter().map(ShareRowOf::key).collect();
    let sorted = ["abacus", "holiday", "zoo"].map(|word| ShareRowKey::Name(slug(word)));
    assert_eq!(words, sorted);
}

/// Mallory knows the number of Anna's space. Whatever he writes with it is refused, and what came with it as well.
#[test]
fn a_space_of_another_account_cannot_be_taken_over() {
    let mut both = Both::new();
    both.commit(&[begin(ANNA, PHOTOS), took(ANNA, PHOTOS, 1)])
        .unwrap();
    for attempt in [
        vec![begin(MALLORY, PHOTOS)],
        vec![took(MALLORY, PHOTOS, 1)],
        vec![begin(MALLORY, TAXES), begin(MALLORY, PHOTOS)],
        vec![begin(MALLORY, TAXES), took(MALLORY, PHOTOS, 2)],
    ] {
        assert_eq!(both.commit(&attempt), Err(StoreError::NotItsSpace));
    }
    let sql = SqlRegistry::new(&both.conn);
    assert_eq!(spaces(&sql, MALLORY, 1), Vec::new());
    // the space that came with the attempt was not begun either
    assert_eq!(sql.space_owner(&TAXES), Ok(None));
    both.commit(&[begin(ANNA, TAXES)]).unwrap();
}

/// A space begins with the row that says what it is. The rows behind it can come in the same commit.
#[test]
fn a_row_before_its_space_is_refused() {
    let mut both = Both::new();
    let refused = both.commit(&[took(ANNA, PHOTOS, 1), begin(ANNA, PHOTOS)]);
    assert_eq!(refused, Err(StoreError::NotItsSpace));
    both.commit(&[begin(ANNA, PHOTOS), took(ANNA, PHOTOS, 1)])
        .unwrap();
    let two = both.commit(&[begin(ANNA, TAXES), begin(MALLORY, TAXES)]);
    assert_eq!(two, Err(StoreError::NotItsSpace));
}

/// A readable name stays with its account, also when no link has it any more: otherwise an old invitation would lead to
/// the files of somebody else.
#[test]
fn a_name_that_was_given_up_goes_to_nobody_else() {
    let mut both = Both::new();
    both.commit(&[name(ANNA, "holiday", Some(1))]).unwrap();
    both.commit(&[name(ANNA, "holiday", None)]).unwrap();
    assert_eq!(
        both.commit(&[name(MALLORY, "holiday", Some(2))]),
        Err(StoreError::NotItsShare)
    );
    both.commit(&[name(ANNA, "holiday", Some(4))]).unwrap();
}

/// A row that stands under the key of another account is damage, and not an answer.
#[test]
fn a_row_under_a_wrong_key_is_not_read() {
    let mut both = Both::new();
    both.commit(&[begin(ANNA, PHOTOS)]).unwrap();
    let moved = both.conn.execute(
        "update reg_space_row set id = ?1",
        params![id_of(&MALLORY, &SpaceRowKey::Of(PHOTOS, SpacePart::Now))],
    );
    assert_eq!(moved, Ok(1));
    let sql = SqlRegistry::new(&both.conn);
    let damaged = StoreError::Corrupt("reg_space_row");
    let from = SpaceRowKey::Of(PHOTOS, SpacePart::Now);
    assert_eq!(sql.space_row(&MALLORY, &from), Err(damaged));
    let most = EntriesLimit::new(1).unwrap();
    assert_eq!(sql.space_rows_page(&MALLORY, &from, most), Err(damaged));
}
