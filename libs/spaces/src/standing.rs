//! What the author of an entry was at the moment that he names: his role in the space and his role in his
//! account (planning/architecture.md section 5.9).
//!
//! `azlin_space_log::Members::writer` says whether an entry counts at all. Some entries are orders with a rule of
//! their own: in a conversation only a manager makes somebody an administrator of it. Whoever reads such an entry a
//! year later has to know what its author was then, and not what he is now.
//!
//! Example: Anna manages the conversation "fair" and makes Ben an administrator of it on Monday. On Friday she
//! leaves the company. Her order from Monday goes on to count, because she was a manager at the two places that it
//! names. The same order with a place from Saturday does not count.
//!
//! The author is looked up at the same two places as in [`Writers`], with the same rules.

use azlin_known::{Read, Why};
use azlin_seams::{mutant, AccountId, AccountRole, ChainSeq};
use azlin_space_log::{Author, Home, Position};
use azlin_teamlog::Counts;

use crate::role::SpaceRole;
use crate::state::EntryRecord;
use crate::writers::{When, Writers};

/// The roles that somebody had at an earlier moment.
///
/// Implements planning/architecture.md section 5.9 (an entry of a space's log is looked up at two places).
///
/// Caller: `Writers::standing`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoleThen {
    /// The strongest role that he had in the space, by his own grant or through a group. `None`: he had none.
    /// Example: he has a grant as a viewer, and his group manages the space; then he is a manager.
    pub role: Option<SpaceRole>,
    /// His role in the account of the space. For somebody from another account it is always a guest, whatever
    /// he is at home.
    pub rank: AccountRole,
}

impl RoleThen {
    /// Somebody of another account whom the member list has not let in.
    pub(crate) const fn of_a_stranger() -> RoleThen {
        RoleThen {
            role: None,
            rank: AccountRole::Guest,
        }
    }
}

impl Writers<'_> {
    /// What an author was in the space and in the account, at the two places that his entry names.
    ///
    /// It does not say whether the entry counts. Ask `writer` first: that one also knows the hold of a new device.
    /// Somebody of another account whom the member list has not let in is a guest without a role, and nobody looks
    /// further.
    ///
    /// - [`Read::NotThere`]: he had not joined at that moment, or he was suspended or taken out, or the device was
    ///   not his. An order of his has no weight then.
    /// - [`Read::NotKnown`]: one of the lists is not at hand or was not read as far as he names, or the time of a
    ///   waiting entry has come and [`crate::settle`] was not called. When only proofs of a team are at hand and not
    ///   its log, also as long as a group could make him stronger and nobody has shown whether he was in it:
    ///   [`Writers::to_ask_for_standing`] says what to ask.
    ///
    /// The answer for one entry can rise once. A grant that waits gives its role from the end of the wait on, and
    /// then for the places from the time of the wait too, as it does for `writer`. So whoever keeps what he has
    /// worked out from the answers works it out again after `settle` has changed the list.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: a log of a conversation or a project, for the orders in it (SPACE-KIT).
    pub fn standing(&self, author: &Author, at: &Position) -> Read<RoleThen> {
        let here = self.space.account();
        let (account, own) = match author.home {
            Home::Here => (here, at.team_log),
            // Somebody of the team is never a guest from another account.
            Home::Elsewhere { account, .. } if account == here => return Read::NotThere,
            Home::Elsewhere { account, log } => (account, log),
        };
        if !self.is_settled() {
            return Read::NotKnown(Why::NoAnswer);
        }
        if self.team(here).is_none() || self.team(account).is_none() {
            return self.standing_by_proofs(author, at);
        }
        let list = at.space_chain.seq;
        self.today(here, &at.team_log)
            .and_then(|team_log| self.team_at(here, team_log))
            .and_then(|_| self.entry_at(list))
            .and_then(|entry| {
                if self.is_a_stranger(author, list) {
                    return Read::Known(RoleThen::of_a_stranger());
                }
                let own = self.today(account, &own);
                let place = own.and_then(|own| self.looked_up_at(account, own, list));
                place.and_then(|place| self.standing_by_the_log(account, place, author, entry))
            })
    }

    /// The same for the place of his team's log at which he is looked up. `entry` is the entry of the member list
    /// that he names.
    pub(crate) fn standing_by_the_log(
        &self,
        account: AccountId,
        place: ChainSeq,
        author: &Author,
        entry: &EntryRecord,
    ) -> Read<RoleThen> {
        self.team_at(account, place).and_then(|(_, then)| {
            let earliest = then.stamp().max(entry.at);
            let device = then.device(&author.device);
            let device = device.filter(|device| device.member == author.member);
            let is_his = device.is_some_and(|device| match device.counts(self.now) {
                Counts::Yes | Counts::NotBefore(_) => true,
                Counts::No => false,
            });
            let is_there = is_his && then.is_active(&author.member, earliest);
            let member = then.member_at(&author.member, earliest);
            let counts = is_there || mutant!("spaces_standing_of_who_left");
            let Some(member) = member.filter(|_| counts) else {
                return Read::NotThere;
            };
            let when = When::At {
                place: entry.seq,
                earliest,
            };
            Read::Known(RoleThen {
                role: self.caps((account, &author.member), &then, when).role(),
                rank: if account == self.space.account() {
                    member.role
                } else {
                    AccountRole::Guest
                },
            })
        })
    }
}
