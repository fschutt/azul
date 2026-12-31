//! Who somebody is, for whoever may not read the log of his company: `member_get`.
//!
//! An example. Dora is a guest in a folder of Alice's company, and a file in it is signed by a laptop of which her program knows nothing. It asks, and
//! gets the signed entries that brought Bob and his laptop into the company, and the row that says that both are there now. Dora's program checks all of
//! it (`azlin-guest-proof`). It does not have to believe this server.
//!
//! ```text
//!  the right to ask ──► read as far as the leader ──► may she ask about this one? ──► the team
//!                                                                                      │
//!  the entries and rows ◄── the right once more ◄── the signed head ◄── its tree ◄─────┘
//! ```
//!
//! Whether somebody may ask at all says [`Inner::enter`], at every question. A guest whose connection has been open since the morning, and whom his
//! company let go at noon, hears `revoked` from then on.
//!
//! A member asks about anybody in his own account. Over a space one asks only about people who have or had a right there, and hears the same about
//! everybody else as about a number that nobody has ([`team_of`]).

use std::sync::Arc;

use azlin_guest_proof::{show, NotShown};
use azlin_known::Read;
use azlin_regbase::{AccountId, LeaderTime, MemberId, SpaceId};
use azlin_registry::dispatch::guests::{team_of, team_to_sign, NotToAsk, TeamToSign};
use azlin_registry::dispatch::team_log::{NoTeam, TeamStates};
use azlin_registry::entries::{EntryKey, LogOf};
use azlin_registry::{RegistryRead, StoreError};
use azlin_seams::ChainSeq;
use azlin_teamlog::rows::TeamRows;
use azlin_wire::head::Header;
use azlin_wire::refuse::Missing;
use azlin_wire::values::Setting;
use azlin_wire::verbs::{MemberGet, MemberGetAnswer, TeamEntry, WhoIs};

use super::allowed::{may, About, Allowed, Asked, Kind};
use super::answer::Refused;
use super::reply::Reply;
use super::session::Guest;
use super::store::Store;
use super::verbs::Inner;

impl Asked for MemberGet {
    fn about(&self) -> About {
        match &self.space {
            Setting::Is(space) => About::Space(*space),
            Setting::Unset => About::Account,
        }
    }
}

/// Which people somebody asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Among {
    /// Those of his own account.
    Account(AccountId),
    /// Those of a space that he may read.
    Space(SpaceId),
}

/// Shows who somebody is.
pub(super) async fn member_get<S: Store>(
    inner: &Arc<Inner<S>>,
    guest: &Guest,
    ask: MemberGet,
) -> Result<Reply<S>, Refused> {
    match &ask.space {
        Setting::Unset => {
            let allowed: Allowed<S, may::Member> = inner.enter(guest, &ask).await?;
            let account = allowed.owner().ok_or(Refused::NotReadable)?;
            shown(&allowed, Among::Account(account), ask.who).await
        }
        Setting::Is(space) => {
            let allowed: Allowed<S, may::Read> = inner.enter(guest, &ask).await?;
            allowed.lets_read()?;
            shown(&allowed, Among::Space(*space), ask.who).await
        }
    }
}

async fn shown<S: Store, R: Kind>(
    allowed: &Allowed<S, R>,
    among: Among,
    who: WhoIs,
) -> Result<Reply<S>, Refused> {
    // Before this server reads on: at that time the team was at least as new as what is read then.
    let now = allowed.free().now();
    allowed.catch_up().await?;
    let asked = allowed
        .look_with(move |rows, checks| whose_team(rows, checks.teams, among, &who, now))
        .await?
        .map_err(refused)?;
    let account = asked.team.account();

    let (asked, tree) = with_its_tree(asked).await?;
    let head = asked.head(tree.root()).ok_or(Refused::NotReadable)?;
    let Read::Known(head) = allowed.free().team_head(head).await else {
        // this server is no voter, for example, and another one has the key
        return Err(Refused::NotReadable);
    };

    // The same head can have been signed two minutes ago. The rows are the same ones, or it would have another root.
    let signed = head.told().signed;
    let proof = allowed.look(move |rows| {
        let mut read = |place| entry(rows, &account, place);
        match show(&asked.team, &tree, &who, signed, &mut read) {
            Err(NotShown::Entry(why)) => Err(why),
            said => Ok(said),
        }
    });
    match proof.await? {
        Ok(proof) => Reply::checked(MemberGetAnswer { head }, "who somebody is", &proof),
        Err(why) => Err(fault("the proof about somebody", &why)),
    }
}

/// Whether everybody can check who a member of another company is, before he is let into a space.
///
/// Example: twelve administrators of Dora's company have let in one another, and the last one Dora. Whoever checks that she belongs to the company goes
/// back over all of them, and one answer does not hold so many entries. She would be in the space, and no device could say who has written her files.
///
/// This takes no right away and gives none. The group decides about the entry, and it does not ask this: the way back can have thousands of entries, and
/// everybody else would wait for them. A server that does not know this company or this person yet leaves the answer to the group as well.
///
/// # Errors
///
/// [`Refused::NotYet`]: his proof is longer than an answer.
///
/// Caller: `grant_set` for a guest.
pub(super) async fn can_be_shown<S: Store, R: Kind>(
    allowed: &Allowed<S, R>,
    account: AccountId,
    member: MemberId,
) -> Result<(), Refused> {
    let now = allowed.free().now();
    let asked = allowed
        .look_with(
            move |rows, checks| match team_to_sign(rows, checks.teams, &account, now) {
                Ok(team) => Ok(Some(team)),
                Err(NoTeam::NotBegun) => Ok(None),
                Err(NoTeam::Unreadable(why)) => Err(why),
            },
        )
        .await?;
    let Some(asked) = asked else { return Ok(()) };
    let (asked, tree) = with_its_tree(asked).await?;
    let proof = allowed.look(move |rows| {
        let mut read = |place| entry(rows, &account, place);
        let who = WhoIs::Member { member };
        match show(&asked.team, &tree, &who, asked.at, &mut read) {
            Err(NotShown::Entry(why)) => Err(why),
            said => Ok(said.map(drop)),
        }
    });
    match proof.await? {
        Ok(()) => Ok(()),
        Err(NotShown::TooLong) => Err(Refused::NotYet),
        Err(why) => Err(fault("the proof about a guest", &why)),
    }
}

/// The tree over a team of ten thousand people takes some milliseconds, and the others on this thread do not wait for it.
async fn with_its_tree(asked: TeamToSign) -> Result<(TeamToSign, TeamRows), Refused> {
    let tree = tokio::task::spawn_blocking(move || asked.team.rows().map(|tree| (asked, tree)));
    match tree.await {
        Ok(Ok(made)) => Ok(made),
        Ok(Err(why)) => Err(fault("the tree over a team", &why)),
        Err(why) => Err(fault("the tree over a team", &why)),
    }
}

/// The team of the one who is asked about.
fn whose_team(
    rows: &dyn RegistryRead,
    teams: &dyn TeamStates,
    among: Among,
    who: &WhoIs,
    now: LeaderTime,
) -> Result<Result<TeamToSign, NotToAsk>, StoreError> {
    let account = match among {
        Among::Account(account) => Ok(account),
        Among::Space(space) => team_of(rows, teams, &space, who, now),
    };
    let team = account
        .and_then(|account| team_to_sign(rows, teams, &account, now).map_err(NotToAsk::from));
    match team {
        // no answer of the store is no "there is nobody"
        Err(NotToAsk::Team(NoTeam::Unreadable(why))) => Err(why),
        said => Ok(said),
    }
}

fn refused(why: NotToAsk) -> Refused {
    match why {
        NotToAsk::Nobody => Refused::Missing(Missing::Person),
        NotToAsk::Team(why) => fault("the team of somebody who has a right", &why),
    }
}

/// The entry at this place, as it goes to every device.
fn entry(
    rows: &dyn RegistryRead,
    account: &AccountId,
    place: ChainSeq,
) -> Result<TeamEntry, StoreError> {
    let key = EntryKey {
        log: LogOf::Team,
        seq: place,
    };
    let gap = StoreError::Corrupt("a team log with a gap");
    let row = rows.log_entry(account, &key)?.ok_or(gap)?;
    TeamEntry::decode(&row.entry).map_err(|_| StoreError::Corrupt("an entry of a team log"))
}

/// Something is wrong here, and says nothing about the one who is asked about.
fn fault(what: &'static str, why: &dyn std::fmt::Display) -> Refused {
    log::error!(target: "azlin::native", "azlin/1: {what} cannot be made: {why}");
    Refused::NotReadable
}

#[cfg(test)]
#[path = "guests_test.rs"]
pub(crate) mod tests;
