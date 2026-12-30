//! Links: somebody makes one, changes it, ends it, opens it, and what went out over it is counted.
//!
//! What a link means and who may change it stands in libs/links, once, for every program. The orders here read the rows, ask libs/links, and
//! write what it says.
//!
//! | file | what |
//! |---|---|
//! | [`look`] | what an order and a server read before they decide |
//! | [`make`] | `link_create` |
//! | [`change`] | `link_update` and `link_revoke` |
//! | [`used`] | an opening and the counts |
//! | [`list`] | the rows of `link_list` |
//! | [`files`] | how many links open each file |
//! | [`shown`] | what a visitor gets |
//! | [`sent`] | what goes out over a link, and when somebody has had all of it |
//!
//! # Every message can come twice
//!
//! The answer to a message can get lost, and then the same message comes again. The device draws the id of a link and names the number of the
//! link that it has seen. So the second message finds the link, or the change, and gets the answer of the first one. Example: Anna's train
//! goes into a tunnel while her phone makes a link. When it comes out, the phone asks again, and there is one link and not two.
//!
//! An opening may be counted twice without harm: the first time and the devices are the same ones. What went out is counted once: a server
//! that does not hear whether its counts were written does not send them again.

pub mod list;
pub mod look;
pub mod sent;
pub mod shown;

mod change;
mod files;
mod make;
#[cfg(test)]
mod tests;
mod used;

pub use used::{would_open, Would};

use azlin_links::{ChangeMark, OptionError, OptionName, PublicLinkId, RecordError};
use azlin_regbase::{AccountId, LeaderTime, LogIndex, ObjectName, SpaceId};
use azlin_seams::{hash48, ByteCount};
use azlin_wire::bad::NotWritten;
use azlin_wire::values::List;
use azlin_wire::verbs::{
    LinkChanges, LinkCreate, LinkCreateAnswer, LinkGrant, LinkGrants, LinkOption, LinkParts,
    LinkResolve, LinkResolveAnswer, LinkRevokeAnswer, LinkUpdate, LinkUpdateAnswer, LinkUpdating,
};

use self::look::Password;
use super::{AccountNeeds, Entry, Kind, Order, Reply};
use crate::apply::{Applied, Code, Refusal};
use crate::canon::{Canon, Writer};
use crate::check::Known;
use crate::error::{ApplyError, Invariant, StoreError};
use crate::restore::coming::{all_back, ComesBack};
use crate::said::Said;
use crate::share_rows::forms::{self, NoForm};
use crate::store::RegistryRead;
use crate::sync_rows::{ObjectAt, ObjectSeen};

/// The domain of the mark of a message.
const MARK_DOMAIN: &str = "azlin-link-message-v1";

/// Somebody makes a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Make {
    /// Whose space it is.
    pub account: AccountId,
    /// Who makes it.
    pub by: Known,
    /// The question.
    pub ask: Said<LinkCreate>,
    /// Its body.
    pub parts: Said<LinkParts>,
}

/// The body of a `link_update`. Which one a question has says its change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    /// None.
    None,
    /// New values of options.
    Changes(Said<LinkChanges>),
    /// What a live folder shows now.
    Grants(Said<LinkGrants>),
    /// What belongs to the new key.
    Parts(Said<LinkParts>),
}

/// Somebody changes a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    /// Whose link it is.
    pub account: AccountId,
    /// Who changes it.
    pub by: Known,
    /// The question.
    pub ask: Said<LinkUpdate>,
    /// Its body.
    pub body: Body,
}

/// Somebody ends links. They are all of one account: whoever has links in two accounts gives two orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct End {
    /// Whose links they are.
    pub account: AccountId,
    /// Who ends them.
    pub by: Known,
    /// The links.
    pub links: Vec<PublicLinkId>,
}

/// Somebody has pressed the button on the page of a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    /// Whose link it is.
    pub account: AccountId,
    /// The question.
    pub ask: Said<LinkResolve>,
    /// Who opens it. `None`: nobody whom we know.
    pub by: Option<Known>,
    /// Whether he has shown the password.
    pub password: Password,
}

/// What went out over one link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Went {
    /// The link.
    pub link: PublicLinkId,
    /// How many downloads were finished.
    pub downloads: u32,
    /// How many bytes, also those of a download that broke off.
    pub bytes: ByteCount,
}

/// The orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinksCmd {
    /// `link_create`.
    Make(Make),
    /// `link_update`.
    Update(Update),
    /// `link_revoke`.
    End(End),
    /// The opening of a link in `link_resolve`.
    Open(Open),
    /// What the servers sent over the links of an account. The leader hears of it from them and gives this order: at once before the last piece
    /// of a download goes out that a link has only a number of, and for all others from time to time.
    Count {
        /// Whose links they are.
        account: AccountId,
        /// Each link once.
        went: Vec<Went>,
    },
}

/// The most links of one [`LinksCmd::Count`].
pub const COUNTED_MOST: usize = 1_000;

/// The most downloads of one link in one [`LinksCmd::Count`]. A server that has sent more gives another order.
pub const DOWNLOADS_MOST: u32 = 10_000;

closed_enum! {
    /// Whether the downloads of a link were counted.
    Counted, "outcome of a count", {
        /// All of them.
        Yes = 1 => "counted",
        /// The link had ended, or has had all of its downloads. The server does not send the last piece.
        NoMore = 2 => "no_more_downloads",
        /// There is no such link in the account.
        NotThere = 3 => "no_such_link",
    }
}

/// Why nothing happened with a link, when the answer of the message has no word for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoLink {
    /// There is no such link, or he had never anything to do with it.
    NoSuchLink,
    /// The space is not one of this account.
    NoSuchSpace,
    /// The link names an object that is not stored. A visitor would find a link into nothing.
    NoSuchObject,
    /// The object may still come out of the copy: the storage was lost, and its files are being written back.
    ObjectOnItsWay,
    /// The link names a file request that is not one of this space.
    NoSuchRequest,
    /// He may not do this with a link.
    NotAllowed,
    /// Nobody makes a link into an archived space.
    Archived,
    /// Somebody else has changed the link since he looked at it.
    ChangedSince {
        /// The number of the link now.
        changed: u64,
    },
    /// The message holds something that no link has.
    BadForm,
}

impl Refusal for NoLink {
    fn code(&self) -> Code {
        match self {
            NoLink::NoSuchLink
            | NoLink::NoSuchSpace
            | NoLink::NoSuchObject
            | NoLink::NoSuchRequest => Code::NotFound,
            NoLink::ObjectOnItsWay => Code::NotReady,
            NoLink::NotAllowed | NoLink::Archived => Code::Forbidden,
            NoLink::ChangedSince { .. } => Code::Conflict,
            NoLink::BadForm => Code::BadRequest,
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            NoLink::NoSuchLink => "no_such_link",
            NoLink::NoSuchSpace => "no_such_space",
            NoLink::NoSuchObject => "no_such_object",
            NoLink::ObjectOnItsWay => "files_come_back",
            NoLink::NoSuchRequest => "no_such_request",
            NoLink::NotAllowed => "not_your_link",
            NoLink::Archived => "space_is_archived",
            NoLink::ChangedSince { .. } => "link_was_changed",
            NoLink::BadForm => "no_form_of_a_link",
        }
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

/// The answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinksReply {
    /// To [`LinksCmd::Make`].
    Made(Said<LinkCreateAnswer>),
    /// To [`LinksCmd::Update`].
    Updated(Said<LinkUpdateAnswer>),
    /// To [`LinksCmd::End`]: one outcome for each link.
    Ended(Said<LinkRevokeAnswer>),
    /// To [`LinksCmd::Open`]. Only for [`azlin_wire::verbs::LinkOpened::Open`] the server gives out a credential.
    Opened(Said<LinkResolveAnswer>),
    /// To [`LinksCmd::Count`]: one for each link.
    Counted(Vec<Counted>),
    /// Nothing happened.
    Refused(NoLink),
}

impl Order for LinksCmd {
    type Reply = LinksReply;

    fn kind(&self) -> Kind {
        match self {
            LinksCmd::Make(_) => Kind::LinkCreate,
            // whoever writes into the space shows the visitors of a live folder its new state
            LinksCmd::Update(update) => match update.ask.header().change {
                LinkUpdating::Repoint { .. } => Kind::LinkRepoint,
                LinkUpdating::Options
                | LinkUpdating::Audience { .. }
                | LinkUpdating::Rotate { .. }
                | LinkUpdating::Pause
                | LinkUpdating::Resume => Kind::LinkUpdate,
            },
            LinksCmd::End(_) => Kind::LinkRevoke,
            LinksCmd::Open(_) => Kind::LinkOpen,
            LinksCmd::Count { .. } => Kind::LinkCount,
        }
    }

    fn account(&self) -> AccountId {
        match self {
            LinksCmd::Make(make) => make.account,
            LinksCmd::Update(update) => update.account,
            LinksCmd::End(end) => end.account,
            LinksCmd::Open(open) => open.account,
            LinksCmd::Count { account, .. } => *account,
        }
    }

    /// Whoever cannot pay any more can still pause and end his links, and his visitors still read.
    fn needs(&self) -> AccountNeeds {
        match self {
            LinksCmd::Make(_) => AccountNeeds::Writes,
            LinksCmd::Update(update) => match update.ask.header().change {
                LinkUpdating::Pause => AccountNeeds::Open,
                LinkUpdating::Options
                | LinkUpdating::Audience { .. }
                | LinkUpdating::Repoint { .. }
                | LinkUpdating::Rotate { .. }
                | LinkUpdating::Resume => AccountNeeds::Writes,
            },
            LinksCmd::End(_) | LinksCmd::Open(_) | LinksCmd::Count { .. } => AccountNeeds::Open,
        }
    }

    fn apply(
        &self,
        view: &impl RegistryRead,
        entry: &Entry<'_>,
    ) -> Result<Applied<LinksReply>, ApplyError> {
        let done = match self {
            LinksCmd::Make(cmd) => make::make(view, entry, cmd),
            LinksCmd::Update(cmd) => change::update(view, entry, cmd),
            LinksCmd::End(cmd) => change::end(view, entry, cmd),
            LinksCmd::Open(cmd) => used::open(view, entry, cmd),
            LinksCmd::Count { account, went } => used::count(view, entry, account, went),
        };
        match done {
            Ok(applied) => Ok(applied),
            Err(Stop::No(why)) => Ok(Applied::nothing(LinksReply::Refused(why))),
            Err(Stop::Says(reply)) => Ok(Applied::nothing(*reply)),
            Err(Stop::Failed(why)) => Err(why),
        }
    }
}

impl Reply for LinksReply {
    fn refusal(&self) -> Option<&dyn Refusal> {
        match self {
            LinksReply::Refused(why) => Some(why),
            LinksReply::Made(_)
            | LinksReply::Updated(_)
            | LinksReply::Ended(_)
            | LinksReply::Opened(_)
            | LinksReply::Counted(_) => None,
        }
    }
}

// ---- what the files beside this one share ----

/// Why an order ends without a change.
enum Stop {
    /// It is refused.
    No(NoLink),
    /// The answer of the message has a word for it.
    Says(Box<LinksReply>),
    /// The store did not answer, or contradicts itself.
    Failed(ApplyError),
}

impl From<NoLink> for Stop {
    fn from(why: NoLink) -> Stop {
        Stop::No(why)
    }
}

impl From<StoreError> for Stop {
    fn from(why: StoreError) -> Stop {
        Stop::Failed(why.into())
    }
}

/// A value of the message that no link has.
impl From<NoForm> for Stop {
    fn from(_: NoForm) -> Stop {
        Stop::No(NoLink::BadForm)
    }
}

/// An answer that nobody can write down: its time is after the year 9999.
fn unwritten(_: NotWritten) -> Stop {
    Stop::Failed(Invariant::new("answer_of_a_link_not_written").into())
}

type Done = Result<Applied<LinksReply>, Stop>;

/// Which message it was: two have the same mark only when the same person asks for the same thing.
fn mark(by: &Known, texts: &[&[u8]]) -> ChangeMark {
    let mut who = Writer::new();
    by.who.account.put(&mut who);
    by.who.member.put(&mut who);
    let parts: Vec<&[u8]> = std::iter::once(who.as_bytes())
        .chain(texts.iter().copied())
        .collect();
    let hash = hash48(MARK_DOMAIN, &parts);
    let mut bytes = [0; 32];
    for (byte, of_hash) in bytes.iter_mut().zip(hash.as_bytes()) {
        *byte = *of_hash;
    }
    ChangeMark::from_bytes(bytes)
}

/// The names of the options in an answer. `None` for no name at all: then no option is the matter.
fn named<const MOST: u32>(
    names: impl IntoIterator<Item = OptionName>,
) -> Option<List<LinkOption, 1, MOST>> {
    List::new(forms::option_names(names))
}

/// The options that make a link contradict itself.
fn contradicting(why: &RecordError) -> Vec<OptionName> {
    match why {
        RecordError::Options(errors) => errors.iter().map(OptionError::option).collect(),
        // the people of a link and the keys for them are not the same people
        RecordError::DuplicateWrap(_)
        | RecordError::WrapKeyMismatch(_)
        | RecordError::WrapsAreNotThePeople => vec![OptionName::Audience],
        RecordError::FactsChanged | RecordError::KeyedBeforeCreated => Vec::new(),
    }
}

/// Whether every object that a link opens is stored. So a visitor sees the old state of a folder or the new one, and never a half of it.
fn stored(
    view: &impl RegistryRead,
    account: AccountId,
    space: SpaceId,
    manifest: &ObjectName,
    grants: &[LinkGrant],
) -> Result<(), Stop> {
    let names = std::iter::once(manifest).chain(grants.iter().map(|grant| &grant.object));
    for name in names {
        let at = ObjectAt {
            account,
            space,
            name: name.clone(),
        };
        match view.object(&at)?.map(|object| object.seen) {
            Some(ObjectSeen::There) => {}
            Some(ObjectSeen::Hidden { .. }) => return Err(NoLink::NoSuchObject.into()),
            None => return Err(not_there(view, account, space)?.into()),
        }
    }
    Ok(())
}

/// What to say of an object that the store does not have.
fn not_there(
    view: &impl RegistryRead,
    account: AccountId,
    space: SpaceId,
) -> Result<NoLink, StoreError> {
    Ok(match all_back(view, &account, &space)? {
        ComesBack::Whole => NoLink::NoSuchObject,
        ComesBack::StillComing => NoLink::ObjectOnItsWay,
    })
}

/// Where and when an order applies.
#[derive(Clone, Copy)]
struct When {
    now: LeaderTime,
    index: LogIndex,
}

impl When {
    fn of(entry: &Entry<'_>) -> When {
        When {
            now: entry.ctx.now,
            index: entry.ctx.index,
        }
    }
}

// ---- the bytes in the log ----

variants_in_bytes! { LinksCmd {
    1 => Make(make),
    2 => Update(update),
    3 => End(end),
    4 => Open(open),
    5 => Count { account, went },
} }

fields_in_bytes! { Make { account, by, ask, parts } }

fields_in_bytes! { Update { account, by, ask, body } }

variants_in_bytes! { Body {
    1 => None,
    2 => Changes(changes),
    3 => Grants(grants),
    4 => Parts(parts),
} }

fields_in_bytes! { End { account, by, links } }

fields_in_bytes! { Open { account, ask, by, password } }

fields_in_bytes! { Went { link, downloads, bytes } }

variants_in_bytes! { LinksReply {
    1 => Made(answer),
    2 => Updated(answer),
    3 => Ended(answer),
    4 => Opened(answer),
    5 => Counted(counted),
    6 => Refused(why),
} }

variants_in_bytes! { NoLink {
    1 => NoSuchLink,
    2 => NoSuchSpace,
    3 => NoSuchObject,
    4 => NoSuchRequest,
    5 => NotAllowed,
    6 => Archived,
    7 => ChangedSince { changed },
    8 => BadForm,
    9 => ObjectOnItsWay,
} }

variants_in_bytes! { Password {
    1 => NotShown,
    2 => Shown,
} }
