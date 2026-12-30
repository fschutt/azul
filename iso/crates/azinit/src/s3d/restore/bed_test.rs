//! A storage whose rows are back and whose files are still on their way: what the tests of the files stand on.

use azlin_content::pack::{pack_id, pack_name};
use azlin_proto::raft::{ExemptReason, ObjectMeta, QuotaCheck, RaftRequest};
use azlin_proto::units::ByteSize;
use azlin_regbase::{AccountId, AccountKind, LeaderTime, MemberId, SpaceId};
use azlin_registry::restore::coming::{all_back, ComesBack};
use azlin_registry::space_rows::{
    HistoryDays, LockRule, SpaceFact, SpaceKind, SpaceRow, SpaceRowOf,
};
use azlin_registry::sync_rows::{
    FilesBack, Gone, NewestRestores, ObjectRow, RestoreRow, SyncFact, SyncRow,
};
use azlin_registry::testkit::Fixture;
use azlin_registry::{Change, RegistryStore};
use azlin_seams::{Hash48, RestoreEpoch};
use azlin_spaces::HistoryMode;
use azlin_wire::ids::{Named, ObjectName, RepositoryName};

use crate::s3d::meta::db::moves::{newest, Newest};
use crate::s3d::meta::db::MetaDb;
use crate::s3d::meta::registry::SqlRegistry;
use crate::s3d::native::mark::{Holds, Mark};
use crate::s3d::native::names::Place;

pub(in crate::s3d) const ALICE: AccountId = AccountId::from_bytes([0xa1; 16]);
pub(in crate::s3d) const BOB: AccountId = AccountId::from_bytes([0xb0; 16]);

/// The number of the restore: the second at which it was ordered.
const RESTORE: RestoreEpoch = RestoreEpoch::new(1_900_000_000);

pub(in crate::s3d) const fn at(secs: u64) -> LeaderTime {
    LeaderTime::from_secs(secs)
}

/// The space of an account. Each has one.
pub(in crate::s3d) fn space_of(account: AccountId) -> SpaceId {
    SpaceId::from_bytes(*account.as_bytes())
}

/// A pack with these bytes.
pub(in crate::s3d) fn pack(bytes: &[u8]) -> Named {
    let hash = pack_name(bytes);
    let id = pack_id(&hash);
    Named {
        name: ObjectName::Pack { id },
        hash,
    }
}

/// A part of the repository with these bytes.
pub(in crate::s3d) fn part(name: &str, bytes: &[u8]) -> Named {
    Named {
        name: ObjectName::Repository {
            name: RepositoryName::parse(name).unwrap(),
        },
        hash: pack_name(bytes),
    }
}

pub(in crate::s3d) fn place(account: AccountId, file: &Named) -> Place {
    Place::object(&account, &space_of(account), &file.name)
}

/// The object as its commit writes it.
pub(in crate::s3d) fn object(file: &Named, length: usize) -> ObjectMeta {
    let mark = Mark {
        holds: Holds::Files,
        hash: file.hash,
    };
    ObjectMeta {
        size: ByteSize::of_len(length),
        etag: mark.to_string(),
        created_at: 100,
        ..ObjectMeta::default()
    }
}

/// The entry with which a restore writes a file.
pub(in crate::s3d) fn written_back(
    account: AccountId,
    file: &Named,
    meta: ObjectMeta,
) -> RaftRequest {
    let place = place(account, file);
    RaftRequest::PutIfAbsent {
        inner: Box::new(RaftRequest::Put {
            bucket: place.bucket().as_str().into(),
            key: place.key().into(),
            meta,
            if_match: None,
            if_none_match_any: true,
            quota: QuotaCheck::Exempt(ExemptReason::OffsiteRestore),
        }),
    }
}

/// The rows of an account whose storage was brought back, and what they say about its files. The files themselves are not there yet.
pub(in crate::s3d) fn rows_are_back(db: &MetaDb, account: AccountId, files: &[(&Named, Gone)]) {
    let space = space_of(account);
    let row = SpaceRow {
        space,
        account,
        kind: SpaceKind::Shared,
        key_epoch: azlin_keys::Epoch::FIRST,
        history: HistoryMode::Full,
        chain_head: azlin_chain::Head {
            chain: azlin_chain::ChainId::space(space),
            seq: azlin_keys::ChainSeq::new(3),
            hash: Hash48::from_bytes([7; 48]),
        },
        created_by: MemberId::from_bytes([1; 16]),
        archived_at: None,
        history_days: HistoryDays::new(90),
        new_objects: LockRule::None,
    };
    let restore = RestoreRow {
        number: RESTORE,
        document: Vec::new(),
        head: None,
        files: FilesBack::OnTheWay,
    };
    let restores = NewestRestores {
        any: RESTORE,
        of_storage: RESTORE,
    };
    let mut changes = vec![
        Change::PutAccount(Fixture::new().account_row(account, AccountKind::Personal)),
        Change::PutSpaceRow(SpaceRowOf {
            account,
            fact: SpaceFact::Now(row),
        }),
    ];
    let of_files = files.iter().map(|(file, gone)| {
        let row = ObjectRow {
            gone: *gone,
            ..ObjectRow::new((*file).clone())
        };
        SyncFact::Object(space, row)
    });
    let facts = [
        SyncFact::Restores(restores),
        SyncFact::Restore(space, restore),
    ];
    let facts = facts.into_iter().chain(of_files);
    changes.extend(facts.map(|fact| Change::PutSyncRow(SyncRow { account, fact })));
    SqlRegistry::new(&db.conn).commit(&changes).unwrap();
}

/// What a server of this storage says about a file that it does not have.
pub(in crate::s3d) fn says(db: &MetaDb, account: AccountId) -> ComesBack {
    all_back(&SqlRegistry::new(&db.conn), &account, &space_of(account)).unwrap()
}

/// The newest version of a file, a hidden one as well. `None`: there is none, or it was given up.
pub(in crate::s3d) fn lies_there(db: &MetaDb, account: AccountId, file: &Named) -> Option<Newest> {
    let place = place(account, file);
    newest(&db.conn, place.bucket().as_str(), place.key()).unwrap()
}
