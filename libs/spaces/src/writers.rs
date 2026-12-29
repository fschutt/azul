//! Who could write in a space at an earlier moment (planning/architecture.md section 5.9 "The team log and
//! the space chains" and section 5.13).
//!
//! Every entry of a space's log names two places: how far its author had read the member list of the space
//! (the space chain), and how far the log of the team. [`Writers`] looks both up and says whether the
//! author could write there. [`azlin_space_log::check`] asks it for each entry.
//!
//! Example: Bob is in the group "sales", and "sales" has the role editor in the space since place 3 of the
//! member list. He leaves the group with entry 41 of the team log. An entry of his that names "place 5 and
//! place 40" counts, and one that names "place 5 and place 41" does not.
//!
//! ## What counts
//!
//! - The member had joined and was neither suspended nor removed.
//! - The device belonged to that member and was not taken out. When administrators let it in, its hold
//!   (section 7.5) is over by the clock of whoever asks, and nobody took it out before that.
//! - The member, or a group that it was in, had a role that reads and writes. A role that only writes
//!   ("uploader") is not enough: whoever puts a new state on top of the log has to know the old one. What
//!   an uploader sends comes in on another way (`azlin-space-kit`, `uploads`).
//!
//! ## What the two places cannot say
//!
//! They say how much the author had read, and not what time it was. The latest of the two stamps is the
//! earliest time that fits. So a membership with an end counts until one of the two lists has an entry from
//! after that day. A new key of the space is such an entry.
//!
//! ## What was not read
//!
//! A place that these copies have not come to gives "not known" and never "no". The same goes for the log
//! of another account, when a guest wrote the entry and this device does not have it.

use std::collections::BTreeMap;

use azlin_known::{Read, Why};
use azlin_regbase::SignerPublic;
use azlin_seams::{AccountId, ChainSeq, UnixTime};
use azlin_space_log::{Author, Home, KeyChange, Members, Position, Writer};
use azlin_teamlog::{Counts, PublicKeys, TeamState, Then};
use azul_crypto::registry::SUITE_STRONG_1024;

use crate::grant::Grantee;
use crate::ops::SpaceOp;
use crate::role::{role_caps, union, Caps, SpaceRole};
use crate::state::{EntryRecord, SpaceState};

/// The checked member list of a space together with the checked team logs that it speaks of.
///
/// Implements planning/architecture.md section 5.9 (an entry of a space's log is looked up at two places)
/// and section 5.13 (what a device refuses).
///
/// Caller: the client and the node, for `azlin_space_log::Space::members`.
#[derive(Debug)]
pub struct Writers<'a> {
    space: &'a SpaceState,
    teams: &'a [&'a TeamState],
    now: UnixTime,
    /// For each grantee the places of the member list at which its role changed, and what it was from
    /// there on.
    roles: BTreeMap<Grantee, Vec<(ChainSeq, Option<SpaceRole>)>>,
}

impl<'a> Writers<'a> {
    /// `teams` are the logs of the account of the space and of the accounts of its guests, as far as they
    /// are at hand, in any order. `now` is the time by the clock of this device or node. It decides whether
    /// the hold of a new device is over, so it is no stamp that came with a list: a hacked server could end
    /// the hold with one.
    pub fn new(space: &'a SpaceState, teams: &'a [&'a TeamState], now: UnixTime) -> Writers<'a> {
        let mut roles: BTreeMap<Grantee, Vec<(ChainSeq, Option<SpaceRole>)>> = BTreeMap::new();
        for record in space.chain.entries() {
            let (grantee, role) = match &record.op {
                SpaceOp::Create { first_manager, .. } => {
                    (Grantee::Member(*first_manager), Some(SpaceRole::Manager))
                }
                SpaceOp::Grant { grantee, role, .. } => (*grantee, Some(*role)),
                SpaceOp::Revoke { grantee } => (*grantee, None),
                SpaceOp::Rekey { .. } | SpaceOp::History { .. } => continue,
            };
            roles.entry(grantee).or_default().push((record.seq, role));
        }
        Writers {
            space,
            teams,
            now,
            roles,
        }
    }

    /// What the grantee's own grant allowed after the entry at `place` of the member list.
    fn caps_at(&self, grantee: &Grantee, place: ChainSeq) -> Caps {
        let changes = self.roles.get(grantee).into_iter().flatten();
        match changes.rev().find(|(since, _)| *since <= place) {
            Some((_, Some(role))) => role_caps(*role),
            Some((_, None)) | None => Caps::NONE,
        }
    }

    /// The entry of the member list at this place.
    fn entry_at(&self, place: ChainSeq) -> Read<&'a EntryRecord> {
        let entries = self.space.chain.entries();
        let found = entries.partition_point(|entry| entry.seq < place);
        match entries.get(found) {
            Some(entry) if entry.seq == place => Read::Known(entry),
            Some(_) | None => Read::NotKnown(Why::NoAnswer),
        }
    }

    /// The team of this account as it stood at `place` of its log.
    fn team_at(&self, account: AccountId, place: ChainSeq) -> Read<(&'a TeamState, Then<'a>)> {
        let team = self.teams.iter().find(|team| team.account() == account);
        let Some(team) = team.copied() else {
            return Read::NotKnown(Why::NoAnswer);
        };
        match team.at_place(place) {
            Ok(then) => Read::Known((team, then)),
            Err(_not_read_so_far) => Read::NotKnown(Why::NoAnswer),
        }
    }
}

impl Members for Writers<'_> {
    fn writer(&self, author: &Author, at: &Position) -> Read<Writer> {
        let here = self.space.account;
        let (account, place) = match author.home {
            Home::Here => (here, at.team_log),
            // A guest comes from another account. Somebody of the team is never one.
            Home::Elsewhere { account, .. } if account == here => {
                return Read::Known(Writer::MayNot);
            }
            Home::Elsewhere { account, log } => (account, log),
        };
        self.entry_at(at.space_chain).and_then(|entry| {
            self.team_at(account, place).and_then(|(team, then)| {
                let Some(device) = then.device(&author.device) else {
                    return match team.device(&author.device) {
                        Some(_came_later) => Read::Known(Writer::MayNot),
                        None => Read::NotThere,
                    };
                };
                let earliest = then.stamp().max(entry.at);
                let could_act =
                    device.member == author.member && then.is_active(&author.member, earliest);
                if !could_act {
                    return Read::Known(Writer::MayNot);
                }
                let caps = match author.home {
                    Home::Here => then
                        .groups_of(&author.member, earliest)
                        .into_iter()
                        .map(Grantee::Group)
                        .chain([Grantee::Member(author.member)])
                        .map(|grantee| self.caps_at(&grantee, at.space_chain))
                        .fold(Caps::NONE, union),
                    Home::Elsewhere { account, .. } => {
                        let member = author.member;
                        self.caps_at(&Grantee::External { account, member }, at.space_chain)
                    }
                };
                if !(caps.can_read() && caps.can_write()) {
                    return Read::Known(Writer::MayNot);
                }
                match device.counts(self.now) {
                    Counts::Yes => key_of(device.keys),
                    Counts::NotBefore(until) => Read::Known(Writer::NotYet { until }),
                    Counts::No => Read::Known(Writer::MayNot),
                }
            })
        })
    }

    fn key_changes(&self) -> Read<&[KeyChange]> {
        // Without the first entry nobody can say that there was no new key.
        if self.space.is_created() {
            Read::Known(self.space.key_changes())
        } else {
            Read::NotKnown(Why::NoAnswer)
        }
    }
}

/// The key with which a device signs entries. A device that has only a key of the old kind signs none.
fn key_of(keys: &PublicKeys) -> Read<Writer> {
    let bundle = match &keys.strong {
        Some(bundle) => bundle,
        None => return Read::NotThere,
    };
    match SignerPublic::new(SUITE_STRONG_1024, bundle) {
        Ok(key) => Read::Known(Writer::May(key)),
        Err(_no_key_of_this_suite) => Read::NotKnown(Why::Unreadable),
    }
}
