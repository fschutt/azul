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
use azlin_teamlog::{TeamState, Wipe};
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MadeKey {
    /// She has a new key, and this computer has it. `paper`: from when on the new paper counts, or `None` when she keeps the one that she has. `files`:
    /// what the devices that went do with the files that lie on them.
    Made {
        paper: Option<Counts>,
        files: FilesThere,
    },
    /// The other devices are out, and no key was made: the servers do not know the time now, and without it nobody can say who may get one. The same
    /// call makes it later, with [`OldDevices::Stay`].
    OnlyLocked,
    /// Nothing was changed. A new key would close files that she can still open. A paper that was printed a moment ago is worth nothing.
    NotMade(WhoHasHerKey),
}

/// Where the key of a person is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhoHasHerKey {
    /// This computer has it by now. When another device has to go, [`ThisDevice::take_out`] does it.
    ThisComputer,
    /// Another device of hers is in the account, and gives it to this one as soon as she opens it once. When she does not have that one any more, the
    /// program asks again with [`OldDevices::Out`].
    AnotherOfHers,
    /// Her paper or the people whom she trusts bring another computer in. It has her key from this time on.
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
    /// Nothing is made while a device is there that can have her key. With [`OldDevices::Out`] all others go, also one that her paper brings in just now.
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
        let change =
            |team: &TeamLog, paper: Option<&WayPublic>| -> Result<Option<TeamChange>, Fault> {
                let now = self.now()?;
                let next = if self.has_her_key(team, now)? {
                    Err(WhoHasHerKey::ThisComputer)
                } else {
                    next_key(team, self.own(), others, paper, now)?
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
        let goes_with = sends(paper, others, has_others(&log, &member, self.id()));
        self.changes_by(goes_with, |team| change(team, public.as_ref()))?;
        if let Some(who) = somebody_has_it.get() {
            return Ok(MadeKey::NotMade(who));
        }
        let paper = way.map(|way| self.counts(&way)).transpose()?;
        let wipe = match others {
            OldDevices::Stay => Wipe::Keep,
            OldDevices::Out { wipe } => wipe,
        };
        let log = self.team_as_read().at(self.now()?);
        let files = files_there(wipe, NewKey::Made, &waited, &log, self.id());
        self.keeps_keys_if_it_can();
        Ok(MadeKey::Made { paper, files })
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

/// Whether the person has a device beside this one that is not out.
fn has_others(log: &TeamState, member: &MemberId, me: DeviceId) -> bool {
    let mut hers = log.devices_of(member);
    hers.any(|other| other.id != me && other.revoked_at.is_none())
}

/// The message with which devices go takes the lock and the next key, and nothing beside them. The servers do that one at once, also when they are busy.
/// A new paper has to go through the message for the whole log.
const fn sends(paper: HerPaper, others: OldDevices, has_others: bool) -> Sends {
    match (paper, others) {
        (HerPaper::Stays, OldDevices::Out { .. }) if has_others => Sends::Away,
        (HerPaper::Stays | HerPaper::New, OldDevices::Out { .. } | OldDevices::Stay) => Sends::New,
    }
}

#[cfg(test)]
#[path = "anew_test.rs"]
mod anew_test;
