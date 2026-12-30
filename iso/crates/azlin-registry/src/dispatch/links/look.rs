//! What an order and a server read about a link before they decide.
//!
//! A server that somebody asks to open a link reads the rows with these functions, and the order that counts the opening reads them again
//! in its own step. So both say the same, and an account that has lost its links in between is noticed.

use std::collections::BTreeSet;

use azlin_links::credential::{renew, CredentialClaims, CredentialSpec};
use azlin_links::resolve::{
    resolve, Asked, Caller, ExpiredBy, ResolveCtx, ResolveRefusal, Resolved,
};
use azlin_links::{Counters, DeviceToken, LinkRecord, PausedBy, Pauses, PublicLinkId};
use azlin_regbase::{AccountId, AccountRole, LeaderTime, MemberId, RequestId, SpaceId};
use azlin_seams::ByteCount;
use azlin_wire::values::Seconds;
use azlin_wire::verbs::{AskedLink, LinkExpiry, LinkOpened};

use crate::check::{may, rows, About, Asker, Known, May, NoRow, Whether};
use crate::dispatch::team_log::{locked_at, team_now, NoTeam, TeamStates};
use crate::erase_rows::{open_to, OpenTo, Owner};
use crate::error::StoreError;
use crate::rows::MemberState;
use crate::share_rows::{
    block_of, record, LinkBlock, LinkNow, LinkPart, Replaced, RequestNow, RequestPart, ShareFact,
    ShareRowKey, SharedId,
};
use crate::store::RegistryRead;
use azlin_contract::native::Right;

/// What stands under an id of a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnderId {
    /// The link.
    Link(Box<LinkNow>),
    /// It got a new key and so a new id. The old id opens nothing.
    Replaced(Replaced),
}

/// Whose link it is, and its id. `None`: there is no link with this id or this name.
///
/// # Errors
/// The store did not answer.
pub fn find<R: RegistryRead + ?Sized>(
    view: &R,
    asked: &AskedLink,
) -> Result<Option<(AccountId, PublicLinkId)>, StoreError> {
    match asked {
        AskedLink::Id { link } => {
            let owner = view.share_owner(&SharedId::Link(*link))?;
            Ok(owner
                .and_then(Owner::account)
                .map(|account| (account, *link)))
        }
        AskedLink::Slug { slug } => {
            let owner = view.share_owner(&SharedId::Name(slug.clone()))?;
            let Some(account) = owner.and_then(Owner::account) else {
                return Ok(None);
            };
            let row = view.share_row(&account, &ShareRowKey::Name(slug.clone()))?;
            match row.map(|row| row.fact) {
                Some(ShareFact::Name(name)) => Ok(name.link.map(|link| (account, link))),
                Some(_) | None => Err(StoreError::Corrupt("a name of a link without its row")),
            }
        }
    }
}

/// What the account has under this id of a link.
///
/// # Errors
/// The store did not answer, or the row is damaged.
pub fn under_id<R: RegistryRead + ?Sized>(
    view: &R,
    account: &AccountId,
    link: &PublicLinkId,
) -> Result<Option<UnderId>, StoreError> {
    let row = view.share_row(account, &ShareRowKey::Link(*link, LinkPart::Now))?;
    match row.map(|row| row.fact) {
        None => Ok(None),
        Some(ShareFact::Link(now)) => Ok(Some(UnderId::Link(Box::new(now)))),
        Some(ShareFact::Replaced(old)) => Ok(Some(UnderId::Replaced(old))),
        Some(_) => Err(StoreError::Corrupt("a link with the row of something else")),
    }
}

/// How often the link was used. A link without such a row was never used.
///
/// # Errors
/// The store did not answer, or the row is damaged.
pub fn used<R: RegistryRead + ?Sized>(
    view: &R,
    account: &AccountId,
    link: &PublicLinkId,
) -> Result<Counters, StoreError> {
    let row = view.share_row(account, &ShareRowKey::Link(*link, LinkPart::Used))?;
    match row.map(|row| row.fact) {
        None => Ok(Counters::zero()),
        Some(ShareFact::Used(_, used)) => Ok(used),
        Some(_) => Err(StoreError::Corrupt("the counts of a link")),
    }
}

/// The link with its counts, as libs/links reads it, and as it counts at `now`.
///
/// A link waits when whoever made it has locked all her other devices since ([`waits`]). It then looks as if she had paused it, and she brings it
/// back as she would bring back any other one.
///
/// A link that the operator has blocked looks as if he had paused it. Its maker changes nothing about it then, and cannot open it with a new key.
///
/// # Errors
/// The store did not answer, or the row is damaged.
pub fn record_of<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    account: &AccountId,
    row: &LinkNow,
    now: LeaderTime,
) -> Result<LinkRecord, StoreError> {
    let locked = when_locked(view, teams, account, &row.by, now)?;
    let mut row = row.clone();
    if waits(&row, locked) {
        row.pauses = row.pauses.with(PausedBy::Owner);
    }
    row.pauses = with_the_block(view, account, &row)?;
    record(&row, used(view, account, &row.link())?)
}

/// The pauses in the row of a link, and the one of the operator, who has a row of his own for it.
///
/// # Errors
/// The store did not answer, or the row is damaged. That is never "it is not blocked".
pub fn with_the_block<R: RegistryRead + ?Sized>(
    view: &R,
    account: &AccountId,
    row: &LinkNow,
) -> Result<Pauses, StoreError> {
    Ok(match block_of(view, account, &row.link())? {
        LinkBlock::Blocked => row.pauses.with(PausedBy::Operator),
        LinkBlock::NotBlocked => row.pauses,
    })
}

/// When this person locked all her other devices for the last time.
///
/// # Errors
/// The store did not answer. That is never "she has not".
pub fn when_locked<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    account: &AccountId,
    member: &MemberId,
    now: LeaderTime,
) -> Result<Option<LeaderTime>, StoreError> {
    match team_now(view, teams, account, now) {
        Ok(team) => Ok(locked_at(&team, member)),
        // the lock is an entry of this log
        Err(NoTeam::NotBegun) => Ok(None),
        Err(NoTeam::Unreadable(why)) => Err(why),
    }
}

/// Whether a link waits because its maker has locked all her other devices, for the last time at `locked`.
///
/// Example: a thief takes Anna's phone and makes a link to her photos. She locks everything but her laptop, and in that moment all of her links
/// wait, also the one that she does not know of. Nothing is written into their rows: she can have ten thousand of them, and a server that stops
/// in the middle would leave some of them open. On her laptop she then brings back the ones from before a day that she picks.
#[must_use]
pub fn waits(row: &LinkNow, locked: Option<LeaderTime>) -> bool {
    locked.is_some_and(|locked| locked >= row.resumed)
}

/// A file request of the account.
///
/// # Errors
/// The store did not answer, or the row is damaged.
pub fn request<R: RegistryRead + ?Sized>(
    view: &R,
    account: &AccountId,
    request: &RequestId,
) -> Result<Option<RequestNow>, StoreError> {
    let row = view.share_row(account, &ShareRowKey::Request(*request, RequestPart::Now))?;
    match row.map(|row| row.fact) {
        None => Ok(None),
        Some(ShareFact::Request(now)) => Ok(Some(now)),
        Some(_) => Err(StoreError::Corrupt(
            "a request with the row of something else",
        )),
    }
}

/// Whether somebody has this right in the space now.
///
/// # Errors
/// The store did not answer.
pub fn has<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    by: &Known,
    right: Right,
    space: SpaceId,
    now: LeaderTime,
) -> Result<bool, StoreError> {
    let whether = Whether {
        asker: Asker::Known(Box::new(by.clone())),
        right,
        about: About::Space(space),
    };
    Ok(matches!(may(view, teams, &whether, now)?, May::Yes(_)))
}

/// Whether somebody may change this link now: whoever made it, as long as he reads in its space, or whoever manages that space.
///
/// `link_update` asks this, and so does the list of the links before it gives out the key of one.
///
/// # Errors
/// The store did not answer. That is never a no.
pub fn may_change<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    by: &Known,
    link: &PublicLinkId,
    now: LeaderTime,
) -> Result<bool, StoreError> {
    let whether = Whether {
        asker: Asker::Known(Box::new(by.clone())),
        right: Right::Manage,
        about: About::Link(*link.as_bytes()),
    };
    Ok(matches!(may(view, teams, &whether, now)?, May::Yes(_)))
}

/// Whether the one who made a link may still have links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MakerIs {
    /// He is in the account.
    There,
    /// He is suspended. His links wait with him.
    Suspended,
    /// He is out, and his links with him.
    Gone,
}

/// Looks up who made a link. The rows of his links are not changed when he goes: a person can have ten thousand of them, and he is taken out
/// in one step. So every opening asks this.
///
/// # Errors
/// The store did not answer.
pub fn maker<R: RegistryRead + ?Sized>(
    view: &R,
    account: &AccountId,
    member: &MemberId,
) -> Result<MakerIs, StoreError> {
    match rows::member(&view, account, member) {
        Ok(row) => Ok(match row.state {
            MemberState::Active => MakerIs::There,
            MemberState::Suspended => MakerIs::Suspended,
            MemberState::Pending | MemberState::Invited | MemberState::Removed => MakerIs::Gone,
        }),
        Err(NoRow::Unreadable(_, why)) => Err(why),
        Err(NoRow::Missing(_) | NoRow::Old(_) | NoRow::Foreign(_)) => Ok(MakerIs::Gone),
    }
}

/// Who opens a link of `account`, in the words of libs/links.
///
/// A credential that counts no more makes nobody: a phone that was taken out yesterday opens what everybody opens. A guest of the account is
/// signed in and no member of it, so a link "for all members" is not for him.
///
/// # Errors
/// The store did not answer.
pub fn visitor<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    account: &AccountId,
    by: Option<&Known>,
    now: LeaderTime,
) -> Result<Caller, StoreError> {
    let Some(by) = by else {
        return Ok(Caller::Anonymous);
    };
    let whether = Whether {
        asker: Asker::Known(Box::new(by.clone())),
        right: Right::Own,
        about: About::Account,
    };
    if !matches!(may(view, teams, &whether, now)?, May::Yes(_)) {
        return Ok(Caller::Anonymous);
    }
    let who = by.who;
    let signed_in = Caller::SignedIn {
        account: who.account,
        member: who.member,
    };
    if who.account != *account {
        return Ok(signed_in);
    }
    let team = match team_now(view, teams, account, now) {
        Ok(team) => team,
        Err(NoTeam::NotBegun) => return Ok(signed_in),
        Err(NoTeam::Unreadable(why)) => return Err(why),
    };
    match team.member(&who.member) {
        Some(member) if member.role != AccountRole::Guest => {
            let groups: BTreeSet<_> = team
                .effective_groups(&who.member, now)
                .into_iter()
                .collect();
            Ok(Caller::Member {
                account: who.account,
                member: who.member,
                groups,
            })
        }
        Some(_) | None => Ok(signed_in),
    }
}

/// Whether somebody has shown the password of a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Password {
    /// No, or the link has none.
    NotShown,
    /// Yes, on this connection.
    Shown,
}

/// What a server knows about a visitor, and the registry does not.
pub struct Visit<'a> {
    /// The link, as it stood in the address.
    pub asked: &'a AskedLink,
    /// Who opens it.
    pub by: Option<&'a Known>,
    /// The number that a browser keeps for a link that counts devices.
    pub device: Option<DeviceToken>,
    /// Whether he has shown the password.
    pub password: Password,
    /// What went out over the link today, and the most for a day.
    pub today: Today,
}

/// The bytes of a day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Today {
    /// What went out since midnight.
    pub served: ByteCount,
    /// The most that a link for everybody serves in a day.
    pub most: ByteCount,
}

impl Today {
    /// For a step that does not look at the bytes of the day. Every server counts them in its memory, so they stand in no order.
    pub const NOT_ASKED: Today = Today {
        served: ByteCount::ZERO,
        most: ByteCount::MAX,
    };
}

/// Why a link does not open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Closed {
    /// There is no such link. The visit counts as a miss.
    NotThere,
    /// The word for the visitor.
    Says(LinkOpened),
}

/// A link that was found, and everything that decides whether it opens.
pub struct Door {
    /// Whose it is.
    pub account: AccountId,
    /// The row.
    pub now: LinkNow,
    /// The same with its counts.
    pub record: LinkRecord,
    maker: MakerIs,
    /// The link itself when the operator has blocked it, and otherwise none.
    blocked: BTreeSet<PublicLinkId>,
    public_links_off: bool,
    visitor: Caller,
}

impl Door {
    /// Reads everything about a link that somebody asks for. `None`: there is none.
    ///
    /// # Errors
    /// The store did not answer, or a row is damaged.
    pub fn find<R: RegistryRead + ?Sized>(
        view: &R,
        teams: &dyn TeamStates,
        asked: &AskedLink,
        by: Option<&Known>,
        now: LeaderTime,
    ) -> Result<Option<Door>, StoreError> {
        let Some((account, link)) = find(view, asked)? else {
            return Ok(None);
        };
        match open_to(view, account)? {
            OpenTo::All | OpenTo::KeptSpaces | OpenTo::Nobody => {}
            // The operator has closed the account. Its people hear why, and a stranger hears of no account.
            OpenTo::WaysBack => return Ok(None),
        }
        let row = match under_id(view, &account, &link)? {
            Some(UnderId::Link(row)) => *row,
            Some(UnderId::Replaced(_)) => return Ok(None),
            None => return Err(StoreError::Corrupt("a link without its row")),
        };
        let account_row = view.account(&account)?;
        let account_row = account_row.ok_or(StoreError::Corrupt("a link of no account"))?;
        let record = record_of(view, teams, &account, &row, now)?;
        let by_operator = record.pauses().has(PausedBy::Operator);
        Ok(Some(Door {
            maker: maker(view, &account, &row.by)?,
            blocked: by_operator.then_some(link).into_iter().collect(),
            visitor: visitor(view, teams, &account, by, now)?,
            record,
            public_links_off: account_row.links_disabled,
            account,
            now: row,
        }))
    }

    /// The question for libs/links. `opens` is for the step that counts an opening: a person has pressed the button.
    pub fn question<'a>(
        &'a self,
        visit: &Visit<'a>,
        now: LeaderTime,
        opens: Opens,
    ) -> ResolveCtx<'a> {
        ResolveCtx {
            asked: match visit.asked {
                AskedLink::Id { link } => Asked::Id(*link),
                AskedLink::Slug { slug } => Asked::Slug(slug.clone()),
            },
            now,
            caller: self.visitor.clone(),
            device: visit.device,
            blocks: &self.blocked,
            links_disabled: self.public_links_off,
            served_today: visit.today.served,
            daily_cap: visit.today.most,
            password_verified: visit.password == Password::Shown,
            human_step: opens == Opens::ByAPerson,
        }
    }

    /// Whether the one who made the link stops it.
    ///
    /// # Errors
    /// What the visitor hears.
    pub const fn maker_allows(&self) -> Result<(), Closed> {
        match self.maker {
            MakerIs::There => Ok(()),
            MakerIs::Suspended => Err(Closed::Says(LinkOpened::Paused)),
            MakerIs::Gone => Err(Closed::Says(LinkOpened::Ended)),
        }
    }

    /// Whether the link opens now. It counts nothing.
    ///
    /// # Errors
    /// What the visitor hears.
    pub fn opens(&self, visit: &Visit<'_>, now: LeaderTime) -> Result<Resolved, Closed> {
        let question = self.question(visit, now, Opens::NotYet);
        // first for whom the link is: a stranger hears "not for you", and not that the person who made it is gone
        let resolved = resolve(&self.record, &question).map_err(|why| self.closed(why))?;
        self.maker_allows()?;
        Ok(resolved)
    }

    /// Whether somebody goes on with a link that he has opened before.
    ///
    /// # Errors
    /// What the visitor hears.
    pub fn goes_on(
        &self,
        visit: &Visit<'_>,
        before: &CredentialClaims,
        now: LeaderTime,
    ) -> Result<CredentialSpec, Closed> {
        let question = self.question(visit, now, Opens::NotYet);
        let credential = renew(&self.record, before, &question).map_err(|why| self.closed(why))?;
        self.maker_allows()?;
        Ok(credential)
    }

    /// Who opens it.
    pub const fn visitor(&self) -> &Caller {
        &self.visitor
    }

    /// What a visitor hears for a refusal of libs/links.
    pub fn closed(&self, why: ResolveRefusal) -> Closed {
        use ResolveRefusal as Why;
        Closed::Says(match why {
            Why::NotFound => return Closed::NotThere,
            Why::SignInRequired => LinkOpened::SignIn,
            Why::NotAllowed => LinkOpened::NotForYou,
            // with the key of the request, to which he seals what he writes
            Why::NeedsApproval { request: _ } => LinkOpened::AskFirst {
                request: self.now.what.header().request.clone(),
            },
            Why::LoginNeeded => LinkOpened::Password,
            Why::Revoked => LinkOpened::Ended,
            Why::OneTimeUsed => LinkOpened::Used,
            Why::Blocked => LinkOpened::Blocked,
            Why::Paused => LinkOpened::Paused,
            Why::PublicLinksOff => LinkOpened::NoPublicLinks,
            Why::NotYetOpen { opens_at } => LinkOpened::NotYet { opens: opens_at },
            Why::Expired { by } => LinkOpened::Expired {
                by: match by {
                    ExpiredBy::Date => LinkExpiry::Date,
                    ExpiredBy::AfterOpen => LinkExpiry::AfterOpen,
                    ExpiredBy::Idle => LinkExpiry::Idle,
                },
            },
            Why::DownloadsExhausted => LinkOpened::NoDownloadsLeft,
            Why::BytesCapExhausted => LinkOpened::NoBytesLeft,
            Why::DeviceTokenNeeded => LinkOpened::WhichDevice,
            Why::DeviceLimit => LinkOpened::TooManyDevices,
            // it is a day at the most
            Why::DailyCapReached { retry_after } => match Seconds::new(retry_after.as_secs()) {
                Some(wait) => LinkOpened::EnoughForToday { wait },
                None => LinkOpened::Paused,
            },
            Why::StaleCredential => LinkOpened::OldCredential,
        })
    }
}

/// Whether this step is the one of a person who has pressed the button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opens {
    /// A page looks at the link.
    NotYet,
    /// He has pressed it.
    ByAPerson,
}
