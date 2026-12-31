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
//! | [`may::Change`] | read, write and delete in one space, and get the files that came in through its requests |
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

use azlin_chain::{
    Signed as SignedPaper, SignedEnds, SpaceHead, TeamHead, TimeAnswer, TimeQuestion,
};
use azlin_creds::{Scope, ScopedOp};
use azlin_known::{Read, Why};
use azlin_proto::contract4::native::Verb;
use azlin_proto::placement::sign::MapTrust;
use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_proto::units::ByteSize;
use azlin_regbase::{
    AccountId, AnchorSet, ClientVersion, LeaderTime, MetaGroupId, Place, SignerId, SpaceId,
};
use azlin_registry::check::SignedWith;
use azlin_registry::dispatch::Checks;
use azlin_registry::keys::KeyStanding;
use azlin_registry::{RegistryRead, StoreError};
use azlin_seams::RestoreEpoch;
use azlin_wire::question::Ask;
use azlin_wire::refuse::{Leader, Missing, WhyForbidden, WhyNoAccount};
use azlin_wire::values::Setting;
use azlin_wire::verbs::{Load, SignedRestore};

use super::account::{Account, Whose};
use super::answer::Refused;
use super::between::ComesFrom;
use super::limit::End;
use super::limits::Share;
use super::names::Bucket;
use super::on_disks::OnDisks;
use super::operator::Desks;
use super::pay::Prices;
use super::restores::{record_for, record_in_space, InSpace};
use super::session::Guest;
use super::store::{Moves, Standing, Store, TooFast};
use super::told::Told;
use super::uploads::{Upload, Uploads};
use super::verbs::{Inner, Rules};
use crate::s3d::map::Signed;
use crate::s3d::meta::registry::issue::{AskedRefresh, Refreshed};
use crate::s3d::meta::registry::member::{AskedPaper, Paper};
use crate::s3d::meta::registry::visitors::{AskedVisit, Visited};
use crate::s3d::NodeError;

pub use azlin_proto::contract4::native::Right;
/// Who asks for what, and what the registry says to it. The leader of the metadata group reads the same question once
/// more, in the step in which it applies the change.
pub use azlin_registry::check::{About, Asker, Known, May, Part, Reach, Whether, Who, Yes};

pub mod news;
pub mod objects;
pub mod orders;
pub mod sent;

/// What somebody hears who never had a right there: the same as when it does not exist. So nobody finds out which ids
/// are taken.
fn not_there(about: &About) -> Refused {
    match about {
        About::Space(_)
        | About::Object(_, _)
        | About::Part(_, _, _)
        | About::Log(_, _)
        | About::Members(_)
        | About::Orders(_) => Refused::Missing(Missing::Space),
        About::Upload(_) => Refused::Missing(Missing::Upload),
        About::Request(_) => Refused::Missing(Missing::Request),
        About::Link(_) => Refused::Missing(Missing::Link),
        About::Invitation { .. } => Refused::Missing(Missing::Person),
        // the secret of an invitation has 32 bytes, so nobody finds one by trying
        About::NewAccount { voucher, .. } => {
            let why = match voucher {
                None => WhyNoAccount::NobodyPaid,
                Some(_) => WhyNoAccount::InvitationUnknown,
            };
            Refused::Forbidden(WhyForbidden::NewAccount { why })
        }
        // everybody knows his own account, and whoever makes a new space drew its number himself
        About::Account | About::NewSpace(_) => Refused::OutOfScope,
    }
}

/// A question whose header says all that [`Inner::enter`] needs. Which right it needs says [`Ask::right`].
pub trait Asked: Ask {
    fn about(&self) -> About;

    /// Whether an object moves with it.
    fn moves(&self) -> Moves {
        Moves::Little
    }
}

/// Who wants a change of the metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum By {
    /// Somebody who asked for it. The leader looks up his right once more, by the newest rows.
    Asker(Whether),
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
    /// The account that has the space.
    owner: AccountId,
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
        let owner = found.owner?;
        Some(OfSpace {
            owner,
            space: found.space?,
            bucket: Bucket::of(&owner),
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
    /// The version of the program that asks. `None`: it has not said `hello`.
    client: Option<ClientVersion>,
    held: R::Held,
    /// For whom the question and its bytes count. `None`: another server asks, and it is no customer.
    share: Option<Share>,
    /// The question counts until this is dropped.
    seat: Option<S::Seat>,
    whose: Whose,
    right: PhantomData<R>,
}

/// What needs no right: the signed map, the clock, the keys and the groups for the check of a credential.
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

    /// The metadata group that has an account, for the check of its credentials.
    pub async fn group_of(&self, account: &AccountId) -> Read<MetaGroupId> {
        self.store.group_of(account).await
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

    /// The identity keys that vouch for credentials now.
    pub async fn identity_keys(&self) -> Read<AnchorSet> {
        self.store.identity_keys().await
    }

    /// How the key that has signed a credential stands in the metadata group.
    pub async fn key_standing(&self, signed: SignedWith, key: SignerId) -> Read<KeyStanding> {
        self.store.key_standing(signed, key).await
    }

    /// Reads as far as the leader of the metadata group has read now.
    ///
    /// # Errors
    /// Nobody leads the group now, or this server is too far behind.
    pub async fn catch_up(&self) -> Result<(), NodeError> {
        self.store.catch_up().await
    }

    /// How far this server has read the team log of the account whose credential somebody has shown. `NotThere`: the log has no entry yet, or he was
    /// taken out. How far it goes now is then no longer his business, and why he is out he hears at his next question.
    pub async fn stand(&self, known: &Known) -> Read<Place> {
        let right = match &known.reach {
            Reach::Only(scopes) if scopes.allows(&ScopedOp::Recovering) => Right::Recovering,
            Reach::Only(_) | Reach::AllOfThePerson => Right::Own,
        };
        let whether = Whether {
            asker: Asker::Known(Box::new(known.clone())),
            right,
            about: About::Account,
        };
        // The right after the log: so he hears of no entry that is newer than the one that took him out.
        let stand = self.store.stand(&known.who.account).await;
        match self.store.may(&whether).await {
            // a server that is behind says how far it is, and the device goes to another one
            Read::Known(May::Yes(_) | May::Behind) => stand,
            Read::Known(
                May::Never | May::Smaller | May::Ended | May::Expired | May::Revoked(_),
            ) => Read::NotThere,
            Read::NotThere => Read::NotKnown(Why::NoAnswer),
            Read::NotKnown(why) => Read::NotKnown(why),
        }
    }

    /// The time, as the metadata group signs it for whoever asks.
    pub async fn time(&self, question: TimeQuestion) -> Read<TimeAnswer> {
        self.store.time(question).await
    }

    /// The end of the member list of a space and of its files, signed by the metadata group. A signature is given out again
    /// for some minutes, so whoever asks for the same head twice costs no second one.
    ///
    /// `head` comes out of [`Allowed::look`], from the same state as the rest of the answer. `NotKnown`: nobody can sign it
    /// now, and the client asks later.
    pub async fn space_head(&self, head: SpaceHead) -> Read<SignedPaper<SpaceHead>> {
        self.store.space_head(head).await
    }

    /// The same for the team log of an account.
    pub async fn team_head(&self, head: TeamHead) -> Read<SignedPaper<TeamHead>> {
        self.store.team_head(head).await
    }

    /// The same for the ends of the logs of a space.
    pub async fn log_ends(&self, table: SignedEnds) -> Read<SignedPaper<SignedEnds>> {
        self.store.log_ends(table).await
    }

    /// The keys whose signature this server believes when it is about the map. The operator signs a restore with one of them.
    #[must_use]
    pub fn map_keys(&self) -> MapTrust {
        self.store.map_keys()
    }

    /// The desks for the orders of the operator. `None`: this store has none.
    #[must_use]
    pub fn desks(&self) -> Option<&Desks> {
        self.store.desks()
    }

    /// What an account costs here.
    #[must_use]
    pub fn prices(&self) -> Read<Arc<Prices>> {
        self.store.prices()
    }

    /// Gives up an upload that nobody comes for any more.
    pub async fn forget(&self, written: &OnDisks) {
        self.store.forget(written).await;
    }

    /// Counts bytes that came in or went out for somebody.
    pub fn charge(&self, who: &Share, bytes: ByteSize) {
        self.store.charge(who, bytes);
    }
}

/// What a question with a right does, for a server that is about to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
    /// It only reads, or it goes on with an upload that was begun.
    GoesOn,
    /// It writes objects, or changes who belongs to an account or a space.
    Begins,
}

const fn work_of(right: Right) -> Work {
    match right {
        Right::Anybody
        | Right::Member
        | Right::Read
        | Right::Open
        | Right::OwnUpload
        | Right::OtherNode => Work::GoesOn,
        Right::Change
        | Right::Append
        | Right::Drop
        | Right::Manage
        | Right::Own
        | Right::Signed
        | Right::Service
        | Right::Joining
        | Right::Recovering => Work::Begins,
    }
}

fn stands_for(standing: Standing, work: Work) -> Result<(), Refused> {
    match (standing, work) {
        (Standing::Works, _) | (Standing::Draining, Work::GoesOn) => Ok(()),
        (Standing::Left, _) | (Standing::Draining, Work::Begins) => Err(Refused::Busy),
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
        let (yes, account) = self.look_up(&whether).await?;
        let Yes {
            owner,
            space: found,
            // the leader looks in newer lists than these
            places: _,
        } = yes;
        let store = &self.free.store;
        stands_for(store.standing(), work_of(right))?;
        let bucket = owner.as_ref().map(Bucket::of);
        let whose = whose(&whether.asker, owner.as_ref());
        if R::Held::ASKS_THE_ACCOUNT && owner.is_some() && account.is_none() {
            // The registry has just said yes, so there is one. That it is closed says only its row.
            return Err(Refused::Busy);
        }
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
            account: account.map(|account| account.seen_by(whose)),
        };
        let Some(held) = R::Held::of(found) else {
            log::error!(target: "azlin::native", "azlin/1: {} is about a space, and nothing says which one", Q::VERB.name());
            return Err(Refused::NotReadable);
        };
        let share = share_of(guest.comes_from(), &whether, bucket);
        let seat = share.as_ref().map(|who| store.enter(who, ask.moves()));
        let seat = seat.transpose();
        let seat = seat.map_err(|TooFast { seconds }| Refused::TooFast { seconds })?;
        Ok(Allowed {
            inner: Arc::clone(self),
            whether,
            verb: Q::VERB,
            client: guest.client(),
            held,
            share,
            seat,
            whose,
            right: PhantomData,
        })
    }

    /// Whether the right is there at this moment, and the account that has what it is about.
    async fn look_up(&self, whether: &Whether) -> Result<(Yes, Option<Account>), Refused> {
        in_time_of(whether, self.free.now())?;
        // no answer is no "you may not"
        let late = Read::NotKnown(Why::NoAnswer);
        let looked = End::after(self.rules.answer).or(late, self.free.store.enters(whether));
        match looked.await {
            Read::Known((May::Yes(yes), account)) => Ok((yes, account)),
            Read::Known((may_not, _)) => Err(self.refused(whether, &may_not).await),
            Read::NotThere | Read::NotKnown(_) => Err(Refused::NotReadable),
        }
    }

    async fn refused(&self, whether: &Whether, may: &May) -> Refused {
        match may {
            May::Never => not_there(&whether.about),
            May::Smaller => Refused::OutOfScope,
            May::Ended => Refused::Ended(self.free.store.proof(whether).await),
            May::Behind => Refused::Behind {
                leader: self.free.store.leader().await,
            },
            May::Expired => Refused::Expired,
            May::Revoked(what) => Refused::Revoked(*what, self.free.store.proof(whether).await),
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

/// Out of whose share a question comes, when it is about the account that has the bucket `owner`.
///
/// The share of an account is for whoever has shown one of its credentials, or one that it lets in. An example of the others: anybody may send the
/// first entry of a new account, and name in it an account that has been here for years. With 256 such questions whose bodies come slowly, the
/// computers of that customer would find no place on this server.
fn share_of(from: ComesFrom, whether: &Whether, owner: Option<Bucket>) -> Option<Share> {
    match (&whether.asker, hangs_on(whether.right)) {
        (Asker::OtherNode, _) => None,
        (Asker::Known(known), HangsOn::TheCredential) => owner.map(match came_with(&known.reach) {
            CameWith::ALink => Share::VisitorsOf,
            CameWith::AnAccount => Share::Of,
        }),
        (Asker::Known(_), HangsOn::SomethingElse) | (Asker::Stranger, _) => {
            Some(Share::Network(from))
        }
    }
}

/// Whose the account `owner` is, for the one who asks. Somebody without an account of his own has nothing that could be confused with it.
fn whose(asker: &Asker, owner: Option<&AccountId>) -> Whose {
    match (asker, owner) {
        (Asker::Known(known), Some(owner)) if known.who.account != *owner => Whose::SomebodyElses,
        (Asker::Known(_) | Asker::Stranger | Asker::OtherNode, _) => Whose::Own,
    }
}

/// What a credential was given out for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CameWith {
    /// Whoever opened a link has it, for a quarter of an hour.
    ALink,
    /// It belongs to a device, to an app, or to somebody who comes back.
    AnAccount,
}

fn came_with(reach: &Reach) -> CameWith {
    let Reach::Only(scopes) = reach else {
        return CameWith::AnAccount;
    };
    let of_a_link = |scope: &Scope| match scope {
        Scope::LinkRead { .. } | Scope::RequestUpload { .. } | Scope::LogAppend { .. } => true,
        Scope::App(_) | Scope::AppItself | Scope::Recovering => false,
    };
    if scopes.as_slice().iter().any(of_a_link) {
        CameWith::ALink
    } else {
        CameWith::AnAccount
    }
}

/// Whether the credential has not run out. A connection can stay open longer than that.
fn in_time_of(whether: &Whether, now: LeaderTime) -> Result<(), Refused> {
    match (&whether.asker, hangs_on(whether.right)) {
        (_, HangsOn::SomethingElse) => Ok(()),
        (Asker::Known(known), HangsOn::TheCredential) if now < known.until => Ok(()),
        (Asker::Known(_), HangsOn::TheCredential) => Err(Refused::Expired),
        (Asker::Stranger | Asker::OtherNode, HangsOn::TheCredential) => Err(Refused::Stranger),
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
    pub fn who(&self) -> Option<Who> {
        match &self.whether.asker {
            Asker::Known(known) => Some(known.who),
            Asker::Stranger | Asker::OtherNode => None,
        }
    }

    #[must_use]
    pub const fn about(&self) -> &About {
        &self.whether.about
    }

    /// The version of the program that asks, as it said it in `hello`. It is only its word. `None`: it has not said `hello`.
    #[must_use]
    pub const fn client(&self) -> Option<ClientVersion> {
        self.client
    }

    /// What needs no right.
    #[must_use]
    pub fn free(&self) -> &Free<S> {
        &self.inner.free
    }

    /// What is said once a minute, however often somebody asks.
    pub(super) fn told(&self) -> &Told {
        &self.inner.told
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
        self.look_with(move |view, _| rows(view)).await
    }

    /// The same, with the teams and the member lists that this server has in its memory. Without them each question about a
    /// list would read all of its entries again.
    ///
    /// # Errors
    /// See [`Allowed::look`].
    pub async fn look_with<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead, &Checks<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, Refused> {
        in_time_of(&self.whether, self.inner.free.now())?;
        let store = &self.inner.free.store;
        match store.look_with(&self.whether, rows).await {
            Read::Known(Seen::Answer(answer)) => Ok(answer),
            Read::Known(Seen::MayNot(may)) => Err(self.inner.refused(&self.whether, &may).await),
            Read::NotThere | Read::NotKnown(_) => Err(Refused::NotReadable),
        }
    }

    /// Has this server read as far as the leader of the metadata group has now. After that it knows of everything that
    /// was said to be done before this question came.
    ///
    /// # Errors
    /// Nobody leads the group now, or this server is too far behind.
    pub async fn catch_up(&self) -> Result<(), Refused> {
        let caught_up = self.inner.free.store.catch_up().await;
        caught_up.map_err(|why| Refused::by_store(&why, "reading on"))
    }

    /// Who leads the metadata group, as far as this server knows.
    pub async fn leader(&self) -> Leader {
        self.inner.free.store.leader().await
    }

    fn by(&self) -> By {
        By::Asker(self.whether.clone())
    }

    /// Asks the leader of the metadata group for a change. When he says that the right is gone, this server reads as far
    /// as he has, looks again, and says what it finds.
    ///
    /// Only the calls of [`objects`] and [`orders`] reach this, and each of them says for which rights it is.
    async fn propose(&self, request: RaftRequest) -> Result<RaftResponse, NotDone> {
        let store = &self.inner.free.store;
        let first = store.propose(self.by(), request.clone()).await;
        match first.map_err(NotDone::Store)? {
            Said::Done(said) => return Ok(said),
            Said::RightGone => {}
        }
        store.catch_up().await.map_err(NotDone::Store)?;
        let yes = self.inner.look_up(&self.whether).await;
        // he may again: somebody gave him the right back in this moment
        yes.map_err(NotDone::NoRight)?;
        let second = store.propose(self.by(), request).await;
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

impl<S: Store, R: Kind> Allowed<S, R> {
    /// Who asks, with the credential that he showed. For a check in the registry that has to ask about many spaces at once.
    #[must_use]
    pub const fn asker(&self) -> &Asker {
        &self.whether.asker
    }
}

impl<S: Store, R: Kind<Held = OfPeople>> Allowed<S, R> {
    /// The account that the question is about, as the registry names it. `None`: it is about none, for example "what time is
    /// it".
    #[must_use]
    pub const fn owner(&self) -> Option<AccountId> {
        self.held.owner
    }

    /// Writes beside the off-site copies who is out of this account. Whoever takes somebody out hears "he is out" after it and not before: from
    /// then on a restore keeps him out too.
    ///
    /// # Errors
    /// The copy cannot be written now. The entry counts all the same, and the device asks once more.
    pub async fn tell_who_is_out(&self) -> Result<(), Refused> {
        let account = self.owner().ok_or(Refused::NotReadable)?;
        let told = self.inner.free.store.tell_who_is_out(&account).await;
        // the entry stands in the log, so "nothing was done" would be wrong
        told.map_err(|why| Refused::by_store(&why, "writing who is out").after_a_step())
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

    /// Asks the leader of the metadata group about a link, for somebody who has its address. The link decides what he gets.
    ///
    /// # Errors
    /// Nobody can answer now.
    pub(super) async fn visit(&self, asked: AskedVisit) -> Result<Visited, Refused> {
        let said = self.inner.free.store.visit(asked).await;
        said.map_err(|why| Refused::by_store(&why, "opening a link"))
    }

    /// The signed record of a restore of the whole storage, as whoever asks may see it ([`record_for`]).
    ///
    /// # Errors
    /// The rows cannot be read now.
    pub(super) async fn restore(
        &self,
        number: Setting<RestoreEpoch>,
    ) -> Result<Option<SignedRestore>, Refused> {
        let (asker, now) = (self.whether.asker.clone(), self.free().now());
        self.look_with(move |rows, checks| record_for(rows, checks.teams, &asker, number, now))
            .await
    }
}

impl<S: Store> Allowed<S, may::Read> {
    /// The signed record of a restore of the whole storage, with the row of an account that the member list of the space names
    /// ([`record_in_space`]).
    ///
    /// # Errors
    /// The rows cannot be read now.
    pub(super) async fn restore_in_space(
        &self,
        account: AccountId,
        number: Setting<RestoreEpoch>,
    ) -> Result<InSpace, Refused> {
        let (owner, space) = (self.held.owner, self.held.space);
        self.look(move |rows| record_in_space(rows, &owner, &space, &account, number))
            .await
    }
}

impl<S: Store> Allowed<S, may::Own> {
    /// Has the leader of the metadata group sign a paper that says who this person is in his account, and gives the first
    /// second in which it no longer counts. When he says that this one may have none, this server reads as far as he has,
    /// looks again, and says what it finds.
    ///
    /// # Errors
    /// He was taken out, he asks without a device, or nobody can answer now.
    pub(super) async fn assert_member(&self) -> Result<(Vec<u8>, LeaderTime), Refused> {
        let known = match &self.whether.asker {
            Asker::Known(known) if known.who.device.is_some() => known,
            // the paper names the device that shows it, and an app has none
            Asker::Known(_) | Asker::Stranger | Asker::OtherNode => {
                return Err(Refused::OutOfScope)
            }
        };
        let store = &self.inner.free.store;
        let said = store.assert_member(AskedPaper::of(known)).await;
        match said.map_err(|why| Refused::by_store(&why, "signing who somebody is"))? {
            Paper::Signed { paper, until } => return Ok((paper, LeaderTime::from_secs(until))),
            Paper::NotNow => return Err(Refused::NotNow),
            Paper::MayNot => {}
        }
        self.catch_up().await?;
        self.still().await?;
        // he may again: somebody let him in again in this moment
        Err(Refused::NotNow)
    }
}

#[cfg(test)]
#[path = "allowed_test.rs"]
mod tests;
