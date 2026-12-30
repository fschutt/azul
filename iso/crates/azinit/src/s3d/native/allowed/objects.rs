//! What somebody who may can do with the objects of a space: read them, write them, take them away.
//!
//! An object is named by what it is ([`Lies`]): "the head", "the pack with this id". Where it lies in the store is worked
//! out here, from the account and the space of the right. So a handler that mixes up two spaces cannot be written.

use azlin_proto::raft::{ListPage, ObjectMeta, RaftRequest, RaftResponse};
use azlin_proto::units::ByteSize;
use azlin_regbase::{LeaderTime, SpaceId};
use azlin_wire::ids::ObjectName;
use azlin_wire::verbs::ObjectClass;
use bytes::Bytes;
use futures::Stream;
use tokio::sync::mpsc;

use super::{may, About, Allowed, By, Kind, NotDone, OfSpace, Said};
use crate::s3d::native::account::{Account, Writes};
use crate::s3d::native::answer::Refused;
use crate::s3d::native::commit::{version_of, Fate, Verdict};
use crate::s3d::native::mark::Mark;
use crate::s3d::native::names::{Bucket, Lies, Place, Shelf};
use crate::s3d::native::room::{Room, Used};
use crate::s3d::native::store::{Store, Way};
use crate::s3d::native::uploads::{Once, OnlyIf};
use crate::s3d::placed::BodyWritten;
use crate::s3d::NodeError;

/// A right with which objects are read.
pub trait Reads: Kind<Held = OfSpace> {
    /// Whether it reaches this object.
    fn reaches(about: &About, what: &Lies) -> bool;

    /// Whether the state of the account lets somebody with this right read.
    ///
    /// # Errors
    /// The account is closed or locked.
    fn lets_read(account: &Account) -> Result<(), Refused>;
}

impl Reads for may::Read {
    fn reaches(_: &About, _: &Lies) -> bool {
        true
    }

    fn lets_read(account: &Account) -> Result<(), Refused> {
        account.may_read()
    }
}

impl Reads for may::Open {
    /// Only the object in the header: a link opens that one, and whoever has the link must not get to the others.
    fn reaches(about: &About, what: &Lies) -> bool {
        match (about, what) {
            (About::Object(_, named), Lies::Object(wanted)) => named == wanted,
            (About::Object(_, _), Lies::Head) => false,
            (
                About::Account
                | About::Space(_)
                | About::Upload(_)
                | About::Request(_)
                | About::Link(_),
                _,
            ) => false,
        }
    }

    fn lets_read(account: &Account) -> Result<(), Refused> {
        account.may_read()
    }
}

/// Whoever changes something looks first at what is there. Whether the account takes the change is asked when it is made:
/// an account that is full takes a head, and no file.
macro_rules! reads_what_it_changes {
    ($($right:ident)+) => {
        $(impl Reads for may::$right {
            fn reaches(_: &About, _: &Lies) -> bool {
                true
            }

            fn lets_read(_: &Account) -> Result<(), Refused> {
                Ok(())
            }
        })+
    };
}

reads_what_it_changes!(Change Append Manage);

/// A right with which objects are written.
pub trait WritesObjects: Kind<Held = OfSpace> {
    /// Whether it may put something there.
    fn may_put(about: &About, what: &Lies) -> bool;
}

impl WritesObjects for may::Change {
    fn may_put(_: &About, _: &Lies) -> bool {
        true
    }
}

impl WritesObjects for may::Drop {
    /// Only into the file request whose address he has. He gets no way to the files of the space, not even to their names.
    fn may_put(about: &About, what: &Lies) -> bool {
        match (about, what) {
            (About::Request(his), Lies::Object(ObjectName::Drop { request, .. })) => his == request,
            (
                About::Request(_),
                Lies::Object(ObjectName::Pack { .. } | ObjectName::Repository { .. }) | Lies::Head,
            )
            | (
                About::Account
                | About::Space(_)
                | About::Object(_, _)
                | About::Upload(_)
                | About::Link(_),
                _,
            ) => false,
        }
    }
}

/// What became of an object that was to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removed {
    Now,
    /// There was none.
    NotThere,
}

impl<S: Store, R: Kind<Held = OfSpace>> Allowed<S, R> {
    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.held.space
    }

    fn place(&self, what: &Lies) -> Place {
        match what {
            Lies::Head => Place::head_in(&self.held.bucket, &self.held.space),
            Lies::Object(name) => Place::object_in(&self.held.bucket, &self.held.space, name),
        }
    }

    /// How much the account may hold after this write.
    ///
    /// # Errors
    /// The account takes no such write.
    pub fn room(&self, writes: Writes) -> Result<Room, Refused> {
        self.held.account.room(writes)
    }

    /// Whether the account lets anybody delete now.
    ///
    /// # Errors
    /// Its state does not.
    pub fn may_delete(&self) -> Result<(), Refused> {
        self.held.account.may_delete()
    }

    /// Until when nobody deletes anything in this account.
    #[must_use]
    pub const fn deletes_from(&self) -> Option<LeaderTime> {
        self.held.account.deletes_from()
    }

    /// Waits for a place among the bodies that move at the same time.
    ///
    /// # Errors
    /// There is none now, and another server may have one.
    pub async fn turn(&self, way: Way) -> Result<S::Turn, Refused> {
        let store = &self.inner.free.store;
        store
            .turn(&self.held.bucket, way)
            .await
            .ok_or(Refused::Busy)
    }

    /// Whose bytes an answer carries, and the place of the question. It counts until the last byte went out.
    ///
    /// # Errors
    /// The question has no place.
    pub fn leaves(self) -> Result<(Bucket, S::Seat), Refused> {
        let seat = self.seat.ok_or(Refused::NotReadable)?;
        Ok((self.held.bucket, seat))
    }
}

impl<S: Store, R: Reads> Allowed<S, R> {
    /// The row of an object. `None`: the metadata group has none. `doing` is for the log.
    ///
    /// # Errors
    /// The right does not reach it, the state of the account does not allow it, or it cannot be read now.
    pub async fn row(
        &self,
        what: &Lies,
        doing: &'static str,
    ) -> Result<Option<ObjectMeta>, Refused> {
        R::lets_read(&self.held.account)?;
        if !R::reaches(self.about(), what) {
            return Err(Refused::OutOfScope);
        }
        let row = self.inner.free.store.row(&self.place(what)).await;
        row.map_err(|why| Refused::by_store(&why, doing))
    }

    /// The bytes of an object from `from` up to and without `to`. Each piece was checked against its shards.
    pub fn bytes(
        &self,
        what: &Lies,
        row: &ObjectMeta,
        from: u64,
        to: u64,
    ) -> mpsc::Receiver<Result<Bytes, NodeError>> {
        let store = &self.inner.free.store;
        store.bytes(&self.place(what), row, from, to)
    }
}

impl<S: Store> Allowed<S, may::Read> {
    /// All objects of one class in the space: the way from a key back to a name.
    #[must_use]
    pub fn shelf(&self, class: ObjectClass) -> Shelf {
        Shelf::in_bucket(&self.held.bucket, &self.held.space, class)
    }

    /// The next objects of a class after a key, as the metadata group has them. There can be some among them that this
    /// protocol did not put there.
    ///
    /// # Errors
    /// See [`Allowed::row`].
    pub async fn page(
        &self,
        class: ObjectClass,
        after: Option<&str>,
        most: u32,
    ) -> Result<ListPage, Refused> {
        self.held.account.may_read()?;
        let shelf = self.shelf(class);
        let page = self.inner.free.store.page(&shelf, after, most).await;
        page.map_err(|why| Refused::by_store(&why, "listing objects"))
    }
}

impl<S: Store, R: WritesObjects> Allowed<S, R> {
    /// Whether the account has room for so many bytes more. The leader of the metadata group decides it when the object
    /// comes; this refuses before the client has sent its body.
    ///
    /// # Errors
    /// It has not, or what it has cannot be read now.
    pub async fn fits(&self, room: Room, bytes: ByteSize) -> Result<(), Refused> {
        let used = self.used().await?;
        if room.takes(used, bytes) {
            Ok(())
        } else {
            Err(full(room, used))
        }
    }

    /// The refusal of a full account, with the numbers that the client shows.
    pub async fn full(&self, room: Room) -> Refused {
        match self.used().await {
            Ok(used) => full(room, used),
            Err(refused) => refused,
        }
    }

    async fn used(&self) -> Result<Used, Refused> {
        let used = self.inner.free.store.used(&self.held.bucket).await;
        used.map_err(|why| Refused::by_store(&why, "reading what an account has"))
    }

    /// Writes `length` bytes to the disks. Nobody sees them before [`Allowed::commit`].
    ///
    /// # Errors
    /// They could not be written.
    pub async fn write<B>(&self, room: Room, length: u64, body: B) -> Result<BodyWritten, NodeError>
    where
        B: Stream<Item = Result<Bytes, NodeError>> + Unpin + Send,
    {
        let store = &self.inner.free.store;
        let quota = room.proposed();
        store.write(&self.held.bucket, quota, length, body).await
    }

    /// Counts bytes that came in for the account.
    pub fn charge(&self, bytes: ByteSize) {
        self.inner.free.charge(&self.held.bucket, bytes);
    }

    /// Gives up what was written and not committed.
    pub async fn forget(&self, written: &BodyWritten) {
        self.inner.free.forget(written).await;
    }

    /// Asks the metadata group to make `written` the object `what`, if `only_if` holds there.
    ///
    /// # Errors
    /// [`Refused::TooFew`]: it did not count, and it never will, because nothing was logged. Every other one: nobody knows
    /// whether it counted. Whoever asks the same again hears what became of it, and [`Allowed::settle`] decides it.
    pub async fn commit(
        &self,
        written: &BodyWritten,
        what: &Lies,
        mark: &Mark,
        only_if: &OnlyIf,
    ) -> Result<Verdict, Refused> {
        if !R::may_put(self.about(), what) {
            self.forget(written).await;
            return Ok(Verdict::NoRight(Refused::OutOfScope));
        }
        let object = ObjectMeta {
            size: written.size,
            etag: mark.to_string(),
            chunks: written.chunks.clone(),
            created_at: i64::try_from(self.inner.free.now().as_secs()).unwrap_or(i64::MAX),
            ..ObjectMeta::default()
        };
        let (if_match, if_nothing) = match only_if {
            OnlyIf::Always => (None, false),
            OnlyIf::Nothing => (None, true),
            OnlyIf::Mark(mark) => (Some(mark.clone()), false),
        };
        let place = self.place(what);
        let bucket = place.bucket().as_str().to_string();
        let key = place.key().to_string();
        let request = written.put_request(bucket, key, object, if_match, if_nothing);
        let said = match self.propose(request).await {
            Ok(said) => said,
            Err(NotDone::NoRight(refused)) => {
                self.forget(written).await;
                return Ok(Verdict::NoRight(refused));
            }
            Err(NotDone::Store(why)) => {
                return Err(Refused::by_store(&why, "committing an object"));
            }
        };
        let verdict = match said {
            RaftResponse::Written {
                version,
                last_modified,
                ..
            } => return version_of(version, last_modified).map(Verdict::Counts),
            RaftResponse::PreconditionFailed => Verdict::NotMet,
            RaftResponse::QuotaExceeded => Verdict::Full,
            RaftResponse::NoSuchSession => Verdict::NoUpload,
            other @ (RaftResponse::Ok
            | RaftResponse::Deleted { .. }
            | RaftResponse::NotFound
            | RaftResponse::NoSuchUpload
            | RaftResponse::InvalidPart
            | RaftResponse::EntityTooSmall
            | RaftResponse::Restored { .. }
            | RaftResponse::Purged { .. }
            | RaftResponse::PurgedPage { .. }
            | RaftResponse::RestoredPage { .. }
            | RaftResponse::Batch(_)
            | RaftResponse::Registry { .. }
            // `propose` has answered it already
            | RaftResponse::RightGone
            | RaftResponse::Error(_)) => {
                log::error!(target: "azlin::native", "azlin/1: the metadata group answered a commit with {other:?}");
                return Err(Refused::NotReadable);
            }
        };
        if written.session.is_none() {
            // a session ends with its commit; pieces without one have nobody else who clears them away
            self.forget(written).await;
        }
        Ok(verdict)
    }

    /// Ends an upload whose commit was asked for, and says whether that commit counted.
    ///
    /// # Errors
    /// The metadata group does not answer now.
    pub async fn settle(
        &self,
        written: &BodyWritten,
        what: &Lies,
        mark: &Mark,
    ) -> Result<Fate, Refused> {
        settle(&*self.inner.free.store, written, &self.place(what), mark).await
    }

    /// What a commit asks for, with the place that it is for. An upload keeps it, so that whoever cancels it finds the
    /// object again.
    #[must_use]
    pub fn once(&self, name: ObjectName, only_if: OnlyIf) -> Once {
        Once {
            place: Place::object_in(&self.held.bucket, &self.held.space, &name),
            name,
            only_if,
        }
    }
}

impl<S: Store> Allowed<S, may::OwnUpload> {
    /// Ends his upload whose commit was asked for, and says whether that commit counted.
    ///
    /// # Errors
    /// The metadata group does not answer now.
    pub async fn settle_upload(
        &self,
        written: &BodyWritten,
        once: &Once,
        mark: &Mark,
    ) -> Result<Fate, Refused> {
        settle(&*self.inner.free.store, written, &once.place, mark).await
    }
}

impl<S: Store> Allowed<S, may::Change> {
    /// Takes an object away.
    ///
    /// # Errors
    /// The state of the account does not allow it, the right has ended, or nobody knows whether it went.
    pub async fn delete(&self, name: ObjectName) -> Result<Removed, NotDone> {
        self.may_delete().map_err(NotDone::NoRight)?;
        if self.deletes_from().is_some() {
            return Err(NotDone::NoRight(Refused::ReadOnly));
        }
        let place = self.place(&Lies::Object(name));
        let request = RaftRequest::Delete {
            bucket: place.bucket().as_str().to_string(),
            key: place.key().to_string(),
            at: i64::try_from(self.inner.free.now().as_secs()).unwrap_or(i64::MAX),
            if_match: None,
        };
        match self.propose(request).await? {
            RaftResponse::Deleted { existed: true } => Ok(Removed::Now),
            RaftResponse::Deleted { existed: false } | RaftResponse::NotFound => {
                Ok(Removed::NotThere)
            }
            other => {
                let why = format!("the metadata group answered a delete with {other:?}");
                Err(NotDone::Store(NodeError::Internal(why)))
            }
        }
    }
}

/// The session ends first. After that the commit cannot count any more, so what stands there now is the answer for good.
/// In the other order a commit that was still on its way could count after the look.
///
/// An error is never [`Refused::TooFew`]: the commit before this may count.
async fn settle<S: Store>(
    store: &S,
    written: &BodyWritten,
    place: &Place,
    mark: &Mark,
) -> Result<Fate, Refused> {
    if let Some(session) = written.session {
        let end = RaftRequest::SessionAbort { session, at: 0 };
        // it clears away what this server wrote, and that needs no right of anybody
        let ended = store.propose(By::OwnWork, end).await;
        let ended =
            ended.map_err(|why| Refused::by_store(&why, "ending an upload").after_a_step())?;
        match ended {
            Said::Done(_) => {}
            Said::RightGone => return Err(Refused::NotNow),
        }
    }
    let row = store.row(place).await;
    let row = row.map_err(|why| Refused::by_store(&why, "looking for an object").after_a_step())?;
    match row {
        Some(row) if row.etag == mark.to_string() => {
            version_of(row.version, row.created_at).map(Fate::Counted)
        }
        Some(_) | None => {
            if written.session.is_none() {
                store.forget(written).await;
            }
            Ok(Fate::Never)
        }
    }
}

fn full(room: Room, used: Used) -> Refused {
    Refused::Full {
        used: used.all(),
        limit: room.plan().get(),
    }
}
