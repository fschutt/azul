//! The rows of `link_list`: which links somebody sees, and what he sees of each.
//!
//! | who | "all my links" | the links of a space, or one link |
//! |---|---|---|
//! | whoever made a link, as long as he reads in its space | yes, with its key | yes, with its key |
//! | whoever manages the space | yes, with its key | yes, with its key |
//! | whoever only reads there | no | yes, without its key |
//! | everybody else | no | no |
//!
//! The key of a link stands in its row sealed with the key of the space ([`LinkParts::own`](azlin_wire::verbs::LinkParts)). Example: Carl reads
//! the photos and is taken out in the evening. If he had got the keys of all links with the list, he could still build their addresses, and a
//! link goes on when the space gets a new key.

use std::collections::BTreeMap;
use std::ops::Bound;

use azlin_contract::native::Right;
use azlin_links::{Counters, PublicLinkId};
use azlin_regbase::{AccountId, LeaderTime, MemberId, SpaceId};
use azlin_wire::ids::LinkRevision;
use azlin_wire::values::{Amount, List, Setting, Switch};
use azlin_wire::verbs::{AfterLink, Link, LinkList, LinkState, LinkUse, LinksOf, PausedBy, Rest};

use super::look::{has, may_change, used, waits, when_locked, with_the_block};
use crate::check::Known;
use crate::dispatch::team_log::TeamStates;
use crate::erase_rows::Owner;
use crate::error::StoreError;
use crate::share_rows::{
    each_share_row, forms, LinkNow, LinkPart, ShareFact, ShareRowKey, ShareRowOf, SharedId,
};
use crate::space_rows::Further;
use crate::store::RegistryRead;

/// A part of a list, in the order of the ids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Links {
    /// The links.
    pub links: Vec<Link>,
    /// Whether there are more behind them.
    pub rest: Rest,
}

/// What somebody may do with a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sees {
    /// He hears nothing of it.
    Nothing,
    /// He reads in its space.
    TheRow,
    /// He may change it, so he gets its key too.
    TheKeyToo,
}

/// Looks up what somebody may do with the links of an account. The answer hangs on the space of a link and on whether he made it, so a list of
/// ten thousand links into three spaces asks six times at the most.
struct Eyes<'a, R: RegistryRead + ?Sized> {
    view: &'a R,
    teams: &'a dyn TeamStates,
    by: &'a Known,
    account: &'a AccountId,
    now: LeaderTime,
    known: BTreeMap<(SpaceId, bool), Sees>,
    /// Of each person who made one of the links, when she locked her other devices.
    locked: BTreeMap<MemberId, Option<LeaderTime>>,
}

impl<R: RegistryRead + ?Sized> Eyes<'_, R> {
    /// Whether he made it. The row names the person and not his account, so somebody of another account with the same number is not him.
    fn is_his(&self, row: &LinkNow) -> bool {
        self.by.who.account == *self.account && self.by.who.member == row.by
    }

    fn sees(&mut self, row: &LinkNow) -> Result<Sees, StoreError> {
        let key = (row.space(), self.is_his(row));
        if let Some(sees) = self.known.get(&key) {
            return Ok(*sees);
        }
        let sees = if may_change(self.view, self.teams, self.by, &row.link(), self.now)? {
            Sees::TheKeyToo
        } else if has(
            self.view,
            self.teams,
            self.by,
            Right::Read,
            row.space(),
            self.now,
        )? {
            Sees::TheRow
        } else {
            Sees::Nothing
        };
        self.known.insert(key, sees);
        Ok(sees)
    }

    /// Whether the link waits because its maker locked her other devices. Its row does not say so.
    fn waits(&mut self, row: &LinkNow) -> Result<bool, StoreError> {
        let locked = match self.locked.get(&row.by) {
            Some(locked) => *locked,
            None => {
                let locked = when_locked(self.view, self.teams, self.account, &row.by, self.now)?;
                self.locked.insert(row.by, locked);
                locked
            }
        };
        Ok(waits(row, locked))
    }
}

/// The links of `account` that `by` asks for, `most` of them at the most.
///
/// The right to see them is looked up here, link by link, in the state from which the rows come. For "all my links" these are the ones of his own
/// account that he made or manages: whoever manages a space of another account asks for that space.
///
/// # Errors
/// The store did not answer, or a row is damaged. It is never an empty list, and never a link without its key: somebody would take that for "I
/// may not change it".
pub fn list<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    by: &Known,
    account: &AccountId,
    ask: &LinkList,
    now: LeaderTime,
) -> Result<Links, StoreError> {
    let mut eyes = Eyes {
        view,
        teams,
        by,
        account,
        now,
        known: BTreeMap::new(),
        locked: BTreeMap::new(),
    };
    let from = match (&ask.of, &ask.after) {
        (LinksOf::One { link }, AfterLink::Start) => {
            Bound::Included(ShareRowKey::Link(*link, LinkPart::Now))
        }
        (_, AfterLink::Link { link }) => Bound::Excluded(ShareRowKey::Link(*link, LinkPart::Block)),
        (LinksOf::Everything | LinksOf::Space { .. }, AfterLink::Start) => Bound::Unbounded,
    };
    let most = usize::try_from(ask.most.get()).unwrap_or(usize::MAX);
    let mut found = Links {
        links: Vec::new(),
        rest: Rest::End,
    };
    each_share_row(view, account, from.as_ref(), |row| {
        let mut row = match row {
            ShareRowOf {
                fact: ShareFact::Link(row),
                ..
            } => row,
            ShareRowOf {
                fact: ShareFact::Used(..) | ShareFact::Block(_) | ShareFact::Replaced(_),
                ..
            } => return Ok(Further::Yes),
            // the rows of the names and of the requests come behind all links
            ShareRowOf {
                fact:
                    ShareFact::Name(_) | ShareFact::Request(_) | ShareFact::Here(_) | ShareFact::Gone(_),
                ..
            } => return Ok(Further::Enough),
        };
        let asked = match &ask.of {
            LinksOf::Everything => true,
            LinksOf::Space { space } => row.space() == *space,
            LinksOf::One { link } if row.link() == *link => true,
            LinksOf::One { .. } => return Ok(Further::Enough),
        };
        if !asked {
            return Ok(Further::Yes);
        }
        let sees = match (eyes.sees(&row)?, &ask.of) {
            (Sees::Nothing, _) | (Sees::TheRow, LinksOf::Everything) => return Ok(Further::Yes),
            (sees, _) => sees,
        };
        if found.links.len() >= most {
            found.rest = Rest::More;
            return Ok(Further::Enough);
        }
        let counts = used(view, account, &row.link())?;
        let waits = eyes.waits(&row)?;
        row.pauses = with_the_block(view, account, &row)?;
        found.links.push(shown(&row, waits, &counts, sees)?);
        Ok::<Further, StoreError>(Further::Yes)
    })?;
    Ok(found)
}

/// A link, as one who sees it gets it.
fn shown(row: &LinkNow, waits: bool, counts: &Counters, sees: Sees) -> Result<Link, StoreError> {
    const DAMAGED: StoreError = StoreError::Corrupt("a link that nobody can write down");
    let what = row.what.header();
    let parts = row.parts.header();
    let setting = |time: Option<LeaderTime>| time.map_or(Setting::Unset, Setting::Is);
    Ok(Link {
        link: row.link(),
        space: row.space(),
        by: row.by,
        made: row.made,
        kind: what.kind,
        manifest: what.manifest.clone(),
        options: what.options.clone(),
        password: match parts.password {
            Setting::Is(_) => Switch::On,
            Setting::Unset => Switch::Off,
        },
        state: state(row, waits).ok_or(DAMAGED)?,
        used: LinkUse {
            downloads: Amount::of(counts.downloads),
            bytes: Amount::of(counts.bytes_served.get()),
            devices: Amount::of(counts.devices_seen.len() as u64),
            first_open: setting(counts.first_open_at),
            last_open: setting(counts.last_open_at),
        },
        request: what.request.clone(),
        comments: what.comments.clone(),
        changed: LinkRevision::new(row.changed.number()).ok_or(DAMAGED)?,
        own: match sees {
            Sees::TheKeyToo => Setting::Is(parts.own.clone()),
            Sees::TheRow | Sees::Nothing => Setting::Unset,
        },
    })
}

fn state(row: &LinkNow, waits: bool) -> Option<LinkState> {
    if let Some(time) = row.ended {
        return Some(LinkState::Ended { time });
    }
    let mut by: Vec<_> = row
        .pauses
        .sources()
        .into_iter()
        .map(forms::paused_by)
        .chain(waits.then_some(PausedBy::Lock))
        .collect();
    if by.is_empty() {
        return Some(LinkState::Open);
    }
    by.sort_unstable();
    List::new(by).map(|by| LinkState::Paused { by })
}

/// Whose links these are, for `link_revoke`: an order holds the links of one account. The ones that nobody has are left out.
///
/// # Errors
/// The store did not answer.
pub fn by_owner<R: RegistryRead + ?Sized>(
    view: &R,
    links: &[PublicLinkId],
) -> Result<BTreeMap<AccountId, Vec<PublicLinkId>>, StoreError> {
    let mut owners: BTreeMap<AccountId, Vec<PublicLinkId>> = BTreeMap::new();
    for link in links {
        let owner = view.share_owner(&SharedId::Link(*link))?;
        if let Some(owner) = owner.and_then(Owner::account) {
            owners.entry(owner).or_default().push(*link);
        }
    }
    Ok(owners)
}
