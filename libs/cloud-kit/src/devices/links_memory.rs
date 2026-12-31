//! A storage with the links of one space in memory, for the tests of this crate and of the apps.
//!
//! ```text
//! let memory = Arc::new(LinksInMemory::default());
//! let made = memory.links().make(share)?;
//! assert_eq!(memory.links().mine()?.links.len(), 1);
//! ```
//!
//! The rules of the servers stand in `azlin-links` and are not in here: it takes every option.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
};

use azlin_client::{Beside, Found, LinkPage, Lost, NotDone, TooFewReceipts};
use azlin_content::{
    pack::{SealKey, SealedPack},
    PackId,
};
use azlin_known::Read;
use azlin_linkkit::{request::SendTo, PublicLinkId};
use azlin_regbase::{LeaderTime, MemberId, RequestId};
use azlin_seams::{Epoch, Secret, SpaceId};
use azlin_spaces::RekeyReason;
use azlin_wire::{
    ids::{Again, LinkRevision, ObjectName},
    values::{Amount, List, Setting, Switch},
    verbs::{
        AfterLink, Link, LinkChange, LinkCreate, LinkEnded, LinkGrants, LinkMade, LinkOption,
        LinkParts, LinkRevoke, LinkState, LinkUpdate, LinkUpdated, LinkUpdating, LinkUse, LinksOf,
        PausedBy,
    },
};
use azul_storage::DriveError;

use super::{
    fault::Fault,
    links::{LinkFault, LinkStorage, SpaceLinks},
    space_change::NotChanged,
};
use crate::space::Keys;

/// The space.
pub const SPACE: SpaceId = SpaceId::from_bytes([9; 16]);
/// When every link was made.
pub const MADE: LeaderTime = LeaderTime::from_secs(1_800_000_000);

/// A storage in memory that keeps the links of one space, and the keys of the space.
#[derive(Default)]
pub struct LinksInMemory {
    inside: Mutex<Inside>,
    /// How often the space has got a new key.
    pub(super) rekeyed: Mutex<u32>,
}

#[derive(Default)]
pub(super) struct Inside {
    pub(super) lists: BTreeMap<PackId, Vec<u8>>,
    pub(super) links: BTreeMap<PublicLinkId, Link>,
    pub(super) created: Vec<(LinkCreate, LinkParts)>,
    pub(super) grants: Option<LinkGrants>,
    /// So many of the next answers get lost after the work was done.
    pub(super) loses: usize,
    /// What it says to the next question in place of doing it.
    pub(super) made: VecDeque<LinkMade>,
    pub(super) updated: VecDeque<Result<LinkUpdated, Fault>>,
    pub(super) revokes: Vec<usize>,
    pub(super) due: Option<RekeyReason>,
    /// The next file requests that a link with a new address gets. Without one the old request is over.
    pub(super) requests: VecDeque<SendTo>,
    pub(super) ended_requests: Vec<RequestId>,
    /// Most of the servers are away.
    pub(super) few_servers: bool,
}

impl Inside {
    fn answers<T>(&mut self, said: T) -> Result<T, Fault> {
        if self.loses == 0 {
            return Ok(said);
        }
        self.loses -= 1;
        Err(Fault::NoAnswer(NotDone::Unknown(Lost::Ended)))
    }
}

pub(super) fn revision(number: u64) -> LinkRevision {
    LinkRevision::new(number).unwrap()
}

fn row(ask: &LinkCreate, parts: &LinkParts) -> Link {
    Link {
        link: ask.link,
        space: ask.space,
        by: MemberId::from_bytes([1; 16]),
        made: MADE,
        kind: ask.kind,
        manifest: ask.manifest.clone(),
        options: ask.options.clone(),
        password: match parts.password {
            Setting::Is(_) => Switch::On,
            Setting::Unset => Switch::Off,
        },
        state: LinkState::Open,
        used: LinkUse {
            downloads: Amount::of(0),
            bytes: Amount::of(0),
            devices: Amount::of(0),
            first_open: Setting::Unset,
            last_open: Setting::Unset,
        },
        request: ask.request.clone(),
        comments: ask.comments.clone(),
        changed: revision(1),
        own: Setting::Is(parts.own.clone()),
    }
}

impl LinkStorage for LinksInMemory {
    fn store(&self, space: SpaceId, list: SealedPack) -> Result<(), LinkFault> {
        assert_eq!(space, SPACE);
        let mut inside = self.inside();
        inside.lists.insert(list.id(), list.into_bytes());
        if inside.few_servers {
            return Err(LinkFault::TooFewServers(TooFewReceipts));
        }
        Ok(())
    }

    fn read(&self, _space: SpaceId, list: PackId) -> Result<Found<Vec<u8>>, Fault> {
        let found = self.inside().lists.get(&list).cloned();
        Ok(found.map_or(Found::NotThere, Found::Here))
    }

    fn is_named(&self, _space: SpaceId, _list: PackId) {}

    fn create(&self, ask: &LinkCreate, parts: &LinkParts) -> Result<LinkMade, Fault> {
        let mut inside = self.inside();
        let ObjectName::Pack { id } = &ask.manifest else {
            panic!("{:?}", ask.manifest)
        };
        assert!(
            inside.lists.contains_key(id),
            "the list goes up before the link"
        );
        let was_there = inside.links.contains_key(&ask.link);
        inside.created.push((ask.clone(), parts.clone()));
        if let Some(said) = inside.made.pop_front() {
            return Ok(said);
        }
        inside.links.insert(ask.link, row(ask, parts));
        let again = if was_there {
            Again::Already
        } else {
            Again::Now
        };
        inside.answers(LinkMade::Now {
            again,
            time: MADE,
            forced: List::new(vec![LinkOption::Expires]).unwrap(),
            changed: revision(1),
        })
    }

    fn update(&self, ask: &LinkUpdate, beside: Beside<'_>) -> Result<LinkUpdated, Fault> {
        let mut inside = self.inside();
        if let Some(said) = inside.updated.pop_front() {
            return said;
        }
        match (&ask.change, beside) {
            (
                LinkUpdating::Rotate {
                    to,
                    manifest,
                    request,
                    title,
                    message,
                    ..
                },
                Beside::Parts(parts),
            ) => {
                if let Some(mut link) = inside.links.remove(&ask.link) {
                    link.link = *to;
                    link.manifest = manifest.clone();
                    link.request = request.clone();
                    link.options.title = title.clone();
                    link.options.message = message.clone();
                    link.own = Setting::Is(parts.own.clone());
                    inside.links.insert(*to, link);
                }
                inside.answers(LinkUpdated::Rotated {
                    again: Again::Now,
                    changed: revision(2),
                })
            }
            (LinkUpdating::Options, Beside::Changes(changes)) => {
                let options = &mut inside.links.get_mut(&ask.link).unwrap().options;
                for change in changes.changes.as_slice() {
                    match change {
                        LinkChange::Upload { to } => options.upload = *to,
                        other => panic!("{other:?}"),
                    }
                }
                inside.answers(now())
            }
            (LinkUpdating::Repoint { manifest }, Beside::Grants(grants)) => {
                inside.grants = Some(grants.clone());
                inside.links.get_mut(&ask.link).unwrap().manifest = manifest.clone();
                inside.answers(now())
            }
            (LinkUpdating::Pause, Beside::Nothing) => {
                let by = List::new(vec![PausedBy::Owner]).unwrap();
                inside.links.get_mut(&ask.link).unwrap().state = LinkState::Paused { by };
                inside.answers(now())
            }
            (LinkUpdating::Resume, Beside::Nothing) => {
                inside.links.get_mut(&ask.link).unwrap().state = LinkState::Open;
                inside.answers(now())
            }
            other => panic!("{other:?}"),
        }
    }

    fn revoke(&self, ask: &LinkRevoke) -> Result<Vec<LinkEnded>, Fault> {
        let mut inside = self.inside();
        let asked = ask.links.as_slice();
        inside.revokes.push(asked.len());
        let ended = asked.iter().map(|link| match inside.links.remove(link) {
            Some(_) => LinkEnded::Now,
            None => LinkEnded::NotThere,
        });
        let ended = ended.collect();
        inside.answers(ended)
    }

    /// Two links on a page.
    fn page(&self, of: LinksOf, after: AfterLink) -> Result<LinkPage, Fault> {
        let inside = self.inside();
        let asked = |link: &&Link| match of {
            LinksOf::Everything => panic!("only the links of this space are shown"),
            LinksOf::Space { space } => link.space == space,
            LinksOf::One { link: one } => link.link == one,
        };
        let behind = inside
            .links
            .values()
            .filter(asked)
            .filter(|link| match after {
                AfterLink::Start => true,
                AfterLink::Link { link: before } => before < link.link,
            });
        let mut links: Vec<Link> = behind.take(3).cloned().collect();
        let more = links.len() == 3;
        links.truncate(2);
        let last = links.last().map(|link| AfterLink::Link { link: link.link });
        Ok(LinkPage {
            links,
            next: last.filter(|_| more),
        })
    }

    fn key_due(&self, _space: SpaceId) -> Result<Option<RekeyReason>, Fault> {
        Ok(self.inside().due)
    }

    fn another_request(
        &self,
        _space: SpaceId,
        _old: RequestId,
    ) -> Result<Option<SendTo>, NotChanged> {
        Ok(self.inside().requests.pop_front())
    }

    fn end_request(&self, _space: SpaceId, request: RequestId) -> Result<(), NotChanged> {
        self.inside().ended_requests.push(request);
        Ok(())
    }
}

fn now() -> LinkUpdated {
    LinkUpdated::Now {
        again: Again::Now,
        forced: List::new(Vec::new()).unwrap(),
        changed: revision(2),
    }
}

impl LinksInMemory {
    /// The links of the space, for whoever makes them.
    #[must_use]
    pub fn links(self: &Arc<Self>) -> SpaceLinks {
        SpaceLinks {
            storage: Arc::clone(self) as Arc<dyn LinkStorage>,
            keys: Arc::clone(self) as Arc<dyn Keys>,
            space: SPACE,
        }
    }

    /// Changes the rows as the storage would have. Example: the operator pauses a link.
    pub fn rows(&self, change: impl FnOnce(&mut BTreeMap<PublicLinkId, Link>)) {
        change(&mut self.inside().links);
    }

    /// Somebody was taken out of the space (`true`), and then the space got its next key (`false`).
    pub fn waits_for_a_key(&self, waits: bool) {
        self.inside().due = waits.then_some(RekeyReason::Removal);
        if !waits {
            *self.rekeyed.lock().unwrap() += 1;
        }
    }

    pub(super) fn inside(&self) -> MutexGuard<'_, Inside> {
        self.inside.lock().unwrap()
    }

    fn newest_epoch(&self) -> Epoch {
        Epoch::new(1 + *self.rekeyed.lock().unwrap()).unwrap()
    }
}

impl Keys for LinksInMemory {
    fn newest(&self) -> Result<SealKey, DriveError> {
        match self.numbered(self.newest_epoch()) {
            Read::Known(key) => Ok(key),
            Read::NotThere | Read::NotKnown(_) => panic!("the newest key is there"),
        }
    }

    fn numbered(&self, epoch: Epoch) -> Read<SealKey> {
        if epoch > self.newest_epoch() {
            return Read::NotThere;
        }
        Read::Known(SealKey {
            epoch,
            key: Secret::from_bytes([u8::try_from(epoch.get()).unwrap(); 32]),
        })
    }
}
