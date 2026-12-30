//! May he do this? The one place that says so.
//!
//! [`may`] reads the rows and the team log, and gives one of the answers of [`May`]. It has no
//! clock and no memory of its own, so every server that has read equally far says the same.
//!
//! ```text
//!  Bob wants to overwrite a file in "photos"
//!    does his credential still count?     the rules, his device, he himself
//!    has this server read far enough?     Behind, if his credential knows more
//!    what may he do in "photos"?          his grant, and the grants of his groups
//!    does his credential reach that far?  the one of an app names spaces
//! ```
//!
//! | right | who has it |
//! |---|---|
//! | `Anybody` | everybody |
//! | `Own` | a device or an app, about itself, its person and the spaces in which it has any right |
//! | `Member` | a device of a person of the account who is no guest there |
//! | `Read`, `Open` | whoever reads in the space |
//! | `Change`, `Append` | whoever reads and writes there |
//! | `Manage` | whoever manages it; for a link also whoever made it |
//! | `Drop` | whoever has the address of a file request |
//! | `Signed` | somebody known; the signature in the body decides the rest |
//! | `OwnUpload` | somebody known; the server's list of uploads decides the rest |
//! | `OtherNode`, `Service` | whoever showed that key over the connection |
//! | `Joining` | whoever names an open invitation, or an account that has not begun |
//! | `Recovering` | whoever came back with a printed code or two contacts, for ten minutes |
//!
//! Links and file requests have rules of their own, in [`shares`].
//!
//! What the state of the account allows is another question ([`takes`](super::takes)): an unpaid
//! account changes nobody's right.

pub mod shares;

use std::sync::Arc;

use azlin_contract::native::Right;
use azlin_contract::BucketOp;
use azlin_creds::{AppPerms, Scope, ScopedOp, Scopes};
use azlin_regbase::{
    AccountId, AccountRole, DayStart, LeaderTime, MemberId, MemberKind, Place, SpaceId,
};
use azlin_spaces::{union, Caps, Grantee, SpaceRow};
use azlin_teamlog::{DeviceState as TeamDevice, MemberState as TeamMember, TeamState};
use azlin_wire::refuse::WhatRevoked;

use super::asked::{About, Asker, Known, May, Places, Reach, Whether, Yes};
use super::{account, rows, NoRow};
use crate::dispatch::team_log::{team_now, NoTeam, TeamStates};
use crate::entries::{EntryKey, LogOf};
use crate::error::StoreError;
use crate::rows::{DeviceState, MemberState, RevocationSubject};
use crate::space_rows::{SpaceFact, SpacePart, SpaceRowKey};
use crate::store::RegistryRead;

/// Whether somebody may do something at `now`.
///
/// All of it comes from one state of the registry, the one in `view`. `teams` is only the memory of
/// this server: a team that is not there is read again from its log, with the same result.
///
/// # Errors
/// A row or an entry could not be read. That is never a no: the caller asks again later.
pub fn may<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    whether: &Whether,
    now: LeaderTime,
) -> Result<May, StoreError> {
    let look = Look {
        view: &view,
        teams,
        now,
    };
    match look.answer(whether) {
        Ok(yes) => Ok(May::Yes(yes)),
        Err(No::Is(may)) => Ok(may),
        Err(No::NotRead(why)) => Err(why),
    }
}

/// Why there is no yes.
enum No {
    /// This is the answer. It is never [`May::Yes`].
    Is(May),
    /// The store did not answer.
    NotRead(StoreError),
}

impl From<StoreError> for No {
    fn from(why: StoreError) -> No {
        No::NotRead(why)
    }
}

impl From<NoRow> for No {
    fn from(why: NoRow) -> No {
        match why {
            NoRow::Unreadable(_, why) => No::NotRead(why),
            NoRow::Old(_) => No::Is(May::Behind),
            NoRow::Missing(_) | NoRow::Foreign(_) => No::Is(May::Never),
        }
    }
}

/// With whose credential somebody asks.
enum With<'a> {
    /// The one of a device.
    Device,
    /// The one of an app, which names what it reaches.
    App(&'a Scopes),
    /// The one of a link, which names the link.
    Link(&'a Scopes),
    /// The one of somebody who comes back without a device.
    ComingBack,
}

fn with(known: &Known) -> Result<With<'_>, No> {
    let scopes = match (&known.reach, known.who.device) {
        (Reach::AllOfThePerson, Some(_)) => return Ok(With::Device),
        // without a device and without a limit: nobody gets such a credential
        (Reach::AllOfThePerson, None) => return Err(No::Is(May::Never)),
        (Reach::Only(scopes), _) => scopes,
    };
    if scopes.allows(&ScopedOp::Recovering) {
        return Ok(With::ComingBack);
    }
    let of_an_app = |scope: &Scope| match scope {
        Scope::App(_) => true,
        Scope::LinkRead { .. }
        | Scope::RequestUpload { .. }
        | Scope::LogAppend { .. }
        | Scope::Recovering => false,
    };
    if scopes.as_slice().iter().any(of_an_app) {
        Ok(With::App(scopes))
    } else {
        Ok(With::Link(scopes))
    }
}

/// What somebody needs in a space.
#[derive(Clone, Copy)]
enum Needs {
    /// Any right at all.
    Anything,
    Reading,
    /// Reading and writing: whoever makes a new state has to know the old one.
    Changing,
    Managing,
}

impl Needs {
    fn met_by(self, caps: Caps) -> bool {
        match self {
            Needs::Anything => !caps.is_empty(),
            Needs::Reading => caps.can_read(),
            Needs::Changing => caps.can_make_entries(),
            Needs::Managing => caps.can_manage(),
        }
    }

    /// Whether the credential of an app reaches this in the space.
    fn within(self, scopes: &Scopes, space: SpaceId) -> bool {
        let allows = |need| scopes.allows(&ScopedOp::App { space, need });
        match self {
            Needs::Anything => [AppPerms::READ, AppPerms::WRITE, AppPerms::MANAGE]
                .into_iter()
                .any(allows),
            Needs::Reading => allows(AppPerms::READ),
            Needs::Changing => allows(AppPerms::READ.union(AppPerms::WRITE)),
            Needs::Managing => allows(AppPerms::MANAGE),
        }
    }
}

/// Somebody whose credential counts.
struct Caller<'a> {
    known: &'a Known,
    with: With<'a>,
    /// In his own account.
    role: AccountRole,
    team: Arc<TeamState>,
    place: Place,
}

impl Caller<'_> {
    /// Yes, about this space.
    fn about(&self, space: &SpaceRow) -> Yes {
        Yes {
            owner: Some(space.account),
            space: Some(space.space),
            places: Places {
                team: Some(self.place),
                space: Some(Place {
                    seq: space.chain_head.seq,
                    hash: space.chain_head.hash,
                    // The metadata is set back as a whole, so all lists have one number.
                    restores: self.place.restores,
                }),
            },
        }
    }

    /// Yes, about his own account.
    fn at_home(&self) -> Yes {
        Yes {
            owner: Some(self.known.who.account),
            space: None,
            places: Places {
                team: Some(self.place),
                space: None,
            },
        }
    }
}

/// One question.
struct Look<'a> {
    view: &'a dyn RegistryRead,
    teams: &'a dyn TeamStates,
    now: LeaderTime,
}

impl Look<'_> {
    fn answer(&self, whether: &Whether) -> Result<Yes, No> {
        let about = &whether.about;
        let nobody = Yes {
            owner: None,
            space: None,
            places: Places::default(),
        };
        let known = match (whether.right, &whether.asker) {
            (Right::Anybody, _)
            | (Right::OtherNode, Asker::OtherNode)
            | (Right::Service, Asker::Service(_)) => return Ok(nobody),
            (Right::Drop, _) => return self.sends_to(about),
            (Right::Joining, _) => return self.joining(about),
            // Known or not, he has not shown that key.
            (Right::OtherNode | Right::Service, _) => return Err(No::Is(May::Smaller)),
            (
                Right::Own
                | Right::Member
                | Right::Read
                | Right::Open
                | Right::Change
                | Right::Append
                | Right::Manage
                | Right::Signed
                | Right::OwnUpload
                | Right::Recovering,
                Asker::Known(known),
            ) => known,
            (
                Right::Own
                | Right::Member
                | Right::Read
                | Right::Open
                | Right::Change
                | Right::Append
                | Right::Manage
                | Right::Signed
                | Right::OwnUpload
                | Right::Recovering,
                Asker::Stranger | Asker::Service(_) | Asker::OtherNode,
            ) => return Err(No::Is(May::Smaller)),
        };
        let caller = self.caller(known)?;
        match (whether.right, &caller.with) {
            (Right::Recovering, With::ComingBack) => Ok(caller.at_home()),
            (Right::Open, With::Link(_)) => self.link_opens(&caller, about),
            (Right::Append, With::Link(_)) => self.link_comments(&caller, about),
            // nothing else for these two
            (Right::Recovering, With::Device | With::App(_) | With::Link(_))
            | (_, With::ComingBack | With::Link(_)) => Err(No::Is(May::Smaller)),
            (Right::OwnUpload, With::Device | With::App(_)) => Ok(caller.at_home()),
            (Right::Member, With::Device) if caller.role != AccountRole::Guest => {
                Ok(caller.at_home())
            }
            (Right::Member, With::Device | With::App(_)) => Err(No::Is(May::Smaller)),
            (Right::Own, With::Device | With::App(_)) => match self.space_of(about)? {
                None => Ok(caller.at_home()),
                Some(space) => self.in_space(&caller, space, Needs::Anything),
            },
            (Right::Signed, With::Device | With::App(_)) => match self.space_of(about)? {
                None => Ok(caller.at_home()),
                Some(space) => self.signs_in(&caller, space),
            },
            (Right::Read | Right::Open, With::Device | With::App(_)) => {
                self.named(&caller, about, Needs::Reading)
            }
            (Right::Change | Right::Append, With::Device | With::App(_)) => {
                self.named(&caller, about, Needs::Changing)
            }
            (Right::Manage, With::Device | With::App(_)) => match about {
                About::Link(link) => self.manages_link(&caller, link),
                About::Account
                | About::Space(_)
                | About::Object(_, _)
                | About::Part(_, _, _)
                | About::Log(_, _)
                | About::Upload(_)
                | About::Request(_)
                | About::Invitation { .. }
                | About::NewAccount(_) => self.named(&caller, about, Needs::Managing),
            },
            // these were answered before anybody looked who asks
            (
                Right::Anybody | Right::Drop | Right::OtherNode | Right::Service | Right::Joining,
                With::Device | With::App(_),
            ) => Err(No::Is(May::Smaller)),
        }
    }

    // ---- who asks ----

    /// Whether the credential still counts. Its signatures were checked when the connection began;
    /// this is what can have changed since.
    fn caller<'k>(&self, known: &'k Known) -> Result<Caller<'k>, No> {
        let who = known.who;
        if self.now >= known.until {
            return Err(No::Is(May::Expired));
        }
        let with = with(known)?;
        // First how far this server has read. Without that, somebody who was let in a second ago
        // would hear "there is no such person".
        let team = self.team(&who.account)?.ok_or(No::Is(May::Behind))?;
        let place = team_place(&team).ok_or(No::Is(May::Behind))?;
        self.read_as_far(known, &place)?;

        let row = rows::account_as_new_as(&self.view, &who.account, known.rules)?;
        // The rules have changed since, or the account is shut. What he hears then says the answer
        // to `session_refresh`.
        let op = match with {
            With::Link(_) => BucketOp::Link,
            With::Device | With::App(_) | With::ComingBack => BucketOp::Read,
        };
        let shut = account::takes(&row, self.now, op).is_err();
        if row.policy_epoch != known.rules || shut {
            return Err(No::Is(May::Expired));
        }

        let revoked = |what| Err(No::Is(May::Revoked(what)));
        let one = RevocationSubject::CredentialNonce(known.nonce);
        if self.view.revocation(&one)?.is_some() {
            return revoked(WhatRevoked::Credential);
        }
        if let With::Link(_) = with {
            // Whether a link stays when somebody leaves is decided about the link. So here counts
            // its row, and not the person who made it.
            return Ok(Caller {
                known,
                with,
                role: AccountRole::Guest,
                team,
                place,
            });
        }
        // The log and the row of a person say the same as soon as the regular work has written what
        // counts since today. Until then the stricter one counts.
        let member = team.member(&who.member).ok_or(No::Is(May::Never))?;
        let row = rows::member(&self.view, &who.account, &who.member)?;
        for state in [in_the_row(member.state), row.state] {
            match state {
                MemberState::Active => {}
                MemberState::Suspended | MemberState::Removed => {
                    return revoked(WhatRevoked::Member)
                }
                // no credential is given out to somebody who has not come yet
                MemberState::Pending | MemberState::Invited => return Err(No::Is(May::Never)),
            }
        }
        let role = member.role;
        if let Some(id) = &who.device {
            if let Some(TeamDevice::Revoked) = team.device(id).map(|device| device.state) {
                return revoked(WhatRevoked::Device);
            }
            let device = rows::device(&self.view, &who.account, &who.member, id)?;
            match device.state {
                DeviceState::Active => {}
                DeviceState::Revoked => return revoked(WhatRevoked::Device),
                // Its credential was given out after the wait, so this row is older than that.
                DeviceState::Pending => return Err(No::Is(May::Behind)),
            }
            if let Some(family) = &known.family {
                let family = rows::family(&self.view, &who.account, id, family)?;
                if family.revoked_at.is_some() {
                    return revoked(WhatRevoked::Credential);
                }
            }
        }
        match (row.kind, &with, &row.app) {
            (MemberKind::Person, With::Device | With::ComingBack | With::Link(_), _) => {}
            (MemberKind::App, With::App(_), Some(app)) => {
                // an app works through its last day
                if app
                    .expires_at
                    .is_some_and(|last| DayStart::of(self.now) > last)
                {
                    return Err(No::Is(May::Expired));
                }
            }
            (MemberKind::Person, With::App(_), _) | (MemberKind::App, _, _) => {
                return Err(No::Is(May::Never))
            }
        }
        Ok(Caller {
            known,
            with,
            role,
            team,
            place,
        })
    }

    /// The team of an account now. `None`: its log has no entry here.
    fn team(&self, account: &AccountId) -> Result<Option<Arc<TeamState>>, No> {
        match team_now(self.view, self.teams, account, self.now) {
            Ok(team) => Ok(Some(team)),
            Err(NoTeam::NotBegun) => Ok(None),
            Err(NoTeam::Unreadable(why)) => Err(No::NotRead(why)),
        }
    }

    /// Whether this server has read the entry that the credential names.
    ///
    /// Example: Anna let Carl in a second ago, with entry 58, and his credential says 58. A server
    /// that has read up to 55 has never heard of him, and says that it is behind.
    fn read_as_far(&self, known: &Known, ours: &Place) -> Result<(), No> {
        let theirs = known.place;
        if theirs.restores > ours.restores {
            return Err(No::Is(May::Behind));
        }
        // The metadata was set back since. The numbers after that point were given out again, so
        // his place says nothing any more.
        if theirs.restores < ours.restores {
            return Err(No::Is(May::Expired));
        }
        if theirs.seq > ours.seq {
            return Err(No::Is(May::Behind));
        }
        let hash = if theirs.seq == ours.seq {
            ours.hash
        } else {
            let place = EntryKey {
                log: LogOf::Team,
                seq: theirs.seq,
            };
            let entry = self.view.log_entry(&known.who.account, &place)?;
            entry.ok_or(StoreError::Corrupt("a log with a gap"))?.hash
        };
        if hash == theirs.hash {
            Ok(())
        } else {
            Err(No::Is(May::Expired))
        }
    }

    // ---- what it is about ----

    /// The space that the question is about, if it is about one.
    fn space_of(&self, about: &About) -> Result<Option<SpaceId>, No> {
        match about {
            About::Space(space)
            | About::Object(space, _)
            | About::Part(space, _, _)
            | About::Log(space, _) => Ok(Some(*space)),
            About::Request(request) => self.space_of_request(request).map(Some),
            About::Link(link) => self.space_of_link(link).map(Some),
            About::Account | About::Upload(_) | About::Invitation { .. } | About::NewAccount(_) => {
                Ok(None)
            }
        }
    }

    /// A right in a space, for a message whose header has to name the space.
    fn named(&self, caller: &Caller<'_>, about: &About, needs: Needs) -> Result<Yes, No> {
        match self.space_of(about)? {
            Some(space) => self.in_space(caller, space, needs),
            None => Err(No::Is(May::Smaller)),
        }
    }

    // ---- in a space ----

    fn in_space(&self, caller: &Caller<'_>, space: SpaceId, needs: Needs) -> Result<Yes, No> {
        let row = self.space(space)?.ok_or(No::Is(May::Never))?;
        self.by_grants(caller, &row, needs)
    }

    /// The space as it is now. `None`: nobody has made one with this number.
    fn space(&self, space: SpaceId) -> Result<Option<SpaceRow>, No> {
        let Some(owner) = self.view.space_owner(&space)? else {
            return Ok(None);
        };
        let key = SpaceRowKey::Of(space, SpacePart::Now);
        let row = self.view.space_row(&owner, &key)?;
        match row.map(|row| row.fact) {
            Some(SpaceFact::Now(row)) if row.space == space && row.account == owner => {
                Ok(Some(row))
            }
            // Whose it is and what it is are written in one step.
            Some(_) | None => Err(StoreError::Corrupt("a space without its row").into()),
        }
    }

    /// What the grants of the space give him now, and whether that is enough.
    fn by_grants(&self, caller: &Caller<'_>, space: &SpaceRow, needs: Needs) -> Result<Yes, No> {
        let who = caller.known.who;
        let at_home = space.account == who.account;
        let mut names = vec![if at_home {
            Grantee::Member(who.member)
        } else {
            Grantee::External {
                account: who.account,
                member: who.member,
            }
        }];
        if at_home {
            let groups = caller.team.effective_groups(&who.member, self.now);
            names.extend(groups.into_iter().map(Grantee::Group));
        }
        let (mut caps, had_one) = self.grants(space, names)?;
        // An archived space is read and never changed. `azlin_spaces::access` says the same about
        // a whole member list, and a test compares the two.
        if space
            .archived_at
            .is_some_and(|archived| archived <= self.now)
        {
            caps = caps.intersect(Caps::READ);
        }
        if caps.is_empty() {
            let ended = had_one || (at_home && self.was_in_a_group(caller, space)?);
            return Err(No::Is(if ended { May::Ended } else { May::Never }));
        }
        let reaches = match &caller.with {
            With::Device => true,
            With::App(scopes) => needs.within(scopes, space.space),
            With::Link(_) | With::ComingBack => false,
        };
        if needs.met_by(caps) && reaches {
            Ok(caller.about(space))
        } else {
            Err(No::Is(May::Smaller))
        }
    }

    /// What the grants for these names give together, and whether there is one at all, an ended one
    /// too.
    fn grants(
        &self,
        space: &SpaceRow,
        names: impl IntoIterator<Item = Grantee>,
    ) -> Result<(Caps, bool), No> {
        let mut caps = Caps::NONE;
        let mut had_one = false;
        for name in names {
            let key = SpaceRowKey::Of(space.space, SpacePart::Grant(name));
            let Some(row) = self.view.space_row(&space.account, &key)? else {
                continue;
            };
            let SpaceFact::Grant(_, grant) = row.fact else {
                return Err(StoreError::Corrupt("a grant with the row of something else").into());
            };
            had_one = true;
            caps = union(caps, grant.caps());
        }
        Ok((caps, had_one))
    }

    /// Whether he was in a group with a grant until its time was over: a trainee until the end of
    /// June, a project with a last day. Somebody who was taken out of a group by an entry hears
    /// [`May::Never`], because the state of the team does not keep who was in a group before.
    fn was_in_a_group(&self, caller: &Caller<'_>, space: &SpaceRow) -> Result<bool, No> {
        let groups = caller.team.groups();
        let once_in = groups.groups_of(&caller.known.who.member);
        let above = once_in
            .into_iter()
            .flatten()
            .filter_map(|group| groups.path_from_top(group))
            .flatten()
            .map(Grantee::Group);
        let (_, had_one) = self.grants(space, above)?;
        Ok(had_one)
    }

    /// Whether somebody may send a signed entry about this space at all. Which entry he may sign
    /// says the table of the member list, when the body is there.
    fn signs_in(&self, caller: &Caller<'_>, space: SpaceId) -> Result<Yes, No> {
        let Some(row) = self.space(space)? else {
            // the first entry of a new space comes this way
            return Ok(caller.at_home());
        };
        let leads = match caller.role {
            AccountRole::Owner | AccountRole::Admin => true,
            AccountRole::GroupAdmin
            | AccountRole::Helpdesk
            | AccountRole::Member
            | AccountRole::Guest => false,
        };
        // An owner or an admin takes somebody out of a space of the account that he is not in
        // himself.
        let at_home = row.account == caller.known.who.account;
        if leads && at_home && matches!(caller.with, With::Device) {
            return Ok(caller.about(&row));
        }
        self.by_grants(caller, &row, Needs::Anything)
    }

    // ---- without a credential ----

    /// Somebody who is not in an account yet.
    fn joining(&self, about: &About) -> Result<Yes, No> {
        match about {
            About::Invitation { account, member } => self.invited(account, member),
            About::NewAccount(account) => {
                if self.view.log_end(account, &LogOf::Team)?.is_some() {
                    return Err(No::Is(May::Ended));
                }
                Ok(Yes {
                    owner: Some(*account),
                    space: None,
                    places: Places::default(),
                })
            }
            About::Account
            | About::Space(_)
            | About::Object(_, _)
            | About::Part(_, _, _)
            | About::Log(_, _)
            | About::Upload(_)
            | About::Request(_)
            | About::Link(_) => Err(No::Is(May::Smaller)),
        }
    }

    fn invited(&self, account: &AccountId, member: &MemberId) -> Result<Yes, No> {
        let row = rows::member(&self.view, account, member)?;
        match row.state {
            MemberState::Invited => {}
            // somebody has used it
            MemberState::Pending
            | MemberState::Active
            | MemberState::Suspended
            | MemberState::Removed => return Err(No::Is(May::Ended)),
        }
        let team = self.team(account)?;
        Ok(Yes {
            owner: Some(*account),
            space: None,
            places: Places {
                team: team.as_deref().and_then(team_place),
                space: None,
            },
        })
    }
}

/// A state of the log with the word of the row.
const fn in_the_row(state: TeamMember) -> MemberState {
    match state {
        TeamMember::Invited => MemberState::Invited,
        TeamMember::Pending => MemberState::Pending,
        TeamMember::Active => MemberState::Active,
        TeamMember::Suspended => MemberState::Suspended,
        TeamMember::Removed => MemberState::Removed,
    }
}

/// The newest entry of the team log.
fn team_place(team: &TeamState) -> Option<Place> {
    let head = team.head()?;
    Some(Place {
        seq: head.seq,
        hash: head.hash,
        restores: team.tip().epoch(),
    })
}
