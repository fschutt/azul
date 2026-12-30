//! Who may write in a space, when somebody of two accounts reads along (planning/architecture.md section 5.12
//! "Guests").
//!
//! A company shares a folder with Carol, who has an account of her own, and she may write in it. Carol's
//! program may not read the log of the company, and nobody in the company may read the log of Carol's account.
//! Still each side has to know which devices belong to the authors on the other side. For that there are
//! proofs (`member_get`): the signed entries that brought somebody into his account, and his row under the
//! root that stands in the signed head of its log. `azlin-guest-proof` checks them and keeps what they say.
//!
//! [`OtherTeam`] is what this crate asks of such a memory, and [`Writers::with_others`] puts it beside the logs
//! that are at hand. The rules stay those of [`Writers`]: the same two places, the same roles, the same hold of
//! a new device.
//!
//! ## What is different for an account without its log
//!
//! - **What nobody has shown is "not known".** The answer "he is in no group with a role here" cannot be shown
//!   by a few rows, because there may be one more group. So nobody is refused for it; the entry waits until
//!   somebody shows more.
//! - **The time of a place.** Whoever has the log knows the stamp of each entry, and takes the later one of the
//!   two lists as the earliest time that fits. Here only the member list of the space has a stamp. It makes a
//!   difference for a membership with an end day: it can count until the next entry of the member list.

use core::fmt;
use std::collections::BTreeMap;

use azlin_chain::Restores;
use azlin_known::{Read, Why};
use azlin_regbase::SignerPublic;
use azlin_seams::{AccountId, ChainSeq, DeviceId, GroupId, MemberId, RestoreEpoch, UnixTime};
use azlin_space_log::{Author, Home, MayWrite, Position, Writer};

use crate::grant::Grantee;
use crate::role::Caps;
use crate::state::EntryRecord;
use crate::writers::{highest_places, Due, DueReason, Writers};

/// How a device and its member stood in their account at one place of its log.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `OtherTeam::device`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stood {
    /// Both were there. This is the key of the device.
    Is(SignerPublic),
    /// The device waits until this time, because somebody else let it in.
    NotYet {
        /// When the wait ends.
        until: UnixTime,
    },
    /// The device or the member was out.
    Out {
        /// Since when, by the time that the server gave to the entry that says so. For a member who was locked
        /// it is the time of the signed head that showed it first.
        since: UnixTime,
    },
    /// The log has the device, and it came later, or it belongs to somebody else.
    IsNot,
}

/// How a member stands in his account by the newest answer.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `OtherTeam::member`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Belongs {
    /// He has joined and is neither locked nor out.
    Yes,
    /// He is locked or was taken out.
    NoMore {
        /// The first place of the log of his account at which he was out.
        from: ChainSeq,
        /// The time, as in [`Stood::Out`].
        since: UnixTime,
    },
}

/// Whether the rows that were shown put a member into a group. There is no "no": it is [`Read::NotKnown`].
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `OtherTeam::in_group`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InGroup {
    /// He was in it, himself or through a group below it.
    Yes,
}

/// The moment that a question to [`OtherTeam`] is about.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `OtherTeam::device`, `OtherTeam::in_group`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
    /// The place of the log of that account.
    pub place: ChainSeq,
    /// The earliest time that fits the place, for rights that end on a day.
    pub time: UnixTime,
    /// The clock of whoever asks. It decides whether the hold of a new device is over.
    pub now: UnixTime,
}

/// What somebody knows of the team of another account, from proofs that were checked.
///
/// Every answer is about a place of the log of that account. A place behind the newest one that a signed head
/// has shown is not known.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `Writers::with_others`; `azlin_guest_proof::Account` implements it.
pub trait OtherTeam: fmt::Debug {
    /// The account.
    fn account(&self) -> AccountId;

    /// The newest restore that its newest signed head knows.
    fn restores(&self) -> Read<RestoreEpoch>;

    /// The newest place that a signed head has shown.
    fn newest(&self) -> Read<ChainSeq>;

    /// How this device of this member stood at that moment.
    ///
    /// [`Read::NotThere`]: a signed head has shown that the account has no such device.
    fn device(&self, device: &DeviceId, member: &MemberId, at: &Moment) -> Read<Stood>;

    /// How the member stands by the newest answer about him.
    fn member(&self, member: &MemberId) -> Read<Belongs>;

    /// Whether the member was in the group at that moment.
    fn in_group(&self, member: &MemberId, group: &GroupId, at: &Moment) -> Read<InGroup>;
}

/// Something that has to be asked with `member_get` before an author can be judged.
///
/// Implements planning/architecture.md section 5.12.
///
/// Caller: `Writers::to_ask`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ToAsk {
    /// Whether this device belongs to the account.
    Device {
        /// The account.
        account: AccountId,
        /// The device.
        device: DeviceId,
    },
    /// Whether this member is in this group.
    InGroup {
        /// The account.
        account: AccountId,
        /// The member.
        member: MemberId,
        /// The group.
        group: GroupId,
    },
    /// Only how far the log of the account goes: an entry names a later place than the newest one shown.
    HowFar {
        /// The account.
        account: AccountId,
    },
}

/// The guests of a space who do not belong to their own account any more.
///
/// Implements planning/architecture.md section 5.6 ("When a new key is due").
///
/// Caller: `Writers::guests_who_left`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuestsNow {
    /// For these the space needs a new key.
    pub due: Vec<Due>,
    /// Of these nobody has shown how they stand now. Ask before a key is made.
    pub not_known: Vec<(AccountId, MemberId)>,
}

impl<'a> Writers<'a> {
    /// The same lists, and beside them what proofs have shown of accounts whose log is not at hand. Where both
    /// are there, the log counts.
    ///
    /// Implements planning/architecture.md section 5.12.
    ///
    /// Caller: the client, for a space with guests, on both sides.
    #[must_use]
    pub fn with_others(
        mut self,
        others: &'a [&'a dyn OtherTeam],
        restores: &Restores,
    ) -> Writers<'a> {
        self.others = others;
        for other in others.iter().copied() {
            let account = other.account();
            if self.team(account).is_some() {
                continue;
            }
            let known = match other.restores() {
                Read::Known(known) => known,
                Read::NotThere | Read::NotKnown(_) => continue,
            };
            if let Some(highest) = highest_places(self.space, account, known, restores) {
                self.named.insert(account, highest);
            }
        }
        self
    }

    fn other(&self, account: AccountId) -> Option<&'a dyn OtherTeam> {
        let mut others = self.others.iter().copied();
        others.find(|other| other.account() == account)
    }

    /// Whether the log of this account goes as far as `place`. An invented number is not known, and never a
    /// place where everything is allowed.
    fn reaches(&self, account: AccountId, place: ChainSeq) -> Read<()> {
        if self.team(account).is_some() {
            return self.team_at(account, place).map(|_| ());
        }
        let Some(other) = self.other(account) else {
            return Read::NotKnown(Why::NoAnswer);
        };
        other.newest().and_then(|newest| {
            if place <= newest {
                Read::Known(())
            } else {
                Read::NotKnown(Why::NoAnswer)
            }
        })
    }

    /// Whether an author may write, when the log of his account or the one of the space's account is not at
    /// hand. The steps are those of [`azlin_space_log::Members::writer`] for `Writers`.
    pub(crate) fn writer_by_proofs(&self, author: &Author, at: &Position) -> Read<Writer> {
        let here = self.space.account();
        let (account, own) = match author.home {
            Home::Here => (here, at.team_log),
            Home::Elsewhere { account, .. } if account == here => {
                return Read::Known(Writer::MayNot);
            }
            Home::Elsewhere { account, log } => (account, log),
        };
        self.reaches(here, at.team_log)
            .and_then(|()| self.entry_at(at.space_chain))
            .and_then(|entry| {
                let place = self.looked_up_at(account, own, at.space_chain);
                place.and_then(|place| {
                    // The log says more than a proof.
                    if self.team(account).is_some() {
                        return self.by_the_log(account, place, author, at, entry);
                    }
                    match self.other(account) {
                        Some(other) => self.by_a_proof(other, place, author, at, entry),
                        None => Read::NotKnown(Why::NoAnswer),
                    }
                })
            })
    }

    fn by_a_proof(
        &self,
        other: &dyn OtherTeam,
        place: ChainSeq,
        author: &Author,
        at: &Position,
        entry: &EntryRecord,
    ) -> Read<Writer> {
        let moment = Moment {
            place,
            time: entry.at,
            now: self.now,
        };
        let stood = other.device(&author.device, &author.member, &moment);
        stood.and_then(|stood| {
            let may = match stood {
                Stood::Is(key) => Writer::May(key),
                Stood::NotYet { until } => Writer::NotYet { until },
                Stood::Out { .. } | Stood::IsNot => return Read::Known(Writer::MayNot),
            };
            let caps = self.caps_by_proofs(other, &author.member, at.space_chain, &moment);
            caps.map(|caps| {
                if caps.can_make_entries() {
                    may
                } else {
                    Writer::MayNot
                }
            })
        })
    }

    /// What a member who belonged to his account could do in the space, as far as it is about writing. A right
    /// through a group is looked for only when he has none of his own.
    fn caps_by_proofs(
        &self,
        other: &dyn OtherTeam,
        member: &MemberId,
        list: ChainSeq,
        moment: &Moment,
    ) -> Read<Caps> {
        let (account, member) = (other.account(), *member);
        if account != self.space.account() {
            return Read::Known(self.caps_at(&Grantee::External { account, member }, list));
        }
        let own = self.caps_at(&Grantee::Member(member), list);
        if own.can_make_entries() {
            return Read::Known(own);
        }
        let mut open = None;
        for (group, caps) in self.groups_that_write(list) {
            match other.in_group(&member, &group, moment) {
                Read::Known(InGroup::Yes) => return Read::Known(caps),
                Read::NotThere => {}
                Read::NotKnown(why) => open = Some(why),
            }
        }
        match open {
            Some(why) => Read::NotKnown(why),
            None => Read::Known(own),
        }
    }

    /// The groups that have a role with which one can write, at this place of the member list.
    fn groups_that_write(&self, list: ChainSeq) -> impl Iterator<Item = (GroupId, Caps)> + '_ {
        self.roles.keys().filter_map(move |grantee| {
            let caps = self.caps_at(grantee, list);
            match grantee {
                Grantee::Group(group) if caps.can_make_entries() => Some((*group, caps)),
                Grantee::Group(_)
                | Grantee::Member(_)
                | Grantee::External { .. }
                | Grantee::Capability(_) => None,
            }
        })
    }

    /// Whether somebody of an account without its log may write by everything that is known now. See
    /// [`Writers::still`].
    pub(crate) fn still_by_proofs(&self, author: &Author) -> Read<MayWrite> {
        let account = match author.home {
            Home::Here => self.space.account(),
            Home::Elsewhere { account, .. } => account,
        };
        let entries = self.space.chain.entries();
        let (Some(other), Some(newest)) = (self.other(account), entries.last()) else {
            return Read::NotKnown(Why::NoAnswer);
        };
        let list = newest.seq;
        other.newest().and_then(|place| {
            let moment = Moment {
                place,
                time: self.now,
                now: self.now,
            };
            let stood = other.device(&author.device, &author.member, &moment);
            stood.and_then(|stood| match stood {
                Stood::IsNot => Read::NotThere,
                Stood::Out { since } => Read::Known(MayWrite::NoMore { since }),
                // The hold ends by itself, so it is no right that somebody has lost.
                Stood::Is(_) | Stood::NotYet { .. } => {
                    let caps = self.caps_by_proofs(other, &author.member, list, &moment);
                    caps.map(|caps| {
                        if caps.can_make_entries() {
                            MayWrite::Still
                        } else {
                            MayWrite::NoMore {
                                since: self.grant_ended(account, author.member),
                            }
                        }
                    })
                }
            })
        })
    }

    /// The time of the newest entry of the member list that changed the own grant of this person; without one
    /// the time of the first entry.
    fn grant_ended(&self, account: AccountId, member: MemberId) -> UnixTime {
        let grantee = if account == self.space.account() {
            Grantee::Member(member)
        } else {
            Grantee::External { account, member }
        };
        let changed = self.roles.get(&grantee).and_then(|line| line.last());
        let entries = self.space.chain.entries();
        let entry = match changed {
            Some((place, _)) => entries.iter().find(|entry| entry.seq == *place),
            None => entries.first(),
        };
        entry.map_or(self.now, |entry| entry.at)
    }

    /// What somebody has to ask before [`azlin_space_log::Members::writer`] can answer for this author. Empty
    /// when it can, or when the member list of the space itself is missing.
    ///
    /// Example: a guest reads a new entry of Anna's. Her laptop is not known here, and she writes through the
    /// group "sales". So it is asked whose laptop that is, and whether Anna is in "sales".
    ///
    /// Implements planning/architecture.md section 5.12.
    ///
    /// Caller: the client, before it checks the entries of a space with guests.
    pub fn to_ask(&self, author: &Author, at: &Position) -> Vec<ToAsk> {
        let here = self.space.account();
        let (account, own) = match author.home {
            Home::Here => (here, at.team_log),
            Home::Elsewhere { account, log } => (account, log),
        };
        let mut ask = match self.reaches(here, at.team_log) {
            Read::Known(()) => Vec::new(),
            Read::NotThere | Read::NotKnown(_) => vec![ToAsk::HowFar { account: here }],
        };
        if self.team(account).is_some() {
            return ask;
        }
        let place = match self.looked_up_at(account, own, at.space_chain) {
            Read::Known(place) => place,
            // An account of which nobody has shown anything yet.
            Read::NotThere | Read::NotKnown(_) => own,
        };
        let device = ToAsk::Device {
            account,
            device: author.device,
        };
        let Some(other) = self.other(account) else {
            ask.push(device);
            return ask;
        };
        let entry = match self.entry_at(at.space_chain) {
            Read::Known(entry) => entry,
            Read::NotThere | Read::NotKnown(_) => return ask,
        };
        let moment = Moment {
            place,
            time: entry.at,
            now: self.now,
        };
        match other.device(&author.device, &author.member, &moment) {
            Read::NotKnown(_) => {
                ask.push(device);
                return ask;
            }
            Read::Known(Stood::Is(_) | Stood::NotYet { .. }) => {}
            // That is an answer, whatever his role is.
            Read::Known(Stood::Out { .. } | Stood::IsNot) | Read::NotThere => return ask,
        }
        let caps = self.caps_by_proofs(other, &author.member, at.space_chain, &moment);
        match caps {
            Read::Known(_) | Read::NotThere => {}
            Read::NotKnown(_) => {
                let groups = self.groups_that_write(at.space_chain);
                ask.extend(groups.map(|(group, _)| ToAsk::InGroup {
                    account,
                    member: author.member,
                    group,
                }));
            }
        }
        ask
    }

    /// The guests who may read here and have left their own account since the newest key, or were locked there.
    /// `read_to` is the table that the entry of the newest key names: how far its author had read the log of
    /// each guest's account. It is empty for a key without guests.
    ///
    /// Example: Carol leaves her company at entry 40 of its log. The newest key of the folder names place 38 of
    /// that log, so she has it, and the folder needs the next one. That the node lets her in nowhere any more
    /// does not take the key away from her.
    ///
    /// Accounts whose log is at hand are not looked at: for them [`Writers::key_is_due`] says it.
    ///
    /// Implements planning/architecture.md section 5.6 ("When a new key is due").
    ///
    /// Caller: a manager's device, the key agent.
    pub fn guests_who_left(&self, read_to: &BTreeMap<AccountId, ChainSeq>) -> GuestsNow {
        let mut now = GuestsNow::default();
        for grant in self.space.active_grants().filter(|grant| grant.reads()) {
            let Grantee::External { account, member } = grant.grantee else {
                continue;
            };
            if self.team(account).is_some() {
                continue;
            }
            let belongs = match self.other(account) {
                Some(other) => other.member(&member),
                None => Read::NotKnown(Why::NoAnswer),
            };
            match belongs {
                Read::Known(Belongs::Yes) => {}
                Read::Known(Belongs::NoMore { from, since }) => {
                    let is_known_to_the_key = read_to.get(&account).is_some_and(|to| from <= *to);
                    if !is_known_to_the_key {
                        now.due.push(Due {
                            since,
                            reason: DueReason::Member { account, member },
                        });
                    }
                }
                // A grant names only somebody who was there, so an account without him is one that was not
                // read right.
                Read::NotThere | Read::NotKnown(_) => now.not_known.push((account, member)),
            }
        }
        now
    }
}
