//! A `meta.db` of a test, what the tests write into it, the feed that reads it, and somebody with a device.

use std::sync::Arc;

use azlin_creds::GrantClaims;
use azlin_proto::contract4::native::Status;
use azlin_proto::raft::RaftRequest;
use azlin_regbase::{AccountId, DeviceId, HelloFrom, LeaderTime, LogIndex, SpaceId};
use azlin_registry::check::Places;
use azlin_registry::events::from_changes::from_changes;
use azlin_registry::events::{Audience, DerivedEvent, EventKind, EventSubject};
use azlin_registry::sync_rows::{HeadPlace, KeptHeads, SpaceSync, SyncFact, SyncRow};
use azlin_registry::{Change, RegistryStore};
use azlin_wire::ids::{DropId, HeadHash, HeadNumber, ObjectName, RequestId};
use rusqlite::params;

use super::rows::{self, Page, Round, Since, Wanted};
use super::source::{Coming, Source};
use crate::s3d::meta::db::{MetaDb, MetaError};
use crate::s3d::meta::registry::SqlRegistry;
use crate::s3d::native::allowed::{May, Who, Yes};
use crate::s3d::native::mark::{Holds, Mark};
use crate::s3d::native::names::Place;
use crate::s3d::native::session::Guest;
use crate::s3d::native::test_bed::Bed;
use crate::s3d::placed::tests::MemMeta;
use crate::s3d::raft::OwnCopy;
use crate::s3d::NodeError;

/// The group of a test.
#[derive(Clone)]
pub(crate) struct Memory(pub(crate) Arc<MemMeta>);

impl Memory {
    pub(crate) fn new() -> Memory {
        Memory(MemMeta::new())
    }

    fn read<T: Send + 'static>(
        &self,
        ask: impl FnOnce(&MetaDb, LogIndex) -> Result<T, MetaError>,
    ) -> Coming<T> {
        // the number is read while the database is held, so the two belong together
        let read = self.0.with_db(|db| ask(db, self.applied()));
        let read = read.map_err(|why| NodeError::Internal(why.to_string()));
        Box::pin(async move { read })
    }

    pub(crate) fn applied(&self) -> LogIndex {
        LogIndex::new(self.0.applied())
    }

    /// One more entry of the log, about something that nobody here listens to.
    pub(crate) fn entry(&self) -> LogIndex {
        let request = RaftRequest::SessionAbort {
            session: [0; 16],
            at: 0,
        };
        self.0.apply(&request);
        self.applied()
    }

    /// The group has this id from now on, as after it was founded anew from a copy. No entry can do that: the first id of
    /// a group stays as long as its database.
    pub(crate) fn found(&self, id: &str) {
        self.entry();
        self.0.with_db(|db| {
            let new = "insert or replace into sm_meta(key, value) values('group', ?1)";
            db.conn.execute(new, params![id.as_bytes()]).unwrap();
        });
    }

    /// An entry of the registry with this event.
    pub(crate) fn says(
        &self,
        account: AccountId,
        kind: EventKind,
        subject: EventSubject,
        audience: Audience,
    ) -> LogIndex {
        let index = self.entry();
        let event = DerivedEvent {
            kind,
            account,
            subject,
            audience,
            index,
        };
        self.0
            .with_db(|db| rows::write(&db.conn, &[event]))
            .unwrap();
        index
    }

    /// Somebody gives a space its next head: the row that the order of such a head writes, and what follows from it.
    pub(crate) fn head(&self, owner: AccountId, space: SpaceId, number: u64) -> LogIndex {
        let index = self.entry();
        let row = head_row(owner, space, number);
        self.0.with_db(|db| {
            let mut registry = SqlRegistry::new(&db.conn);
            let changes = [row];
            let events = from_changes(&registry, &changes, index).unwrap();
            registry.commit(&changes).unwrap();
            rows::write(&db.conn, &events).unwrap();
        });
        index
    }

    /// Somebody sends an object.
    pub(crate) fn object(&self, owner: AccountId, space: SpaceId, name: &ObjectName) -> LogIndex {
        let index = self.entry();
        let version = i64::try_from(index.get()).unwrap();
        let place = Place::object(&owner, &space, name);
        let (bucket, key) = (place.bucket().as_str(), place.key());
        let mark = Mark {
            holds: Holds::Files,
            hash: azlin_content::pack::pack_name(b"a pack"),
        };
        self.0.with_db(|db| {
            let new = "insert into objects(bucket, key, version, size, etag, created_at, chunks) values(?1, ?2, ?3, 1, ?4, 0, x'')";
            let row = params![bucket, key, version, mark.to_string()];
            db.conn.execute(new, row).unwrap();
        });
        index
    }

    /// A file comes in through a file request.
    pub(crate) fn drops(
        &self,
        owner: AccountId,
        space: SpaceId,
        request: RequestId,
        number: u8,
    ) -> LogIndex {
        let drop = DropId::from_bytes([number; 16]);
        self.object(owner, space, &ObjectName::Drop { request, drop })
    }
}

impl Source for Memory {
    fn copy(&self) -> OwnCopy {
        OwnCopy::UpToDate
    }

    fn round(&self, since: Since) -> Coming<Round> {
        self.read(|db, applied| rows::round(db, applied, &since))
    }

    fn pages(&self, wanted: Vec<Wanted>) -> Coming<Vec<Page>> {
        self.read(|db, _| wanted.iter().map(|one| rows::page(db, one)).collect())
    }

    fn heads(
        &self,
        spaces: Vec<(AccountId, SpaceId)>,
    ) -> Coming<Vec<(SpaceId, Option<HeadNumber>)>> {
        self.read(|db, _| heads_in(db, &spaces))
    }
}

/// The row of a space that has this head.
pub(crate) fn head_row(owner: AccountId, space: SpaceId, number: u64) -> Change {
    let number = HeadNumber::new(number).unwrap();
    let newest = HeadPlace {
        number,
        hash: HeadHash::from_bytes([7; 48]),
        time: LeaderTime::from_secs(1),
    };
    let heads = KeptHeads {
        oldest: number,
        newest,
    };
    let now = SpaceSync {
        heads: Some(heads),
        ..SpaceSync::EMPTY
    };
    Change::PutSyncRow(SyncRow {
        account: owner,
        fact: SyncFact::Now(space, now),
    })
}

/// [`rows::heads`] of a database of the tests.
pub(crate) fn heads_in(
    db: &MetaDb,
    spaces: &[(AccountId, SpaceId)],
) -> Result<Vec<(SpaceId, Option<HeadNumber>)>, MetaError> {
    let registry = SqlRegistry::new(&db.conn);
    rows::heads(&registry, spaces).map_err(|why| registry.why(why))
}

/// Whoever has this may do everything in the account and in its spaces.
pub(crate) fn may_all(owner: AccountId) -> May {
    May::Yes(Yes {
        owner: Some(owner),
        space: None,
        places: Places::default(),
    })
}

/// A person with one device, who may do everything in his account, on a connection on which the device has shown who
/// it is.
pub(crate) async fn device(bed: &Bed, account: AccountId, number: u8) -> (Who, Guest) {
    let person = bed.authority.device(account);
    let device = DeviceId::from_bytes([number; 16]);
    let claims = GrantClaims {
        device: Some(device),
        ..person.claims()
    };
    let credential = bed.authority.sign(claims);
    let person = person.with(credential);
    let rights = (person.member, may_all(account));
    bed.desk.around().rights.extend([rights]);
    let (guest, exporter) = bed.stranger();
    let shown = person.shows_as(HelloFrom::Device(device), exporter);
    let (got, _) = bed.hello(&guest, &shown).await;
    assert_eq!(got.status(), Status::Ok, "{got:?}");
    let who = Who {
        account,
        member: person.member,
        device: Some(device),
    };
    (who, guest)
}
