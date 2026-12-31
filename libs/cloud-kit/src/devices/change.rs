//! Another computer of the person comes into the account, or goes.
//!
//! Each change is one or more signed entries of the team log. This computer signs them behind the last entry that it has read. When somebody
//! else was faster, it reads on and signs anew. "Done" is said when the entry stands in the log that this computer has read and checked, and
//! not when a server says so: one that was broken into could say "the phone is locked" and do nothing.

use std::{collections::BTreeSet, time::Duration};

use azlin_client::{
    enroll::{
        lock_without_new_key, missing_wraps, shown, DeviceNote, Inside, NoEntry, NoPersonKey,
        Shown, SpaceNote, TakeOut, Vouched, Whom, WithKey,
    },
    new_keys::names::Names,
    signed_in::{Remembered, TeamLog},
    Client, NotDone,
};
use azlin_contract::native::Status;
use azlin_keys::strong::KeyBundle;
use azlin_regbase::{DayStart, Place};
use azlin_seams::{DeviceId, Hash48, OsEntropy, Stamp};
use azlin_teamlog::{entry_hash, Actor, Op, TeamState, Wipe};
use azlin_wire::verbs::{Adding, EntryAdded, KeyOf, TeamChange, TeamLogAppend};
use azul_storage::runtime::block_on;

use super::{
    account_order::AccountOrder,
    fault::Fault,
    names::Called,
    own_spaces::OutOfSpace,
    people::Decided,
    this_device::{HowNew, ThisDevice},
};

/// How often a change is made anew when others are faster.
pub(super) const TRIES: usize = 4;
/// How often one change is sent when no answer comes. The servers take the same entry once.
const SENDS: usize = 3;
/// How often the log is read until the entry is in it, and how long between two times. A server can be a moment behind the one that took it.
pub(super) const LOOKS: usize = 10;
pub(super) const LOOK_AGAIN: Duration = Duration::from_millis(500);

/// One device of the person, as the signed log has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub device: DeviceId,
    pub called: Called,
    /// Whether it is this one.
    pub is_this: bool,
    /// When it came in.
    pub since: Stamp,
    /// It was let in, and it counts from this time on. Until then every other device can still take it out.
    pub waits_until: Option<Stamp>,
    /// The day on which it got a credential last. `None`: the servers did not say it.
    pub last_seen: Option<DayStart>,
    /// The last day on which two computers seem to have used its key. One of them may be a copy that somebody made. It may also be the same
    /// computer after its folder came back from a backup, so a person decides: he takes it out, and lets it in again when it is his.
    pub twice_on: Option<DayStart>,
}

/// What came of [`ThisDevice::take_out`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakenOut {
    /// The devices that are out now.
    pub devices: Vec<DeviceId>,
    pub key: NewKey,
    pub files: FilesThere,
}

/// What the devices that are out do with the files that lie on them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesThere {
    /// They stay there.
    Stay,
    /// Each device deletes them as soon as it reaches a server and reads the signed order.
    Go,
    /// The same, from this time on. Until then every device of the person that is still in, and everybody who stands above her, can stop it. The
    /// devices are out all the same.
    GoFrom(Stamp),
}

/// Whether the person has a new key that the devices which are out do not know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewKey {
    Made,
    /// The servers do not know the time now, for example because they reach no time server. The devices are out, and no server gives them anything.
    /// The first device of the person that is awake when the servers know the time again makes the key ([`ThisDevice::keep_keys`]).
    Later,
}

impl ThisDevice {
    /// The devices of the person, the oldest first. Those that were taken out are not in it.
    ///
    /// Which ones there are stands in the signed log. When each was seen last is the word of the servers, and it comes with a credential. So a
    /// program that has just started asks for a new one here.
    ///
    /// # Errors
    ///
    /// The log could not be read, or the servers do not take this computer any more.
    pub fn devices(&self) -> Result<Vec<Listed>, Fault> {
        if self.voice().seen().is_empty() {
            match self.renew() {
                // The list is good without the days.
                Ok(()) | Err(Fault::NoAnswer(_) | Fault::Busy) => {}
                Err(why) => return Err(why),
            }
        }
        let seen = self.voice().seen().clone();
        let days = |device: &DeviceId| seen.iter().find(|seen| seen.device == *device);
        let names = self.names_if_known()?;
        let now = self.now()?;
        let log = self.team()?.at(now);
        let member = self.member(&log)?;
        let mut listed: Vec<Listed> = log
            .devices_of(&member)
            .filter(|device| device.revoked_at.is_none())
            .map(|device| Listed {
                device: device.id,
                called: Called::by(names.device(&device.id), &device.id),
                is_this: device.id == self.id(),
                since: device.added_at,
                waits_until: device.hold.filter(|_| !device.state.is_active_at(now)),
                last_seen: days(&device.id).map(|seen| seen.last_seen),
                twice_on: days(&device.id).and_then(|seen| seen.twice_on),
            })
            .collect();
        listed.sort_by_key(|device| (device.since, device.device));
        Ok(listed)
    }

    /// Lets a new computer into the account of the person. Its code was read, and the person has said that both screens show the same words.
    /// When the answer is not [`Decided::NotSent`], the new computer has to get the line of the account ([`ThisDevice::address`]).
    ///
    /// Somebody who has set up a passkey lets a computer in only with it. This function asks for none, so a program with a window calls
    /// [`ThisDevice::orders`] with [`AccountOrder::LetIn`].
    ///
    /// The code can have the name of the new computer with it ([`Vouched::called`]), for example "Anna's phone". It cannot be changed later.
    ///
    /// The new computer also gets a note of what this one has seen: how long the lists are, and the newest state of each space. With it a
    /// server cannot show the new one an older state.
    ///
    /// # Errors
    ///
    /// The change was not made, or it cannot be found in the log ([`Fault::NotConfirmed`]).
    pub fn let_in(&self, code: &Vouched) -> Result<Decided, Fault> {
        self.unconfirmed(&AccountOrder::LetIn(code.clone()))
    }

    /// Takes devices of the person out, and gives her a new key that they do not get. The answer names the ones that are out now.
    ///
    /// The servers answer them with a refusal from this moment on. `wipe` says what they do with the files that lie on them. With [`Wipe::Erase`]
    /// they delete them a day later ([`FilesThere::GoFrom`]), because a thief with her phone could give the same order for her laptop.
    ///
    /// When the servers do not know the time, nobody can seal a new key. Then the devices go alone, and the key comes later ([`NewKey::Later`]).
    /// Their files stay, also with [`Wipe::Erase`]: no day can begin without a time, and a device that is out cannot be taken out once more. The
    /// lock comes first, and the answer says that the files stay.
    ///
    /// # Errors
    ///
    /// The change was not made, or it cannot be found in the log ([`Fault::NotConfirmed`]). A computer that was let in by a colleague and never
    /// got the key of the person cannot make the next one from it: [`Fault::NoPersonKey`].
    pub fn take_out(&self, whom: Whom, wipe: Wipe) -> Result<TakenOut, Fault> {
        let before = self.devices()?;
        let waited: Vec<Place> = erases_of(&self.team_as_read().at(self.now()?), self.id())
            .map(|(place, _)| place)
            .collect();
        let with_new_key = self.changes(Sends::Away, |inside, _team| {
            Ok(TakeOut::make(inside, whom, wipe, &mut OsEntropy)?
                .change()
                .clone())
        });
        let key = match with_new_key {
            Ok(()) => NewKey::Made,
            Err(Fault::NotOpened(NoEntry::LogOld)) => {
                self.changes_by(Sends::Away, |team| {
                    let inside = Inside::of(team, self.own(), self.now()?)?;
                    let locks = lock_without_new_key(&inside, whom, &mut OsEntropy)?;
                    Ok(Some(locks))
                })?;
                NewKey::Later
            }
            Err(why) => return Err(why),
        };
        let after: BTreeSet<DeviceId> =
            self.devices()?.iter().map(|listed| listed.device).collect();
        let gone = before.iter().map(|listed| listed.device);
        let log = self.team_as_read().at(self.now()?);
        let files = files_there(wipe, key, &waited, &log, self.id());
        Ok(TakenOut {
            devices: gone.filter(|device| !after.contains(device)).collect(),
            key,
            files,
        })
    }

    /// Seals the key of the person for those of her other devices that have none. One that had to wait gets it this way as soon as another one
    /// is awake.
    ///
    /// # Errors
    ///
    /// The servers did not say who has none, or did not take the keys.
    pub(super) fn give_keys(
        &self,
        team: &TeamLog,
        person: &[KeyBundle],
        now: Stamp,
    ) -> Result<(), Fault> {
        let log = team.at(now);
        let member = self.member(&log)?;
        let epoch = log.member(&member).ok_or(NoPersonKey::Log(NoEntry::NotIn));
        let epoch = epoch.map_err(Fault::NoPersonKey)?.key_epoch;
        let missing = block_on(self.client().missing_keys(KeyOf::Member { member }, epoch))??;
        let stored = BTreeSet::new();
        let inside = self.inside(team, person, &stored, now)?;
        // Whom the server names counts for nothing: the key is sealed only for devices that the log has.
        if let Some(wraps) = missing_wraps(&inside, missing.to_ask_next(), &mut OsEntropy)? {
            block_on(self.client().add_keys(&wraps))??;
        }
        Ok(())
    }

    pub(super) fn inside<'a>(
        &'a self,
        team: &TeamLog,
        person: &'a [KeyBundle],
        stored: &'a BTreeSet<azlin_keys::strong::person::WrapName>,
        now: Stamp,
    ) -> Result<WithKey<'a>, Fault> {
        let newest = person
            .first()
            .ok_or(Fault::NoPersonKey(NoPersonKey::NotGiven))?;
        Ok(WithKey::of(team, self.own(), newest, stored, now)?)
    }

    /// What this computer has seen of the storage.
    pub(super) fn note(&self, team: &TeamLog) -> Result<DeviceNote, Fault> {
        let mut spaces = Vec::new();
        for space in self.spaces()? {
            // The new computer gets the place that this one has seen. A server that shows it an older list gives the same alarm there.
            let as_seen = || -> Result<Option<Place>, Fault> {
                let seen = block_on(Remembered::members(self.client(), space))??;
                Ok(seen.map(|seen| seen.place))
            };
            let place = match self.space(space, HowNew::Now) {
                Ok(seen) => seen.list.place(),
                Err(Fault::NoAnswer(why @ NotDone::Refused(_))) if why.is_final() => {
                    match self.leaves_space(space)? {
                        // The new computer cannot read it either.
                        OutOfSpace::Shown => None,
                        OutOfSpace::NotShown => as_seen()?,
                    }
                }
                Err(alarm) if alarm.is_alarm() => as_seen()?,
                Err(why) => return Err(why),
            };
            // A space without a first entry is one that this computer has not finished.
            let Some(chain) = place else {
                continue;
            };
            let files = block_on(self.client().newest_seen(space))??;
            spaces.push(SpaceNote {
                space,
                chain,
                files,
            });
        }
        Ok(DeviceNote {
            team: team
                .place()
                .ok_or(Fault::NoPersonKey(NoPersonKey::Log(NoEntry::Empty)))?,
            spaces,
        })
    }

    /// Makes a change, sends it, and reads it back.
    pub(super) fn changes(
        &self,
        sends: Sends,
        make: impl Fn(&WithKey<'_>, &TeamLog) -> Result<TeamChange, Fault>,
    ) -> Result<(), Fault> {
        self.changes_with(sends, |team, now| self.person(team, now), make)
    }

    /// The same for a computer that has no envelope with the key of the person yet. `person` says how it gets the key.
    pub(super) fn changes_with(
        &self,
        sends: Sends,
        person: impl Fn(&TeamLog, Stamp) -> Result<Vec<KeyBundle>, Fault>,
        make: impl Fn(&WithKey<'_>, &TeamLog) -> Result<TeamChange, Fault>,
    ) -> Result<(), Fault> {
        self.changes_by(sends, |team| {
            let now = self.now()?;
            let (person, stored) = (person(team, now)?, BTreeSet::new());
            let names = match sends {
                Sends::New => self.names_if_known()?,
                // A name comes with somebody or something new.
                Sends::Away => Names::default(),
            };
            let inside = self.inside(team, &person, &stored, now)?;
            make(&inside.with_names(&names), team).map(Some)
        })
    }

    /// The core of it: signs behind what was just read, sends, and reads back. `signs` is called again when somebody else was faster. `None`: there is
    /// nothing left to do, for example because the other one has done the same.
    pub(super) fn changes_by(
        &self,
        sends: Sends,
        signs: impl Fn(&TeamLog) -> Result<Option<TeamChange>, Fault>,
    ) -> Result<(), Fault> {
        // Every entry that went out. The answer to one can be lost, and the server that is read next can be behind the one that has it.
        let mut sent = Vec::with_capacity(TRIES);
        let is_in = |team: &TeamLog, sent: &[Hash48]| sent.iter().any(|entry| team.has(entry));
        let mut last = Fault::TooManyTries;
        for _ in 0..TRIES {
            let team = self.team()?;
            if is_in(&team, &sent) {
                return Ok(());
            }
            let Some(change) = signs(&team)? else {
                return Ok(());
            };
            let mine = last_of(&change).ok_or(Fault::NotConfirmed)?;
            sent.push(mine);
            match self.send(sends, &change) {
                Ok(added) => return self.reads_back(&mine, &added),
                // Nobody knows whether this one is in, so nobody says that nothing was changed.
                Err(Fault::NoAnswer(why @ NotDone::Unknown(_))) => last = Fault::NoAnswer(why),
                Err(Fault::NoAnswer(why)) if may_be_there(&why) => {}
                Err(why) => return Err(why),
            }
        }
        if is_in(&self.team()?, &sent) {
            return Ok(());
        }
        Err(last)
    }

    pub(super) fn send(&self, sends: Sends, change: &TeamChange) -> Result<EntryAdded, Fault> {
        let mut again = 1;
        loop {
            let sent = self.asked(|| Ok(block_on(sends.send(self.client(), change))??));
            match sent {
                Err(Fault::NoAnswer(NotDone::Unknown(_))) if again < SENDS => again += 1,
                done => return done,
            }
        }
    }

    /// Waits until the entry stands in the log.
    fn reads_back(&self, mine: &Hash48, added: &EntryAdded) -> Result<(), Fault> {
        for look in 1..=LOOKS {
            let team = self.team()?;
            let restores = team.place().ok_or(Fault::NotConfirmed)?.restores;
            let said = Place {
                seq: added.seq,
                hash: added.hash,
                restores,
            };
            match shown(mine, &said, &team) {
                Shown::InTheLog => return Ok(()),
                Shown::NotThere => return Err(Fault::NotConfirmed),
                Shown::NotYet if look < LOOKS => std::thread::sleep(LOOK_AGAIN),
                Shown::NotYet => {}
            }
        }
        Err(Fault::NotConfirmed)
    }
}

/// Which question carries the change.
#[derive(Clone, Copy)]
pub(super) enum Sends {
    /// Something new comes into the log.
    New,
    /// Devices go. The servers do this at once, also when they are busy.
    Away,
}

impl Sends {
    async fn send(self, client: &Client, change: &TeamChange) -> Result<EntryAdded, NotDone> {
        let said = match self {
            Sends::New => {
                client
                    .add_to_team(
                        TeamLogAppend {
                            adding: Adding::Member,
                        },
                        change,
                    )
                    .await?
            }
            Sends::Away => client.remove_devices(change).await?,
        };
        Ok(said.to_check())
    }
}

/// What the devices that went do with their files. `waited` are the orders of this device that waited before.
pub(super) fn files_there(
    wipe: Wipe,
    key: NewKey,
    waited: &[Place],
    log: &TeamState,
    me: DeviceId,
) -> FilesThere {
    match (wipe, key) {
        (Wipe::Keep, NewKey::Made | NewKey::Later) | (Wipe::Erase, NewKey::Later) => {
            FilesThere::Stay
        }
        (Wipe::Erase, NewKey::Made) => erases_of(log, me)
            .find(|(place, _)| !waited.contains(place))
            .map_or(FilesThere::Go, |(_, from)| FilesThere::GoFrom(from)),
    }
}

/// The orders of this device to delete files on others that do not count yet, and from when on each does.
pub(super) fn erases_of(
    log: &TeamState,
    me: DeviceId,
) -> impl Iterator<Item = (Place, Stamp)> + '_ {
    log.waiting().filter_map(move |waiting| {
        let is_mine = match waiting.by {
            Actor::Device { device, .. } => device == me,
            Actor::Recovery { .. } | Actor::Delegate(_) | Actor::Payments => false,
        };
        let erases = matches!(
            waiting.order,
            Op::DeviceRemove {
                wipe: Wipe::Erase,
                ..
            }
        );
        (is_mine && erases).then_some((waiting.place, waiting.counts_from))
    })
}

/// Of several entries in one change the servers name the last one.
fn last_of(change: &TeamChange) -> Option<Hash48> {
    let last = change.entries.as_slice().last()?;
    Some(entry_hash(last.entry.as_bytes()))
}

/// The entry can be in the log although this answer came: the answer to the first sending was lost, or somebody else's entry stands at the
/// place, and then this one is made anew.
pub(super) fn may_be_there(why: &NotDone) -> bool {
    match why {
        NotDone::Unknown(_) => true,
        NotDone::Refused(why) => why.to_ask_next().status() == Status::Conflict,
        NotDone::NoNode(_)
        | NotDone::NoRightAnyMore
        | NotDone::Later { .. }
        | NotDone::NoAnswer(_)
        | NotDone::Map(_)
        | NotDone::NoMapYet
        | NotDone::NoWord(_)
        | NotDone::Stopped
        | NotDone::Disk(_) => false,
    }
}

#[cfg(test)]
#[path = "change_test.rs"]
mod change_test;
