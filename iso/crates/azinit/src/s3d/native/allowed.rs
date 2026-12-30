//! That somebody may do what he asks for, as a value. Whoever has none reaches nothing: the calls of the store hang on it.
//!
//! ```text
//!  header ──► enter ──► Allowed<S, may::Change> ──► the handler ──► row, write, commit, delete
//!                │
//!                └────► a refusal. The body of the question was not read yet
//! ```
//!
//! The header says which right a question needs, and `verbs.rs` calls [`Inner::enter`] before the handler. So a handler
//! cannot forget the check, and it cannot ask for less than the message says. What it gets depends on the right:
//!
//! | right | what the value can do |
//! |---|---|
//! | [`may::Read`] | read the objects of one space ([`objects`]) |
//! | [`may::Open`] | read one object, the one in the header |
//! | [`may::Change`] | read, write and delete in one space |
//! | [`may::Drop`] | write into one file request, and read nothing |
//! | [`may::Signed`] | [`Allowed::take`] an entry that somebody signed, and write nothing else |
//! | the others | read rows of the registry, and give the orders that [`orders::Order`] lists for the right |
//!
//! No call of it takes an account or a space: they are in the value. What needs no right, for example the signed map, is
//! in [`Free`].
//!
//! # A new message
//!
//! Three things, two of them in the file of its handler. What it is about comes from its header:
//!
//! ```ignore
//! impl Asked for LinkList {
//!     fn about(&self) -> About {
//!         About::Space(self.space)
//!     }
//! }
//! ```
//!
//! The handler names the right that it was given, and does not compile with a call that this right does not have:
//!
//! ```ignore
//! pub async fn link_list<S: Store>(
//!     allowed: Allowed<S, may::Read>,
//!     ask: LinkList,
//! ) -> Result<Reply<S>, Refused> {
//!     let space = allowed.space();
//!     let links = allowed.look(move |rows| links_of(rows, &space)).await?;
//!     Reply::bytes(LinkListAnswer {}, written(links)?)
//! }
//! ```
//!
//! And a line in `verbs.rs`. `enter` finds out from the handler which right it is to make, and refuses when the question
//! needs another one:
//!
//! ```ignore
//! Question::LinkList(ask) => links::link_list(inner.enter(guest, &ask).await?, ask).await,
//! ```
//!
//! A message that writes has an [`orders::Order`], and one that carries a signed entry an [`orders::Entry`].

use std::marker::PhantomData;
use std::sync::Arc;

use azlin_creds::{AppPerms, Scope, ScopedOp, Scopes};
use azlin_known::{Read, Why};
use azlin_proto::contract4::native::Verb;
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_proto::units::ByteSize;
use azlin_regbase::{AccountId, LeaderTime, Place as ListPlace, SpaceId};
use azlin_registry::{RegistryRead, StoreError};
use azlin_wire::ids::{ObjectName, RequestId, UploadId};
use azlin_wire::question::Ask;
use azlin_wire::refuse::Missing;
use azlin_wire::verbs::Load;

use super::account::Account;
use super::answer::Refused;
use super::limit::End;
use super::names::Bucket;
use super::session::{Guest, Who};
use super::store::{Moves, Standing, Store, TooFast};
use super::uploads::{Upload, Uploads};
use super::verbs::{Inner, Rules};
use crate::s3d::control::Looked;
use crate::s3d::map::Signed;
use crate::s3d::meta::registry::issue::{AskedRefresh, Refreshed};
use crate::s3d::placed::BodyWritten;
use crate::s3d::NodeError;

pub use azlin_proto::contract4::native::Right;

pub mod objects;
pub mod orders;

/// What a question is about. Its header says it, so it is known before the body comes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// Whoever asks, or his account.
    Account,
    Space(SpaceId),
    /// One object of a space. A link opens this one and no other.
    Object(SpaceId, ObjectName),
    /// An upload that somebody began.
    Upload(UploadId),
    /// A file request, by its address.
    Request(RequestId),
    /// A link, by the bytes of its id. The registry knows in which space it is and who made it.
    Link([u8; 8]),
}

impl About {
    /// The space that the header names.
    const fn space(&self) -> Option<SpaceId> {
        match self {
            About::Space(space) | About::Object(space, _) => Some(*space),
            About::Account | About::Upload(_) | About::Request(_) | About::Link(_) => None,
        }
    }

    /// What somebody hears who never had a right there: the same as when it does not exist. So nobody finds out which
    /// ids are taken.
    fn not_there(&self) -> Refused {
        match self {
            About::Space(_) | About::Object(_, _) => Refused::Missing(Missing::Space),
            About::Upload(_) => Refused::Missing(Missing::Upload),
            About::Request(_) => Refused::Missing(Missing::Request),
            About::Link(_) => Refused::Missing(Missing::Link),
            // everybody knows his own account
            About::Account => Refused::OutOfScope,
        }
    }
}

/// A question that says which right it needs. There is no "none": one that a stranger may ask says [`Right::Anybody`].
/// This goes as soon as the questions of `libs/wire` say it themselves.
pub trait HasRight: Ask {
    fn right(&self) -> Right;
}

macro_rules! rights {
    ($($right:ident: $($question:ident)+;)+) => {
        $($(impl HasRight for azlin_wire::verbs::$question {
            fn right(&self) -> Right {
                Right::$right
            }
        })+)+
    };
}

rights! {
    Anybody: Hello Ping MapGet PriceList SessionRefresh DeviceEnrollBegin DeviceEnrollFinish LinkResolve LinkLogin;
    Own: Watch MemberAssert PushRegister SpaceKeyGet;
    Member: TeamLogGet MemberGet;
    Read: ObjectLocate ObjectList HeadGet HeadList LogGet SpaceChainGet LinkCreate LinkList ObjectVerify LockGet
        ReplicaStatus;
    Open: ObjectGet;
    Change: PackPut PackCommit ObjectDelete HeadSet InboxList;
    Append: LogAppend;
    Drop: RequestUpload;
    Manage: LinkUpdate LinkRevoke;
    Signed: DeviceRemove SpaceCreate SpaceKeyRotate RetentionSet SpaceHistorySet GrantSet GrantRevoke RequestCreate
        RequestRevoke TeamLogAppend LockSet HoldSet SpacePromote;
    OwnUpload: ShardPut ShardForward PackCancel;
    OtherNode: ReplicateStream;
    Service: RestoreAsOf EntitlementPut;
}

/// A question whose header says all that [`Inner::enter`] needs.
pub trait Asked: HasRight {
    fn about(&self) -> About;

    /// Whether an object moves with it.
    fn moves(&self) -> Moves {
        Moves::Little
    }
}

/// How far a credential reaches by itself, whatever the registry says about its holder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// It is the credential of a device. What its person may do says the registry.
    AllOfThePerson,
    /// An app or a link: no more than these.
    Only(Scopes),
}

/// Somebody who has shown a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub who: Who,
    pub reach: Reach,
    /// When the credential ends.
    pub until: LeaderTime,
}

/// Who asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asker {
    Known(Known),
    /// He has shown no credential. Some rights need none: whoever has the address of a file request may use it.
    Stranger,
}

/// The question to the registry whether somebody may do something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Whether {
    pub asker: Asker,
    pub right: Right,
    pub about: About,
}

/// How far the lists were read in which a right was looked up. It travels with a change to the leader of the metadata
/// group, whose lists may go further: somebody may have been taken out meanwhile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Places {
    /// In the team log of the account. `None`: the right does not come from there.
    pub team: Option<ListPlace>,
    /// In the member list of the space.
    pub space: Option<ListPlace>,
}

/// What the registry says about a [`Whether`]. That it could not be read is none of these: see [`Read`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum May {
    Yes(Yes),
    /// He never had a right there.
    Never,
    /// He has a right there, and not this one: a viewer who writes.
    Smaller,
    /// He had one, and it ended.
    Ended,
    /// His credential was given out at a place of the team log that this server has not read yet.
    Behind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Yes {
    /// Whose account it is about. For the guest of a space that is another one than his own. `None`: it is about no
    /// account, for example a price list.
    pub owner: Option<AccountId>,
    /// The space, when the header does not name it: a file request belongs to one.
    pub space: Option<SpaceId>,
    pub places: Places,
}

/// Who wants a change of the metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum By {
    /// Somebody who asked for it, and how far the lists were read when his right was looked up.
    Asker { whether: Whether, places: Places },
    /// This server clears away something of its own: an upload that nobody comes for any more.
    OwnWork,
}

/// What the leader says to a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Done(RaftResponse),
    /// The right had ended when the change came, so nothing was changed.
    RightGone,
}

/// Rows of the registry that were read together with the right to see them, both from one state. So a server that is cut
/// off from the others never shows something newer than the rights that it knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen<T> {
    MayNot(May),
    Answer(T),
}

/// What a right about objects holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfSpace {
    space: SpaceId,
    bucket: Bucket,
    account: Account,
}

/// What a right about people, orders or an upload holds. The state of the account does not count here: a stolen laptop
/// is taken out of an account that nobody paid for as well.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfPeople {
    owner: Option<AccountId>,
    space: Option<SpaceId>,
}

/// What [`Inner::enter`] found.
pub struct Found {
    owner: Option<AccountId>,
    space: Option<SpaceId>,
    /// `None`: the right does not need it, so nobody looked.
    account: Option<Account>,
}

/// What a right holds: [`OfSpace`] or [`OfPeople`].
pub trait Held: Sized + Send + Sync + 'static {
    /// Whether the state of the account counts.
    const ASKS_THE_ACCOUNT: bool;

    /// `None`: something is not there that this right cannot be without.
    fn of(found: Found) -> Option<Self>;
}

impl Held for OfSpace {
    const ASKS_THE_ACCOUNT: bool = true;

    fn of(found: Found) -> Option<OfSpace> {
        Some(OfSpace {
            space: found.space?,
            bucket: Bucket::of(&found.owner?),
            account: found.account?,
        })
    }
}

impl Held for OfPeople {
    const ASKS_THE_ACCOUNT: bool = false;

    fn of(found: Found) -> Option<OfPeople> {
        Some(OfPeople {
            owner: found.owner,
            space: found.space,
        })
    }
}

mod sealed {
    pub trait Sealed {}
}

/// A right, as a type. [`may`] has all of them.
pub trait Kind: sealed::Sealed + Send + Sync + 'static {
    const RIGHT: Right;
    type Held: Held;
}

/// The rights as types, for `Allowed<S, may::Read>`.
pub mod may {
    use super::{sealed::Sealed, Kind, OfPeople, OfSpace, Right};

    macro_rules! kinds {
        ($($name:ident holds $held:ident;)+) => {
            $(
                #[doc = concat!("See [`Right::", stringify!($name), "`].")]
                #[derive(Debug, Clone, Copy, PartialEq, Eq)]
                pub enum $name {}

                impl Sealed for $name {}

                impl Kind for $name {
                    const RIGHT: Right = Right::$name;
                    type Held = $held;
                }
            )+
        };
    }

    kinds! {
        Anybody holds OfPeople;
        Own holds OfPeople;
        Member holds OfPeople;
        Read holds OfSpace;
        Open holds OfSpace;
        Change holds OfSpace;
        Append holds OfSpace;
        Drop holds OfSpace;
        Manage holds OfSpace;
        Signed holds OfPeople;
        OwnUpload holds OfPeople;
        OtherNode holds OfPeople;
        Service holds OfPeople;
        Joining holds OfPeople;
        Recovering holds OfPeople;
    }
}

/// Somebody may do what he asks for. Only [`Inner::enter`] makes one.
pub struct Allowed<S: Store, R: Kind> {
    inner: Arc<Inner<S>>,
    whether: Whether,
    verb: Verb,
    places: Places,
    held: R::Held,
    /// The question counts for its account until this is dropped. `None`: it is about no account.
    seat: Option<S::Seat>,
    right: PhantomData<R>,
}

/// What needs no right: the signed map, the clock, the state of an account for the check of a credential.
pub struct Free<S: Store> {
    /// Nobody else reaches it.
    store: Arc<S>,
}

impl<S: Store> Clone for Free<S> {
    fn clone(&self) -> Free<S> {
        Free {
            store: Arc::clone(&self.store),
        }
    }
}

impl<S: Store> Free<S> {
    #[must_use]
    pub fn new(store: S) -> Free<S> {
        Free {
            store: Arc::new(store),
        }
    }

    #[must_use]
    pub fn account(&self, bucket: &Bucket) -> Read<Account> {
        self.store.account(bucket)
    }

    pub async fn look_again(&self) -> Looked {
        self.store.look_again().await
    }

    #[must_use]
    pub fn load(&self) -> Load {
        self.store.load()
    }

    #[must_use]
    pub fn now(&self) -> LeaderTime {
        self.store.now()
    }

    #[must_use]
    pub fn map(&self) -> Read<Arc<Signed>> {
        self.store.map()
    }

    #[must_use]
    pub fn seeds(&self) -> Read<Arc<Signed>> {
        self.store.seeds()
    }

    /// Gives up an upload that nobody comes for any more.
    pub async fn forget(&self, written: &BodyWritten) {
        self.store.forget(written).await;
    }

    /// Counts bytes that went out for an account.
    pub fn charge(&self, bucket: &Bucket, bytes: ByteSize) {
        self.store.charge(bucket, bytes);
    }
}

/// What a question with a right does, for a server that is about to stop or has heard nothing from the control database
/// for long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
    /// It only reads, or it goes on with an upload that was begun.
    GoesOn,
    /// It writes objects.
    NewObjects,
    /// It changes who belongs to an account or a space. That does not wait for the rows of the control database.
    People,
}

const fn work_of(right: Right) -> Work {
    match right {
        Right::Anybody
        | Right::Member
        | Right::Read
        | Right::Open
        | Right::OwnUpload
        | Right::OtherNode => Work::GoesOn,
        Right::Change | Right::Append | Right::Drop | Right::Manage => Work::NewObjects,
        Right::Own | Right::Signed | Right::Service | Right::Joining | Right::Recovering => {
            Work::People
        }
    }
}

fn stands_for(standing: Standing, work: Work) -> Result<(), Refused> {
    match (standing, work) {
        (Standing::Works, _)
        | (Standing::Draining, Work::GoesOn)
        | (Standing::RowsTooOld, Work::GoesOn | Work::People) => Ok(()),
        (Standing::Left, _) | (Standing::Draining, Work::NewObjects | Work::People) => {
            Err(Refused::Busy)
        }
        (Standing::RowsTooOld, Work::NewObjects) => Err(Refused::NotNow),
    }
}

impl<S: Store> Inner<S> {
    /// Whether the caller may ask this, now. It runs before the body is read, and once for every question: a connection
    /// stays open for hours, and a right can end at any moment.
    ///
    /// The account is the one of the credential, or the one that the registry names. It is never read from the message.
    /// So the id of another account's space leads nowhere, even if a credential named it.
    ///
    /// # Errors
    /// He may not, or this server cannot tell now.
    pub(super) async fn enter<Q: Asked, R: Kind>(
        self: &Arc<Self>,
        guest: &Guest,
        ask: &Q,
    ) -> Result<Allowed<S, R>, Refused> {
        let right = ask.right();
        if right != R::RIGHT {
            log::error!(target: "azlin::native", "azlin/1: {} needs the right {right:?}, and its handler has {:?}", Q::VERB.name(), R::RIGHT);
            return Err(Refused::NotReadable);
        }
        let whether = Whether {
            asker: self.asker(guest, right)?,
            right,
            about: ask.about(),
        };
        let Yes {
            owner,
            space: found,
            places,
        } = self.look_up(&whether).await?;
        let store = &self.free.store;
        stands_for(store.standing(), work_of(right))?;
        let bucket = owner.as_ref().map(Bucket::of);
        let account = match &bucket {
            Some(bucket) if R::Held::ASKS_THE_ACCOUNT => match store.account(bucket) {
                Read::Known(account) => Some(account),
                // this node has no row for it, for example because the account is on another cluster now. That it was
                // closed is said only by its row
                Read::NotThere => return Err(Refused::Busy),
                Read::NotKnown(_) => return Err(Refused::NotReadable),
            },
            Some(_) | None => None,
        };
        let space = match (whether.about.space(), found) {
            (Some(named), Some(found)) if named != found => {
                log::error!(target: "azlin::native", "azlin/1: the registry was asked about one space and answered about another");
                return Err(Refused::NotReadable);
            }
            (Some(named), _) => Some(named),
            (None, found) => found,
        };
        let found = Found {
            owner,
            space,
            account,
        };
        let Some(held) = R::Held::of(found) else {
            log::error!(target: "azlin::native", "azlin/1: {} is about a space, and nothing says which one", Q::VERB.name());
            return Err(Refused::NotReadable);
        };
        let seat = bucket.map(|bucket| store.enter(&bucket, ask.moves()));
        let seat = seat.transpose();
        let seat = seat.map_err(|TooFast { seconds }| Refused::TooFast { seconds })?;
        Ok(Allowed {
            inner: Arc::clone(self),
            whether,
            verb: Q::VERB,
            places,
            held,
            seat,
            right: PhantomData,
        })
    }

    /// Whether the right is there at this moment.
    async fn look_up(&self, whether: &Whether) -> Result<Yes, Refused> {
        in_time_of(whether, self.free.now())?;
        // no answer is no "you may not"
        let late = Read::NotKnown(Why::NoAnswer);
        let looked = End::after(self.rules.answer).or(late, self.free.store.may(whether));
        match looked.await {
            Read::Known(May::Yes(yes)) => Ok(yes),
            Read::Known(may_not) => Err(self.refused(whether, &may_not).await),
            Read::NotThere | Read::NotKnown(_) => Err(Refused::NotReadable),
        }
    }

    async fn refused(&self, whether: &Whether, may: &May) -> Refused {
        match may {
            May::Never => whether.about.not_there(),
            May::Smaller => Refused::OutOfScope,
            May::Ended => Refused::Ended,
            May::Behind => Refused::Behind {
                leader: self.free.store.leader().await,
            },
            // nobody refuses somebody who may
            May::Yes(_) => Refused::NotReadable,
        }
    }
}

/// What a right hangs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HangsOn {
    TheCredential,
    /// The address of a file request, an invitation, a key of the signed map, a proof in the body, or nothing.
    SomethingElse,
}

pub(super) const fn hangs_on(right: Right) -> HangsOn {
    match right {
        Right::Anybody | Right::Drop | Right::OtherNode | Right::Service | Right::Joining => {
            HangsOn::SomethingElse
        }
        Right::Own
        | Right::Member
        | Right::Read
        | Right::Open
        | Right::Change
        | Right::Append
        | Right::Manage
        | Right::Signed
        | Right::OwnUpload
        | Right::Recovering => HangsOn::TheCredential,
    }
}

/// Whether the credential has not run out. A connection can stay open longer than that.
fn in_time_of(whether: &Whether, now: LeaderTime) -> Result<(), Refused> {
    match (&whether.asker, hangs_on(whether.right)) {
        (_, HangsOn::SomethingElse) => Ok(()),
        (Asker::Known(known), HangsOn::TheCredential) if now < known.until => Ok(()),
        (Asker::Known(_), HangsOn::TheCredential) => Err(Refused::Expired),
        (Asker::Stranger, HangsOn::TheCredential) => Err(Refused::Stranger),
    }
}

/// Why a change was not done.
#[derive(Debug)]
pub enum NotDone {
    /// The right had ended. Nothing was changed.
    NoRight(Refused),
    Store(NodeError),
}

impl NotDone {
    /// What the client hears. `doing` is for the log: "committing an object".
    #[must_use]
    pub fn told(self, doing: &'static str) -> Refused {
        match self {
            NotDone::NoRight(refused) => refused,
            NotDone::Store(why) => Refused::by_store(&why, doing),
        }
    }
}

impl<S: Store, R: Kind> Allowed<S, R> {
    /// Who asks. `None`: somebody without a credential, whose right needs none.
    #[must_use]
    pub const fn who(&self) -> Option<Who> {
        match &self.whether.asker {
            Asker::Known(known) => Some(known.who),
            Asker::Stranger => None,
        }
    }

    #[must_use]
    pub const fn about(&self) -> &About {
        &self.whether.about
    }

    /// What needs no right.
    #[must_use]
    pub fn free(&self) -> &Free<S> {
        &self.inner.free
    }

    #[must_use]
    pub fn rules(&self) -> &Rules {
        &self.inner.rules
    }

    /// Whether the right is still there. A question that goes on for hours, as `watch` does, asks this before each thing
    /// that it tells.
    ///
    /// # Errors
    /// It ended, or this server cannot tell now.
    pub async fn still(&self) -> Result<(), Refused> {
        self.inner.look_up(&self.whether).await.map(drop)
    }

    /// Reads rows of the registry. The right is looked up once more in the state that they are read from, so the answer
    /// is never newer than the right to see it.
    ///
    /// # Errors
    /// The right ended, or the rows cannot be read now.
    pub async fn look<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, Refused> {
        in_time_of(&self.whether, self.inner.free.now())?;
        match self.inner.free.store.look(&self.whether, rows).await {
            Read::Known(Seen::Answer(answer)) => Ok(answer),
            Read::Known(Seen::MayNot(may)) => Err(self.inner.refused(&self.whether, &may).await),
            Read::NotThere | Read::NotKnown(_) => Err(Refused::NotReadable),
        }
    }

    fn by(&self, places: Places) -> By {
        By::Asker {
            whether: self.whether.clone(),
            places,
        }
    }

    /// Asks the leader of the metadata group for a change. When he says that the right is gone, this server reads as far
    /// as he has, looks again, and says what it finds.
    ///
    /// Only the calls of [`objects`] and [`orders`] reach this, and each of them says for which rights it is.
    async fn propose(&self, request: RaftRequest) -> Result<RaftResponse, NotDone> {
        let store = &self.inner.free.store;
        let first = store.propose(self.by(self.places), request.clone()).await;
        match first.map_err(NotDone::Store)? {
            Said::Done(said) => return Ok(said),
            Said::RightGone => {}
        }
        store.catch_up().await.map_err(NotDone::Store)?;
        let yes = self.inner.look_up(&self.whether).await;
        // he may again: somebody gave him the right back in this moment
        let Yes { places, .. } = yes.map_err(NotDone::NoRight)?;
        let second = store.propose(self.by(places), request).await;
        match second.map_err(NotDone::Store)? {
            Said::Done(said) => Ok(said),
            Said::RightGone => Err(NotDone::NoRight(Refused::NotNow)),
        }
    }

    /// The uploads of this server, for the handlers of the packs.
    pub(super) fn uploads(&self) -> &Uploads {
        &self.inner.uploads
    }
}

impl<S: Store> Allowed<S, may::OwnUpload> {
    /// The upload that the header names, if whoever asks began it.
    #[must_use]
    pub fn upload(&self) -> Option<Arc<Upload>> {
        let About::Upload(id) = self.about() else {
            return None;
        };
        self.inner.uploads.find(id, &self.who()?)
    }
}

impl<S: Store> Allowed<S, may::Anybody> {
    /// Asks the leader of the metadata group for a new credential. The proof in the question decides.
    ///
    /// # Errors
    /// Nobody can answer now.
    pub(super) async fn refresh(&self, asked: AskedRefresh) -> Result<Refreshed, Refused> {
        let said = self.inner.free.store.refresh(asked).await;
        said.map_err(|why| Refused::by_store(&why, "giving out a credential"))
    }
}

/// What an app may, by its credential alone. That is all that this server knows about somebody as long as it does not
/// read the registry, so it lets no person and no link in.
#[must_use]
pub fn by_the_credential(whether: &Whether) -> May {
    let yes = |owner| {
        May::Yes(Yes {
            owner,
            space: None,
            places: Places::default(),
        })
    };
    let known = match (&whether.asker, whether.right) {
        (_, Right::Anybody) => return yes(None),
        (Asker::Known(known), _) => known,
        (Asker::Stranger, _) => return May::Smaller,
    };
    let owner = Some(known.who.account);
    let need = match whether.right {
        Right::Read | Right::Open => AppPerms::READ,
        // whoever makes a new state has to know the old one
        Right::Change | Right::Append => AppPerms::READ.union(AppPerms::WRITE),
        Right::Manage => AppPerms::MANAGE,
        // the list of the uploads says who began one
        Right::OwnUpload => return yes(owner),
        Right::Anybody
        | Right::Own
        | Right::Member
        | Right::Drop
        | Right::Signed
        | Right::OtherNode
        | Right::Service
        | Right::Joining
        | Right::Recovering => return May::Smaller,
    };
    let (Reach::Only(scopes), Some(space)) = (&known.reach, whether.about.space()) else {
        return May::Smaller;
    };
    let allows = |need| scopes.allows(&ScopedOp::App { space, need });
    let is_an_app = scopes.as_slice().iter().any(|scope| match scope {
        Scope::App(_) => true,
        Scope::LinkRead { .. } | Scope::RequestUpload { .. } | Scope::LogAppend { .. } => false,
    });
    let one_of_them = [AppPerms::READ, AppPerms::WRITE, AppPerms::MANAGE];
    if allows(need) {
        yes(owner)
    } else if is_an_app && !one_of_them.into_iter().any(allows) {
        May::Never
    } else {
        May::Smaller
    }
}

#[cfg(test)]
#[path = "allowed_test.rs"]
mod tests;
