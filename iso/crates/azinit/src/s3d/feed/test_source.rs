//! A `meta.db` of a test, what the tests write into it, and the feed that reads it.

use std::sync::Arc;

use azlin_proto::raft::RaftRequest;
use azlin_regbase::{AccountId, LogIndex, SpaceId};
use azlin_registry::events::{Audience, DerivedEvent, EventKind, EventSubject};
use azlin_wire::ids::{DropId, HeadHash, HeadNumber, ObjectName, RequestId, UploadId};
use rusqlite::params;

use super::rows::{self, Page, Round, Since, Wanted};
use super::source::{Coming, Source};
use crate::s3d::meta::db::{MetaDb, MetaError};
use crate::s3d::native::mark::Mark;
use crate::s3d::native::names::Place;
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

    /// The group is founded with this id.
    pub(crate) fn found(&self, id: &str) {
        self.0.apply(&RaftRequest::FoundGroup { id: id.into() });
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

    fn puts(&self, place: &Place, mark: &str) -> LogIndex {
        let index = self.entry();
        let version = i64::try_from(index.get()).unwrap();
        let (bucket, key) = (place.bucket().as_str(), place.key());
        self.0.with_db(|db| {
            let old = "update objects set deleted_at = 1 where bucket = ?1 and key = ?2 and deleted_at is null";
            db.conn.execute(old, params![bucket, key]).unwrap();
            let new = "insert into objects(bucket, key, version, size, etag, created_at, chunks) values(?1, ?2, ?3, 1, ?4, 0, x'')";
            db.conn.execute(new, params![bucket, key, version, mark]).unwrap();
        });
        index
    }

    /// Somebody gives a space its next head.
    pub(crate) fn head(&self, owner: AccountId, space: SpaceId, number: u64) -> LogIndex {
        let mark = Mark::Head {
            number: HeadNumber::new(number).unwrap(),
            hash: HeadHash::from_bytes([7; 48]),
        };
        self.puts(&Place::head(&owner, &space), &mark.to_string())
    }

    /// Somebody sends an object that is no head.
    pub(crate) fn object(
        &self,
        owner: AccountId,
        space: SpaceId,
        name: &ObjectName,
    ) -> LogIndex {
        let mark = Mark::Pack {
            hash: azlin_content::pack::pack_name(b"a pack"),
            upload: UploadId::from_bytes([3; 16]),
        };
        let place = Place::object(&owner, &space, name);
        self.puts(&place, &mark.to_string())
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
        self.read(|db, _| rows::heads(db, &spaces))
    }
}
