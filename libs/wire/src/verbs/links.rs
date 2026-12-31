//! Links to files, for people without an account too: `link_create`, `link_update`, `link_revoke`, `link_list`, `link_resolve`, `link_login`.
//!
//! The key of a link stands behind the `#` of its address, and no server ever gets it. So the server can say who may fetch the sealed files, and
//! until when. It cannot read the title of the link.
//!
//! The rules behind the options are those of `azlin_links`. Who can open a link changes only when the link gets a new key, and then it has a new id.

use azlin_contract::native::{Right, Verb};
use azlin_links::{PublicLinkId, Slug};
use azlin_regbase::{LeaderTime, MemberId, SpaceId, UserGroupId};
use azlin_seams::KeyId;

use crate::{
    bad::Bad,
    body::{Body, BodyLength},
    head::Header,
    ids::{Again, DeviceToken, LinkRevision, LogName, LoginId, ObjectName, RequestId},
    limits::{
        LINKS_MOST, LINK_CHANGES_MOST, LINK_GRANTS_MOST, LINK_PEOPLE_MOST, LINK_WRAPS_MOST,
        LOGIN_MOST, LOGIN_PROOF,
    },
    question::{Answer, Ask},
    values::{
        Amount, BytesLimit, Count, CountLimit, CredentialBytes, DevicesLimit, Envelope,
        GuessesLeft, List, PasswordRecord, ReadBytes, ReadLength, Rows, SealedLinkKey,
        SealedMessage, SealedRequestKey, SealedTitle, Seconds, Setting, Switch,
    },
    verbs::data::Rest,
};

// ---- what a link is ----

choice! {
    /// For whom a link is.
    Audience {
        /// Whoever has the address.
        1 Anyone,
        /// Whoever has an account.
        2 SignedIn,
        /// Every member of this account.
        3 Members,
        /// The members of these groups. A list without any is refused: it could mean nobody, or everybody.
        4 Groups { groups: List<UserGroupId, 1, LINK_PEOPLE_MOST> },
        /// These people. The key of the link is wrapped to each of them, so the address alone opens nothing.
        5 People { people: List<MemberId, 1, LINK_PEOPLE_MOST> },
        /// Whoever asked, and was let in by the one who made the link.
        6 Approval,
    }
}

impl Audience {
    /// Groups and people stand there once and in order.
    fn check(&self) -> Result<(), Bad> {
        match self {
            Audience::Groups { groups } => groups.rises("groups"),
            Audience::People { people } => people.rises("people"),
            Audience::Anyone | Audience::SignedIn | Audience::Members | Audience::Approval => {
                Ok(())
            }
        }
    }
}

words! {
    /// What a link shows.
    LinkKind {
        1 File,
        2 Selection,
        /// A folder as it was.
        3 FolderSnapshot,
        /// A folder as it is, with every change.
        4 FolderLive,
        /// One version of a file.
        5 Version,
    }
}

words! {
    Rights {
        1 Download,
        /// Our apps do not save the file. A changed app could.
        2 PreviewOnly,
    }
}

words! {
    /// When the one who made a link hears that somebody opened it.
    Notify {
        1 Never,
        2 FirstOpen,
        3 EveryOpen,
    }
}

header! {
    /// The options of a link. What they mean, and who enforces them, says the plan (5.12).
    LinkOptions {
        1 must audience: Audience,
        2 must app_only: Switch,
        3 must subfolders: Switch,
        4 must not_before: Setting<LeaderTime>,
        5 must expires: Setting<LeaderTime>,
        6 must expires_after_open: Setting<Seconds>,
        7 must idle_expiry: Setting<Seconds>,
        8 must one_time: Switch,
        9 must most_downloads: Setting<CountLimit>,
        10 must most_bytes: Setting<BytesLimit>,
        11 must most_devices: Setting<DevicesLimit>,
        12 must rights: Rights,
        13 must upload: Switch,
        14 must edit: Switch,
        15 must comment: Switch,
        16 must reshare: Switch,
        17 must watermark: Switch,
        18 must notify: Notify,
        19 must open_log: Switch,
        20 must title: Setting<SealedTitle>,
        21 must message: Setting<SealedMessage>,
        22 must slug: Setting<Slug>,
    }
}

words! {
    /// The name of an option, for an answer that says which one is the matter.
    LinkOption {
        1 Audience,
        2 Password,
        3 AppOnly,
        4 Kind,
        5 Subfolders,
        6 NotBefore,
        7 Expires,
        8 ExpiresAfterOpen,
        9 IdleExpiry,
        10 OneTime,
        11 MostDownloads,
        12 MostBytes,
        13 MostDevices,
        14 Rights,
        15 Upload,
        16 Edit,
        17 Comment,
        18 Reshare,
        19 Watermark,
        20 Notify,
        21 OpenLog,
        22 Title,
        23 Message,
        24 Slug,
    }
}

/// How many names of options there are.
const OPTIONS: u32 = 24;

choice! {
    /// How much of an object a link may read.
    #[derive(Copy)]
    PartOfObject {
        1 Whole,
        2 Bytes { from: ReadBytes, count: ReadLength },
    }
}

header! {
    /// An object, or a part of it, that a link may read. Nothing else of a pack is given out.
    LinkGrant {
        1 must object: ObjectName,
        2 must part: PartOfObject,
    }
}

header! {
    /// The key of a link, wrapped to one of the people for whom it is.
    LinkWrap {
        1 must member: MemberId,
        2 must key: KeyId,
        3 must envelope: Envelope,
    }
}

header! {
    /// What belongs to the key of a link and changes with it. It is the body of `link_create`, and of a `link_update` that gives a new key.
    LinkParts {
        1 must grants: List<LinkGrant, 0, LINK_GRANTS_MOST>,
        /// What the server needs to check the password. A link without a password has none.
        2 must password: Setting<PasswordRecord>,
        3 must wraps: List<LinkWrap, 0, LINK_WRAPS_MOST>,
        /// The key of the link for those who manage it. Without this it would stand only in the address, and nobody could copy the link again on another
        /// computer, or read its title in the list. The server gives it back only to somebody who may change the link.
        4 must own: SealedLinkKey,
    }
}

header! {
    /// The file request that belongs to a link. A visitor seals his files to its public key.
    ///
    /// The maker of the link seals this key with the key of the link, and the server only keeps it. The server has no key of a link, so it cannot put its
    /// own key there and read what people send. The number of the request is open, because the server has to find the request.
    LinkRequest {
        1 must id: RequestId,
        2 must key: SealedRequestKey,
    }
}

// ---- link_create ----

header! {
    /// Makes a link. The body is [`LinkParts`].
    LinkCreate {
        /// The device draws the id. When the answer is lost, it asks again with the same id, and there is one link and not two.
        1 must link: PublicLinkId,
        2 must space: SpaceId,
        3 must kind: LinkKind,
        /// The sealed list of what the link shows, with the keys of its pieces.
        4 must manifest: ObjectName,
        5 must options: LinkOptions,
        /// The file request for what people send back, or for asking to be let in.
        6 must request: Setting<LinkRequest>,
        /// The log for comments.
        7 must comments: Setting<LogName>,
    }
}

choice! {
    /// What became of a new link.
    LinkMade {
        /// It is there, since `time`. The policy of the account may have made some options stricter, and those stand here. The next change names `changed`.
        1 Now { again: Again, time: LeaderTime, forced: List<LinkOption, 0, OPTIONS>, changed: LinkRevision },
        2 SlugTaken,
        /// The policy does not allow these options.
        3 PolicyForbids { options: List<LinkOption, 1, OPTIONS> },
        /// These options contradict each other, or something that they need is missing. Example: a readable name without a password.
        4 Contradicts { options: List<LinkOption, 1, OPTIONS> },
        /// Another link has this id. The device draws a new one.
        5 IdTaken,
    }
}

header! {
    LinkCreateAnswer {
        1 must outcome: LinkMade,
    }
}

impl Ask for LinkCreate {
    const VERB: Verb = Verb::LinkCreate;
    type Answer = LinkCreateAnswer;

    fn right(&self) -> Right {
        Right::Read
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(LinkParts::MOST)
    }

    fn check(&self) -> Result<(), Bad> {
        self.options.audience.check()
    }
}

impl Answer for LinkCreateAnswer {}

// ---- link_update ----

choice! {
    /// What a `link_update` does.
    LinkUpdating {
        /// Changes options that do not touch the key. The body is [`LinkChanges`]. All of them count, or none.
        1 Options,
        /// Changes the groups for which the link is.
        2 Audience { to: Audience },
        /// A live folder has a new version. The body is [`LinkGrants`].
        3 Repoint { manifest: ObjectName },
        /// Gives the link a new key, because fewer people may open it from now on. The body is [`LinkParts`]. The link gets the new id `to`, which the
        /// device draws, and its old address opens nothing from this moment on.
        ///
        /// The title and the message are sealed with the key of the link, so they come anew with it: what is `Unset` here is gone. With a second question
        /// for them the link would have texts that nobody can open, until that question arrives.
        4 Rotate {
            to: PublicLinkId,
            kind: LinkKind,
            subfolders: Switch,
            audience: Audience,
            manifest: ObjectName,
            request: Setting<LinkRequest>,
            title: Setting<SealedTitle>,
            message: Setting<SealedMessage>,
        },
        5 Pause,
        6 Resume,
    }
}

header! {
    /// Changes a link. When it was changed since `seen`, the answer is `conflict` with [`crate::refuse::Lost::Link`]. Example: Anna takes the password off, and
    /// at the same time Bob, who has seen the password, lets everybody in. Without `seen` both would count.
    LinkUpdate {
        1 must link: PublicLinkId,
        2 must seen: LinkRevision,
        3 must change: LinkUpdating,
    }
}

choice! {
    /// The new value of one option.
    LinkChange {
        1 AppOnly { to: Switch },
        2 NotBefore { to: Setting<LeaderTime> },
        3 Expires { to: Setting<LeaderTime> },
        4 ExpiresAfterOpen { to: Setting<Seconds> },
        5 IdleExpiry { to: Setting<Seconds> },
        6 OneTime { to: Switch },
        7 MostDownloads { to: Setting<CountLimit> },
        8 MostBytes { to: Setting<BytesLimit> },
        9 MostDevices { to: Setting<DevicesLimit> },
        10 Rights { to: Rights },
        11 Upload { to: Switch },
        12 Edit { to: Switch },
        13 Comment { to: Switch },
        14 Reshare { to: Switch },
        15 Watermark { to: Switch },
        16 Notify { to: Notify },
        17 OpenLog { to: Switch },
        18 Title { to: Setting<SealedTitle> },
        19 Message { to: Setting<SealedMessage> },
        20 Slug { to: Setting<Slug> },
        /// A link that had no file request gets one.
        21 Request { to: LinkRequest },
        /// A link that had no log for comments gets one.
        22 Comments { to: LogName },
        /// Lets one more person in.
        23 Person { wrap: LinkWrap },
    }
}

header! {
    /// The body of a `link_update` that changes options, in the order of their numbers. Each option stands there once, and of the people who are let in each
    /// one once, in the order of their ids.
    LinkChanges {
        1 must changes: List<LinkChange, 1, LINK_CHANGES_MOST>,
    }
}

impl LinkChange {
    /// Where the change stands in the list.
    fn place(&self) -> (u64, Option<MemberId>) {
        let person = if let LinkChange::Person { wrap } = self {
            Some(wrap.member)
        } else {
            None
        };
        (self.number(), person)
    }
}

impl Body for LinkChanges {
    /// Example: "ends on Friday" and "has no end" in one change. Which of the two counts would depend on who reads the list, so it is refused.
    fn check(&self) -> Result<(), Bad> {
        let changes = self.changes.as_slice();
        if changes.is_sorted_by(|one, next| one.place() < next.place()) {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "changes" })
        }
    }
}

header! {
    /// The body of a `link_update` for a new version of a live folder.
    LinkGrants {
        1 must grants: List<LinkGrant, 0, LINK_GRANTS_MOST>,
    }
}

words! {
    /// Who paused a link.
    PausedBy {
        1 Owner,
        /// Several people reported it. It stays like this until the operator has decided.
        2 Reports,
        3 Operator,
        /// Whoever made the link has locked all her other devices since, and nobody has brought it back. [`LinkUpdating::Resume`] does. Example: Anna's
        /// laptop is stolen, and she locks everything but her phone. Her links wait, because the thief may have made some of them.
        4 Lock,
    }
}

choice! {
    /// What became of a change.
    LinkUpdated {
        /// `changed` is what the next change names as `seen`.
        1 Now { again: Again, forced: List<LinkOption, 0, OPTIONS>, changed: LinkRevision },
        /// The link has the new key and the new id.
        2 Rotated { again: Again, changed: LinkRevision },
        /// This would let somebody open the link with a key that he should no longer have. It needs [`LinkUpdating::Rotate`].
        3 NeedsNewKey { options: List<LinkOption, 1, OPTIONS> },
        /// Reports or the operator paused it, and nobody changes it now. It never says `Owner` or `Lock`: such a link can be changed as before.
        4 Frozen { by: PausedBy },
        /// The link was ended.
        5 Over,
        6 SlugTaken,
        7 PolicyForbids { options: List<LinkOption, 1, OPTIONS> },
        8 Contradicts { options: List<LinkOption, 1, OPTIONS> },
        /// Only a live folder gets a new version.
        9 NotLive,
        /// The link has a file request, a log or this person already, and it is not the one of this question.
        10 HasOne,
        /// Another link has the id that was drawn for the new key. The device draws another one.
        11 IdTaken,
    }
}

header! {
    LinkUpdateAnswer {
        1 must outcome: LinkUpdated,
    }
}

impl Ask for LinkUpdate {
    const VERB: Verb = Verb::LinkUpdate;
    type Answer = LinkUpdateAnswer;

    fn right(&self) -> Right {
        match self.change {
            LinkUpdating::Repoint { .. } => Right::Change,
            LinkUpdating::Options
            | LinkUpdating::Audience { .. }
            | LinkUpdating::Rotate { .. }
            | LinkUpdating::Pause
            | LinkUpdating::Resume => Right::Manage,
        }
    }

    fn body(&self) -> BodyLength {
        match &self.change {
            LinkUpdating::Options => BodyLength::UpTo(LinkChanges::MOST),
            LinkUpdating::Repoint { .. } => BodyLength::UpTo(LinkGrants::MOST),
            LinkUpdating::Rotate { .. } => BodyLength::UpTo(LinkParts::MOST),
            LinkUpdating::Audience { .. } | LinkUpdating::Pause | LinkUpdating::Resume => {
                BodyLength::None
            }
        }
    }

    fn check(&self) -> Result<(), Bad> {
        match &self.change {
            LinkUpdating::Audience { to: audience } | LinkUpdating::Rotate { audience, .. } => {
                audience.check()
            }
            LinkUpdating::Options
            | LinkUpdating::Repoint { .. }
            | LinkUpdating::Pause
            | LinkUpdating::Resume => Ok(()),
        }
    }
}

impl Answer for LinkUpdateAnswer {}

// ---- link_revoke ----

header! {
    /// Ends links, one or many at once.
    LinkRevoke {
        1 must links: List<PublicLinkId, 1, LINKS_MOST>,
    }
}

words! {
    /// What became of one link of a `link_revoke`.
    LinkEnded {
        1 Now,
        2 Already,
        3 NotThere,
        /// The link is somebody else's, and this one may not manage it.
        4 NotAllowed,
    }
}

header! {
    /// One outcome for each link, in the order of the question.
    LinkRevokeAnswer {
        1 must outcomes: List<LinkEnded, 1, LINKS_MOST>,
    }
}

impl Ask for LinkRevoke {
    const VERB: Verb = Verb::LinkRevoke;
    type Answer = LinkRevokeAnswer;

    /// The links can lie in several spaces. So the node looks for each one by itself whether he may manage it, and [`LinkEnded::NotAllowed`] is its
    /// answer for the others.
    fn right(&self) -> Right {
        Right::Own
    }
}

impl Answer for LinkRevokeAnswer {}

impl LinkRevokeAnswer {
    /// Each link with its outcome.
    ///
    /// # Errors
    ///
    /// Another number of outcomes than links. Nobody knows then which belongs to which.
    pub fn pairs(&self, asked: &LinkRevoke) -> Result<Vec<(PublicLinkId, LinkEnded)>, Bad> {
        let (links, outcomes) = (asked.links.as_slice(), self.outcomes.as_slice());
        if links.len() == outcomes.len() {
            Ok(links
                .iter()
                .copied()
                .zip(outcomes.iter().copied())
                .collect())
        } else {
            Err(Bad::NotAllowed { field: "outcomes" })
        }
    }
}

// ---- link_list ----

choice! {
    /// Which links.
    #[derive(Copy)]
    LinksOf {
        /// All that the person made, and all that he manages.
        1 Everything,
        2 Space { space: SpaceId },
        3 One { link: PublicLinkId },
    }
}

choice! {
    /// Where a part of the list begins.
    #[derive(Copy)]
    AfterLink {
        1 Start,
        2 Link { link: PublicLinkId },
    }
}

header! {
    LinkList {
        1 must of: LinksOf,
        2 must after: AfterLink,
        3 must most: Count,
    }
}

header! {
    /// The body is a row of [`Link`], in the order of their ids.
    LinkListAnswer {
        /// How many links follow. When fewer come, the answer broke off.
        1 must rows: Rows,
        2 must rest: Rest,
    }
}

choice! {
    /// Whether a link works.
    LinkState {
        1 Open,
        /// By everybody who is in the list. Somebody can have paused a link herself before she locked her other devices: then it says `Owner` and `Lock`.
        2 Paused { by: List<PausedBy, 1, 4> },
        3 Ended { time: LeaderTime },
    }
}

header! {
    /// How often a link was used. No row says by whom.
    LinkUse {
        1 must downloads: Amount,
        2 must bytes: Amount,
        3 must devices: Amount,
        4 must first_open: Setting<LeaderTime>,
        5 must last_open: Setting<LeaderTime>,
    }
}

header! {
    /// One link of the list.
    Link {
        1 must link: PublicLinkId,
        2 must space: SpaceId,
        3 must by: MemberId,
        4 must made: LeaderTime,
        5 must kind: LinkKind,
        6 must manifest: ObjectName,
        7 must options: LinkOptions,
        8 must password: Switch,
        9 must state: LinkState,
        10 must used: LinkUse,
        11 must request: Setting<LinkRequest>,
        12 must comments: Setting<LogName>,
        /// Whoever changes the link names this number.
        13 must changed: LinkRevision,
        /// What [`LinkParts`] brought, for somebody who may change this link: whoever made it, and a manager of the space. Every other reader of the
        /// space gets `Unset`. Example: Bob only reads in the space and is taken out in the evening. With this he would still have the whole address of
        /// each link, and a link goes on when the space gets a new key.
        14 must own: Setting<SealedLinkKey>,
    }
}

impl Ask for LinkList {
    const VERB: Verb = Verb::LinkList;
    type Answer = LinkListAnswer;

    /// [`LinksOf::Everything`] names no space. There the node looks for each link by itself whether he may see it, and leaves out the others.
    fn right(&self) -> Right {
        match self.of {
            LinksOf::Everything => Right::Own,
            LinksOf::Space { .. } | LinksOf::One { .. } => Right::Read,
        }
    }

    fn check(&self) -> Result<(), Bad> {
        match (self.of, self.after) {
            // One link has no second part, and an empty answer would say that it is not there.
            (LinksOf::One { .. }, AfterLink::Link { .. }) => {
                Err(Bad::NotAllowed { field: "after" })
            }
            (LinksOf::One { .. }, AfterLink::Start)
            | (LinksOf::Everything | LinksOf::Space { .. }, _) => Ok(()),
        }
    }
}

impl Answer for LinkListAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::Frames { each: Link::MOST }
    }

    fn check(&self) -> Result<(), Bad> {
        self.rest.check(self.rows)
    }
}

// ---- link_resolve ----

choice! {
    /// The link as it stands in its address.
    AskedLink {
        1 Id { link: PublicLinkId },
        2 Slug { slug: Slug },
    }
}

words! {
    /// What somebody does with a link.
    LinkStep {
        /// Looks at the page in front of it. A mail program that looks at every address does this, and it does not count.
        1 Look,
        /// Opens it: a person has pressed the button.
        2 Open,
        /// Opens it, and was told before that the one who made the link sees who opened it.
        3 OpenAndBeNamed,
        /// Goes on with a link that he opened before, when its credential is about to run out.
        4 GoOn,
    }
}

header! {
    /// Asks what a link shows. The answer brings a credential for its files.
    LinkResolve {
        1 must asked: AskedLink,
        2 must step: LinkStep,
        /// For a link that counts devices.
        3 must device: Setting<DeviceToken>,
    }
}

words! {
    /// By which rule the time of a link is over.
    LinkExpiry {
        1 Date,
        2 AfterOpen,
        3 Idle,
    }
}

choice! {
    /// What a node says about a link. The cases are those of `azlin_links::resolve::ResolveRefusal`; a link that is not there is `not_found`. A
    /// stranger who may not open the link gets the same answer whether it works or not.
    LinkOpened {
        /// The body is an [`OpenLink`].
        1 Open,
        /// The answer to [`LinkStep::Look`]. The body is a [`LinkFace`].
        2 Face,
        3 SignIn,
        4 NotForYou,
        /// The one who made it has to let him in. With a request the person can ask there.
        5 AskFirst { request: Setting<LinkRequest> },
        /// `link_login` comes first.
        6 Password,
        /// The one who made the link sees who opens it. The person has to be told.
        7 WillBeNamed,
        8 Ended,
        9 Used,
        10 Blocked,
        11 Paused,
        /// The account has no public links at the moment.
        12 NoPublicLinks,
        13 NotYet { opens: LeaderTime },
        14 Expired { by: LinkExpiry },
        15 NoDownloadsLeft,
        16 NoBytesLeft,
        /// The link counts devices, and the question names none.
        17 WhichDevice,
        18 TooManyDevices,
        19 EnoughForToday { wait: Seconds },
        /// The link has another key by now.
        20 OldCredential,
    }
}

header! {
    LinkResolveAnswer {
        1 must outcome: LinkOpened,
    }
}

header! {
    /// What the page in front of a link shows.
    LinkFace {
        1 must kind: LinkKind,
        2 must title: Setting<SealedTitle>,
        3 must message: Setting<SealedMessage>,
        4 must password: Switch,
        5 must app_only: Switch,
        6 must open_log: Switch,
    }
}

header! {
    /// An open link.
    OpenLink {
        1 must link: PublicLinkId,
        2 must space: SpaceId,
        3 must kind: LinkKind,
        4 must manifest: ObjectName,
        /// It reads what the link shows and nothing else, and it is good for a quarter of an hour.
        5 must credential: CredentialBytes,
        6 must until: LeaderTime,
        7 must rights: Rights,
        8 must watermark: Switch,
        9 must title: Setting<SealedTitle>,
        10 must message: Setting<SealedMessage>,
        /// The key of the link, wrapped to the one who asks, for a link to named people.
        11 must key: Setting<Envelope>,
        /// Where he can put files, when the link takes some.
        12 must request: Setting<LinkRequest>,
        /// Where he can write comments, when the link takes some.
        13 must comments: Setting<LogName>,
    }
}

impl Ask for LinkResolve {
    const VERB: Verb = Verb::LinkResolve;
    type Answer = LinkResolveAnswer;

    fn right(&self) -> Right {
        Right::Anybody
    }
}

impl Answer for LinkResolveAnswer {
    fn body(&self) -> BodyLength {
        match self.outcome {
            LinkOpened::Open => BodyLength::UpTo(OpenLink::MOST),
            LinkOpened::Face => BodyLength::UpTo(LinkFace::MOST),
            _ => BodyLength::None,
        }
    }
}

// ---- link_login ----

choice! {
    /// The two messages of the check of a password (`azlin_linkpass`). The password itself never leaves the device.
    #[derive(Copy)]
    LoginStep {
        /// Asks for the salt and for how much work the device has to do. There is no body.
        1 First,
        /// The body is the proof, 32 bytes.
        2 Second { login: LoginId },
    }
}

header! {
    /// Checks the password of a link. A link that is not there answers like one with a wrong password, so nobody finds out which ids are given out.
    LinkLogin {
        1 must asked: AskedLink,
        2 must step: LoginStep,
    }
}

words! {
    /// Whose guesses were too many. The two have limits of their own, and only for the second one the maker of the link is told.
    Guesses {
        /// Those of this client.
        1 Yours,
        /// Those of everybody together, for this link.
        2 Everybodys,
    }
}

choice! {
    #[derive(Copy)]
    LoginOutcome {
        /// The body is the salt and the amount of work. The second message names `login`.
        1 GoOn { login: LoginId },
        /// The password is right. `link_resolve` on this connection opens the link.
        2 Right,
        3 Wrong { left: GuessesLeft },
        /// Too many guesses. Until then no password is looked at.
        4 TooMany { whose: Guesses, until: LeaderTime },
        /// The link has no password.
        5 NoPassword,
    }
}

header! {
    LinkLoginAnswer {
        1 must outcome: LoginOutcome,
    }
}

impl Ask for LinkLogin {
    const VERB: Verb = Verb::LinkLogin;
    type Answer = LinkLoginAnswer;

    fn right(&self) -> Right {
        Right::Anybody
    }

    fn body(&self) -> BodyLength {
        match self.step {
            LoginStep::First => BodyLength::None,
            LoginStep::Second { .. } => BodyLength::Exactly(LOGIN_PROOF),
        }
    }
}

impl Answer for LinkLoginAnswer {
    fn body(&self) -> BodyLength {
        match self.outcome {
            LoginOutcome::GoOn { .. } => BodyLength::UpTo(LOGIN_MOST),
            LoginOutcome::Right
            | LoginOutcome::Wrong { .. }
            | LoginOutcome::TooMany { .. }
            | LoginOutcome::NoPassword => BodyLength::None,
        }
    }
}
