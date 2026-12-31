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
//! | `Signed` | somebody known who has any right there; the signature in the body decides the rest |
//! | `OwnUpload` | somebody known; the server's list of uploads decides the rest |
//! | `OtherNode` | whoever showed the key of a server over the connection |
//! | `Service` | whoever brings a paper of the payments service or the operator: its signature is checked in the order |
//! | `Joining` | whoever names an invitation into an account, one to open an account, or an account that somebody has paid for; everybody, where the map says that accounts are free |
//! | `Recovering` | whoever came back with a printed code or two contacts, for ten minutes |
//!
//! Two lists of a space are read by the owners and admins of its account too, also when they are not
//! in the space: who is in it, and what was ordered there.
//!
//! Links and file requests have rules of their own, in [`shares`].
//!
//! What the state of the account allows is another question ([`takes`](super::takes)): an unpaid
//! account changes nobody's right. In a closed one only its owners and admins have rights: they read its
//! team log and who is in the account, they sign that the account is deleted, and they stop an order that
//! waits, for example this deletion.

pub mod shares;

use std::cell::Cell;
use std::sync::Arc;

use azlin_cluster_map::map::SignUp;
use azlin_contract::native::Right;
use azlin_contract::BucketOp;
use azlin_creds::{AppPerms, Scope, ScopedOp, Scopes};
use azlin_regbase::{
    AccountId, AccountRole, DayStart, LeaderTime, MemberId, MemberKind, Place, SpaceId,
};
use azlin_seams::Hash48;
use azlin_spaces::{union, Caps, Grantee, SpaceRow};
use azlin_teamlog::{DeviceState as TeamDevice, MemberState as TeamMember, TeamState};
use azlin_wire::refuse::WhatRevoked;

use super::asked::{About, Asker, Known, May, Places, Reach, Whether, Yes};
use super::key::SignedWith;
use super::{account, rows, NoRow};
use crate::dispatch::team_log::{team_now, NoTeam, TeamStates};
use crate::entries::{EntryKey, LogOf};
use crate::erase_rows::{kept, open_to, OpenTo, Owner};
use crate::error::StoreError;
use crate::rows::{DeviceState, MemberState, RevocationSubject};
use crate::session::rules::{Given, GoesOn, Rules};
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
        open: Cell::new(None),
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
    /// The one of an app.
    App(AppReach<'a>),
    /// The one of a link, which names the link.
    Link(&'a Scopes),
    /// The one of somebody who comes back without a device.
    ComingBack,
}

/// How far the credential of an app reaches. Its grants have to allow the thing in either case.
#[derive(Clone, Copy)]
enum AppReach<'a> {
    /// As far as the grants say at this moment. A mail server that is let into one more space uses it at once.
    Grants,
    /// Only into the spaces that these name, and there no further than they say.
    Named(&'a Scopes),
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
    if scopes.allows(&ScopedOp::AppItself) {
        return Ok(With::App(AppReach::Grants));
    }
    let of_an_app = |scope: &Scope| match scope {
        Scope::App(_) | Scope::AppItself => true,
        Scope::LinkRead { .. }
        | Scope::RequestUpload { .. }
        | Scope::LogAppend { .. }
        | Scope::Recovering => false,
    };
    if scopes.as_slice().iter().any(of_an_app) {
        Ok(With::App(AppReach::Named(scopes)))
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
    /// Managing a link into the space. A link is no file: it still opens when the space is archived,
    /// so somebody has to be able to end it.
    ManagingItsLinks,
}

impl Needs {
    fn met_by(self, caps: Caps) -> bool {
        match self {
            Needs::Anything => !caps.is_empty(),
            Needs::Reading => caps.can_read(),
            Needs::Changing => caps.can_make_entries(),
            Needs::Managing | Needs::ManagingItsLinks => caps.can_manage(),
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
            Needs::Managing | Needs::ManagingItsLinks => allows(AppPerms::MANAGE),
        }
    }
}

/// Whether somebody with this role runs the account: its owners and its admins.
pub(crate) const fn leads(role: AccountRole) -> bool {
    match role {
        AccountRole::Owner | AccountRole::Admin => true,
        AccountRole::GroupAdmin
        | AccountRole::Helpdesk
        | AccountRole::Member
        | AccountRole::Guest => false,
    }
}

/// Whether an account is open to its people.
#[derive(Clone, Copy)]
enum Home {
    Open,
    /// The operator has marked it as archived, or the days of a ban are over. Nobody reads a file of it.
    Shut,
}

/// Somebody whose credential counts.
struct Caller<'a> {
    known: &'a Known,
    with: With<'a>,
    /// His own account.
    home: Home,
    /// In his own account.
    role: AccountRole,
    team: Arc<TeamState>,
    place: Place,
}

impl Caller<'_> {
    /// Whether he may do this while his account is shut.
    ///
    /// Example: Emil's account is archived, because he has not paid for years. He deletes it, and a week later he
    /// thinks better of it. Without this, nobody but the operator could do either. His device reads the team log for
    /// that, and signs an entry about the account. Which entry it is, the order looks at: while the account is shut the
    /// team log takes only these two.
    fn ends_it(&self, whether: &Whether) -> bool {
        leads(self.role)
            && matches!(
                (whether.right, &whether.about, &self.with),
                (Right::Member, _, With::Device)
                    | (Right::Signed, About::Account, With::Device)
                    | (Right::Recovering, _, With::ComingBack)
            )
    }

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
    /// What was read last about an erased account. The space mostly belongs to the account of whoever
    /// asks, and then the same three rows are not read twice.
    open: Cell<Option<(AccountId, OpenTo)>>,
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
            // A paper proves itself, whoever brings it.
            (Right::Anybody | Right::Service, _) | (Right::OtherNode, Asker::OtherNode) => {
                return Ok(nobody)
            }
            (Right::Drop, _) => return self.sends_to(about),
            (Right::Joining, _) => return self.joining(about),
            // Known or not, he has not shown that key.
            (Right::OtherNode, Asker::Known(_) | Asker::Stranger) => {
                return Err(No::Is(May::Smaller))
            }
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
                Asker::Stranger | Asker::OtherNode,
            ) => return Err(No::Is(May::Smaller)),
        };
        let caller = self.caller(known)?;
        match caller.home {
            Home::Open => {}
            Home::Shut if caller.ends_it(whether) => return Ok(caller.at_home()),
            // The answer to `session_refresh` says that the account is shut.
            Home::Shut => return Err(No::Is(May::Expired)),
        }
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
            (Right::Signed, With::Device | With::App(_)) => match about {
                About::NewSpace(space) => self.begins(&caller, *space),
                About::Account
                | About::Space(_)
                | About::Object(_, _)
                | About::Part(_, _, _)
                | About::Log(_, _)
                | About::Members(_)
                | About::Orders(_)
                | About::Upload(_)
                | About::Request(_)
                | About::Link(_)
                | About::Invitation { .. }
                | About::NewAccount { .. } => match self.space_of(about)? {
                    None => Ok(caller.at_home()),
                    Some(space) => self.signs_in(&caller, space),
                },
            },
            (Right::Read, With::Device | With::App(_)) => match about {
                About::Members(space) => self.oversees(&caller, *space, Needs::Reading),
                About::Account
                | About::Space(_)
                | About::Object(_, _)
                | About::Part(_, _, _)
                | About::Log(_, _)
                | About::Orders(_)
                | About::NewSpace(_)
                | About::Upload(_)
                | About::Request(_)
                | About::Link(_)
                | About::Invitation { .. }
                | About::NewAccount { .. } => self.named(&caller, about, Needs::Reading),
            },
            (Right::Open, With::Device | With::App(_)) => {
                self.named(&caller, about, Needs::Reading)
            }
            (Right::Change | Right::Append, With::Device | With::App(_)) => {
                self.named(&caller, about, Needs::Changing)
            }
            (Right::Manage, With::Device | With::App(_)) => match about {
                About::Link(link) => self.manages_link(&caller, link),
                About::Orders(space) => self.oversees(&caller, *space, Needs::Managing),
                About::Account
                | About::Space(_)
                | About::Object(_, _)
                | About::Part(_, _, _)
                | About::Log(_, _)
                | About::Members(_)
                | About::NewSpace(_)
                | About::Upload(_)
                | About::Request(_)
                | About::Invitation { .. }
                | About::NewAccount { .. } => self.named(&caller, about, Needs::Managing),
            },
            // these were answered before anybody looked who asks
            (
                Right::Anybody | Right::Drop | Right::OtherNode | Right::Service | Right::Joining,
                With::Device | With::App(_),
            ) => Err(No::Is(May::Smaller)),
        }
    }

    /// What of an account is still open to people, when somebody has deleted it.
    fn open_to(&self, account: AccountId) -> Result<OpenTo, No> {
        if let Some((of, open)) = self.open.get() {
            if of == account {
                return Ok(open);
            }
        }
        let open = open_to(&self.view, account)?;
        self.open.set(Some((account, open)));
        Ok(open)
    }

    // ---- who asks ----

    /// Whether the credential still counts. Its signatures were checked when the connection began;
    /// this is what can have changed since.
    fn caller<'k>(&self, known: &'k Known) -> Result<Caller<'k>, No> {
        let who = known.who;
        if self.now >= known.until {
            return Err(No::Is(May::Expired));
        }
        // Whoever has stolen the key of the group makes credentials in the name of anybody. When the
        // operator takes that key back, all of them end, also on a connection that is open. The devices
        // get their next credential from the new key.
        let SignedWith { group, epoch } = known.signed_with;
        let key = RevocationSubject::KeyEpoch(group, epoch);
        if self.view.revocation(&key)?.is_some() {
            return Err(No::Is(May::Expired));
        }
        let with = with(known)?;
        match self.open_to(who.account)? {
            // Whose account has spaces that stay, still reads them.
            OpenTo::All | OpenTo::KeptSpaces => {}
            // The operator has closed it. Whoever comes back with his paper goes on, and the device of the thief does not.
            OpenTo::WaysBack => {
                if !matches!(with, With::ComingBack) {
                    return Err(No::Is(May::Expired));
                }
            }
            // The answer to `session_refresh` says that the account is gone.
            OpenTo::Nobody => return Err(No::Is(May::Expired)),
        }
        // First how far this server has read. Without that, somebody who was let in a second ago
        // would hear "there is no such person".
        let team = self.team(&who.account)?.ok_or(No::Is(May::Behind))?;
        let place = team_place(&team).ok_or(No::Is(May::Behind))?;
        self.read_as_far(known, &place)?;

        let row = rows::account_as_new_as(&self.view, &who.account, known.rules)?;
        // The rules have changed since. What he hears then says the answer to `session_refresh`.
        if row.policy_epoch != known.rules {
            return Err(No::Is(May::Expired));
        }
        let op = match with {
            With::Link(_) => BucketOp::Link,
            With::Device | With::App(_) | With::ComingBack => BucketOp::Read,
        };
        let home = match (account::takes(&row, self.now, op), &with) {
            (Ok(()), _) => Home::Open,
            (Err(_), With::Device | With::ComingBack) => Home::Shut,
            (Err(_), With::App(_) | With::Link(_)) => return Err(No::Is(May::Expired)),
        };
        let of_account = Rules::from(&row);

        let revoked = |what| Err(No::Is(May::Revoked(what)));
        if let With::Link(_) = with {
            // Whether a link stays when somebody leaves is decided about the link. So here counts
            // its row, and not the person who made it.
            return Ok(Caller {
                known,
                with,
                home,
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
            let in_the_log = team.device(id).ok_or(No::Is(May::Never))?;
            let row = rows::device(&self.view, &who.account, &who.member, id)?;
            for state in [device_in_the_row(&in_the_log.state), row.state] {
                match state {
                    DeviceState::Active => {}
                    DeviceState::Revoked => return revoked(WhatRevoked::Device),
                    // Its credential was given out after the wait. So this server has not read as
                    // far, or its clock is behind.
                    DeviceState::Pending => return Err(No::Is(May::Behind)),
                }
            }
            // The answer with this credential never came to the device, and it has asked again since. So
            // whoever has it took it from somewhere else.
            if row.is_lost(&known.nonce) {
                return Err(No::Is(May::Expired));
            }
        }
        if let With::Device = with {
            // The rules are the same, and others hold for him: he was put into a group since, or is no
            // owner any more. Asked with the role in his row, as the refresh does it. So a credential
            // that he gets now is not refused at once.
            let rules = of_account.with_team(&team, &who.member, self.now);
            let given = Given {
                since: known.since,
                signed_in: known.signed_in,
            };
            match rules.go_on(row.role, given, self.now) {
                GoesOn::Yes => {}
                GoesOn::No => return Err(No::Is(May::Expired)),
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
            home,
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

    /// The space that the question is about. `None`: it is about whoever asks.
    fn space_of(&self, about: &About) -> Result<Option<SpaceId>, No> {
        match about {
            About::Space(space)
            | About::Object(space, _)
            | About::Part(space, _, _)
            | About::Log(space, _)
            | About::Members(space)
            | About::Orders(space) => Ok(Some(*space)),
            About::Request(request) => self.space_of_request(request).map(Some),
            About::Link(link) => self.space_of_link(link).map(Some),
            About::Account => Ok(None),
            // each of these has one right, and another place that answers for it
            About::Upload(_)
            | About::NewSpace(_)
            | About::Invitation { .. }
            | About::NewAccount { .. } => Err(No::Is(May::Smaller)),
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

    /// Whether somebody still reads in a space of this account. Its rows go away while the account is
    /// erased, so this is asked before they are read.
    ///
    /// Example: Anna has deleted her account, and a court wants her to keep "contracts". Bob can still
    /// read there. Everything else of hers sounds to him as if it had never been.
    fn is_open(&self, account: AccountId, space: SpaceId) -> Result<bool, No> {
        Ok(match self.open_to(account)? {
            OpenTo::All => true,
            OpenTo::KeptSpaces => kept(&self.view, account, space)?.is_some(),
            OpenTo::WaysBack | OpenTo::Nobody => false,
        })
    }

    /// The space as it is now. `None`: nobody has made one with this number.
    fn space(&self, space: SpaceId) -> Result<Option<SpaceRow>, No> {
        let owner = self.view.space_owner(&space)?;
        // One of an erased account is no space any more.
        let Some(owner) = owner.and_then(Owner::account) else {
            return Ok(None);
        };
        if !self.is_open(owner, space)? {
            return Err(No::Is(May::Never));
        }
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
        if self.is_archived(space) && !matches!(needs, Needs::ManagingItsLinks) {
            caps = caps.intersect(Caps::READ);
        }
        if caps.is_empty() {
            let ended = had_one || (at_home && self.was_in_a_group(caller, space)?);
            return Err(No::Is(if ended { May::Ended } else { May::Never }));
        }
        let reaches = match &caller.with {
            With::App(AppReach::Named(scopes)) => needs.within(scopes, space.space),
            // the grants were looked up above
            With::Device | With::App(AppReach::Grants) => true,
            With::Link(_) | With::ComingBack => false,
        };
        if needs.met_by(caps) && reaches {
            Ok(caller.about(space))
        } else {
            Err(No::Is(May::Smaller))
        }
    }

    fn is_archived(&self, space: &SpaceRow) -> bool {
        space
            .archived_at
            .is_some_and(|archived| archived <= self.now)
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
        self.oversees(caller, space, Needs::Anything)
    }

    /// The first entry of a new space.
    ///
    /// When the answer gets lost, the device sends the entry again, and then the space is there. It
    /// counts like any other entry about a space of his: the order finds it in its place and says so.
    fn begins(&self, caller: &Caller<'_>, space: SpaceId) -> Result<Yes, No> {
        if self.space(space)?.is_some() {
            return self.signs_in(caller, space);
        }
        let reaches = match &caller.with {
            With::Device => true,
            With::App(AppReach::Named(scopes)) => Needs::Anything.within(scopes, space),
            // a space that is not there yet has no grant, so an app that lives by its grants begins none
            With::App(AppReach::Grants) | With::Link(_) | With::ComingBack => false,
        };
        if !reaches {
            return Err(No::Is(May::Smaller));
        }
        Ok(Yes {
            space: Some(space),
            ..caller.at_home()
        })
    }

    /// A right in a space that the owners and admins of its account have as well, also when they are
    /// not in the space. It is for its signed lists only.
    ///
    /// Example: Bob has left the company, and he was the only manager of "sales". Anna owns the
    /// account and was never in "sales". She reads who is in it, and takes Bob out.
    fn oversees(&self, caller: &Caller<'_>, space: SpaceId, needs: Needs) -> Result<Yes, No> {
        let row = self.space(space)?.ok_or(No::Is(May::Never))?;
        let at_home = row.account == caller.known.who.account;
        // An app has what its grants say, also the app of an owner.
        if leads(caller.role) && at_home && matches!(caller.with, With::Device) {
            return Ok(caller.about(&row));
        }
        self.by_grants(caller, &row, needs)
    }

    // ---- without a credential ----

    /// Somebody who is not in an account yet, or who does not know that he is: the answer to his
    /// first entry can get lost. Then he sends it again, hears yes here, and the order finds the entry
    /// in its place and says that it stands there. So this yes only lets the body be read. Another
    /// first entry is refused by the order.
    fn joining(&self, about: &About) -> Result<Yes, No> {
        match about {
            About::Invitation { account, member } => self.invited(account, member),
            // Without this question every number that somebody draws would open the door.
            About::NewAccount { account, voucher } => {
                self.takes_somebody_in(account)?;
                let paid = self.view.account(account)?.is_some();
                if !paid && !self.invited_to_open(voucher.as_ref())? && !self.is_free()? {
                    return Err(No::Is(May::Never));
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
            | About::Members(_)
            | About::Orders(_)
            | About::NewSpace(_)
            | About::Upload(_)
            | About::Request(_)
            | About::Link(_) => Err(No::Is(May::Smaller)),
        }
    }

    /// Whether everybody who asks gets an account. The map says so, with the signature of the operator.
    fn is_free(&self) -> Result<bool, No> {
        Ok(match self.view.taken_map()?.map(|taken| taken.sign_up) {
            Some(SignUp::Free(_)) => true,
            Some(SignUp::Paid | SignUp::Invited) | None => false,
        })
    }

    /// Whether the operator has given out this secret. One that was used or is over counts here too: only whoever has the link knows
    /// it, and the order tells him which of the two it is. It takes neither of them.
    fn invited_to_open(&self, voucher: Option<&Hash48>) -> Result<bool, No> {
        Ok(match voucher {
            Some(hash) => self.view.invitation(hash)?.is_some(),
            None => false,
        })
    }

    /// An account that is erased takes nobody in, not even when somebody pays for it again.
    fn takes_somebody_in(&self, account: &AccountId) -> Result<(), No> {
        match self.open_to(*account)? {
            OpenTo::All => Ok(()),
            OpenTo::KeptSpaces | OpenTo::WaysBack | OpenTo::Nobody => Err(No::Is(May::Never)),
        }
    }

    fn invited(&self, account: &AccountId, member: &MemberId) -> Result<Yes, No> {
        self.takes_somebody_in(account)?;
        let row = rows::member(&self.view, account, member)?;
        let team = self.team(account)?.ok_or(No::Is(May::Never))?;
        let in_the_log = team.member(member).ok_or(No::Is(May::Never))?;
        // The stricter one counts, as with everybody else. Whoever asks has shown nothing yet, so he hears of somebody who
        // was taken out what he hears of a number that nobody has.
        for state in [in_the_row(in_the_log.state), row.state] {
            match state {
                MemberState::Invited | MemberState::Pending | MemberState::Active => {}
                MemberState::Suspended | MemberState::Removed => return Err(No::Is(May::Never)),
            }
        }
        Ok(Yes {
            owner: Some(*account),
            space: None,
            places: Places {
                team: team_place(&team),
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

/// The same for a device.
const fn device_in_the_row(state: &TeamDevice) -> DeviceState {
    match state {
        TeamDevice::Pending { .. } => DeviceState::Pending,
        TeamDevice::Active => DeviceState::Active,
        TeamDevice::Revoked => DeviceState::Revoked,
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
