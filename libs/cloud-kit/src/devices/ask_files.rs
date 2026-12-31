//! Asking somebody for files.
//!
//! Example: Anna wants the photos that Ben took at the party. She writes "Photos of the party" and an end, and gets an address
//! ([`ThisDevice::ask_for_files`]). Ben opens it in the app, without an account, and sends his photos. He sees no file of Anna's, and none of
//! what others have sent.
//!
//! 1. Her laptop draws a request with a key of its own and writes it into the signed list of the space. So no server can make a request, or
//!    change how much it takes.
//! 2. It makes a link that shows no file and takes some. The public key of the request is sealed into the link, so no server can put a key of
//!    its own there and read what Ben sends.
//! 3. What Ben sends lies in the request until a person of the space keeps it or deletes it ([`super::Incoming`]).
//!
//! A link that shows files can take some too, for example an offer that comes back signed: [`ThisDevice::share_and_take`].
//!
//! The name of a request is the title of its link, and the servers cannot read it. A request ends with its link. When a person ends it
//! ([`ThisDevice::stop_asking`]) the signed list says so too, for a server that goes on taking files.

use std::{collections::BTreeMap, fmt, num::NonZeroU32};

use azlin_client::enroll::NoKeys;
use azlin_linkkit::{mine::Mine, request::SendTo};
use azlin_regbase::{new_key_suite, RequestId, SealPublic};
use azlin_requests::{is_over, key::request_key};
use azlin_seams::{ByteCount, OsEntropy, SpaceId, Stamp};
use azlin_spaces::{FileRequest, RequestRow, SpaceOp, SpaceState};
use azlin_teamlog::TeamState;
use azlin_wire::{
    values::{Setting, Switch},
    verbs::{Audience, LinkEnded, LinkKind, LinkState, RequestCreate, RequestRevoke},
};

use super::{
    fault::Fault,
    links::{LinkFault, MadeLink, Share, SpaceLinks},
    space_change::{NotChanged, SpaceOrder},
    this_device::{HowNew, ThisDevice},
};

/// How much a request takes from all visitors together. What a person takes out makes no room for more: otherwise somebody with the address
/// fills the space anew after each time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Most {
    pub files: NonZeroU32,
    pub bytes: ByteCount,
}

impl Default for Most {
    /// 100 files and 1 GB.
    fn default() -> Most {
        Most {
            files: FileRequest::START_FILES,
            bytes: FileRequest::START_SIZE,
        }
    }
}

/// A request that was made, with the link that shows it.
#[derive(Clone, Debug)]
pub struct Asked {
    pub request: RequestId,
    /// Its address is a secret: whoever has it can send files.
    pub link: MadeLink,
    /// Until when it takes files, by the signed list. The rules of the account can have made it earlier than the person wanted. `None`: until
    /// somebody ends it.
    pub until: Option<Stamp>,
}

/// Why a request was not made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotAsked {
    /// The signed list did not get it. Example: the rules of the account allow no requests.
    Request(NotChanged),
    /// There is no link that shows it.
    Link(LinkFault),
}

impl fmt::Display for NotAsked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotAsked::Request(why) => why.fmt(f),
            NotAsked::Link(why) => why.fmt(f),
        }
    }
}

impl std::error::Error for NotAsked {}

/// A request for files of a space.
#[derive(Clone, Debug)]
pub struct AskedFor {
    /// What the signed list says about it.
    pub row: RequestRow,
    /// The link that shows it. `None`: there is none any more, or this person may not see it.
    pub link: Option<Mine>,
}

impl AskedFor {
    /// What the person has called it. `None`: this computer cannot read it.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.link.as_ref()?.title.as_deref()
    }

    /// Whether somebody with the address can still send files.
    #[must_use]
    pub fn is_open(&self, now: Stamp) -> bool {
        let is_shown = self.link.as_ref().is_some_and(|link| match link.row.state {
            LinkState::Open => true,
            LinkState::Paused { .. } | LinkState::Ended { .. } => false,
        });
        is_shown && !is_over(&self.row, now)
    }
}

/// What became of the link when a request was ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItsLink {
    /// It showed no file, so it has ended too.
    Ended,
    /// It shows files. It goes on, and takes none any more.
    ShowsFiles,
    /// It takes no file any more. Whoever opens it still finds an empty page.
    NotEnded(LinkFault),
    /// There is none.
    None,
}

impl ThisDevice {
    /// Asks for files. `name` is what a visitor reads, for example "Photos of the party". `until`: from this moment on nothing comes in.
    ///
    /// The person of this computer manages the space.
    ///
    /// # Errors
    ///
    /// See [`NotAsked`]. Nobody has an address then.
    pub fn ask_for_files(
        &self,
        space: SpaceId,
        name: &str,
        until: Option<Stamp>,
        most: Most,
    ) -> Result<Asked, NotAsked> {
        let mut share = Share::new(LinkKind::FolderLive, Audience::Anyone);
        share.title = Some(name);
        share.options.expires = until.map_or(Setting::Unset, Setting::Is);
        self.share_and_take(space, share, most)
    }

    /// Makes a link with which a visitor can also send files back. It takes them as long as the link lasts.
    ///
    /// # Errors
    ///
    /// See [`NotAsked`].
    pub fn share_and_take(
        &self,
        space: SpaceId,
        share: Share<'_>,
        most: Most,
    ) -> Result<Asked, NotAsked> {
        let until = match share.options.expires {
            Setting::Is(until) => Some(until),
            Setting::Unset => None,
        };
        let made = self
            .new_request(space, |request, key, team, now| {
                from_visitors(request, key, until, most, team, now)
            })
            .map_err(NotAsked::Request)?;
        let to = SendTo {
            request: made.request,
            key: made.key,
        };
        match self.links(space).make(taking(share, &to)) {
            Ok(link) => Ok(Asked {
                request: to.request,
                link,
                until: made.expires,
            }),
            Err(why) => {
                // drop: nobody has an address for this request. It stands in the list as one without a link, and a person can end it there.
                drop(self.end_request(space, to.request));
                Err(NotAsked::Link(why))
            }
        }
    }

    /// The requests of a space that take files from everybody with the address, the newest first. Those that have ended are among them, because
    /// something can lie in them.
    ///
    /// # Errors
    ///
    /// The signed list or the links could not be read.
    pub fn asked_for(&self, space: SpaceId) -> Result<Vec<AskedFor>, Fault> {
        let rows = self.requests(space).all()?;
        Ok(with_links(rows, self.links(space).mine()?.links))
    }

    /// Ends a request: nothing comes in any more. What has come stays there until somebody keeps it or deletes it.
    ///
    /// # Errors
    ///
    /// The signed list does not have the end. [`ItsLink`] says what became of the link.
    pub fn stop_asking(&self, space: SpaceId, request: RequestId) -> Result<ItsLink, NotChanged> {
        self.end_request(space, request)?;
        Ok(end_with(&self.links(space), request))
    }

    /// A new request in the place of `old`, with its limits and its end, for a link that gets a new address: a request ends together with the
    /// address that showed it. The old one is ended with [`end_request`](Self::end_request) when the new address is there.
    pub(super) fn another_request(
        &self,
        space: SpaceId,
        old: RequestId,
    ) -> Result<SendTo, NotChanged> {
        let seen = self.space(space, HowNew::Now)?;
        let old = seen.list.state().request(&old).map(|row| &row.request);
        let most = old.map_or_else(Most::default, |old| Most {
            files: old.most_files,
            bytes: old.most_bytes,
        });
        let until = old.and_then(|old| old.expires);
        let made = self.new_request(space, |request, key, team, now| {
            from_visitors(request, key, until, most, team, now)
        })?;
        Ok(SendTo {
            request: made.request,
            key: made.key,
        })
    }

    /// Draws a request and its key, and writes what `text` makes of them into the signed list of the space.
    pub(super) fn new_request(
        &self,
        space: SpaceId,
        text: impl FnOnce(RequestId, SealPublic, &TeamState, Stamp) -> FileRequest,
    ) -> Result<FileRequest, NotChanged> {
        let seen = self.space(space, HowNew::Now)?;
        let request = RequestId::generate(&mut OsEntropy).map_err(NoKeys::from)?;
        let key = seen.keys.newest().map_err(NotChanged::NoKey)?.k_seal();
        let key = request_key(new_key_suite(), key.expose(), &space, &request);
        let (key, _) = key.map_err(|why| Fault::Computer(why.to_string()))?;
        let now = self.now()?;
        let made = text(request, key, &seen.team.at(now), now);
        self.changes_space(space, RequestCreate { space }, |behind| {
            Ok(match behind.list.state().request(&request) {
                Some(_) => None,
                None => Some(SpaceOrder {
                    op: SpaceOp::RequestSet(made.clone()),
                    keys: Vec::new(),
                }),
            })
        })?;
        Ok(made)
    }

    /// Writes the end of a request into the signed list of the space.
    pub(super) fn end_request(&self, space: SpaceId, request: RequestId) -> Result<(), NotChanged> {
        self.changes_space(space, RequestRevoke { space }, |behind| {
            Ok(ends(behind.list.state(), request))
        })
    }
}

/// The entry that ends a request. `None`: it is over, or there is none with this number.
pub(super) fn ends(list: &SpaceState, request: RequestId) -> Option<SpaceOrder> {
    let row = list.request(&request)?;
    row.ended_at.is_none().then(|| SpaceOrder {
        op: SpaceOp::RequestEnd { request },
        keys: Vec::new(),
    })
}

/// A request that takes files from everybody with the address, within the rules of the account.
pub(super) fn from_visitors(
    request: RequestId,
    key: SealPublic,
    until: Option<Stamp>,
    most: Most,
    team: &TeamState,
    now: Stamp,
) -> FileRequest {
    let rules = &team.policy().request_policy;
    let of_rules = Bounds {
        // The list takes the time of its entry, which is not before this one.
        until: rules.max_expiry.and_then(|most| now.checked_add(most)),
        files: rules.max_files,
        bytes: rules.max_bytes,
    };
    let (until, most) = of_rules.around(until, most);
    FileRequest {
        request,
        key,
        writer: None,
        expires: until,
        most_files: most.files,
        most_bytes: most.bytes,
    }
}

/// What the rules of the account allow a request that is made now.
struct Bounds {
    until: Option<Stamp>,
    files: u32,
    bytes: ByteCount,
}

impl Bounds {
    /// What the person wants, made smaller where the rules are stricter. Rules that allow no file at all refuse the request themselves.
    fn around(&self, until: Option<Stamp>, most: Most) -> (Option<Stamp>, Most) {
        let until = match (until, self.until) {
            (Some(wanted), Some(latest)) => Some(wanted.min(latest)),
            (Some(one), None) | (None, Some(one)) => Some(one),
            (None, None) => None,
        };
        let files = NonZeroU32::new(self.files);
        let most = Most {
            files: files.map_or(most.files, |allowed| most.files.min(allowed)),
            bytes: most.bytes.min(self.bytes),
        };
        (until, most)
    }
}

/// The link of `share`, with a place where a visitor puts files.
fn taking<'a>(mut share: Share<'a>, to: &'a SendTo) -> Share<'a> {
    share.options.upload = Switch::On;
    share.request = Some(to);
    share
}

/// The request that a link shows.
fn shown_by(link: &Mine) -> Option<RequestId> {
    match &link.row.request {
        Setting::Is(request) => Some(request.id),
        Setting::Unset => None,
    }
}

/// The requests for everybody, the newest first, each with its link.
fn with_links(rows: Vec<RequestRow>, links: Vec<Mine>) -> Vec<AskedFor> {
    let links = links.into_iter();
    let mut links: BTreeMap<RequestId, Mine> = links
        .filter_map(|link| Some((shown_by(&link)?, link)))
        .collect();
    // A request that names its one sender is the mailbox of a mail server ([`ThisDevice::mail_servers`]).
    let rows = rows.into_iter().filter(|row| row.request.writer.is_none());
    let mut asked: Vec<AskedFor> = rows
        .map(|row| AskedFor {
            link: links.remove(&row.request.request),
            row,
        })
        .collect();
    asked.sort_by_key(|asked| std::cmp::Reverse(asked.row.made_at));
    asked
}

/// Ends the link of a request that has ended, when the link shows no file.
fn end_with(links: &SpaceLinks, request: RequestId) -> ItsLink {
    let mine = match links.mine() {
        Ok(mine) => mine,
        Err(why) => return ItsLink::NotEnded(why.into()),
    };
    let Some(link) = mine.alive().find(|link| shown_by(link) == Some(request)) else {
        return ItsLink::None;
    };
    match links.files_of(&link) {
        Ok(list) if !list.files.is_empty() => return ItsLink::ShowsFiles,
        Ok(_) => {}
        Err(why) => return ItsLink::NotEnded(why),
    }
    match links.end(&[link.row.link]).as_deref() {
        Ok([LinkEnded::Now | LinkEnded::Already | LinkEnded::NotThere]) => ItsLink::Ended,
        Ok([LinkEnded::NotAllowed]) => {
            ItsLink::NotEnded(LinkFault::NoKeys(azlin_linkkit::mine::NoAddress::NotGiven))
        }
        // One answer for one link.
        Ok(_) => ItsLink::NotEnded(Fault::NotConfirmed.into()),
        Err(why) => ItsLink::NotEnded(why.clone().into()),
    }
}

#[cfg(test)]
#[path = "ask_files_test.rs"]
mod tests;
