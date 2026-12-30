//! Somebody comes back with her paper or with the cards of two people whom she trusts, because no device of hers is left.
//!
//! Example: Anna's only laptop burns on Monday. She buys a new one and gives it the text of her paper.
//!
//! | day | what the new laptop does |
//! |---|---|
//! | Monday | It draws its own keys, signs in with the code of the paper, takes the burnt laptop out and lets itself in. That entry waits for two days. |
//! | Tuesday | Asked again, it says until when it waits. If somebody else had found the paper, the second owner of the account would see his computer in the list, and could say no to it. |
//! | Wednesday | It signs in as itself. The code opens the key of Anna once more. The laptop makes her next key and a new paper, for the old ones were in the hands of whoever has the burnt laptop. Then it asks the storage which spaces are hers. |
//!
//! With two cards it is the same after two weeks. The cards go on to work afterwards, and the paper is a new one here too: nobody knows where the
//! old one is.
//!
//! She gives it the paper or the cards each time, because the code is written down nowhere. Its own keys are in the keychain from Monday on, before the
//! servers hear of them.

use std::{fmt, sync::Arc};

use azlin_client::{
    enroll::{
        ways_with, Cards, NewWays, NoEntry, NoKeys, NoPersonKey, OldDevices, OwnDevice, Paper,
        Renewed, WayBack, WayStanding, WithKey,
    },
    first::AccountAddress,
    signed_in::{read_team, TeamLog},
    Client, ClientVersion,
};
use azlin_keys::strong::{
    recovery::{WayForm, WayOwner, WayPublic},
    KeyBundle,
};
use azlin_seams::{Epoch, OsEntropy, Stamp};
use azlin_teamlog::{
    Actor, DeviceState, MemberKeyNow, PasskeyParty, TeamState, TrustedKeys, Which, Wipe,
};
use azlin_wire::verbs::{Adding, KeysOf, Reading, TeamChange, TeamLogAppend};
use azul_storage::runtime::block_on;

use super::{
    change::{may_be_there, Sends, LOOKS, LOOK_AGAIN, TRIES},
    fault::{Fault, NotByPaper},
    folder::{here, AccountFolder, Here},
    new_ways::{printed_paper, Counts},
    sign_up::wall_clock,
    this_device::ThisDevice,
    voice::{renew, Voice},
};

/// What somebody has left when every device of hers is gone.
#[derive(Clone, Copy, Debug)]
pub enum StillHas<'a> {
    /// Her paper. The wait is two days.
    Paper(&'a Paper),
    /// The cards of two people whom she trusts. The wait is two weeks: two people can agree behind her back.
    Cards(&'a Cards),
}

impl StillHas<'_> {
    /// The account, and one server of its storage.
    #[must_use]
    pub const fn address(&self) -> AccountAddress {
        match self {
            StillHas::Paper(paper) => paper.address,
            StillHas::Cards(cards) => cards.address,
        }
    }

    pub(super) const fn owner(&self) -> WayOwner {
        match self {
            StillHas::Paper(paper) => paper.owner(),
            StillHas::Cards(cards) => cards.owner(),
        }
    }

    /// The keys. That takes a second and half a gigabyte of memory: whoever guesses codes pays it for each guess.
    pub(super) fn way(&self, now: Stamp) -> Result<WayBack, NoKeys> {
        let (owner, form) = (self.owner(), WayForm::One);
        match self {
            StillHas::Paper(paper) => WayBack::by_code(&owner, &paper.code, form, now),
            StillHas::Cards(cards) => WayBack::by_contacts(&owner, &cards.secret, form, now),
        }
    }
}

/// A computer whose person has nothing but the paper or the cards.
///
/// 1. [`ComingBack::begin`] with the text of the paper or of the cards.
/// 2. [`ComingBack::comes`]. After the wait the same two again.
pub struct ComingBack {
    folder: AccountFolder,
    address: AccountAddress,
    owner: WayOwner,
    way: WayBack,
    client: Arc<Client>,
    version: ClientVersion,
}

impl fmt::Debug for ComingBack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ComingBack({})", self.address.account)
    }
}

/// How far somebody has come.
#[derive(Debug)]
pub enum CameBack {
    /// The account has this computer in its list, and it counts from this time on. Whoever comes back does the same again then.
    Waits { until: Option<Stamp> },
    /// This computer is in the account.
    In(Returned),
}

/// Somebody who is back.
#[derive(Debug)]
pub struct Returned {
    pub device: ThisDevice,
    pub paper: PaperNow,
}

/// Which paper brings the person back the next time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaperNow {
    /// The one that was printed last. This program did not reach its end the time before, and the new paper counted already.
    PrintedLast,
    /// The new one. When it counts, the old one is worth nothing any more. Until then she keeps both.
    New(Counts),
}

/// Where this computer stands by the team log.
enum Stands {
    NotThere,
    Waits { until: Stamp },
    Counts,
}

impl ComingBack {
    /// Makes the keys out of the code or the secret of the cards.
    ///
    /// `client` was started in the folder of `folder` ([`client_folder`](super::client_folder)) for the storage that `has` names.
    ///
    /// # Errors
    ///
    /// [`Fault::HasAccount`]: the folder belongs to somebody already.
    pub fn begin(
        folder: &AccountFolder,
        has: StillHas<'_>,
        client: Arc<Client>,
        version: ClientVersion,
    ) -> Result<ComingBack, Fault> {
        let address = has.address();
        match here(folder)? {
            Here::Nobody => {}
            Here::Back(there) if there.account == address.account => {}
            Here::Back(_) | Here::Opening(_) | Here::Coming(_) | Here::LetIn(_) | Here::In(_) => {
                return Err(Fault::HasAccount)
            }
        }
        Ok(ComingBack {
            folder: folder.clone(),
            address,
            owner: has.owner(),
            way: has.way(wall_clock())?,
            client,
            version,
        })
    }

    /// Goes as far as it can today: lets this computer in, says until when it waits, or ends the wait.
    ///
    /// Every other device of the person is out from today on, and `wipe` says whether it deletes its files when it hears of it. Whoever still
    /// has one that she uses lets the new computer in with that one, and needs no paper. As long as a device with her key is there, a new
    /// paper would have to wait for a month: the one who makes it could be somebody with a stolen laptop.
    ///
    /// After the wait this computer makes her next key, because whoever has the old devices can have the old one, and a new paper with it.
    /// `print` gets the text of that paper before anything is sent, and it has written it down when it returns: from the next moment on it is
    /// the paper that counts.
    ///
    /// # Errors
    ///
    /// [`Fault::Paper`] when the paper or the cards bring nobody in. After every other fault the same can be done again.
    pub fn comes(
        &self,
        wipe: Wipe,
        print: impl FnOnce(&str) -> Result<(), Fault>,
    ) -> Result<CameBack, Fault> {
        if let Here::Back(_) = here(&self.folder)? {
            let device = self.as_itself()?;
            match device.renew() {
                Ok(()) => return Ok(CameBack::In(self.is_back(device, print)?)),
                Err(Fault::Waits { until }) => return Ok(CameBack::Waits { until }),
                // The entry never came to the servers, or somebody has said no. That stands in the log, and the paper can read it.
                Err(Fault::SignedOut(_)) => {}
                Err(why) => return Err(why),
            }
        }
        match self.lets_itself_in(wipe) {
            Ok(Stands::Waits { until }) => Ok(CameBack::Waits { until: Some(until) }),
            // The server that was asked first was behind the others.
            Ok(Stands::Counts) => {
                let device = self.as_itself()?;
                device.renew()?;
                Ok(CameBack::In(self.is_back(device, print)?))
            }
            Ok(Stands::NotThere) => Err(Fault::TooManyTries),
            // This computer is not in the log and does not come in with these keys, so the folder is free for the next try and for another account.
            Err(no @ Fault::Paper(NotByPaper::SaidNo | NotByPaper::Barred { .. })) => {
                self.folder.forgets_back(&self.address)?;
                Err(no)
            }
            Err(why) => Err(why),
        }
    }

    /// This computer with its own keys, which it has since the first day.
    fn as_itself(&self) -> Result<ThisDevice, Fault> {
        let own = self.folder.own_device(&self.address)?;
        let client = Arc::clone(&self.client);
        ThisDevice::of(&self.folder, self.address, client, self.version, own)
    }

    /// Signs in with the paper or the cards and adds this computer to the team log, when it does not stand there yet.
    fn lets_itself_in(&self, wipe: Wipe) -> Result<Stands, Fault> {
        let voice = Arc::new(Voice::by_paper(&self.way, self.version)?);
        let speaks = Arc::clone(&voice) as Arc<dyn azlin_client::Account>;
        self.client.sign_in(speaks);
        match renew(&self.client, &voice) {
            // The servers say no more than that, so nobody learns from them whether there is such a paper.
            Err(Fault::SignedOut(_)) => return Err(Fault::Paper(NotByPaper::NotKnown)),
            done => done?,
        }
        let trusted = TrustedKeys::none().with_passkeys_of(PasskeyParty::of_our_apps());
        let mut log = TeamLog::new(self.way.account(), trusted);
        let mut now = self.reads(&mut log)?;
        match self.way.standing(&log.at(now)) {
            WayStanding::Counts => {}
            WayStanding::Waits { until } => return Err(Fault::Paper(NotByPaper::TooNew { until })),
            WayStanding::NotKnown => return Err(Fault::Paper(NotByPaper::NotKnown)),
        }
        // Written down before they are sent, so after a lost answer the same computer goes on.
        let draw = || Ok(OwnDevice::draw(&mut OsEntropy)?);
        let own = self.folder.begin_back(&self.address, draw)?;
        for _ in 0..TRIES {
            match stands(&log, now, &own)? {
                // Asked here and not before: somebody whose computer was stopped hears that first, and forgets its keys.
                Stands::NotThere => {
                    if let Some(until) = self.way.barred_until(&log.at(now), now) {
                        return Err(Fault::Paper(NotByPaper::Barred { until }));
                    }
                }
                there @ (Stands::Waits { .. } | Stands::Counts) => return Ok(there),
            }
            let ask = TeamLogAppend {
                adding: Adding::Recovering,
            };
            let team = log.at(now);
            let old = old_devices(&self.way, &team, wipe, now);
            let change = self.way.bring_in(&team, &own, old, now, &mut OsEntropy)?;
            match block_on(self.client.add_to_team(ask, &change))? {
                Ok(_) => return self.reads_back(&mut log, &own),
                Err(why) if may_be_there(&why) => {}
                Err(why) => return Err(why.into()),
            }
            now = self.reads(&mut log)?;
        }
        stands(&log, now, &own)
    }

    /// Reads the team log on to its end. The answer is the time of the servers.
    fn reads(&self, log: &mut TeamLog) -> Result<Stamp, Fault> {
        block_on(read_team(&self.client, log, Reading::Recovering))??;
        Ok(block_on(self.client.time())???.time())
    }

    /// Waits until this computer stands in the log. A server can be a moment behind the one that took the entry.
    fn reads_back(&self, log: &mut TeamLog, own: &OwnDevice) -> Result<Stands, Fault> {
        for look in 1..=LOOKS {
            let now = self.reads(log)?;
            match stands(log, now, own)? {
                Stands::NotThere if look < LOOKS => std::thread::sleep(LOOK_AGAIN),
                Stands::NotThere => {}
                there @ (Stands::Waits { .. } | Stands::Counts) => return Ok(there),
            }
        }
        Err(Fault::NotConfirmed)
    }

    /// The wait is over, and the servers know this computer as itself.
    fn is_back(
        &self,
        device: ThisDevice,
        print: impl FnOnce(&str) -> Result<(), Fault>,
    ) -> Result<Returned, Fault> {
        let team = device.team()?;
        let now = device.now()?;
        let log = team.at(now);
        let paper = match log.member_key_now(&device.member(&log)?) {
            MemberKeyNow::Good { .. } => {
                let person = self.person(&device, &team, now)?;
                device.give_keys(&team, &person, now)?;
                PaperNow::PrintedLast
            }
            // The devices that went with the first step have the key of the person.
            MemberKeyNow::Due(_) => self.makes_the_next_key(&device, print)?,
            MemberKeyNow::NobodyThere => {
                return Err(Fault::NoPersonKey(NoPersonKey::Log(NoEntry::NotIn)))
            }
        };
        let spaces = match device.spaces_beside(&[]) {
            Ok(spaces) => spaces,
            Err(alarm) if alarm.is_alarm() => return Err(alarm),
            // `ThisDevice::first_space` asks again.
            Err(_the_storage_is_silent) => Vec::new(),
        };
        let own = (device.own(), self.owner.member);
        self.folder.is_in(self.address, own, spaces)?;
        Ok(Returned { device, paper })
    }

    /// The key of the person. As long as no envelope is for this computer, the one for the paper has it.
    fn person(
        &self,
        device: &ThisDevice,
        team: &TeamLog,
        now: Stamp,
    ) -> Result<Vec<KeyBundle>, Fault> {
        match device.person(team, now) {
            Err(Fault::NoPersonKey(NoPersonKey::NotGiven)) => {}
            done => return done,
        }
        let wraps = device.asked(|| {
            let mine = self.client.wrapped_keys(KeysOf::Owner, Epoch::FIRST);
            Ok(block_on(mine)??)
        })?;
        let key = self.way.person_key(&team.at(now), &wraps, now);
        Ok(vec![key.map_err(Fault::NoPersonKey)?])
    }

    fn makes_the_next_key(
        &self,
        device: &ThisDevice,
        print: impl FnOnce(&str) -> Result<(), Fault>,
    ) -> Result<PaperNow, Fault> {
        let way = printed_paper(&self.address, self.owner.member, device.now()?, print)?;
        let public = way.public()?;
        device.changes_with(
            Sends::New,
            |team, now| self.person(device, team, now),
            |inside, _team| Ok(next_key(inside, &public)?),
        )?;
        device.counts(&way).map(PaperNow::New)
    }
}

/// The next key of the person, with a new paper. The cards of the people whom she trusts stay good.
fn next_key(inside: &WithKey<'_>, paper: &WayPublic) -> Result<TeamChange, NoEntry> {
    let ways = ways_with(inside, std::slice::from_ref(paper))?;
    let next = Renewed::make(inside, NewWays::These(&ways), &mut OsEntropy)?;
    Ok(next.change().clone())
}

/// Every device of the person that the way may take out goes. When none is left the log takes no such order: she had signed all of them out before.
fn old_devices(way: &WayBack, team: &TeamState, wipe: Wipe, now: Stamp) -> OldDevices {
    let member = way.member();
    let by = Actor::Recovery {
        member,
        way: way.way(),
    };
    if team
        .devices_hit_by(&Which::All { member }, &by, now)
        .is_empty()
    {
        OldDevices::Stay
    } else {
        OldDevices::Out { wipe }
    }
}

/// Where the computer with these keys stands at `now`. No wait ends after the time at which the servers signed the log: since then somebody can
/// have said no.
fn stands(log: &TeamLog, now: Stamp, own: &OwnDevice) -> Result<Stands, Fault> {
    let known = log.signed().map_or(now, |signed| signed.min(now));
    let team = log.at(now);
    let Some(device) = team.device(&own.id()) else {
        return Ok(Stands::NotThere);
    };
    match device.state {
        DeviceState::Pending { hold_until } if hold_until > known => {
            Ok(Stands::Waits { until: hold_until })
        }
        DeviceState::Pending { .. } | DeviceState::Active => Ok(Stands::Counts),
        DeviceState::Revoked => Err(Fault::Paper(NotByPaper::SaidNo)),
    }
}

#[cfg(test)]
#[path = "way_back_test.rs"]
mod way_back_test;
