//! The links of a space: made, listed, changed, ended, and given a new address.
//!
//! ```text
//! let links = device.links(space);
//! let made = links.make(Share { files, title: Some("Offer"), ..Share::new(LinkKind::FolderSnapshot, Audience::Anyone) })?;
//! copy(made.address("https://drive.azlin.io")?);
//! for link in links.mine()?.links { show(link.title, link.row.used) }
//! links.end(&[made.link])?;
//! ```
//!
//! The key of a link is drawn here and stands in its address. The storage gets the list of the files sealed with this key, so it can say who
//! may fetch the sealed pieces, and it cannot read the names. What a link is made of is decided in [`azlin_linkkit`], and which options go
//! together in `azlin_links`, by the servers.
//!
//! Links for named people are not made here: their key goes into an envelope for each person, and nobody makes these envelopes yet.
//!
//! Every function here waits for the network, so none is called from the thread of a window.

use std::{fmt, sync::Arc};

use azlin_client::{Beside, Found, LinkPage, NotDone, TooFewReceipts};
use azlin_content::{
    pack::{SealKey, SealedPack},
    PackId,
};
use azlin_known::Read;
use azlin_linkkit::{
    list::{NotMade, SharedFile, SharedList, Source},
    make::{changes, may_begin_empty, new_version, plain, NewLink, NoLink, Wish},
    mine::{Keys as LinkKeys, Mine, NoAddress},
    own::Own,
    request::{SendBack, SendTo},
    LinkUrl, PublicLinkId, Slug, UrlError,
};
use azlin_regbase::RequestId;
use azlin_requests::is_over;
use azlin_seams::{Epoch, OsEntropy, SpaceId};
use azlin_spaces::RekeyReason;
use azlin_wire::{
    ids::ObjectName,
    limits::LINKS_MOST,
    refuse::{Conflict, Lost, Refusal},
    values::{List, Setting, Switch},
    verbs::{
        AfterLink, Audience, Link, LinkChange, LinkCreate, LinkEnded, LinkKind, LinkMade,
        LinkOption, LinkOptions, LinkParts, LinkRevoke, LinkState, LinkUpdate, LinkUpdated,
        LinkUpdating, LinksOf, PausedBy, Rest,
    },
};
use azul_crypto::Policy;
use azul_storage::{runtime::block_on, time::now_unix, DriveError};

use super::{
    fault::Fault,
    reads::SpaceReads,
    space_change::NotChanged,
    this_device::{HowNew, ThisDevice},
};
use crate::space::Keys;

/// How often one question is sent when nobody knows whether it was done. The storage takes the same question once.
const SENDS: usize = 3;
/// How often another id is drawn when a link has it already. With 60 random bits it happens to nobody.
const IDS: usize = 3;
/// The most links that [`SpaceLinks::mine`] reads.
const SHOWN_MOST: usize = 10_000;

/// Why a link was not made or not changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkFault {
    /// The storage did not answer, or it refused, for example because this person may not make links here.
    Storage(Fault),
    /// Too many files, too long a title, or too short a password.
    NotSealed(NoLink),
    /// Another link has this readable name.
    NameTaken,
    /// The rules of the account do not allow these options.
    NotAllowed(Vec<LinkOption>),
    /// These options do not go together, or something that they need is missing. Example: a readable name without a password.
    Contradicts(Vec<LinkOption>),
    /// Fewer people may open the link than before, so it needs a new address: [`SpaceLinks::renew`].
    NeedsNewAddress(Vec<LinkOption>),
    /// Somebody has changed the link in the meantime. The person sees it as it is now before he says it again.
    ChangedMeanwhile,
    /// Several people have reported it, or the operator of the storage has paused it.
    Frozen(PausedBy),
    /// It has ended.
    Over,
    /// Only a folder that shows every change gets a new list.
    NotLive,
    /// It has a file request, a log for comments or this person already, and it is another one.
    HasOne,
    /// The keys of the link are not here.
    NoKeys(NoAddress),
    /// It has a password, and nobody has typed it. What the storage keeps to check the password belongs to the old address.
    NeedsPassword,
    /// It is for named people.
    NamedPeople,
    /// The storage does not have the list of its files any more, or another one.
    NoList,
    /// The link takes files too, and its new address did not get the new file request that it needs. The old address still works.
    NoRequest(NotChanged),
    /// Somebody was taken out of the space, and the new key of the space is not made yet. A device of a manager does that by itself.
    KeyDue,
    /// Too few servers of the storage have signed that they hold the list of the files. A link whose list gets lost opens nothing, so none is
    /// made.
    TooFewServers(TooFewReceipts),
}

impl fmt::Display for LinkFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LinkFault::Storage(why) => why.fmt(f),
            LinkFault::NotSealed(why) => why.fmt(f),
            LinkFault::NameTaken => f.write_str("another link has this name"),
            LinkFault::NotAllowed(options) => {
                write!(f, "the rules of the account do not allow {options:?}")
            }
            LinkFault::Contradicts(options) => {
                write!(f, "these options do not go together: {options:?}")
            }
            LinkFault::NeedsNewAddress(options) => {
                write!(f, "the link needs a new address because of {options:?}")
            }
            LinkFault::ChangedMeanwhile => {
                f.write_str("somebody has changed this link in the meantime")
            }
            LinkFault::Frozen(PausedBy::Reports) => {
                f.write_str("this link was reported and is paused")
            }
            LinkFault::Frozen(PausedBy::Operator | PausedBy::Owner | PausedBy::Lock) => {
                f.write_str("this link is paused")
            }
            LinkFault::Over => f.write_str("this link has ended"),
            LinkFault::NotLive => f.write_str("this link shows the files as they were"),
            LinkFault::HasOne => f.write_str("this link has one already"),
            LinkFault::NoKeys(why) => why.fmt(f),
            LinkFault::NeedsPassword => {
                f.write_str("the password of this link is needed once more")
            }
            LinkFault::NamedPeople => {
                f.write_str("a link for named people gets no new address; make a new link")
            }
            LinkFault::NoList => f.write_str("the storage does not have the list of this link"),
            LinkFault::NoRequest(why) => {
                write!(f, "the link takes files, and it got no new place for them: {why}")
            }
            LinkFault::KeyDue => {
                f.write_str("the space gets a new key first; try it again in a moment")
            }
            LinkFault::TooFewServers(_) => {
                f.write_str("too few servers of the storage have kept the link; try it again")
            }
        }
    }
}

impl std::error::Error for LinkFault {}

impl From<Fault> for LinkFault {
    fn from(why: Fault) -> LinkFault {
        if let Fault::NoAnswer(NotDone::Refused(refusal)) = &why {
            if let Refusal::Conflict(Conflict {
                with: Lost::Link { .. },
            }) = refusal.to_ask_next()
            {
                return LinkFault::ChangedMeanwhile;
            }
        }
        LinkFault::Storage(why)
    }
}

impl From<DriveError> for LinkFault {
    fn from(why: DriveError) -> LinkFault {
        LinkFault::Storage(why.into())
    }
}

impl<E: Into<NoLink>> From<NotSealed<E>> for LinkFault {
    fn from(NotSealed(why): NotSealed<E>) -> LinkFault {
        LinkFault::NotSealed(why.into())
    }
}

/// An error of [`azlin_linkkit::make`] on its way to a [`LinkFault`].
struct NotSealed<E>(E);

/// What the person shares.
#[derive(Debug)]
pub struct Share<'a> {
    /// The files, with their names as the visitor sees them.
    pub files: Vec<SharedFile>,
    pub kind: LinkKind,
    /// The options. The title and the message in them are not looked at, because the two below are sealed.
    pub options: LinkOptions,
    pub title: Option<&'a str>,
    /// For whoever opens it.
    pub message: Option<&'a str>,
    pub password: Option<&'a str>,
    /// Where a visitor can put files.
    pub request: Option<&'a SendTo>,
}

impl Share<'_> {
    /// A link without an end, a limit or a password.
    #[must_use]
    pub fn new(kind: LinkKind, audience: Audience) -> Share<'static> {
        Share {
            files: Vec::new(),
            kind,
            options: plain(audience),
            title: None,
            message: None,
            password: None,
            request: None,
        }
    }
}

/// A link that was made, or that has got a new address.
#[derive(Clone, Debug)]
pub struct MadeLink {
    pub link: PublicLinkId,
    /// The options that the rules of the account have made stricter, for example an earlier end.
    pub forced: Vec<LinkOption>,
    own: Own,
    name: Setting<Slug>,
}

impl MadeLink {
    /// The whole link of the service `base`. A secret.
    ///
    /// # Errors
    ///
    /// [`UrlError::BadBase`].
    pub fn address(&self, base: &str) -> Result<LinkUrl, UrlError> {
        let link = self.own.address(base, self.link)?;
        Ok(match &self.name {
            Setting::Is(name) => link.named(name.clone()),
            Setting::Unset => link,
        })
    }
}

/// "My links" of a space.
#[derive(Clone, Debug)]
pub struct MyLinks {
    pub links: Vec<Mine>,
    /// [`Rest::More`]: there are more links than any window shows.
    pub rest: Rest,
}

impl MyLinks {
    /// Those that have not ended. A paused one is among them, because it can go on.
    pub fn alive(self) -> impl Iterator<Item = Mine> {
        let has_ended = |link: &Mine| matches!(link.row.state, LinkState::Ended { .. });
        self.links.into_iter().filter(move |link| !has_ended(link))
    }
}

/// What came of giving all links of a space new addresses.
#[derive(Debug, Default)]
pub struct Renewed {
    pub done: Vec<MadeLink>,
    /// They have a password. Somebody types it for each of them, or makes up a new one: [`SpaceLinks::renew`].
    pub need_password: Vec<Mine>,
    /// Their old addresses still work.
    pub failed: Vec<(Mine, LinkFault)>,
}

/// What this module asks the storage. In the program it is [`ThisDevice`].
pub(super) trait LinkStorage: Send + Sync {
    /// Stores the sealed list of a link on as many servers as every object of the storage.
    fn store(&self, space: SpaceId, list: SealedPack) -> Result<(), LinkFault>;
    /// Reads it. The bytes are those of this id.
    fn read(&self, space: SpaceId, list: PackId) -> Result<Found<Vec<u8>>, Fault>;
    /// A link names the list now, so this computer need not remember that it has sent it.
    fn is_named(&self, space: SpaceId, list: PackId);
    fn create(&self, ask: &LinkCreate, parts: &LinkParts) -> Result<LinkMade, Fault>;
    fn update(&self, ask: &LinkUpdate, beside: Beside<'_>) -> Result<LinkUpdated, Fault>;
    fn revoke(&self, ask: &LinkRevoke) -> Result<Vec<LinkEnded>, Fault>;
    fn page(&self, of: LinksOf, after: AfterLink) -> Result<LinkPage, Fault>;
    /// Reads the lists of the space anew, and says why it needs another key when it does.
    fn key_due(&self, space: SpaceId) -> Result<Option<RekeyReason>, Fault>;
    /// A new file request in the place of `old`, with the same limits. `None`: the old one is over, so nothing takes its place.
    fn another_request(
        &self,
        space: SpaceId,
        old: RequestId,
    ) -> Result<Option<SendTo>, NotChanged>;
    /// Nothing comes in through this request any more.
    fn end_request(&self, space: SpaceId, request: RequestId) -> Result<(), NotChanged>;
}

impl LinkStorage for ThisDevice {
    fn store(&self, space: SpaceId, list: SealedPack) -> Result<(), LinkFault> {
        let stored = self.asked(|| Ok(block_on(self.client().store(space, list.clone()))??))?;
        // This computer keeps no copy of the list.
        stored
            .stored
            .map(|_receipts| ())
            .map_err(LinkFault::TooFewServers)
    }

    fn read(&self, space: SpaceId, list: PackId) -> Result<Found<Vec<u8>>, Fault> {
        self.asked(|| Ok(block_on(self.client().pack(space, list))??))
    }

    fn is_named(&self, space: SpaceId, list: PackId) {
        // drop: a note that stays costs one question at the next start
        drop(block_on(self.client().settle(space, &[list])));
    }

    fn create(&self, ask: &LinkCreate, parts: &LinkParts) -> Result<LinkMade, Fault> {
        let said = self.asked(|| Ok(block_on(self.client().link_create(ask.clone(), parts))??))?;
        Ok(said.to_check())
    }

    fn update(&self, ask: &LinkUpdate, beside: Beside<'_>) -> Result<LinkUpdated, Fault> {
        let said = self.asked(|| Ok(block_on(self.client().link_update(ask.clone(), beside))??))?;
        Ok(said.to_check())
    }

    fn revoke(&self, ask: &LinkRevoke) -> Result<Vec<LinkEnded>, Fault> {
        let said = self.asked(|| Ok(block_on(self.client().link_revoke(ask.clone()))??))?;
        Ok(said.to_check())
    }

    fn page(&self, of: LinksOf, after: AfterLink) -> Result<LinkPage, Fault> {
        let said = self.asked(|| Ok(block_on(self.client().links(of, after))??))?;
        Ok(said.to_check())
    }

    fn key_due(&self, space: SpaceId) -> Result<Option<RekeyReason>, Fault> {
        Ok(self.space(space, HowNew::Now)?.list.state().rekey_due())
    }

    fn another_request(
        &self,
        space: SpaceId,
        old: RequestId,
    ) -> Result<Option<SendTo>, NotChanged> {
        let seen = self.space(space, HowNew::Now)?;
        let now = self.now()?;
        let row = seen.list.state().request(&old);
        if row.is_none_or(|row| is_over(row, now)) {
            return Ok(None);
        }
        // The function of the device itself, not this one: the program finds it first.
        ThisDevice::another_request(self, space, old).map(Some)
    }

    fn end_request(&self, space: SpaceId, request: RequestId) -> Result<(), NotChanged> {
        ThisDevice::end_request(self, space, request)
    }
}

/// The links of one space.
#[derive(Clone)]
pub struct SpaceLinks {
    pub(super) storage: Arc<dyn LinkStorage>,
    pub(super) keys: Arc<dyn Keys>,
    pub(super) space: SpaceId,
}

impl fmt::Debug for SpaceLinks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SpaceLinks({})", self.space)
    }
}

impl ThisDevice {
    /// The links of a space.
    #[must_use]
    pub fn links(&self, space: SpaceId) -> SpaceLinks {
        SpaceLinks {
            storage: Arc::new(self.clone()),
            keys: Arc::new(SpaceReads::new(self.clone(), space)),
            space,
        }
    }
}

impl SpaceLinks {
    /// Makes a link. With a password this takes about a second and 128 MiB of memory.
    ///
    /// # Errors
    ///
    /// See [`LinkFault`]. When the storage gave no answer three times, the link may be there all the same, and it stands in
    /// [`SpaceLinks::mine`] then.
    pub fn make(&self, share: Share<'_>) -> Result<MadeLink, LinkFault> {
        // Said before a password is worked on for a second and a list is stored.
        if share.files.is_empty() && !may_begin_empty(share.kind, share.request.is_some()) {
            return Err(LinkFault::NotSealed(NoLink::List(NotMade::Empty)));
        }
        let audience = &share.options.audience;
        let mut link = NewLink::draw(
            &Policy::strongest(),
            audience,
            share.password,
            &mut OsEntropy,
        )
        .map_err(NotSealed)?;
        let (files, list) = self.store(link.own(), share.files)?;
        let wish = Wish {
            space: self.space,
            kind: share.kind,
            options: share.options,
            title: share.title,
            message: share.message,
            request: share.request,
            comments: None,
            wraps: Vec::new(),
        };
        let key = self.keys.newest()?;
        for _ in 0..IDS {
            let (ask, parts) = link
                .create(&wish, list, &files, &key, &mut OsEntropy)
                .map_err(NotSealed)?;
            return match surely(|| self.storage.create(&ask, &parts))? {
                LinkMade::Now { forced, .. } => {
                    self.storage.is_named(self.space, list);
                    Ok(MadeLink {
                        link: link.id(),
                        forced: forced.as_slice().to_vec(),
                        own: link.own().clone(),
                        name: wish.options.slug,
                    })
                }
                LinkMade::IdTaken => {
                    link.another_id(&mut OsEntropy).map_err(NotSealed)?;
                    continue;
                }
                LinkMade::SlugTaken => Err(LinkFault::NameTaken),
                LinkMade::PolicyForbids { options } => {
                    Err(LinkFault::NotAllowed(options.as_slice().to_vec()))
                }
                LinkMade::Contradicts { options } => {
                    Err(LinkFault::Contradicts(options.as_slice().to_vec()))
                }
            };
        }
        Err(LinkFault::Storage(Fault::TooManyTries))
    }

    /// The links of the space that this person has made or manages, with what this device can read of them.
    ///
    /// # Errors
    ///
    /// The storage did not give the whole list.
    pub fn mine(&self) -> Result<MyLinks, Fault> {
        let of = LinksOf::Space { space: self.space };
        let mut links = Vec::new();
        let mut after = AfterLink::Start;
        loop {
            let page = self.storage.page(of, after)?;
            links.extend(page.links.into_iter().map(|row| self.read(row)));
            after = match page.next {
                None => {
                    return Ok(MyLinks {
                        links,
                        rest: Rest::End,
                    })
                }
                Some(_) if links.len() >= SHOWN_MOST => {
                    return Ok(MyLinks {
                        links,
                        rest: Rest::More,
                    })
                }
                Some(next) => next,
            };
        }
    }

    /// One link as it is now. `None`: the storage does not have it, or does not show it to this person.
    ///
    /// # Errors
    ///
    /// The storage did not answer.
    pub fn one(&self, link: PublicLinkId) -> Result<Option<Mine>, Fault> {
        let page = self.storage.page(LinksOf::One { link }, AfterLink::Start)?;
        let row = page.links.into_iter().find(|row| row.link == link);
        Ok(row.map(|row| self.read(row)))
    }

    /// Changes options of a link that do not touch its key: its end, a limit, its title. All of the changes count, or none. The answer names
    /// the options that the rules of the account have made stricter.
    ///
    /// # Errors
    ///
    /// See [`LinkFault`].
    pub fn change(
        &self,
        link: &Mine,
        wanted: Vec<LinkChange>,
    ) -> Result<Vec<LinkOption>, LinkFault> {
        // The window offers each option once, so this is a fault of the program.
        let wanted = changes(wanted)
            .ok_or_else(|| Fault::Computer(String::from("these changes contradict each other")))?;
        self.update(link, LinkUpdating::Options, Beside::Changes(&wanted))
    }

    /// Nobody opens the link until [`SpaceLinks::go_on`]. Its address stays.
    ///
    /// # Errors
    ///
    /// See [`LinkFault`].
    pub fn pause(&self, link: &Mine) -> Result<(), LinkFault> {
        self.update(link, LinkUpdating::Pause, Beside::Nothing)
            .map(|_forced| ())
    }

    /// A paused link opens again.
    ///
    /// # Errors
    ///
    /// See [`LinkFault`].
    pub fn go_on(&self, link: &Mine) -> Result<(), LinkFault> {
        self.update(link, LinkUpdating::Resume, Beside::Nothing)
            .map(|_forced| ())
    }

    /// The folder of a [`LinkKind::FolderLive`] has other files now, or none any more. Whoever has the address sees them at the next look.
    ///
    /// # Errors
    ///
    /// See [`LinkFault`].
    pub fn show_now(&self, link: &Mine, files: Vec<SharedFile>) -> Result<(), LinkFault> {
        let (files, list) = self.store(keys_of(link)?, files)?;
        let (change, grants) = new_version(list, &files).map_err(NotSealed)?;
        self.update(link, change, Beside::Grants(&grants))?;
        self.storage.is_named(self.space, list);
        Ok(())
    }

    /// Ends links, and says for each one what became of it, in the order of the question.
    ///
    /// # Errors
    ///
    /// The storage did not answer. Some of them may have ended. The same call again says which.
    pub fn end(&self, links: &[PublicLinkId]) -> Result<Vec<LinkEnded>, Fault> {
        let mut ended = Vec::with_capacity(links.len());
        for some in links.chunks(LINKS_MOST as usize) {
            let Some(links) = List::new(some.to_vec()) else {
                return Err(Fault::Computer(String::from(
                    "these are too many links for one question",
                )));
            };
            let ask = LinkRevoke { links };
            ended.extend(surely(|| self.storage.revoke(&ask))?);
        }
        Ok(ended)
    }

    /// Gives a link a new address. The old one opens nothing from then on. The files, the options, the title and the message stay.
    ///
    /// When visitors can also send files, the new address takes them with the same limits. What came in through the old one stays where it is.
    ///
    /// Example: Carl was a manager of the space and could copy each of its links. He was taken out this morning, and he may still have them.
    ///
    /// `password` is the one of the link, or another one, for a link that has a password.
    ///
    /// # Errors
    ///
    /// See [`LinkFault`].
    pub fn renew(&self, link: &Mine, password: Option<&str>) -> Result<MadeLink, LinkFault> {
        self.has_its_new_key()?;
        self.with_new_address(link, password)
    }

    /// Gives a new address to every link of the space that has not ended. An app offers it when a manager was taken out of the space, because he
    /// could copy each of the links.
    ///
    /// # Errors
    ///
    /// The storage did not give the list, or [`LinkFault::KeyDue`]: then no link was changed. What became of each link is in [`Renewed`].
    pub fn renew_all(&self) -> Result<Renewed, LinkFault> {
        self.has_its_new_key()?;
        let mut renewed = Renewed::default();
        for link in self.mine()?.alive() {
            match self.with_new_address(&link, None) {
                Ok(made) => renewed.done.push(made),
                Err(LinkFault::NeedsPassword) => renewed.need_password.push(link),
                Err(why) => renewed.failed.push((link, why)),
            }
        }
        Ok(renewed)
    }

    /// The copy of the keys of a link is sealed with the key of the space. Whoever was taken out still has the one from before.
    fn has_its_new_key(&self) -> Result<(), LinkFault> {
        match self.storage.key_due(self.space)? {
            Some(RekeyReason::Removal) => Err(LinkFault::KeyDue),
            Some(RekeyReason::Manual | RekeyReason::Joiner) | None => Ok(()),
        }
    }

    fn with_new_address(&self, link: &Mine, password: Option<&str>) -> Result<MadeLink, LinkFault> {
        let row = &link.row;
        // Before the question for the password: without the keys of the link no password helps.
        keys_of(link)?;
        match (&row.options.audience, row.password, password) {
            (Audience::People { .. } | Audience::Approval, _, _) => {
                return Err(LinkFault::NamedPeople)
            }
            (_, Switch::On, None) => return Err(LinkFault::NeedsPassword),
            (
                Audience::Anyone | Audience::SignedIn | Audience::Members | Audience::Groups { .. },
                Switch::On | Switch::Off,
                _,
            ) => {}
        }
        let old = match link.request() {
            Some(SendBack::To(to)) => Some(to.request),
            Some(SendBack::No) => None,
            // The storage names a request that does not come from whoever made the link.
            Some(SendBack::Broken) | None => return Err(LinkFault::NoKeys(NoAddress::Broken)),
        };
        let files = self.files_of(link)?;
        let mut new = NewLink::draw(
            &Policy::strongest(),
            &row.options.audience,
            password,
            &mut OsEntropy,
        )
        .map_err(NotSealed)?;
        let (files, list) = self.store(new.own(), files.files)?;
        let Some(old) = old else {
            return self.moves(link, None, &mut new, (list, &files));
        };
        let to = self.storage.another_request(self.space, old);
        let Some(to) = to.map_err(LinkFault::NoRequest)? else {
            // Somebody has ended the request, or its time is up. A link that takes files needs one, so this link takes none from now on.
            let link = self.takes_none(link)?;
            return self.moves(&link, None, &mut new, (list, &files));
        };
        let made = self.moves(link, Some(&to), &mut new, (list, &files));
        let over = match &made {
            Ok(_) => old,
            // Nobody knows which of the two addresses counts. Both requests stay, and "asked for" shows the one without a link.
            Err(LinkFault::Storage(Fault::NoAnswer(NotDone::Unknown(_)))) => return made,
            Err(_) => to.request,
        };
        // drop: no address shows this request any more. It stays in the list "asked for", and a person can end it there
        drop(self.storage.end_request(self.space, over));
        made
    }

    /// Visitors cannot send files with this link any more. The link as it is then.
    fn takes_none(&self, link: &Mine) -> Result<Mine, LinkFault> {
        if link.row.options.upload == Switch::Off {
            return Ok(link.clone());
        }
        self.change(link, vec![LinkChange::Upload { to: Switch::Off }])?;
        self.one(link.row.link)?.ok_or(LinkFault::Over)
    }

    /// Puts `new` in the place of `link`. It shows the files of `list`, and visitors send theirs to `request`.
    fn moves(
        &self,
        link: &Mine,
        request: Option<&SendTo>,
        new: &mut NewLink,
        (list, files): (PackId, &SharedList),
    ) -> Result<MadeLink, LinkFault> {
        let wish = Wish {
            space: self.space,
            kind: link.row.kind,
            options: link.row.options.clone(),
            title: link.title.as_deref(),
            message: link.message.as_deref(),
            request,
            comments: None,
            wraps: Vec::new(),
        };
        let key = self.keys.newest()?;
        for _ in 0..IDS {
            let (change, parts) = new
                .instead(&wish, list, files, &key, &mut OsEntropy)
                .map_err(NotSealed)?;
            match self.ask(link, change, Beside::Parts(&parts))? {
                LinkUpdated::Rotated { .. } => {
                    self.storage.is_named(self.space, list);
                    return Ok(MadeLink {
                        link: new.id(),
                        forced: Vec::new(),
                        own: new.own().clone(),
                        name: wish.options.slug,
                    });
                }
                LinkUpdated::IdTaken => new.another_id(&mut OsEntropy).map_err(NotSealed)?,
                other => return Err(not_changed(other)),
            }
        }
        Err(LinkFault::Storage(Fault::TooManyTries))
    }

    // ---- inside ----

    /// The files that a link shows now. Somebody who asks for files has a link that shows none.
    pub(super) fn files_of(&self, link: &Mine) -> Result<SharedList, LinkFault> {
        let own = keys_of(link)?;
        let ObjectName::Pack { id: list } = &link.row.manifest else {
            return Err(LinkFault::NoList);
        };
        let Found::Here(sealed) = self.storage.read(self.space, *list)? else {
            return Err(LinkFault::NoList);
        };
        own.open_list(&sealed, &self.space).map_err(|_| LinkFault::NoList)
    }

    fn read(&self, row: Link) -> Mine {
        let key_of = |epoch: Epoch| -> Option<SealKey> {
            match self.keys.numbered(epoch) {
                Read::Known(key) => Some(key),
                // Both are "not here yet" for the window, which says whose key is missing.
                Read::NotThere | Read::NotKnown(_) => None,
            }
        };
        Mine::read(row, key_of)
    }

    /// Seals the list of these files and stores it.
    fn store(&self, own: &Own, files: Vec<SharedFile>) -> Result<(SharedList, PackId), LinkFault> {
        let files = SharedList {
            space: self.space,
            made: now_unix(),
            source: Source::Storage,
            files,
        };
        let sealed = own.seal_list(&files, &mut OsEntropy).map_err(NotSealed)?;
        let list = sealed.id();
        self.storage.store(self.space, sealed)?;
        Ok((files, list))
    }

    fn ask(
        &self,
        link: &Mine,
        change: LinkUpdating,
        beside: Beside<'_>,
    ) -> Result<LinkUpdated, Fault> {
        let ask = LinkUpdate {
            link: link.row.link,
            seen: link.row.changed,
            change,
        };
        surely(|| self.storage.update(&ask, beside))
    }

    fn update(
        &self,
        link: &Mine,
        change: LinkUpdating,
        beside: Beside<'_>,
    ) -> Result<Vec<LinkOption>, LinkFault> {
        match self.ask(link, change, beside)? {
            LinkUpdated::Now { forced, .. } => Ok(forced.as_slice().to_vec()),
            other => Err(not_changed(other)),
        }
    }
}

fn keys_of(link: &Mine) -> Result<&Own, LinkFault> {
    match &link.keys {
        LinkKeys::Here(own) => Ok(own),
        LinkKeys::NotYet { .. } => Err(LinkFault::NoKeys(NoAddress::NotYet)),
        LinkKeys::NotGiven => Err(LinkFault::NoKeys(NoAddress::NotGiven)),
        LinkKeys::Broken => Err(LinkFault::NoKeys(NoAddress::Broken)),
    }
}

/// Why the storage has not made a change.
fn not_changed(said: LinkUpdated) -> LinkFault {
    match said {
        LinkUpdated::NeedsNewKey { options } => {
            LinkFault::NeedsNewAddress(options.as_slice().to_vec())
        }
        LinkUpdated::Frozen { by } => LinkFault::Frozen(by),
        LinkUpdated::Over => LinkFault::Over,
        LinkUpdated::SlugTaken => LinkFault::NameTaken,
        LinkUpdated::PolicyForbids { options } => {
            LinkFault::NotAllowed(options.as_slice().to_vec())
        }
        LinkUpdated::Contradicts { options } => LinkFault::Contradicts(options.as_slice().to_vec()),
        LinkUpdated::NotLive => LinkFault::NotLive,
        LinkUpdated::HasOne => LinkFault::HasOne,
        // The answer to another question than the one that was asked.
        LinkUpdated::Now { .. } | LinkUpdated::Rotated { .. } | LinkUpdated::IdTaken => {
            LinkFault::Storage(Fault::NotConfirmed)
        }
    }
}

/// Asks once more when nobody knows whether it was done. The storage knows the question by the id of the link, or by the number of the last
/// change, so there is one link and not two.
fn surely<T>(mut ask: impl FnMut() -> Result<T, Fault>) -> Result<T, Fault> {
    let mut said = ask();
    for _ in 1..SENDS {
        if !matches!(said, Err(Fault::NoAnswer(NotDone::Unknown(_)))) {
            break;
        }
        said = ask();
    }
    said
}

#[cfg(test)]
#[path = "links_test.rs"]
mod tests;
