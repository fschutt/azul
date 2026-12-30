//! Somebody comes back with the paper, because no device of hers is left.
//!
//! Example: Anna's only laptop burns on Monday. She buys a new one and gives it the text of her paper.
//!
//! | day | what the new laptop does |
//! |---|---|
//! | Monday | It draws its own keys, signs in with the code of the paper, and lets itself in. The entry waits for two days. |
//! | Tuesday | Asked again, it says until when it waits. If somebody else had found the paper, Anna would see his computer in the list of her other devices, and the second owner of the account could say no to it. |
//! | Wednesday | It signs in as itself. The code opens the key of Anna once more, and the laptop keeps that key for itself. Then it asks the storage which spaces are hers. |
//!
//! She gives it the paper each time, because the code is written down nowhere. Its own keys are in the keychain from Monday on, before the
//! servers hear of them.

use std::{fmt, sync::Arc};

use azlin_client::{
    enroll::{
        paper_text, NewWays, NoEntry, NoKeys, NoPersonKey, OldDevices, OwnDevice, Paper, Renewed,
        WayBack, WayStanding,
    },
    first::AccountAddress,
    signed_in::{read_team, TeamLog},
    Client, ClientVersion,
};
use azlin_keys::strong::{
    recovery::{StrongCode, WayForm, WayOwner},
    KeyBundle,
};
use azlin_seams::{Epoch, OsEntropy, Stamp};
use azlin_teamlog::{DeviceState, MemberKeyNow, TrustedKeys};
use azlin_wire::verbs::{Adding, KeysOf, Reading, TeamLogAppend};
use azul_storage::runtime::block_on;

use super::{
    change::{may_be_there, Sends, LOOKS, LOOK_AGAIN, TRIES},
    fault::{Fault, NotByPaper},
    folder::{here, AccountFolder, Here},
    sign_up::wall_clock,
    this_device::ThisDevice,
    voice::{renew, Voice},
};

/// A computer whose person has nothing but the paper.
///
/// 1. [`ComingBack::begin`] with the text of the paper.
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
    /// The one that she has just used.
    Same,
    /// The new one. The old one is worth nothing any more.
    New,
    /// The new one from this time on. Until then she keeps both.
    NewFrom(Stamp),
}

/// Where this computer stands by the team log.
enum Stands {
    NotThere,
    Waits { until: Stamp },
    Counts,
}

impl ComingBack {
    /// Makes the keys out of the code. That takes a second and half a gigabyte of memory: whoever guesses codes pays it for each guess.
    ///
    /// `client` was started in the folder of `folder` ([`client_folder`](super::client_folder)) for the storage that the paper names.
    ///
    /// # Errors
    ///
    /// [`Fault::HasAccount`]: the folder belongs to somebody already.
    pub fn begin(
        folder: &AccountFolder,
        paper: &Paper,
        client: Arc<Client>,
        version: ClientVersion,
    ) -> Result<ComingBack, Fault> {
        match here(folder)? {
            Here::Nobody => {}
            Here::Back(there) if there.account == paper.address.account => {}
            Here::Back(_) | Here::Opening(_) | Here::Coming(_) | Here::In(_) => {
                return Err(Fault::HasAccount)
            }
        }
        let owner = paper.owner();
        Ok(ComingBack {
            folder: folder.clone(),
            address: paper.address,
            owner,
            way: WayBack::by_code(&owner, &paper.code, WayForm::One, wall_clock())?,
            client,
            version,
        })
    }

    /// Goes as far as it can today: lets this computer in, says until when it waits, or ends the wait.
    ///
    /// With [`OldDevices::Out`] every other device of the person is out from today on. That is for a stolen one. This computer then makes her
    /// next key after the wait, because the thief can have the old one, and a new paper with it. `print` gets the text of that paper before
    /// anything is sent, and it has written it down when it returns: from the next moment on it is the paper that counts.
    ///
    /// # Errors
    ///
    /// [`Fault::Paper`] when the paper brings nobody in. After every other fault the same can be done again.
    pub fn comes(
        &self,
        old: OldDevices,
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
        match self.lets_itself_in(old) {
            Ok(Stands::Waits { until }) => Ok(CameBack::Waits { until: Some(until) }),
            // The server that was asked first was behind the others.
            Ok(Stands::Counts) => {
                let device = self.as_itself()?;
                device.renew()?;
                Ok(CameBack::In(self.is_back(device, print)?))
            }
            Ok(Stands::NotThere) => Err(Fault::TooManyTries),
            Err(no @ Fault::Paper(NotByPaper::SaidNo)) => {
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

    /// Signs in with the code and adds this computer to the team log, when it does not stand there yet.
    fn lets_itself_in(&self, old: OldDevices) -> Result<Stands, Fault> {
        let voice = Arc::new(Voice::by_paper(&self.way, self.version)?);
        let speaks = Arc::clone(&voice) as Arc<dyn azlin_client::Account>;
        self.client.sign_in(speaks);
        match renew(&self.client, &voice) {
            // The servers say no more than that, so nobody learns from them whether there is such a paper.
            Err(Fault::SignedOut(_)) => return Err(Fault::Paper(NotByPaper::NotKnown)),
            done => done?,
        }
        let mut log = TeamLog::new(self.way.account(), TrustedKeys::none());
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
                Stands::NotThere => {}
                there @ (Stands::Waits { .. } | Stands::Counts) => return Ok(there),
            }
            let ask = TeamLogAppend {
                adding: Adding::Recovering,
            };
            let change = self
                .way
                .bring_in(&log.at(now), &own, old, now, &mut OsEntropy)?;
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
                PaperNow::Same
            }
            // Somebody who is out has the key of the person.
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
        self.folder.is_in(self.address, device.own(), spaces)?;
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
        let code = StrongCode::generate(&mut OsEntropy).map_err(NoKeys::from)?;
        let way = WayBack::by_code(&self.owner, &code, WayForm::One, device.now()?)?;
        let ways = [way.public()?];
        print(&paper_text(&self.address, &self.owner.member, &code))?;
        device.changes_with(
            Sends::New,
            |team, now| self.person(device, team, now),
            |inside, _team| {
                let next = Renewed::make(inside, NewWays::These(&ways), &mut OsEntropy)?;
                Ok(next.change().clone())
            },
        )?;
        match way.standing(&device.team()?.at(device.now()?)) {
            WayStanding::Counts => Ok(PaperNow::New),
            WayStanding::Waits { until } => Ok(PaperNow::NewFrom(until)),
            WayStanding::NotKnown => Err(Fault::NotConfirmed),
        }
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
