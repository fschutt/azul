//! The key of a person, for a computer of hers that is in the account and does not have it.
//!
//! Example: Anna's laptop and her phone were in the car that was stolen. Bob is the second owner of the account and has let her new laptop in. The laptop
//! is in the list of her devices, and none is left that could give it her key
//! ([`KeysNow::NobodyHasHerKey`](super::KeysNow::NobodyHasHerKey)). A program asks her two things, in this order:
//!
//! | question | what the program does | what she loses |
//! |---|---|---|
//! | "Do you still have your paper?" | [`ThisDevice::finds_her_key`] opens her key with it. | nothing |
//! | "Make a new key?", when she has none | [`ThisDevice::makes_her_key`] | the files that only she could open |
//!
//! With the new key everything that a colleague can read too opens as soon as a computer of his is awake.
//!
//! A year later the paper falls out of a book. It lets nobody in any more, but it opens the key of that time, and with that one the files that only she
//! could open: [`ThisDevice::finds_her_key`] again.
//!
//! The same call helps when Bob has let a laptop in beside her phone, and the phone is stolen before it was open once and gave the laptop her key.
//! [`ThisDevice::take_out`] cannot make her next key there. [`ThisDevice::makes_her_key`] with [`OldDevices::Out`] makes one and takes the phone out.

use std::{cell::Cell, slice, sync::Arc};

use azlin_chain::Restores;
use azlin_client::{
    enroll::{
        lock_without_new_key, Inside, NewWays, NoEntry, NoPersonKey, NotAnew, OldDevices,
        OwnDevice, Renewed, WayBack, Whom,
    },
    new_keys::{keep_groups, JustRead, Round, TeamJustRead},
    signed_in::{read_keys, OpensWith, TeamLog},
};
use azlin_keys::strong::recovery::WayPublic;
use azlin_regbase::Place;
use azlin_seams::{DeviceId, Epoch, MemberId, OsEntropy, SpaceId, Stamp};
use azlin_teamlog::{Actor, DeviceState, EnrolledBy, TeamState, Which, Wipe};
use azlin_wire::verbs::{KeyOf, KeysOf, TeamChange, WrappedKey};
use azul_storage::runtime::block_on;

use super::{
    change::{erases_of, files_there, FilesThere, NewKey, Sends},
    fault::{Fault, NotByPaper},
    new_ways::{printed_paper, Counts},
    this_device::{HowNew, ThisDevice},
    way_back::StillHas,
};

/// What happens to the paper of somebody who gets a new key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HerPaper {
    /// She has it. The new key is sealed to it too.
    Stays,
    /// She has none. A new one is printed.
    New,
}

/// What came of [`ThisDevice::makes_her_key`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MadeKey {
    /// She has a new key, and this computer has it.
    Made {
        /// From when on the new paper counts, or `None` when she keeps the one that she has.
        paper: Option<Counts>,
        /// What the devices that went do with the files that lie on them.
        files: FilesThere,
        /// The devices that still wait, also with [`OldDevices::Out`]. See [`StillComes`].
        still_come: Vec<StillComes>,
    },
    /// The other devices are out, and no key was made: the servers do not know the time now, and without it nobody can say who may get one. The same
    /// call makes it later, with [`OldDevices::Stay`].
    OnlyLocked,
    /// Nothing was changed. A new key would close files that she can still open. A paper that was printed a moment ago is worth nothing.
    NotMade(WhoHasHerKey),
}

/// A device that waits, and that this computer cannot take out: her paper or somebody above her has brought it in, and both stand above a device of hers.
/// The program shows it with its time. When she does not know it, somebody above her stops it until then.
///
/// Example: a stranger has found her paper and comes in with it on Friday. The new paper counts only in a month, so it does not end what the old one has
/// begun. Bob, the second owner, can.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StillComes {
    pub device: DeviceId,
    pub until: Stamp,
}

/// Where the key of a person is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhoHasHerKey {
    /// This computer has it by now. When another device has to go, [`ThisDevice::take_out`] does it.
    ThisComputer,
    /// Another device of hers is in the account, and gives it to this one as soon as she opens it once. When she does not have that one any more, the
    /// program asks again with [`OldDevices::Out`].
    AnotherOfHers,
    /// Her paper or the people whom she trusts bring another computer in. It has her key from this time on. When that is not hers, somebody else has her
    /// paper. Then the program asks again with [`OldDevices::Out`] and [`HerPaper::New`]. With [`HerPaper::Stays`] this answer comes again, because a key
    /// that is sealed to the old paper too would be his.
    OneThatComes { until: Stamp },
}

/// What a paper or two cards opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FoundKey {
    /// The key that she has today. This computer has it now.
    OfToday,
    /// An older one. `opened`: the spaces that were closed, and that every device of hers opens now.
    Older { opened: Vec<SpaceId> },
    /// An older one, and this computer does not have the key of today. So the program goes on to [`ThisDevice::makes_her_key`], and then takes the same
    /// paper once more.
    OlderWithoutToday,
}

impl ThisDevice {
    /// Opens the key of the person with her paper or with the cards of two people whom she trusts. It takes a second and half a gigabyte of memory.
    ///
    /// The paper may be one that does not count any more. Whoever has it comes in with nothing here: this computer is in the account already.
    ///
    /// # Errors
    ///
    /// [`Fault::OtherAccount`]: the paper is for another account. [`Fault::Paper`]: it opens no key of this person.
    pub fn finds_her_key(&self, has: StillHas<'_>) -> Result<FoundKey, Fault> {
        let (team, now) = (self.team()?, self.now()?);
        let log = team.at(now);
        let owner = has.owner();
        if owner.account != self.account() {
            return Err(Fault::OtherAccount);
        }
        if owner.member != self.member(&log)? {
            return Err(Fault::Paper(NotByPaper::NotKnown));
        }
        let way = has.way(now)?;
        let keys = self.keys_for_her()?;
        match way.person_key(&log, &keys, now) {
            Ok(key) => {
                self.give_keys(&team, &[key], now)?;
                // A server that keeps the envelope back is heard of here, and not when she opens a file.
                self.person(&team, now)?;
                self.keeps_keys_if_it_can();
                Ok(FoundKey::OfToday)
            }
            Err(NoPersonKey::NotGiven) => self.opens_with_an_older_key(&way, &team, &keys, now),
            Err(why) => Err(Fault::NoPersonKey(why)),
        }
    }

    /// Makes a new key for the person, without the one before. The files that only she could open stay closed until somebody finds an old paper of hers.
    /// So a program comes here only after [`ThisDevice::finds_her_key`], and after she has said yes to that.
    ///
    /// Nothing is made while a device is there that can have her key. With [`OldDevices::Out`] all others go that count. One that waits can stay
    /// ([`StillComes`]).
    ///
    /// `print` gets the text of the new paper before anything is sent, and it has written it down when it returns. When the paper counts says the
    /// answer: at once if somebody above her has let this computer in after all others were out, and otherwise after a wait.
    ///
    /// # Errors
    ///
    /// The change was not made, or it cannot be found in the log ([`Fault::NotConfirmed`]).
    pub fn makes_her_key(
        &self,
        paper: HerPaper,
        others: OldDevices,
        print: impl FnOnce(&str) -> Result<(), Fault>,
    ) -> Result<MadeKey, Fault> {
        let somebody_has_it = Cell::new(None);
        // Whoever comes in with the old paper would open a key that is sealed to it.
        let old_paper_opens = match (paper, others) {
            (HerPaper::Stays, OldDevices::Out { .. }) => true,
            (HerPaper::Stays | HerPaper::New, OldDevices::Stay)
            | (HerPaper::New, OldDevices::Out { .. }) => false,
        };
        let change =
            |team: &TeamLog, printed: Option<&WayPublic>| -> Result<Option<TeamChange>, Fault> {
                let now = self.now()?;
                let log = team.at(now);
                let comes = comes_with_the_paper(&log, &self.member(&log)?, now);
                let next = if self.has_her_key(team, now)? {
                    Err(WhoHasHerKey::ThisComputer)
                } else if let Some(until) = comes.filter(|_| old_paper_opens) {
                    Err(WhoHasHerKey::OneThatComes { until })
                } else {
                    next_key(team, self.own(), others, printed, now)?
                };
                match next {
                    Ok(change) => Ok(Some(change)),
                    Err(who) => {
                        somebody_has_it.set(Some(who));
                        Ok(None)
                    }
                }
            };

        let team = self.team()?;
        // Asked once before a paper is printed, so that she does not get one that will never count.
        match change(&team, None) {
            Ok(_not_sent) => {}
            Err(Fault::NotOpened(NoEntry::LogOld)) => return self.only_locks(others),
            Err(why) => return Err(why),
        }
        if let Some(who) = somebody_has_it.get() {
            return Ok(MadeKey::NotMade(who));
        }
        let now = self.now()?;
        let log = team.at(now);
        let member = self.member(&log)?;
        let way = match paper {
            HerPaper::Stays => None,
            HerPaper::New => Some(printed_paper(self.address(), member, now, print)?),
        };
        let public = way.as_ref().map(WayBack::public).transpose()?;
        let waited: Vec<Place> = erases_of(&log, self.id()).map(|(place, _)| place).collect();
        let goes_with = sends(paper, others, takes_one_out(&log, member, self.id(), now));
        self.changes_by(goes_with, |team| change(team, public.as_ref()))?;
        if let Some(who) = somebody_has_it.get() {
            return Ok(MadeKey::NotMade(who));
        }
        let paper = way.map(|way| self.counts(&way)).transpose()?;
        let wipe = match others {
            OldDevices::Stay => Wipe::Keep,
            OldDevices::Out { wipe } => wipe,
        };
        let now = self.now()?;
        let log = self.team_as_read().at(now);
        let still_come = still_come(&log, &member, self.id(), now);
        let files = files_there(wipe, NewKey::Made, &waited, &log, self.id());
        self.keeps_keys_if_it_can();
        Ok(MadeKey::Made {
            paper,
            files,
            still_come,
        })
    }

    /// The servers know no time, for example because they reach no time server. Nobody makes a key then, and a stolen phone goes out all the same.
    fn only_locks(&self, others: OldDevices) -> Result<MadeKey, Fault> {
        match others {
            OldDevices::Stay => Err(Fault::NotOpened(NoEntry::LogOld)),
            // Nothing is deleted on the others: that waits for a day, and no wait begins without a time.
            OldDevices::Out { wipe: _ } => {
                self.changes_by(Sends::Away, |team| {
                    let inside = Inside::of(team, self.own(), self.now()?)?;
                    let lock = lock_without_new_key(&inside, Whom::AllOthers, &mut OsEntropy)?;
                    Ok(Some(lock))
                })?;
                Ok(MadeKey::OnlyLocked)
            }
        }
    }

    /// Everything that the servers have sealed to this device, to her other keys and to her ways back.
    fn keys_for_her(&self) -> Result<Vec<WrappedKey>, Fault> {
        self.asked(|| {
            let keys = self.client().wrapped_keys(KeysOf::Owner, Epoch::FIRST);
            Ok(block_on(keys)??)
        })
    }

    /// Whether this computer opens the key that the person has today.
    fn has_her_key(&self, team: &TeamLog, now: Stamp) -> Result<bool, Fault> {
        match self.person(team, now) {
            Ok(_) => Ok(true),
            Err(Fault::NoPersonKey(NoPersonKey::NotGiven)) => Ok(false),
            Err(why) => Err(why),
        }
    }

    /// The keys of the groups and of the names come with the next round of the program when they do not come now. Her own key is here already, so this is
    /// no fault of the call.
    fn keeps_keys_if_it_can(&self) {
        // drop: the program calls keep_keys in each round of its work and hears the same fault there
        drop(self.keep_keys());
    }

    fn opens_with_an_older_key(
        &self,
        way: &WayBack,
        team: &TeamLog,
        keys: &[WrappedKey],
        now: Stamp,
    ) -> Result<FoundKey, Fault> {
        let older = match way.person_keys(team, keys, now) {
            Ok(older) => older,
            Err(NoPersonKey::NotGiven) => return Err(Fault::Paper(NotByPaper::NotKnown)),
            Err(why) => return Err(Fault::NoPersonKey(why)),
        };
        if !self.has_her_key(team, now)? {
            return Ok(FoundKey::OlderWithoutToday);
        }
        let mut person = self.person(team, now)?;
        person.extend(older);
        let opens = self.opens_with(team, &person, now)?;

        // A group in which she is alone. Its key was sealed to her old one too.
        let lists = TeamJustRead::of(team, self.own(), now).map_err(Fault::NoNewKey)?;
        let groups = block_on(keep_groups(self.client(), &lists, &opens, &mut OsEntropy))?;

        let mut opened = Vec::new();
        for space in self.look_for_spaces()? {
            if self.opens_space_with(space, &opens)? {
                opened.push(space);
            }
        }
        // What failed with a group kept no space closed that she had for herself.
        let (Round::Done | Round::ReadAgain) = groups?;
        Ok(FoundKey::Older { opened })
    }

    /// Seals the newest key of the space to the key that she has today. `false`: the space was open already, or these keys do not open it.
    fn opens_space_with(&self, space: SpaceId, opens: &OpensWith) -> Result<bool, Fault> {
        let seen = self.space(space, HowNew::Now)?;
        if seen.keys.newest().is_ok() {
            return Ok(false);
        }
        let now = self.now()?;
        let who = seen.who(now)?;
        let keys = self.asked(|| Ok(block_on(read_keys(self.client(), &who, opens))??))?;
        let Ok(newest) = keys.newest() else {
            return Ok(false);
        };
        let (of, epoch) = (KeyOf::Space { space }, newest.epoch);
        let restores = Arc::new(Restores::new());
        let lists = JustRead::of(&seen.team, &seen.list, restores, self.own(), now);
        let lists = lists.map_err(Fault::NoNewKey)?;
        let missing = self.asked(|| Ok(block_on(self.client().missing_keys(of, epoch))??))?;
        let parts = lists.space_keys_for_others(&keys, missing.to_ask_next(), &mut OsEntropy);
        for part in parts.map_err(Fault::NoNewKey)? {
            block_on(self.client().add_keys(&part))??;
        }
        Ok(self.space(space, HowNew::Anew)?.keys.newest().is_ok())
    }
}

/// The change with the new key, or who has the one of today.
fn next_key(
    team: &TeamLog,
    own: &OwnDevice,
    others: OldDevices,
    paper: Option<&WayPublic>,
    now: Stamp,
) -> Result<Result<TeamChange, WhoHasHerKey>, Fault> {
    let inside = Inside::of(team, own, now)?;
    let ways = match paper {
        Some(paper) => NewWays::These(slice::from_ref(paper)),
        None => NewWays::AsBefore,
    };
    match Renewed::anew(&inside, others, ways, &mut OsEntropy) {
        Ok(next) => Ok(Ok(next.change().clone())),
        Err(NotAnew::AnotherCounts) => Ok(Err(WhoHasHerKey::AnotherOfHers)),
        Err(NotAnew::AnotherComes { until }) => Ok(Err(WhoHasHerKey::OneThatComes { until })),
        Err(NotAnew::Entry(why)) => Err(why.into()),
    }
}

/// Her paper brings a device in that is not hers. Until when it waits, or `None` when there is none.
fn comes_with_the_paper(log: &TeamState, member: &MemberId, now: Stamp) -> Option<Stamp> {
    log.devices_of(member).find_map(|other| {
        let (DeviceState::Pending { hold_until }, EnrolledBy::Recovery(_)) =
            (other.state, other.enrolled_by)
        else {
            return None;
        };
        (hold_until > now).then_some(hold_until)
    })
}

/// The other devices of the person that wait at `now`.
fn still_come(log: &TeamState, member: &MemberId, me: DeviceId, now: Stamp) -> Vec<StillComes> {
    let others = log.devices_of(member).filter(|other| other.id != me);
    let waiting = others.filter_map(|other| match other.state {
        DeviceState::Pending { hold_until } if hold_until > now => Some(StillComes {
            device: other.id,
            until: hold_until,
        }),
        DeviceState::Pending { .. } | DeviceState::Active | DeviceState::Revoked => None,
    });
    waiting.collect()
}

/// Whether "all others go", ordered by this device, takes at least one out.
fn takes_one_out(log: &TeamState, member: MemberId, device: DeviceId, now: Stamp) -> bool {
    let all = Which::AllBut { member, device };
    let by = Actor::Device { device, member };
    !log.devices_hit_by(&all, &by, now).is_empty()
}

/// The message with which devices go takes the lock and the next key, and nothing beside them. The servers do that one at once, also when they are busy.
/// They refuse it with a key alone, and a new paper has to go through the message for the whole log.
const fn sends(paper: HerPaper, others: OldDevices, takes_one_out: bool) -> Sends {
    match (paper, others) {
        (HerPaper::Stays, OldDevices::Out { .. }) if takes_one_out => Sends::Away,
        (HerPaper::Stays | HerPaper::New, OldDevices::Out { .. } | OldDevices::Stay) => Sends::New,
    }
}

#[cfg(test)]
#[path = "anew_test.rs"]
mod anew_test;
