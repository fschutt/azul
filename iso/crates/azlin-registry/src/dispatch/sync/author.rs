//! Who wrote a record, and what he may do in the space now.
//!
//! Every record carries its author and his signature. The registry believes neither: it reads both signed lists, as every device does later.
//!
//! ```text
//!  "delete these packs", by Anna's laptop
//!     Anna's team log: is this her laptop, and does it still count?        no  -> the signature does not hold
//!     did this key sign exactly these bytes?                               no  -> the signature does not hold
//!     do the places of the two lists that she had read exist?              no  -> she reads the lists again
//!     the grants of the space for Anna and her groups: may she write?      no  -> she may not
//!     for a lock that nobody can shorten: did her passkey say yes?         no  -> no person was there
//! ```
//!
//! What counts is what he may do now, not what he could at the place that he names. Somebody who was an editor until yesterday can still sign
//! with yesterday's place, and his order is refused.

use std::sync::Arc;

use azlin_chain::{Home, Position};
use azlin_links::{Counters, LogId, PublicLinkId};
use azlin_regbase::{AccountId, AccountRole, DeviceId, LeaderTime, MemberId, Place};
use azlin_seams::{Hash48, SignatureVerifier};
use azlin_space_log::Author as EntryAuthor;
use azlin_spaces::{union, Caps, Grantee, SpaceRow};
use azlin_sync_node::{DeviceAuthor, RecordAuthor, SignedRecord, WhichLog};
use azlin_teamlog::{Device, Member, MemberKind, MemberState, PasskeyParty, TeamState};

use super::refused::{BadRecord, NoSync, NotHis};
use super::step::Stop;
use super::HeadBy;
use crate::check::Places;
use crate::dispatch::team_log::{team_now, NoTeam, TeamStates};
use crate::dispatch::Entry;
use crate::entries::{EntryKey, LogOf};
use crate::error::StoreError;
use crate::share_rows::{record, LinkPart, ShareFact, ShareRowKey};
use crate::space_rows::{SpaceFact, SpacePart, SpaceRowKey};
use crate::store::RegistryRead;

/// Somebody whose signature holds, with what he may do in the space now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Author {
    /// A person of the account, or a guest.
    Person {
        may: Caps,
        office: Office,
        there: There,
    },
    /// A program with a list of rights of its own. No passkey belongs to it.
    App { may: Caps },
    /// Somebody who opened a link. He writes comments and does nothing else.
    Visitor,
}

/// What somebody is in the account that has the space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Office {
    /// An owner or an admin. He may keep a space as it is, also one that he is not in.
    Admin,
    /// Everybody else, and every guest.
    None,
}

/// Whether a person sat at the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum There {
    /// One of his own passkeys signed exactly this record.
    Yes,
    NotShown,
}

impl Author {
    /// Whether he may write and delete files here.
    pub fn changes(&self) -> bool {
        match self {
            Author::Person { may, .. } | Author::App { may } => may.can_make_entries(),
            Author::Visitor => false,
        }
    }

    /// Whether he manages the space. No program does, whatever its grant says: these orders are for people.
    pub fn manages(&self) -> bool {
        match self {
            Author::Person { may, .. } => may.can_manage(),
            Author::App { .. } | Author::Visitor => false,
        }
    }

    pub fn is_admin(&self) -> bool {
        match self {
            Author::Person { office, .. } => *office == Office::Admin,
            Author::App { .. } | Author::Visitor => false,
        }
    }

    pub fn is_there(&self) -> bool {
        match self {
            Author::Person { there, .. } => *there == There::Yes,
            Author::App { .. } | Author::Visitor => false,
        }
    }
}

/// Who wrote something. It is a trait so that a test can say it, without two signed lists.
pub(super) trait Writers {
    /// The author of a record, after everything about him was checked.
    fn author(&self, space: &SpaceRow, record: &SignedRecord) -> Result<Author, Stop>;

    /// What the author of an older record may do now, for an order whose time has come. His signature was checked when the order came, and so was the
    /// passkey beside it. `None`: he is gone from his team, or somebody has thrown this device of his out.
    fn still(&self, space: &SpaceRow, record: &SignedRecord) -> Result<Option<Author>, Stop>;

    /// The author of a new head, for the table of who moved it.
    fn mover(&self, space: &SpaceRow, by: &HeadBy) -> Result<EntryAuthor, Stop>;
}

/// The two signed lists, as the registry has them now.
pub(super) struct Lists<'a, V: RegistryRead> {
    view: &'a V,
    teams: &'a dyn TeamStates,
    signatures: &'a dyn SignatureVerifier,
    passkeys: &'a PasskeyParty,
    now: LeaderTime,
}

impl<'a, V: RegistryRead> Lists<'a, V> {
    pub fn new(view: &'a V, entry: &Entry<'a>) -> Lists<'a, V> {
        Lists {
            view,
            teams: entry.checks.teams,
            signatures: entry.checks.signatures,
            passkeys: entry.checks.passkeys,
            now: entry.ctx.now,
        }
    }

    fn team(&self, account: &AccountId) -> Result<Arc<TeamState>, Stop> {
        match team_now(self.view, self.teams, account, self.now) {
            Ok(team) => Ok(team),
            // a guest of an account that nobody has
            Err(NoTeam::NotBegun) => Err(NoSync::NotHis(NotHis::Stranger).into()),
            Err(NoTeam::Unreadable(why)) => Err(why.into()),
        }
    }

    /// His rights in the space: his own grant, and at home also those of his groups. An archived space is read and never changed.
    fn may(
        &self,
        space: &SpaceRow,
        home: Option<AccountId>,
        team: &TeamState,
        member: &Member,
    ) -> Result<Caps, StoreError> {
        let mut names = vec![match home {
            None => Grantee::Member(member.id),
            Some(account) => Grantee::External {
                account,
                member: member.id,
            },
        }];
        if home.is_none() {
            let groups = team.effective_groups(&member.id, self.now);
            names.extend(groups.into_iter().map(Grantee::Group));
        }
        let mut caps = Caps::NONE;
        for name in names {
            let key = SpaceRowKey::Of(space.space, SpacePart::Grant(name));
            match self
                .view
                .space_row(&space.account, &key)?
                .map(|row| row.fact)
            {
                None => {}
                Some(SpaceFact::Grant(_, grant)) => caps = union(caps, grant.caps()),
                Some(_) => {
                    return Err(StoreError::Corrupt(
                        "a grant with the row of something else",
                    ))
                }
            }
        }
        let archived = space.archived_at.is_some_and(|since| since <= self.now);
        Ok(if archived {
            caps.intersect(Caps::READ)
        } else {
            caps
        })
    }

    /// Whether the lists have the entries that he names. An entry of a list that was set back since is none any more.
    fn has_read(
        &self,
        space: &SpaceRow,
        position: &Position,
        at_home: &TeamState,
    ) -> Result<(), Stop> {
        let team = team_place(at_home)?;
        let list = Place {
            seq: space.chain_head.seq,
            hash: space.chain_head.hash,
            // The metadata is set back as a whole, so all lists have one number.
            restores: team.restores,
        };
        let known = self.stands(&space.account, LogOf::Team, &position.team_log, &team)?
            && self.stands(
                &space.account,
                LogOf::Space(space.space),
                &position.space_chain,
                &list,
            )?;
        if known {
            return Ok(());
        }
        Err(NoSync::OldPlaces(Places {
            team: Some(team),
            space: Some(list),
        })
        .into())
    }

    fn stands(
        &self,
        account: &AccountId,
        log: LogOf,
        named: &Place,
        newest: &Place,
    ) -> Result<bool, StoreError> {
        if named.restores != newest.restores || named.seq > newest.seq {
            return Ok(false);
        }
        if named.seq == newest.seq {
            return Ok(named.hash == newest.hash);
        }
        let key = EntryKey {
            log,
            seq: named.seq,
        };
        let entry = self.view.log_entry(account, &key)?;
        let entry = entry.ok_or(StoreError::Corrupt("a log with a gap"))?;
        Ok(entry.hash == named.hash)
    }

    fn by_a_device(
        &self,
        space: &SpaceRow,
        record: &SignedRecord,
        by: &DeviceAuthor,
    ) -> Result<Author, Stop> {
        let owner = self.team(&space.account)?;
        let (home, team) = self.home_of(space, by, &owner)?;
        let (device, member) = active(&team, by, self.now)?;
        record
            .check_device(device.keys.signer(), self.signatures)
            .map_err(|_| NoSync::NotHis(NotHis::Signature))?;
        self.has_read(space, &by.position, &owner)?;
        if let Home::Elsewhere { account, log } = by.home {
            let newest = team_place(&team)?;
            if !self.stands(&account, LogOf::Team, &log, &newest)? {
                return Err(NoSync::OldPlaces(Places {
                    team: Some(newest),
                    space: None,
                })
                .into());
            }
        }
        let there = self.was_there(member, record)?;
        let may = self.may(space, home, &team, member)?;
        Ok(as_author(member, home, may, there))
    }

    /// The account in which somebody is, when it is another one than that of the space, and the team of that account.
    fn home_of(
        &self,
        space: &SpaceRow,
        by: &DeviceAuthor,
        owner: &Arc<TeamState>,
    ) -> Result<(Option<AccountId>, Arc<TeamState>), Stop> {
        match by.home {
            Home::Here => Ok((None, Arc::clone(owner))),
            // The members of the account are named as members, never as guests of their own account.
            Home::Elsewhere { account, .. } if account == space.account => {
                Err(NoSync::NotHis(NotHis::Stranger).into())
            }
            Home::Elsewhere { account, .. } => Ok((Some(account), self.team(&account)?)),
        }
    }

    /// See [`Writers::still`]. A device that has another key by now is still the same device.
    fn is_now(
        &self,
        space: &SpaceRow,
        record: &SignedRecord,
        by: &DeviceAuthor,
    ) -> Result<Author, Stop> {
        let owner = self.team(&space.account)?;
        let (home, team) = self.home_of(space, by, &owner)?;
        let (device, member) = belong(&team, by.device, by.member)?;
        if !device.state.is_active_at(self.now) {
            return Err(NoSync::NotHis(NotHis::Signature).into());
        }
        let may = self.may(space, home, &team, member)?;
        Ok(as_author(member, home, may, shown_by(record)))
    }

    /// Whether his own passkeys signed this record. One that does not hold refuses the whole record: whoever sent it believes that it counts.
    fn was_there(&self, member: &Member, record: &SignedRecord) -> Result<There, Stop> {
        let hash: Hash48 = record.hash_for_a_person();
        for proof in record.passkeys() {
            let held = member
                .passkeys
                .get(&proof.passkey)
                .is_some_and(|key| key.said_yes(proof, hash.as_bytes(), self.passkeys).is_ok());
            if !held {
                return Err(NoSync::NotHis(NotHis::NoPerson).into());
            }
        }
        Ok(shown_by(record))
    }

    /// A visitor writes into the one log of comments that his link names. He has no place in any list, so his key stands in the record.
    fn by_a_visitor(
        &self,
        space: &SpaceRow,
        signed: &SignedRecord,
        link: &PublicLinkId,
    ) -> Result<Author, Stop> {
        let stranger = || Stop::from(NoSync::NotHis(NotHis::Stranger));
        let row = ShareRowKey::Link(*link, LinkPart::Now);
        let now = match self
            .view
            .share_row(&space.account, &row)?
            .map(|row| row.fact)
        {
            Some(ShareFact::Link(now)) if now.space() == space.space => now,
            // a link of another space, one that got a new key, or none
            Some(_) | None => return Err(stranger()),
        };
        let link = record(&now, Counters::zero())?;
        let on = link.options().comment && !link.is_paused() && !link.is_revoked();
        let log = match signed.text().log {
            WhichLog::Named { log } => log,
            WhichLog::Orders => return Err(stranger()),
        };
        let its_own = link.comment_log() == Some(&LogId::from_bytes(*log.as_bytes()));
        if !(on && its_own && now.ended.is_none()) {
            return Err(NoSync::NotHis(NotHis::Role).into());
        }
        signed
            .check_visitor(self.signatures)
            .map_err(|_| NoSync::NotHis(NotHis::Signature))?;
        Ok(Author::Visitor)
    }
}

/// Whether a passkey stands beside the record. It counts only after somebody has checked it.
fn shown_by(record: &SignedRecord) -> There {
    if record.passkeys().is_empty() {
        There::NotShown
    } else {
        There::Yes
    }
}

fn as_author(member: &Member, home: Option<AccountId>, may: Caps, there: There) -> Author {
    match member.kind {
        MemberKind::App => Author::App { may },
        MemberKind::Person => Author::Person {
            may,
            office: office(home, member.role),
            there,
        },
    }
}

fn office(home: Option<AccountId>, role: AccountRole) -> Office {
    match (home, role) {
        (None, AccountRole::Owner | AccountRole::Admin) => Office::Admin,
        (
            None,
            AccountRole::GroupAdmin
            | AccountRole::Helpdesk
            | AccountRole::Member
            | AccountRole::Guest,
        )
        | (Some(_), _) => Office::None,
    }
}

/// The device, when it belongs to this person and both still count.
fn active<'t>(
    team: &'t TeamState,
    by: &DeviceAuthor,
    now: LeaderTime,
) -> Result<(&'t Device, &'t Member), Stop> {
    let (device, member) = belong(team, by.device, by.member)?;
    if !device.state.is_active_at(now) || device.keys.signer_id() != by.signer {
        return Err(NoSync::NotHis(NotHis::Signature).into());
    }
    Ok((device, member))
}

/// The same without the question whether the device still counts: a credential says that already.
fn belong(
    team: &TeamState,
    device: DeviceId,
    member: MemberId,
) -> Result<(&Device, &Member), Stop> {
    let stranger = NoSync::NotHis(NotHis::Stranger);
    let device = team.device(&device).filter(|found| found.member == member);
    let person = team.member(&member);
    match (device, person) {
        (Some(device), Some(member)) if member.state == MemberState::Active => Ok((device, member)),
        (Some(_) | None, Some(_) | None) => Err(stranger.into()),
    }
}

/// The newest entry of a team log.
fn team_place(team: &TeamState) -> Result<Place, StoreError> {
    let head = team
        .head()
        .ok_or(StoreError::Corrupt("a team without an entry"))?;
    Ok(Place {
        seq: head.seq,
        hash: head.hash,
        restores: team.tip().epoch(),
    })
}

impl<V: RegistryRead> Writers for Lists<'_, V> {
    fn author(&self, space: &SpaceRow, record: &SignedRecord) -> Result<Author, Stop> {
        match &record.text().author {
            RecordAuthor::Device(by) => self.by_a_device(space, record, by),
            RecordAuthor::Visitor { link, .. } => self.by_a_visitor(space, record, link),
            RecordAuthor::Group => Err(NoSync::Record(BadRecord::ByTheGroup).into()),
        }
    }

    fn still(&self, space: &SpaceRow, record: &SignedRecord) -> Result<Option<Author>, Stop> {
        let by = match &record.text().author {
            RecordAuthor::Device(by) => by,
            // neither of them can give an order
            RecordAuthor::Visitor { .. } | RecordAuthor::Group => return Ok(None),
        };
        match self.is_now(space, record, by) {
            Ok(author) => Ok(Some(author)),
            Err(Stop::No(_)) => Ok(None),
            Err(Stop::Failed(why)) => Err(why.into()),
        }
    }

    fn mover(&self, space: &SpaceRow, by: &HeadBy) -> Result<EntryAuthor, Stop> {
        let team = self.team(&by.account)?;
        let (device, member) = belong(&team, by.device, by.member)?;
        let home = if by.account == space.account {
            azlin_space_log::Home::Here
        } else {
            azlin_space_log::Home::Elsewhere {
                account: by.account,
                log: team_place(&team)?.seq,
            }
        };
        Ok(EntryAuthor {
            home,
            member: member.id,
            device: device.id,
            signer: device.keys.signer_id(),
        })
    }
}
