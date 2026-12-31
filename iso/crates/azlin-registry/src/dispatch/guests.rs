//! People of other accounts in a space: what the metadata group reads about them.
//!
//! This part has no order of its own. An entry of the member list lets a guest into a space and takes him out of it
//! ([`spaces`](super::spaces)), and his own company takes him out with an entry of its team log ([`team_log`](super::team_log)). Both count for the
//! next question that he asks: [`may`](crate::check::may) reads both logs each time, also when his connection has been open since yesterday. So there
//! is no list of guests that somebody could forget to change.
//!
//! What stands here:
//!
//! - [`OtherAccounts`]: what the rules of a member list ask about the account of a guest before they take an entry.
//! - [`team_of`]: about whom somebody may ask over a space (`member_get`), and to which team that one belongs.
//! - [`team_to_sign`]: the team as it stands in the signed head of its log.
//!
//! An account that another metadata group keeps is not at hand here. About its people the answer is "not known", and the rules of a member list
//! refuse a grant for somebody who is not known.

use std::cell::Cell;
use std::sync::Arc;

use azlin_chain::TeamHead;
use azlin_contract::BucketOp;
use azlin_known::{Read, Why};
use azlin_regbase::{EntryRead, Fits, Kept, LeaderTime, Place, ReadList};
use azlin_seams::{AccountId, ChainSeq, GroupId, Hash48, MemberId, RestoreEpoch, SpaceId};
use azlin_spaces::{Grantee, GuestSays, Standing, TakenOut};
use azlin_teamlog::{Role, TeamState};
use azlin_wire::verbs::WhoIs;

use super::team_log::{team_as_it_stands, team_now, NoTeam, TeamStates};
use super::{AccountNeeds, Entry, Kind, Order, Reply};
use crate::apply::{Applied, Code, Refusal};
use crate::check::{rows, takes, NoRow};
use crate::entries::{EntryKey, LogOf};
use crate::erase_rows::{open_to, OpenTo, Owner};
use crate::error::{ApplyError, StoreError};
use crate::restore::history::kept_since;
use crate::space_rows::{each_space_row, Further, SpaceFact, SpacePart, SpaceRowKey, SpaceRowOf};
use crate::store::RegistryRead;

// ---- the accounts of guests ----

/// The accounts of guests, for the rules of one member list at one moment.
///
/// The rules can only say "not known" when something could not be read. So a failure of the store is kept beside the answer
/// ([`OtherAccounts::failure`]), and whoever asked gives the whole step up. Otherwise a server with a bad disk would refuse an entry that all others
/// take, and from then on it would have another member list than they.
///
/// Caller: `azlin_spaces::AccountView` for the account of the space, wherever it asks about another account.
pub struct OtherAccounts<'a, R: ?Sized> {
    rows: &'a R,
    teams: &'a dyn TeamStates,
    /// The account of the space.
    here: AccountId,
    now: LeaderTime,
    failed: Cell<Option<StoreError>>,
}

impl<'a, R: RegistryRead + ?Sized> OtherAccounts<'a, R> {
    /// `here` is the account of the space, and `now` the time of the entry.
    #[must_use]
    pub const fn new(
        rows: &'a R,
        teams: &'a dyn TeamStates,
        here: AccountId,
        now: LeaderTime,
    ) -> OtherAccounts<'a, R> {
        OtherAccounts {
            rows,
            teams,
            here,
            now,
            failed: Cell::new(None),
        }
    }

    /// The failure of the store behind an answer "not known", if there was one.
    #[must_use]
    pub fn failure(&self) -> Option<StoreError> {
        self.failed.get()
    }

    fn failed<T>(&self, why: StoreError) -> Read<T> {
        self.failed.set(Some(why));
        Read::NotKnown(Why::Unreadable)
    }

    /// The team of this account at the time of the entry.
    ///
    /// Whoever checks a new key of the space asks it for the newest key of a guest, with the same functions as for the people of the own account
    /// (`TeamState::keys_now`). The device that has made the key goes by the log of his company as well, so an account that is closed or locked for
    /// another reason changes no answer about a key.
    pub(crate) fn team(&self, account: AccountId) -> Read<Arc<TeamState>> {
        match team_now(self.rows, self.teams, &account, self.now) {
            Ok(team) => Read::Known(team),
            // Nobody has such an account, or another metadata group keeps it.
            Err(NoTeam::NotBegun) => Read::NotKnown(Why::NoAnswer),
            Err(NoTeam::Unreadable(why)) => self.failed(why),
        }
    }

    /// What the log of this account says about one of its members, before he gets a right in the space.
    ///
    /// Example: Dora was let go in June. In July a manager lets her into a folder, with a place of the log of her company from May. Her company says
    /// today that she is out, so the grant is refused, whatever place it names.
    #[must_use]
    pub fn guest(&self, account: AccountId, member: MemberId) -> Read<GuestSays> {
        let row = match rows::account(&self.rows, &account) {
            Ok(row) => row,
            Err(NoRow::Unreadable(_, why)) => return self.failed(why),
            Err(NoRow::Missing(_) | NoRow::Foreign(_) | NoRow::Old(_)) => {
                return Read::NotKnown(Why::NoAnswer)
            }
        };
        // The operator can have closed the account, because the wrong person may be in it. Its row does not say so.
        let open_to_him = match open_to(self.rows, account) {
            Ok(OpenTo::All) => takes(&row, self.now, BucketOp::Read).is_ok(),
            Ok(OpenTo::KeptSpaces | OpenTo::WaysBack | OpenTo::Nobody) => false,
            Err(why) => return self.failed(why),
        };
        self.team(account).and_then(|team| {
            let (Some(first_entry), Some(newest)) = (team.genesis_hash(), team.head()) else {
                return Read::NotKnown(Why::NoAnswer);
            };
            let Ok(then) = team.at_place(newest.seq) else {
                return Read::NotKnown(Why::NoAnswer);
            };
            if team.member(&member).is_none() {
                return Read::NotThere;
            }
            // Whoever is of a closed account cannot sign in, so he gets no right either.
            let is_active = open_to_him && then.is_active(&member, self.now);
            Read::Known(GuestSays {
                first_entry,
                standing: if is_active {
                    Standing::Active
                } else {
                    Standing::NotActive
                },
            })
        })
    }

    /// How a place in the log of this account fits the log as it is here.
    #[must_use]
    pub fn fits(&self, of: AccountId, place: &Place) -> Fits {
        match self.team(of) {
            Read::Known(team) => place.fits(&Log {
                accounts: self,
                team: &team,
            }),
            Read::NotThere | Read::NotKnown(Why::NoAnswer) => Fits::NotReadYet,
            Read::NotKnown(_) => Fits::NotKnown,
        }
    }

    /// Everybody of this account who was taken out after the place, as a member list of the space's account names them: a guest has no right through a
    /// group of his own company.
    #[must_use]
    pub fn taken_out_after(&self, of: AccountId, place: ChainSeq) -> Read<Vec<TakenOut>> {
        self.team(of).and_then(|team| {
            let newest = team.head().map(|newest| team.at_place(newest.seq));
            let Some(Ok(then)) = newest else {
                return Read::NotKnown(Why::NoAnswer);
            };
            let losses = then.taken_out_after(place);
            Read::Known(
                losses
                    .map(|loss| TakenOut::new(loss, of, self.here))
                    .collect(),
            )
        })
    }
}

/// The log of the team of another account, as far as this server has it.
struct Log<'a, 'b, R: ?Sized> {
    accounts: &'a OtherAccounts<'b, R>,
    team: &'a TeamState,
}

impl<R: RegistryRead + ?Sized> ReadList for Log<'_, '_, R> {
    fn restores(&self) -> RestoreEpoch {
        self.team.tip().epoch()
    }

    fn entry(&self, seq: ChainSeq) -> EntryRead {
        if self.team.head().is_none_or(|newest| seq > newest.seq) {
            return EntryRead::NotReadYet;
        }
        let key = EntryKey {
            log: LogOf::Team,
            seq,
        };
        let read = self.accounts.rows.log_entry(&self.team.account(), &key);
        let gap = StoreError::Corrupt("a team log with a gap");
        match read.and_then(|row| row.ok_or(gap)) {
            Ok(row) => EntryRead::Hash(row.hash),
            Err(why) => {
                self.accounts.failed.set(Some(why));
                EntryRead::NotKnown
            }
        }
    }

    fn kept_since(&self, restores: RestoreEpoch) -> Kept {
        match kept_since(self.accounts.rows, self.team, restores) {
            Ok(kept) => kept,
            Err(why) => {
                self.accounts.failed.set(Some(why));
                Kept::NotKnown
            }
        }
    }
}

// ---- about whom somebody may ask ----

/// Why a question about somebody has no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotToAsk {
    /// Nobody with this number has or had a right in the space. A number that nobody has gives the same answer, so whoever asks for invented numbers
    /// learns of nobody.
    #[error("nobody like that has or had a right in the space")]
    Nobody,
    /// The team log could not be read. That is no "no".
    #[error(transparent)]
    Team(#[from] NoTeam),
}

impl From<StoreError> for NotToAsk {
    fn from(why: StoreError) -> NotToAsk {
        NotToAsk::Team(NoTeam::Unreadable(why))
    }
}

impl Refusal for NotToAsk {
    fn code(&self) -> Code {
        match self {
            NotToAsk::Nobody => Code::NotFound,
            NotToAsk::Team(why) => why.code(),
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            NotToAsk::Nobody => "nobody_like_that",
            NotToAsk::Team(why) => why.reason(),
        }
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

/// To whose team the one belongs whom somebody asks about over `space`. Whether he may read the space was looked up before.
///
/// He may ask about everybody whose signature can stand in the space: who has a right in it or had one until it ended, himself or through a group, and
/// the owners and administrators of the space's account, who also take somebody out of a space that they are not in themselves. He may ask whether
/// somebody is in a group only for a group that has or had a right here.
///
/// Somebody whose right has ended stays among them. What he wrote until then still counts, and a phone that a colleague buys tomorrow has to check it.
///
/// # Errors
///
/// [`NotToAsk`].
///
/// Caller: `member_get` with a space.
pub fn team_of(
    rows: &(impl RegistryRead + ?Sized),
    teams: &dyn TeamStates,
    space: &SpaceId,
    who: &WhoIs,
    now: LeaderTime,
) -> Result<AccountId, NotToAsk> {
    let owner = rows.space_owner(space)?;
    let here = owner.and_then(Owner::account).ok_or(NotToAsk::Nobody)?;
    let look = Look {
        rows,
        teams,
        space: *space,
        here,
        now,
    };
    match who {
        WhoIs::Device { device } => {
            let device = rows.device(device)?.ok_or(NotToAsk::Nobody)?;
            look.has_a_part(device.account, &device.member)
        }
        WhoIs::Member { member } => match look.has_a_part(here, member) {
            Err(NotToAsk::Nobody) => look.guest_with(member)?.ok_or(NotToAsk::Nobody),
            found => found,
        },
        WhoIs::InGroup { member, group } => {
            let named = SpacePart::Grant(Grantee::Group(*group));
            let key = SpaceRowKey::Of(*space, named);
            let is_named = rows.space_row(&here, &key)?.is_some();
            if is_named && look.team(here)?.was_in_group(member, group) {
                Ok(here)
            } else {
                Err(NotToAsk::Nobody)
            }
        }
    }
}

struct Look<'a, R: ?Sized> {
    rows: &'a R,
    teams: &'a dyn TeamStates,
    space: SpaceId,
    /// The account of the space.
    here: AccountId,
    now: LeaderTime,
}

impl<R: RegistryRead + ?Sized> Look<'_, R> {
    fn team(&self, account: AccountId) -> Result<Arc<TeamState>, NoTeam> {
        team_now(self.rows, self.teams, &account, self.now)
    }

    /// The account, when this member of it has or had something to do with the space.
    fn has_a_part(&self, account: AccountId, member: &MemberId) -> Result<AccountId, NotToAsk> {
        let member = *member;
        let own = if account == self.here {
            Grantee::Member(member)
        } else {
            Grantee::External { account, member }
        };
        let key = SpaceRowKey::Of(self.space, SpacePart::Grant(own));
        if self.rows.space_row(&self.here, &key)?.is_some() {
            return Ok(account);
        }
        if account != self.here {
            return Err(NotToAsk::Nobody);
        }
        let team = self.team(account)?;
        let mut roles = team.places_of_member(&member).map(|(_, then)| then.role);
        let leads = roles.any(|role| match role {
            Role::Owner | Role::Admin => true,
            Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest => false,
        });
        if leads || self.in_a_group_with_a_grant(&team, &member)? {
            Ok(account)
        } else {
            Err(NotToAsk::Nobody)
        }
    }

    fn in_a_group_with_a_grant(
        &self,
        team: &TeamState,
        member: &MemberId,
    ) -> Result<bool, StoreError> {
        let mut found = false;
        let first = Grantee::Group(GroupId::from_bytes([0; 16]));
        self.each_grant_from(first, |grantee| match grantee {
            Grantee::Group(group) if team.was_in_group(member, group) => {
                found = true;
                Further::Enough
            }
            Grantee::Group(_) => Further::Yes,
            Grantee::Member(_) | Grantee::External { .. } | Grantee::Capability(_) => {
                Further::Enough
            }
        })?;
        Ok(found)
    }

    /// The account of the guest with this number.
    ///
    /// Two guests of two accounts can have one number, when somebody has chosen his own like that. Then the question is answered about the first one.
    /// Whoever asked looks which account the signed answer is about, so he takes nobody for the other one.
    fn guest_with(&self, number: &MemberId) -> Result<Option<AccountId>, StoreError> {
        let mut found = None;
        let first = Grantee::External {
            account: AccountId::from_bytes([0; 16]),
            member: MemberId::from_bytes([0; 16]),
        };
        self.each_grant_from(first, |grantee| match grantee {
            Grantee::External { account, member } if member == number => {
                found = Some(*account);
                Further::Enough
            }
            Grantee::External { .. } => Further::Yes,
            Grantee::Member(_) | Grantee::Group(_) | Grantee::Capability(_) => Further::Enough,
        })?;
        Ok(found)
    }

    /// Every grant of the space from this one on, the ended ones too, in the order of the rows.
    fn each_grant_from(
        &self,
        first: Grantee,
        mut each: impl FnMut(&Grantee) -> Further,
    ) -> Result<(), StoreError> {
        let from = SpaceRowKey::Of(self.space, SpacePart::Grant(first));
        let look = |row: SpaceRowOf| match row.fact {
            SpaceFact::Grant(space, grant) if space == self.space => Ok(each(&grant.grantee)),
            SpaceFact::Grant(..)
            | SpaceFact::Root(_)
            | SpaceFact::Now(_)
            | SpaceFact::Key(..)
            | SpaceFact::Took(..)
            | SpaceFact::Moved(..) => Ok(Further::Enough),
        };
        each_space_row(self.rows, &self.here, from, look)
    }
}

// ---- the team in a signed head ----

/// A team, and the time for which it holds.
#[derive(Clone, Debug)]
pub struct TeamToSign {
    pub team: Arc<TeamState>,
    /// The time that the head gets. Everything that counts by then is in `team`.
    pub at: LeaderTime,
}

impl TeamToSign {
    /// The head that the metadata group signs. `state` is the root of the tree over the team (`TeamRows::root`). `None`: the log has no entry, or
    /// this state of the team does not know at which times its entries came. A head without them is not signed.
    #[must_use]
    pub fn head(&self, state: Hash48) -> Option<TeamHead> {
        let newest = self.team.head()?;
        Some(TeamHead {
            account: self.team.account(),
            place: Place {
                seq: newest.seq,
                hash: newest.hash,
                restores: self.team.tip().epoch(),
            },
            state,
            times: self.team.tip().times()?,
            signed: self.at,
        })
    }
}

/// The team of `account` for a signed head. `now` is the clock of this server before it has read as far as the leader: later it could name a time by
/// which somebody was taken out whom it does not know of.
///
/// The clocks of two servers never show the same second, and the leader's time stands in the entries. So the time of the head is at least the time up
/// to which the rows were written. Example: the leader took an entry at 12:00:03, and the clock of this server says 12:00:02. With that time in the head
/// each device would report an entry that is later than the head, which is what a server does that gives an order a wrong time.
///
/// While the servers cannot agree how late it is, no wait ends. The head then says the last second for which the team is right, and not what the clock
/// says: see [`team_as_it_stands`].
///
/// # Errors
///
/// [`NoTeam`].
///
/// Caller: `member_get` and `team_log_get`, before the metadata group signs.
pub fn team_to_sign(
    rows: &(impl RegistryRead + ?Sized),
    teams: &dyn TeamStates,
    account: &AccountId,
    now: LeaderTime,
) -> Result<TeamToSign, NoTeam> {
    let mark = rows
        .log_mark(account, &LogOf::Team)?
        .ok_or(NoTeam::NotBegun)?;
    let (team, at) = team_as_it_stands(rows, teams, account, now.max(mark.settled))?;
    Ok(TeamToSign { team, at })
}

// ---- the empty table of orders ----

/// The orders. There is none: see above.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuestsCmd {}

/// The answers, one for each order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuestsReply {}

impl Order for GuestsCmd {
    type Reply = GuestsReply;

    fn kind(&self) -> Kind {
        match *self {}
    }

    fn account(&self) -> AccountId {
        match *self {}
    }

    fn needs(&self) -> AccountNeeds {
        match *self {}
    }

    fn apply(
        &self,
        _view: &impl RegistryRead,
        _entry: &Entry<'_>,
    ) -> Result<Applied<GuestsReply>, ApplyError> {
        match *self {}
    }
}

impl Reply for GuestsReply {
    fn refusal(&self) -> Option<&dyn Refusal> {
        match *self {}
    }
}

#[cfg(test)]
#[path = "guests_test.rs"]
pub(crate) mod tests;
