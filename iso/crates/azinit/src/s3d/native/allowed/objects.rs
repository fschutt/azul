//! What somebody who may can do with the objects of a space: read them, write them, take them away.
//!
//! An object is named by its [`ObjectName`]: "the pack with this id". Where it lies in the store is worked out here, from
//! the account and the space of the right. So a handler that mixes up two spaces cannot be written.

use azlin_known::Read;
use azlin_proto::raft::{ObjectMeta, RaftRequest, RaftResponse};
use azlin_proto::units::ByteSize;
use azlin_regbase::{AccountId, SpaceId};
use azlin_registry::dispatch::requests::{
    NotTaken, RequestsCmd, RequestsReply, Upload as IntoRequest,
};
use azlin_registry::dispatch::sync::{read, NoSync};
use azlin_registry::dispatch::{Answer, Command};
use azlin_registry::restore::coming::{all_back, ComesBack};
use azlin_registry::restore::ReadBy;
use azlin_registry::sync_rows::{ObjectAt, ObjectFact, ObjectSeen};
use azlin_registry::{RegistryRead, StoreError};
use azlin_wire::ids::{Again, ObjectName};
use azlin_wire::values::WhyNotKnown;
use azlin_wire::verbs::{Listed, ObjectClass, ObjectHealth, Rest, WhichObjects};
use bytes::Bytes;
use futures::Stream;
use tokio::sync::mpsc;

use super::{may, About, Allowed, Asker, By, Kind, NotDone, OfSpace, Part, Reach, Said};
use crate::s3d::meta::registry::order;
use crate::s3d::meta::registry::row::RowSays;
use crate::s3d::native::account::{Account, Writes};
use crate::s3d::native::answer::Refused;
use crate::s3d::native::commit::{time_of, Fate, Verdict};
use crate::s3d::native::limits::Share;
use crate::s3d::native::listed::PAGE;
use crate::s3d::native::mark::{Holds, Mark};
use crate::s3d::native::names::{Place, Shelf};
use crate::s3d::native::room::{Room, Used};
use crate::s3d::native::store::{Store, Way};
use crate::s3d::native::uploads::Once;
use crate::s3d::placed::BodyWritten;
use crate::s3d::stored::{Stored, Wanted};
use crate::s3d::NodeError;

/// An object that somebody may read, or the part of it that he may. Only [`Allowed::row`] makes one, so the bytes of an
/// object are reached by nobody whose right does not reach it.
#[derive(Debug, Clone)]
pub struct Readable {
    place: Place,
    object: ObjectMeta,
    /// The part that the header names. `None`: all of it.
    part: Option<Part>,
}

impl Readable {
    #[must_use]
    pub const fn object(&self) -> &ObjectMeta {
        &self.object
    }

    /// Whether the bytes from `from` up to and without `to` lie in the part. A link to three pages of a document opens
    /// these and not what lies beside them.
    fn has(&self, from: u64, to: u64) -> bool {
        let (begins, ends) = match self.part {
            None => (0, None),
            Some(Part { from, much }) => {
                let from = from.get();
                (from, much.map(|much| from.saturating_add(much.get())))
            }
        };
        from >= begins && ends.is_none_or(|ends| to <= ends)
    }
}

/// A right with which objects are read.
pub trait Reads: Kind<Held = OfSpace> {
    /// Whether it reaches this object.
    fn reaches(about: &About, what: &ObjectName) -> bool;

    /// Whether the state of the account lets somebody with this right read.
    ///
    /// # Errors
    /// The account is closed or locked.
    fn lets_read(account: &Account) -> Result<(), Refused>;
}

/// Whether a right about this lets somebody at the files of a space. The owners of an account read the member list and the
/// log of the orders also of a space in which they are not: so they can take somebody out of it. They get no file with it,
/// and not the name of one.
const fn gives_files(about: &About) -> bool {
    match about {
        About::Members(_) | About::Orders(_) => false,
        About::Account
        | About::Space(_)
        | About::Object(_, _)
        | About::Part(_, _, _)
        | About::Log(_, _)
        | About::NewSpace(_)
        | About::Upload(_)
        | About::Request(_)
        | About::Link(_)
        | About::Invitation { .. }
        | About::NewAccount { .. } => true,
    }
}

/// Whether a right about this lets somebody at this file. A question about one file gives that one alone: a link opens a
/// document, and whoever has the link must not get to the others.
fn gives(about: &About, what: &ObjectName) -> bool {
    match about {
        About::Object(_, named) | About::Part(_, named, _) => named == what,
        About::Account
        | About::Space(_)
        | About::Log(_, _)
        | About::Members(_)
        | About::Orders(_)
        | About::NewSpace(_)
        | About::Upload(_)
        | About::Request(_)
        | About::Link(_)
        | About::Invitation { .. }
        | About::NewAccount { .. } => gives_files(about),
    }
}

impl Reads for may::Read {
    fn reaches(about: &About, what: &ObjectName) -> bool {
        gives(about, what)
    }

    fn lets_read(account: &Account) -> Result<(), Refused> {
        account.may_read()
    }
}

impl Reads for may::Open {
    /// Only the object in the header: a link opens that one, and nothing else of the space.
    fn reaches(about: &About, what: &ObjectName) -> bool {
        match about {
            About::Object(_, _) | About::Part(_, _, _) => gives(about, what),
            About::Account
            | About::Space(_)
            | About::Log(_, _)
            | About::Members(_)
            | About::Orders(_)
            | About::NewSpace(_)
            | About::Upload(_)
            | About::Request(_)
            | About::Link(_)
            | About::Invitation { .. }
            | About::NewAccount { .. } => false,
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
            fn reaches(about: &About, what: &ObjectName) -> bool {
                gives(about, what)
            }

            fn lets_read(_: &Account) -> Result<(), Refused> {
                Ok(())
            }
        })+
    };
}

reads_what_it_changes!(Change Append Manage);

/// Where a file came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameFrom {
    /// Somebody of the space put it there.
    TheSpace,
    /// It came in through a file request, and nobody has taken it into the space yet.
    ARequest,
}

impl CameFrom {
    const fn named(what: &ObjectName) -> CameFrom {
        match what {
            ObjectName::Pack { .. } | ObjectName::Repository { .. } => CameFrom::TheSpace,
            ObjectName::Drop { .. } => CameFrom::ARequest,
        }
    }

    const fn of(class: ObjectClass) -> CameFrom {
        match class {
            ObjectClass::Pack | ObjectClass::Repository | ObjectClass::Records => {
                CameFrom::TheSpace
            }
            ObjectClass::Drop => CameFrom::ARequest,
        }
    }
}

/// A right with which somebody gets files as the answer: their bytes, or a list of them.
///
/// ```text
///  a tenant sends his papers to a request of the space "office"
///    Anna changes the space       she sees the papers, and takes them in
///    Bob only reads the space     he sees them from then on, as files of the space
/// ```
pub trait Shows: Reads {
    fn shows(from: CameFrom) -> bool;
}

/// A right that shows the files of the space, and nothing that lies in a request.
macro_rules! shows_the_space {
    ($($right:ident)+) => {
        $(impl Shows for may::$right {
            fn shows(from: CameFrom) -> bool {
                match from {
                    CameFrom::TheSpace => true,
                    CameFrom::ARequest => false,
                }
            }
        })+
    };
}

shows_the_space!(Read Open);

impl Shows for may::Change {
    fn shows(from: CameFrom) -> bool {
        match from {
            CameFrom::TheSpace | CameFrom::ARequest => true,
        }
    }
}

/// A right with which objects are written.
pub trait WritesObjects: Kind<Held = OfSpace> {
    /// Whether it may put something there.
    fn may_put(about: &About, what: &ObjectName) -> bool;
}

impl WritesObjects for may::Change {
    fn may_put(about: &About, what: &ObjectName) -> bool {
        gives(about, what)
    }
}

impl WritesObjects for may::Drop {
    /// Only into the file request whose address he has. He gets no way to the files of the space, not even to their names.
    fn may_put(about: &About, what: &ObjectName) -> bool {
        match (about, what) {
            (About::Request(his), ObjectName::Drop { request, .. }) => his == request,
            (About::Request(_), ObjectName::Pack { .. } | ObjectName::Repository { .. })
            | (
                About::Account
                | About::Space(_)
                | About::Object(_, _)
                | About::Part(_, _, _)
                | About::Log(_, _)
                | About::Members(_)
                | About::Orders(_)
                | About::NewSpace(_)
                | About::Upload(_)
                | About::Link(_)
                | About::Invitation { .. }
                | About::NewAccount { .. },
                _,
            ) => false,
        }
    }
}

impl<S: Store, R: Kind<Held = OfSpace>> Allowed<S, R> {
    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.held.space
    }

    /// The account that has the space. It is the one that the registry names, and not always the one of the person: a
    /// guest has another one.
    #[must_use]
    pub const fn account(&self) -> AccountId {
        self.held.owner
    }

    fn place(&self, what: &ObjectName) -> Place {
        Place::object_in(&self.held.bucket, &self.held.space, what)
    }

    /// An object has a mark that this door does not write, so nobody can say what it is.
    pub fn not_ours(&self) {
        self.told().not_ours.say(|| {
            log::error!(target: "azlin::native", "azlin/1: an object is there that this door did not write");
        });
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

    /// Waits for a place among the bodies that move at the same time, for one of `size`.
    ///
    /// # Errors
    /// There is none now, and another server may have one.
    pub async fn turn(&self, way: Way, size: ByteSize) -> Result<S::Turn, Refused> {
        let share = self.share.as_ref().ok_or(Refused::NotReadable)?;
        let store = &self.inner.free.store;
        store.turn(share, way, size).await.ok_or(Refused::Busy)
    }

    /// For whom the bytes of an answer count, and the place of the question. It counts until the last byte went out.
    ///
    /// # Errors
    /// The question has no place.
    pub fn leaves(self) -> Result<(Share, S::Seat), Refused> {
        match (self.share, self.seat) {
            (Some(share), Some(seat)) => Ok((share, seat)),
            (None, _) | (_, None) => Err(Refused::NotReadable),
        }
    }
}

impl<S: Store, R: Reads> Allowed<S, R> {
    /// An object and its row. `None`: the metadata group has none. `doing` is for the log.
    ///
    /// # Errors
    /// The right does not reach it, the state of the account does not allow it, or it cannot be read now.
    pub async fn row(
        &self,
        what: &ObjectName,
        doing: &'static str,
    ) -> Result<Option<Readable>, Refused> {
        self.lets_read()?;
        if !R::reaches(self.about(), what) {
            return Err(Refused::OutOfScope);
        }
        let place = self.place(what);
        let row = self.newest(&place, doing).await?;
        let part = match self.about() {
            About::Part(_, _, part) => Some(*part),
            About::Object(_, _)
            | About::Account
            | About::Space(_)
            | About::Log(_, _)
            | About::Members(_)
            | About::Orders(_)
            | About::NewSpace(_)
            | About::Upload(_)
            | About::Request(_)
            | About::Link(_)
            | About::Invitation { .. }
            | About::NewAccount { .. } => None,
        };
        Ok(row.map(|object| Readable {
            place,
            object,
            part,
        }))
    }

    /// Whether the state of the account lets somebody with this right read.
    ///
    /// # Errors
    /// The account is closed or locked.
    pub fn lets_read(&self) -> Result<(), Refused> {
        R::lets_read(&self.held.account)
    }

    /// The row that the leader of the metadata group has. When he says that the right is gone, this server reads as far as he has, looks again,
    /// and says what it finds.
    async fn newest(
        &self,
        place: &Place,
        doing: &'static str,
    ) -> Result<Option<ObjectMeta>, Refused> {
        let row = self.inner.free.store.row_for(&self.whether, place).await;
        match row.map_err(|why| Refused::by_store(&why, doing))? {
            RowSays::There(row) => return Ok(Some(*row)),
            RowSays::NotThere => return Ok(None),
            RowSays::StillComing => return Err(NoSync::OnTheWay.into()),
            RowSays::RightGone => {}
        }
        self.catch_up().await?;
        self.still().await?;
        // he may again: somebody gave him the right back in this moment
        Err(Refused::NotNow)
    }

    /// The bytes of an object from `from` up to and without `to`. Each piece was checked against its shards.
    ///
    /// # Errors
    /// They are not in the part that the header of the question names.
    pub fn bytes(
        &self,
        what: &Readable,
        from: u64,
        to: u64,
    ) -> Result<mpsc::Receiver<Result<Bytes, NodeError>>, Refused> {
        if !what.has(from, to) {
            return Err(Refused::OutOfScope);
        }
        let store = &self.inner.free.store;
        Ok(store.bytes(&what.place, &what.object, from, to))
    }
}

impl<S: Store> Allowed<S, may::Read> {
    /// Whether the state of the account lets him see who is in the space.
    ///
    /// The devices of the account always may. Bob is taken out of a locked account too, and whoever does it needs the newest entry of the list for
    /// that. A guest or an app reads the list as long as it reads the files.
    ///
    /// # Errors
    /// The account is closed or locked, and this is no device of it.
    pub fn lets_see_people(&self) -> Result<(), Refused> {
        match self.who() {
            Some(who) if who.account == self.held.owner && who.device.is_some() => Ok(()),
            Some(_) | None => self.lets_read(),
        }
    }

    /// Whether an object is whole, as far as the servers can say now.
    pub async fn health(&self, what: &Readable) -> ObjectHealth {
        let Some(mark) = Mark::parse(&what.object.etag) else {
            self.not_ours();
            let why = WhyNotKnown::Unreadable;
            return ObjectHealth::NotKnown { why };
        };
        let object = Wanted {
            place: what.place.clone(),
            mark,
        };
        let not_now = ObjectHealth::NotKnown {
            why: WhyNotKnown::NoAnswer,
        };
        match self.inner.free.store.health(&object).await {
            // while a storage comes back from a copy, the pieces that nobody has now can still come
            Ok(ObjectHealth::Lost) => match self.comes_back().await {
                Ok(ComesBack::Whole) => ObjectHealth::Lost,
                Ok(ComesBack::StillComing) | Err(_) => not_now,
            },
            Ok(health) => health,
            Err(why) => {
                log::info!(target: "azlin::native", "azlin/1: the servers cannot say now whether an object is whole: {why}");
                not_now
            }
        }
    }
}

impl<S: Store, R: Reads> Allowed<S, R> {
    /// Whether the files of the space are all there again, when the storage was brought back from a copy.
    async fn comes_back(&self) -> Result<ComesBack, Refused> {
        let (account, space) = (self.held.owner, self.held.space);
        self.look(move |rows| all_back(rows, &account, &space))
            .await
    }
}

impl<S: Store> Allowed<S, may::Open> {
    /// How much of the record of a restore whoever asks may see. How far the team log of the account goes is the business of
    /// its people alone: a guest, an app and somebody with a link get the record without that line.
    #[must_use]
    pub fn reads_restores_as(&self) -> ReadBy {
        match &self.whether.asker {
            Asker::Known(known) if known.who.account == self.held.owner => match &known.reach {
                Reach::AllOfThePerson => ReadBy::Team,
                Reach::Only(_) => ReadBy::Guest,
            },
            Asker::Known(_) | Asker::Stranger | Asker::OtherNode => ReadBy::Guest,
        }
    }
}

/// Which objects of a space somebody wants to have in a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sought {
    pub class: ObjectClass,
    pub which: WhichObjects,
}

/// The names of one page that belong into the list, each with what the registry says about it. An object that somebody had
/// erased is in no list.
fn listed_of(
    rows: &dyn RegistryRead,
    names: Vec<ObjectAt>,
    which: WhichObjects,
) -> Result<Vec<Listed>, StoreError> {
    let mut list = Vec::new();
    for at in names {
        // it can have changed since the page was read, and then the newer word counts
        let Some(fact) = rows.object(&at)? else {
            continue;
        };
        let wanted = match (which, &fact.seen) {
            (WhichObjects::There, ObjectSeen::There) => true,
            (WhichObjects::Hidden, ObjectSeen::Hidden { .. }) => !read::is_erased(rows, &at)?,
            (WhichObjects::There, ObjectSeen::Hidden { .. })
            | (WhichObjects::Hidden, ObjectSeen::There) => false,
        };
        if wanted {
            list.push(read::listed(rows, &at, &fact)?);
        }
    }
    Ok(list)
}

impl<S: Store, R: Shows> Allowed<S, R> {
    /// Whether an object belongs into the list. A pack of records lies among the other packs, and only its mark says what it
    /// is. What this door did not write is left out.
    fn seeks(&self, sought: Sought, mark: &str) -> bool {
        match Mark::parse(mark) {
            Some(mark) => mark.holds == Holds::of(sought.class),
            None => {
                self.not_ours();
                false
            }
        }
    }

    /// Whether files that came from there may be the answer.
    ///
    /// [`Allowed::lets_read`] is not enough for that: whoever changes something looks at what is there also in an account whose files nobody gets
    /// any more.
    fn may_show(&self, from: CameFrom) -> Result<(), Refused> {
        self.held.account.may_read()?;
        if R::shows(from) {
            Ok(())
        } else {
            Err(Refused::OutOfScope)
        }
    }

    /// An object for whoever wants its bytes. `None`: the metadata group has none.
    ///
    /// # Errors
    /// See [`Allowed::row`]. Or it lies in a request, and his right is only to read the space.
    pub async fn shown(&self, what: &ObjectName) -> Result<Option<Readable>, Refused> {
        self.may_show(CameFrom::named(what))?;
        self.row(what, "looking for an object").await
    }

    /// The next `most` objects behind a name, in the order of the names, and whether there are more.
    ///
    /// The list has everything that was done before the question came: a program looks here what is left to clear away, and an
    /// object that is missing in the list would stay for ever.
    ///
    /// # Errors
    /// See [`Allowed::shown`].
    pub async fn list(
        &self,
        sought: Sought,
        after: Option<&ObjectName>,
        most: usize,
    ) -> Result<(Vec<Listed>, Rest), Refused> {
        self.may_show(CameFrom::of(sought.class))?;
        if !gives_files(self.about()) {
            return Err(Refused::OutOfScope);
        }
        self.catch_up().await?;
        match self.comes_back().await? {
            ComesBack::Whole => {}
            // a list says of each file that is not in it that it is gone
            ComesBack::StillComing => return Err(NoSync::OnTheWay.into()),
        }
        let shelf = Shelf::in_bucket(&self.held.bucket, &self.held.space, sought.class);
        let mut after = after.map(|name| shelf.key(name));
        let mut list = Vec::new();
        loop {
            let page = self.inner.free.store.page(&shelf, sought.which, after);
            let page = page.await;
            let page = page.map_err(|why| Refused::by_store(&why, "listing objects"))?;
            let ends = page.len() < PAGE as usize;
            after = page.last().map(|row| row.key.clone());
            let names = page.iter().filter(|row| self.seeks(sought, &row.mark));
            let names = names.filter_map(|row| shelf.name(&row.key));
            let names = names.map(|name| ObjectAt {
                account: self.held.owner,
                space: self.held.space,
                name,
            });
            let names: Vec<ObjectAt> = names.collect();
            let more = self.look(move |rows| listed_of(rows, names, sought.which));
            list.extend(more.await?);
            if list.len() > most {
                list.truncate(most);
                return Ok((list, Rest::More));
            }
            if ends {
                return Ok((list, Rest::End));
            }
        }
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

    /// What the account has now. While a body came, other devices of the account have sent theirs.
    async fn used(&self) -> Result<Used, Refused> {
        match self.inner.free.store.account(&self.held.owner).await {
            Read::Known(account) => Ok(account.used()),
            Read::NotThere => Err(Refused::Busy),
            Read::NotKnown(_) => Err(Refused::NotReadable),
        }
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

    /// Counts bytes that came in.
    pub fn charge(&self, bytes: ByteSize) {
        if let Some(share) = &self.share {
            self.inner.free.charge(share, bytes);
        }
    }

    /// Gives up what was written and not committed.
    pub async fn forget(&self, written: &BodyWritten) {
        self.inner.free.forget(written).await;
    }

    /// Asks the metadata group to make `written` the object `what`. An object never changes: when the name is taken, the
    /// answer says whether the same bytes are there.
    ///
    /// # Errors
    /// [`Refused::TooFew`]: it did not count, and it never will, because nothing was logged. Every other one: nobody knows
    /// whether it counted. Whoever asks the same again hears what became of it, and [`Allowed::settle`] decides it.
    pub async fn commit(
        &self,
        written: &BodyWritten,
        what: &ObjectName,
        mark: &Mark,
    ) -> Result<Verdict, Refused> {
        if !R::may_put(self.about(), what) {
            self.forget(written).await;
            return Ok(Verdict::NoRight(Refused::OutOfScope));
        }
        let said = match self.propose(self.put(written, what, mark)).await {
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
            RaftResponse::Written { last_modified, .. } => {
                let (again, time) = (Again::Now, time_of(last_modified));
                return Ok(Verdict::Counts { again, time });
            }
            RaftResponse::PreconditionFailed => self.there(what, mark).await?,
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

    /// The change that makes `written` the object `what`, when nobody has the name.
    fn put(&self, written: &BodyWritten, what: &ObjectName, mark: &Mark) -> RaftRequest {
        let object = ObjectMeta {
            size: written.size,
            etag: mark.to_string(),
            chunks: written.chunks.clone(),
            created_at: i64::try_from(self.inner.free.now().as_secs()).unwrap_or(i64::MAX),
            ..ObjectMeta::default()
        };
        let place = self.place(what);
        let bucket = place.bucket().as_str().to_string();
        let key = place.key().to_string();
        let only_if_nothing = true;
        let put = written.put_request(bucket, key, object, None, only_if_nothing);
        // A deleted object is hidden for some days. While it is, its name is taken: with a second one beside it, the end
        // of its time would take the wrong one away.
        RaftRequest::PutIfAbsent {
            inner: Box::new(put),
        }
    }

    /// The name is taken: whether by the same bytes, and whether they can be read.
    async fn there(&self, what: &ObjectName, mark: &Mark) -> Result<Verdict, Refused> {
        let row = self.inner.free.store.row(&self.place(what)).await;
        let row = row.map_err(|why| Refused::by_store(&why, "looking for an object"))?;
        let Some(row) = row else {
            return self.hidden(what, mark).await;
        };
        match Mark::parse(&row.etag) {
            Some(there) if there.hash == mark.hash => Ok(Verdict::Counts {
                again: Again::Already,
                time: time_of(row.created_at),
            }),
            Some(there) => Ok(Verdict::OtherBytes(there.hash)),
            None => {
                self.not_ours();
                Err(Refused::NotReadable)
            }
        }
    }

    /// The name is taken and nobody can read the object: somebody has deleted it.
    async fn hidden(&self, what: &ObjectName, mark: &Mark) -> Result<Verdict, Refused> {
        let at = ObjectAt {
            account: self.held.owner,
            space: self.held.space,
            name: what.clone(),
        };
        let fact = self.look(move |rows| rows.object(&at)).await?;
        match fact {
            Some(ObjectFact { hash, .. }) if hash != mark.hash => Ok(Verdict::OtherBytes(hash)),
            Some(ObjectFact {
                seen: ObjectSeen::Hidden { .. },
                ..
            }) => Ok(Verdict::Hidden),
            // It came back, or its time ended, between the two looks. Or this server has not read of the deletion yet.
            // The client asks once more and hears which of them it is.
            Some(ObjectFact {
                seen: ObjectSeen::There,
                ..
            })
            | None => Err(Refused::NotNow),
        }
    }

    /// What the servers have of an object whose commit counted, and their receipts.
    ///
    /// # Errors
    /// Nobody can tell now. The object is there all the same.
    pub async fn stored(&self, what: &ObjectName, mark: &Mark) -> Result<Stored, Refused> {
        let object = Wanted {
            place: self.place(what),
            mark: *mark,
        };
        let stored = self.inner.free.store.stored(&object).await;
        stored.map_err(|why| {
            Refused::by_store(&why, "asking the servers for their receipts").after_a_step()
        })
    }

    /// Ends an upload whose commit was asked for, and says whether that commit counted.
    ///
    /// # Errors
    /// The metadata group does not answer now.
    pub async fn settle(
        &self,
        written: &BodyWritten,
        what: &ObjectName,
        mark: &Mark,
    ) -> Result<Fate, Refused> {
        settle(&*self.inner.free.store, written, &self.place(what), mark).await
    }

    /// What a commit asks for, with the place that it is for. An upload keeps it, so that whoever cancels it finds the
    /// object again.
    #[must_use]
    pub fn once(&self, name: ObjectName) -> Once {
        Once {
            place: self.place(&name),
            name,
        }
    }
}

/// What the metadata group says to a file that comes into a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakenIn {
    /// It is there, and the request counts it.
    Now,
    /// The request does not take it.
    Refused(NotTaken),
    /// The account has no room for it.
    Full,
}

impl<S: Store> Allowed<S, may::Drop> {
    /// Asks the metadata group to take a file into its request. The row of the file, the count of the request and the bytes are written in one step,
    /// so no file lies there that its request does not count, and of two senders at the same moment one gets the last place.
    ///
    /// The bytes of a file that is not taken are given up.
    ///
    /// # Errors
    /// [`Refused::TooFew`]: it is not there, and never will be. Every other one: nobody knows. Whoever sends the same file again hears what became of
    /// it.
    pub async fn take_in(
        &self,
        written: &BodyWritten,
        file: IntoRequest,
        mark: &Mark,
    ) -> Result<TakenIn, Refused> {
        let sent = file.coming.sent;
        let what = ObjectName::Drop {
            request: sent.request,
            drop: sent.drop,
        };
        if !may::Drop::may_put(self.about(), &what) || file.account != self.account() {
            self.forget(written).await;
            return Err(Refused::OutOfScope);
        }
        let order = Command::Requests(RequestsCmd::Upload(file));
        let both = order::request_with(&order, self.put(written, &what, mark));
        let said = match self.propose(both).await {
            Ok(said) => said,
            Err(NotDone::NoRight(refused)) => {
                self.forget(written).await;
                return Err(refused);
            }
            Err(NotDone::Store(why)) => {
                let refused = Refused::by_store(&why, "taking a file into a request");
                return self.unheard(written, &what, mark, refused).await;
            }
        };
        let taken = match said {
            RaftResponse::Registry { .. } => match order::answer(said) {
                Ok(Answer::Requests(RequestsReply::Taken)) => return Ok(TakenIn::Now),
                Ok(Answer::Requests(RequestsReply::Refused(why))) => Ok(TakenIn::Refused(why)),
                Ok(other) => Err(order::another(&other)),
                Err(why) => Err(why.into()),
            },
            // the request would have taken it, and the change of the objects did not go: then neither of the two is done
            RaftResponse::QuotaExceeded => Ok(TakenIn::Full),
            RaftResponse::NoSuchSession => Err(Refused::NotNow),
            other @ (RaftResponse::PreconditionFailed
            | RaftResponse::Written { .. }
            | RaftResponse::Ok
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
            // `propose` has answered it already
            | RaftResponse::RightGone
            | RaftResponse::Error(_)) => {
                log::error!(target: "azlin::native", "azlin/1: the metadata group answered a file for a request with {other:?}");
                Err(Refused::NotReadable)
            }
        };
        self.forget(written).await;
        taken
    }

    /// Nobody heard whether the file was taken.
    async fn unheard(
        &self,
        written: &BodyWritten,
        what: &ObjectName,
        mark: &Mark,
        refused: Refused,
    ) -> Result<TakenIn, Refused> {
        if refused == Refused::TooFew {
            self.forget(written).await;
            return Err(refused);
        }
        if written.session.is_none() {
            // The order can still come through, and then these are the bytes of the file.
            return Err(refused);
        }
        match self.settle(written, what, mark).await? {
            Fate::Counted(_) => Ok(TakenIn::Now),
            Fate::Never => Err(refused),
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
        // an object never changes, so the same mark is this very object, whoever sent it
        Some(row) if row.etag == mark.to_string() => Ok(Fate::Counted(time_of(row.created_at))),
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
