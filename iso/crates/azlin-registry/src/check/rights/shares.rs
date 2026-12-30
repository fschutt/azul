//! Links and file requests: who may do something with one, and what the credential of a link opens.
//!
//! | who | what |
//! |---|---|
//! | whoever manages the space of a link | changes and ends the link |
//! | whoever made it, as long as he still reads in the space | the same |
//! | whoever names a file request that exists | sends a file to it |
//! | whoever holds the credential of a link | reads what its grants name, and comments where that is on |
//!
//! The credential of a link counts for a quarter of an hour. A pause, a last day, a limit of bytes and
//! the loss of the person who made the link are asked here again at each request, so they count at
//! once.
//!
//! Whoever sends a file to a request that has ended hears it from the handler with a word of its own.

use azlin_creds::{LinkRef, LogRef, Scope, ScopedOp};
use azlin_links::credential::{may_read, CredentialClaims, LinkScope};
use azlin_links::resolve::over;
use azlin_links::{ByteRange, LinkRecord, LogId, PublicLinkId};
use azlin_regbase::{AccountId, LogName, ObjectName, RequestId, SpaceId};
use azlin_spaces::SpaceRow;

use super::super::asked::{About, May, Part, Places, Yes};
use super::{Caller, Look, Needs, No, With};
use crate::dispatch::links::look::{maker, record_of, MakerIs};
use crate::erase_rows::{OpenTo, Owner};
use crate::error::StoreError;
use crate::share_rows::{
    forms, LinkNow, LinkPart, RequestNow, RequestPart, ShareFact, ShareRowKey, SharedId,
};

/// The name of a link in a credential: the eight bytes of its id, and zeros behind them.
pub fn link_ref(link: &PublicLinkId) -> LinkRef {
    let mut bytes = [0; LinkRef::LEN];
    let (id, _) = bytes.split_at_mut(PublicLinkId::LEN);
    id.copy_from_slice(link.as_bytes());
    LinkRef::from_bytes(bytes)
}

/// The link that a credential names. `None`: no link has such an id.
pub fn link_of(named: &LinkRef) -> Option<PublicLinkId> {
    let (id, zeros) = named
        .as_bytes()
        .split_first_chunk::<{ PublicLinkId::LEN }>()?;
    if zeros.iter().any(|byte| *byte != 0) {
        return None;
    }
    PublicLinkId::from_bytes(*id).ok()
}

/// A link, and whose it is.
struct Owned {
    account: AccountId,
    now: LinkNow,
}

impl Look<'_> {
    /// The space that a link belongs to.
    pub(super) fn space_of_link(&self, id: &[u8; 8]) -> Result<SpaceId, No> {
        Ok(self.link_with(id)?.now.space())
    }

    /// The space that a file request belongs to.
    pub(super) fn space_of_request(&self, id: &RequestId) -> Result<SpaceId, No> {
        let (_, request) = self.request(id)?;
        Ok(request.space)
    }

    /// The links and the file requests of an account end when its deletion begins, also those into a
    /// space that has to stay. The number of a link is never given to another one, so it still says
    /// whose it was, and the rest of its rows are gone.
    fn still_shares(&self, account: AccountId) -> Result<(), No> {
        match self.open_to(account)? {
            OpenTo::All => Ok(()),
            OpenTo::KeptSpaces | OpenTo::WaysBack | OpenTo::Nobody => Err(No::Is(May::Never)),
        }
    }

    fn link_with(&self, id: &[u8; 8]) -> Result<Owned, No> {
        let id = PublicLinkId::from_bytes(*id).map_err(|_| No::Is(May::Never))?;
        self.link(&id)
    }

    /// The link with this id. One that got a new key has a new id, and its old one names no link any
    /// more.
    fn link(&self, id: &PublicLinkId) -> Result<Owned, No> {
        let owner = self.view.share_owner(&SharedId::Link(*id))?;
        let account = owner.and_then(Owner::account).ok_or(No::Is(May::Never))?;
        self.still_shares(account)?;
        let key = ShareRowKey::Link(*id, LinkPart::Now);
        match self.view.share_row(&account, &key)?.map(|row| row.fact) {
            Some(ShareFact::Link(now)) if now.link() == *id => Ok(Owned { account, now }),
            Some(ShareFact::Replaced(_)) => Err(No::Is(May::Never)),
            // Whose it is and what it is are written in one step.
            Some(_) | None => Err(StoreError::Corrupt("a link without its row").into()),
        }
    }

    fn request(&self, id: &RequestId) -> Result<(AccountId, RequestNow), No> {
        let owner = self.view.share_owner(&SharedId::Request(*id))?;
        let account = owner.and_then(Owner::account).ok_or(No::Is(May::Never))?;
        self.still_shares(account)?;
        let key = ShareRowKey::Request(*id, RequestPart::Now);
        match self.view.share_row(&account, &key)?.map(|row| row.fact) {
            Some(ShareFact::Request(now)) if now.request() == *id => Ok((account, now)),
            Some(_) | None => Err(StoreError::Corrupt("a file request without its row").into()),
        }
    }

    /// A file for a file request. Whoever has its address may send one, with a credential or
    /// without.
    pub(super) fn sends_to(&self, about: &About) -> Result<Yes, No> {
        let About::Request(id) = about else {
            return Err(No::Is(May::Smaller));
        };
        let (account, request) = self.request(id)?;
        Ok(Yes {
            owner: Some(account),
            space: Some(request.space),
            places: Places::default(),
        })
    }

    /// A change of a link, or its end.
    ///
    /// Example: Bob made a link to a folder and only reads there now. He may end his link. Once he
    /// is out of the folder, only somebody who manages it may.
    pub(super) fn manages_link(&self, caller: &Caller<'_>, id: &[u8; 8]) -> Result<Yes, No> {
        let link = self.link_with(id)?;
        let who = caller.known.who;
        // The row names the person and not his account, so this holds for the people of the account
        // only. A guest needs the right to manage.
        let his_own = link.now.by == who.member && link.account == who.account;
        let needs = if his_own {
            Needs::Reading
        } else {
            Needs::ManagingItsLinks
        };
        self.in_space(caller, link.now.space(), needs)
    }

    /// The link of this credential. It has to have the key that it had when the credential was
    /// given out.
    fn own_link(&self, caller: &Caller<'_>) -> Result<Owned, No> {
        let With::Link(scopes) = &caller.with else {
            return Err(No::Is(May::Smaller));
        };
        let named = scopes.as_slice().iter().find_map(|scope| match scope {
            Scope::LinkRead { link } => link_of(link),
            Scope::RequestUpload { .. }
            | Scope::LogAppend { .. }
            | Scope::App(_)
            | Scope::AppItself
            | Scope::Recovering => None,
        });
        let link = self.link(&named.ok_or(No::Is(May::Never))?)?;
        if link.account != caller.known.who.account {
            return Err(No::Is(May::Never));
        }
        if link.now.ended.is_some() {
            return Err(No::Is(May::Ended));
        }
        if caller.known.since < link.now.keyed {
            return Err(No::Is(May::Expired));
        }
        Ok(link)
    }

    /// Reading with the credential of a link: what its grants name, in its own space.
    pub(super) fn link_opens(&self, caller: &Caller<'_>, about: &About) -> Result<Yes, No> {
        let (space, object, part) = match about {
            About::Object(space, object) => (space, object, None),
            About::Part(space, object, part) => (space, object, Some(*part)),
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
            | About::NewAccount { .. } => return Err(No::Is(May::Smaller)),
        };
        let link = self.own_link(caller)?;
        if link.now.space() != *space {
            return Err(No::Is(May::Never));
        }
        let record = record_of(self.view, self.teams, &link.account, &link.now, self.now)?;
        if !self.grants_name(caller, &link, &record, object, part) {
            return Err(No::Is(May::Smaller));
        }
        self.goes_on(&link, &record)?;
        // A link can show ten thousand files, so its limit is asked for each of them. Its maker can
        // raise it.
        let served = record.counters().bytes_served;
        if record
            .options()
            .bytes_cap
            .is_some_and(|most| served >= most)
        {
            return Err(No::Is(May::Smaller));
        }
        Ok(caller.about(&self.its_space(&link)?))
    }

    /// Whether a link still lets those in who have opened it before.
    ///
    /// Example: Bob has sent a link to a customer. At noon Anna takes Bob out of the account, or Bob
    /// pauses the link. The customer has opened it at five to twelve, and reads no further.
    fn goes_on(&self, link: &Owned, record: &LinkRecord) -> Result<(), No> {
        if over(record, self.now).is_some() {
            return Err(No::Is(May::Ended));
        }
        // his links wait with somebody who is suspended, and go with somebody who is out
        match maker(self.view, &link.account, &link.now.by)? {
            MakerIs::There => {}
            MakerIs::Suspended => return Err(No::Is(May::Smaller)),
            MakerIs::Gone => return Err(No::Is(May::Ended)),
        }
        if record.is_paused() {
            return Err(No::Is(May::Smaller));
        }
        Ok(())
    }

    fn grants_name(
        &self,
        caller: &Caller<'_>,
        link: &Owned,
        record: &LinkRecord,
        object: &ObjectName,
        part: Option<Part>,
    ) -> bool {
        let range = match part {
            // "To the end" is only known to whoever knows how long the object is. So it needs a
            // grant for the whole object, like the whole object itself.
            None | Some(Part { much: None, .. }) => None,
            Some(Part {
                from,
                much: Some(much),
            }) => match ByteRange::new(from, much) {
                Ok(range) => Some(range),
                // no byte at all, or an end behind the largest number
                Err(_) => return false,
            },
        };
        let Ok(object) = forms::object_ref(object) else {
            return false;
        };
        let scopes = vec![LinkScope::Read(link.now.link())];
        let claims = CredentialClaims::new(caller.known.since, caller.known.until, scopes);
        may_read(record, &claims, self.now, &object, range)
    }

    /// A comment with the credential of a link. Two spaces can have a log of one name, so the space
    /// has to be the one of the link too.
    ///
    /// The credential counts for a quarter of an hour. When somebody pauses the link or its last day
    /// ends in that time, no more comment comes in. An archived space takes none either.
    pub(super) fn link_comments(&self, caller: &Caller<'_>, about: &About) -> Result<Yes, No> {
        let About::Log(space, log) = about else {
            return Err(No::Is(May::Smaller));
        };
        let link = self.own_link(caller)?;
        if link.now.space() != *space {
            return Err(No::Is(May::Never));
        }
        let record = record_of(self.view, self.teams, &link.account, &link.now, self.now)?;
        let on = record.options().comment
            && record.comment_log() == Some(&LogId::from_bytes(*log.as_bytes()));
        if !(on && writes_into(caller, log)) {
            return Err(No::Is(May::Smaller));
        }
        self.goes_on(&link, &record)?;
        let space = self.its_space(&link)?;
        if self.is_archived(&space) {
            return Err(No::Is(May::Smaller));
        }
        Ok(caller.about(&space))
    }

    fn its_space(&self, link: &Owned) -> Result<SpaceRow, No> {
        let space = self.space(link.now.space())?;
        Ok(space.ok_or(StoreError::Corrupt("a link into no space"))?)
    }
}

/// Whether the credential itself names the log. It has it only when comments were on when it was
/// given out.
fn writes_into(caller: &Caller<'_>, log: &LogName) -> bool {
    let With::Link(scopes) = &caller.with else {
        return false;
    };
    scopes.allows(&ScopedOp::LogAppend {
        log: LogRef::from_bytes(*log.as_bytes()),
    })
}
