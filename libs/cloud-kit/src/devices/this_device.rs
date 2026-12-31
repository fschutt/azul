//! This computer, signed in to an account.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use azlin_client::{
    enroll::{NoEntry, NoKeys, NoPersonKey, OwnDevice},
    first::{AccountAddress, Way},
    new_keys::read_groups,
    signed_in::{
        read_guest_keys, read_guests, read_keys, read_person, read_space, read_team, List,
        MemberList, OpensWith, SpaceKeys, TeamLog, Who,
    },
    Client, ClientVersion, NoLink, NoTime, NotDone,
};
use azlin_contract::native::Status;
use azlin_keys::strong::KeyBundle;
use azlin_regbase::DocumentKey;
use azlin_seams::{AccountId, DeviceId, MemberId, SpaceId, Stamp};
use azlin_space_log::{Author, Position};
use azlin_teamlog::{PasskeyParty, TeamState, TrustedKeys};
use azlin_wire::verbs::Reading;
use azul_storage::{runtime::block_on, DriveError};

use super::{
    fault::Fault,
    folder::{client_folder, here, started, Account, AccountFolder, Here, Starts},
    join::has_waited,
    reads::SpaceReads,
    voice::{renew, Renews, Voice},
};
use crate::space::{self, SpaceDrive, SpaceParts, WeakDrive};

/// So long the lists of a space count without another question. An entry by somebody whom the lists do not know yet makes them old at once.
pub(super) const LISTS_LAST: Duration = Duration::from_secs(5 * 60);
/// Lists that were read so long ago are not asked for again. A thousand objects can name one key that is not there.
const JUST_READ: Duration = Duration::from_secs(3);

/// This computer, signed in to an account. A clone is the same one.
///
/// While it is open no other program of this computer can open the same folder.
#[derive(Clone)]
pub struct ThisDevice(Arc<Inner>);

struct Inner {
    folder: AccountFolder,
    address: AccountAddress,
    client: Arc<Client>,
    voice: Arc<Voice>,
    own: OwnDevice,
    version: ClientVersion,
    /// Held while the lists are read, so two parts of a program do not ask for the same thing at once.
    lists: Mutex<Lists>,
    drives: Mutex<OpenDrives>,
}

/// The drives that somebody uses now, each by its space and its folder.
type OpenDrives = BTreeMap<(SpaceId, PathBuf), Arc<Mutex<Option<WeakDrive>>>>;

struct Lists {
    team: TeamLog,
    spaces: BTreeMap<SpaceId, Arc<SpaceSeen>>,
}

/// The lists and the keys of one space, as they were read together.
#[derive(Debug)]
pub struct SpaceSeen {
    pub team: TeamLog,
    pub list: MemberList,
    pub keys: Arc<SpaceKeys>,
    at: Instant,
}

impl SpaceSeen {
    /// Who may write in the space, at `now`.
    ///
    /// # Errors
    ///
    /// The time of an order has come that waited, and the team log was not read far enough to say whether it counts.
    pub fn who(&self, now: Stamp) -> Result<Who, Fault> {
        who(&self.team, &self.list, now)
    }
}

pub(super) fn who(team: &TeamLog, list: &MemberList, now: Stamp) -> Result<Who, Fault> {
    Who::new(team, list, Arc::clone(list.restores()), now).map_err(|why| Fault::BadList {
        list: List::Space(list.space()),
        why,
    })
}

/// How new the lists have to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HowNew {
    /// Some minutes old at most.
    Minutes,
    /// Some seconds old at most.
    Now,
    /// Read again, because this computer has just changed them.
    Anew,
}

impl HowNew {
    const fn oldest(self) -> Duration {
        match self {
            HowNew::Minutes => LISTS_LAST,
            HowNew::Now => JUST_READ,
            HowNew::Anew => Duration::ZERO,
        }
    }
}

impl std::fmt::Debug for ThisDevice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ThisDevice({})", self.0.own.id())
    }
}

impl ThisDevice {
    /// Opens the account of this folder and signs in.
    ///
    /// # Errors
    ///
    /// [`Fault::NoAccount`], [`Fault::HalfOpened`], [`Fault::InUse`], [`Fault::SignedOut`], or no server answers and the last credential has
    /// run out.
    pub fn open(folder: &AccountFolder, starts: &Starts) -> Result<ThisDevice, Fault> {
        let address = match here(folder)? {
            Here::Nobody => return Err(Fault::NoAccount),
            Here::Opening(_) | Here::Coming(_) | Here::Back(_) => return Err(Fault::HalfOpened),
            Here::LetIn(address) => return has_waited(folder, &address, starts),
            Here::In(account) => account.address,
        };
        let device = ThisDevice::start(folder, &address, starts)?;
        match device.ready() {
            Ok(()) => Ok(device),
            Err(why) => {
                // So that the folder is free again when the program tells the person about it.
                device.stop();
                Err(why)
            }
        }
    }

    /// Starts the client of the account of this folder, and signs in later.
    pub(super) fn start(
        folder: &AccountFolder,
        address: &AccountAddress,
        starts: &Starts,
    ) -> Result<ThisDevice, Fault> {
        let own = folder.own_device(address)?;
        let settings = starts(client_folder(folder), Way::by_text(&address.storage));
        let version = settings.version;
        let client = started(folder, settings)?;
        let device = ThisDevice::of(folder, *address, Arc::clone(&client), version, own);
        if device.is_err() {
            // So that the folder is free again.
            // drop: without a runtime there is no client that could be running
            drop(block_on(client.stop()));
        }
        device
    }

    /// The same with a client that is there already. It asks no server.
    pub(super) fn of(
        folder: &AccountFolder,
        address: AccountAddress,
        client: Arc<Client>,
        version: ClientVersion,
        own: OwnDevice,
    ) -> Result<ThisDevice, Fault> {
        let account = AccountId::from_bytes(*address.account.bytes());
        let voice = Arc::new(Voice::new(folder, account, &own, version)?);
        client.sign_in(Arc::clone(&voice) as Arc<dyn azlin_client::Account>);
        // Without this the log ends for this computer at the first order that somebody confirmed with a passkey.
        let trusted = TrustedKeys::none().with_passkeys_of(PasskeyParty::of_our_apps());
        Ok(ThisDevice(Arc::new(Inner {
            folder: folder.clone(),
            address,
            client,
            voice,
            own,
            version,
            lists: Mutex::new(Lists {
                team: TeamLog::new(account, trusted),
                spaces: BTreeMap::new(),
            }),
            drives: Mutex::default(),
        })))
    }

    /// The client of the storage. It speaks for this computer.
    #[must_use]
    pub fn client(&self) -> &Arc<Client> {
        &self.0.client
    }

    /// The line of the storage with the number of the account. A new computer that has been let in gets it.
    #[must_use]
    pub fn address(&self) -> &AccountAddress {
        &self.0.address
    }

    #[must_use]
    pub fn account(&self) -> AccountId {
        AccountId::from_bytes(*self.0.address.account.bytes())
    }

    #[must_use]
    pub fn id(&self) -> DeviceId {
        self.0.own.id()
    }

    /// The version of this program.
    pub(super) fn version(&self) -> ClientVersion {
        self.0.version
    }

    /// The spaces whose drive this computer can open, the first one of the account first.
    ///
    /// # Errors
    ///
    /// The folder cannot be read.
    pub fn spaces(&self) -> Result<Vec<SpaceId>, Fault> {
        match here(&self.0.folder)? {
            Here::In(Account { spaces, .. }) => Ok(spaces),
            Here::Nobody | Here::Opening(_) | Here::Coming(_) | Here::LetIn(_) | Here::Back(_) => {
                Err(Fault::NoAccount)
            }
        }
    }

    /// A folder of this computer for this space alone, for [`ThisDevice::drive`].
    #[must_use]
    pub fn folder_of(&self, space: SpaceId) -> PathBuf {
        self.0.folder.space(space)
    }

    /// Asks for the next credential when it is time. A program that runs all day calls this before each round of its work.
    ///
    /// # Errors
    ///
    /// [`Fault::SignedOut`], or the credential has run out and nobody gives a new one.
    pub fn ready(&self) -> Result<(), Fault> {
        match self.0.voice.renews() {
            Renews::Later => Ok(()),
            Renews::First => self.renew(),
            Renews::Soon => match self.renew() {
                // The one that is here still counts, and the next call asks again.
                Err(Fault::NoAnswer(_) | Fault::Busy) => Ok(()),
                done => done,
            },
        }
    }

    /// Asks for a new credential now. That is also how a program finds out why a server refuses something: a computer that was taken out hears
    /// [`Fault::SignedOut`] here.
    ///
    /// # Errors
    ///
    /// There is no new one.
    pub fn renew(&self) -> Result<(), Fault> {
        renew(&self.0.client, &self.0.voice)
    }

    /// Opens the drive of a space. `device_name` stands in the names of conflict copies, and `folder` is a folder for this space alone
    /// ([`ThisDevice::folder_of`]); without one everything is read anew, for a program that reads one file and ends.
    ///
    /// While somebody uses the drive of a folder, the next caller gets the same one. Two of them would write their notes over each other.
    ///
    /// # Errors
    ///
    /// The lists or the keys of the space could not be read.
    pub fn drive(
        &self,
        space: SpaceId,
        device_name: &str,
        folder: Option<PathBuf>,
    ) -> Result<SpaceDrive, DriveError> {
        let Some(folder) = folder else {
            return self.new_drive(space, device_name, None);
        };
        // Each entry is written in one step, so all are good after a panic.
        let mut drives = (self.0.drives.lock()).unwrap_or_else(PoisonError::into_inner);
        let place = Arc::clone(drives.entry((space, folder.clone())).or_default());
        drop(drives);
        // Held while this one opens, so no other thread opens it too. The other drives do not wait for it: a server can take a minute to answer.
        let mut open = place.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(drive) = open.as_ref().and_then(WeakDrive::upgrade) {
            return Ok(drive);
        }
        let drive = self.new_drive(space, device_name, Some(folder))?;
        *open = Some(drive.weak());
        Ok(drive)
    }

    fn new_drive(
        &self,
        space: SpaceId,
        device_name: &str,
        folder: Option<PathBuf>,
    ) -> Result<SpaceDrive, DriveError> {
        let reads = Arc::new(SpaceReads::new(self.clone(), space));
        space::open(SpaceParts {
            client: Arc::clone(&self.0.client),
            space,
            signer: Arc::clone(self.signer()),
            lists: Arc::clone(&reads) as Arc<dyn space::Lists>,
            keys: reads,
            device_name: device_name.to_string(),
            folder,
        })
    }

    /// The signed lists of a space, as its drive asks for them: who may write there, who this computer is there, and how far it has read them. It
    /// is for a program that moves the head of a space without a drive.
    #[must_use]
    pub fn lists_of(&self, space: SpaceId) -> Arc<dyn space::Lists> {
        Arc::new(SpaceReads::new(self.clone(), space))
    }

    /// What this computer shows a server on a new connection. [`ThisDevice::client`] uses it already.
    #[must_use]
    pub fn introduces(&self) -> Arc<dyn azlin_client::Account> {
        Arc::clone(&self.0.voice) as Arc<dyn azlin_client::Account>
    }

    pub(super) fn voice(&self) -> &Voice {
        &self.0.voice
    }

    /// Says goodbye to the servers. The folder is free for another program afterwards.
    pub fn stop(&self) {
        // drop: without a runtime there is no client that could be running
        drop(block_on(self.0.client.stop()));
    }

    pub(super) fn own(&self) -> &OwnDevice {
        &self.0.own
    }

    pub(super) fn folder(&self) -> &AccountFolder {
        &self.0.folder
    }

    /// The key with which this computer signs entries of a drive and of the logs in it.
    #[must_use]
    pub fn signer(&self) -> &Arc<DocumentKey> {
        self.0.voice.key()
    }

    /// The time of the servers, by their signature.
    ///
    /// # Errors
    ///
    /// No server gives one.
    pub fn now(&self) -> Result<Stamp, Fault> {
        if let Some(now) = self.0.client.known_time() {
            return Ok(now.time());
        }
        match block_on(self.0.client.time())?? {
            Err(NoTime::OtherKey) => {
                self.renew()?;
                Ok(block_on(self.0.client.time())???.time())
            }
            said => Ok(said?.time()),
        }
    }

    /// Does something that asks the servers. When they refuse it, this computer asks for a new credential: either it was taken out, and then
    /// that is the answer, or it has a new one, and then the question goes out once more.
    ///
    /// # Errors
    ///
    /// Those of `ask`, or [`Fault::SignedOut`].
    pub fn asked<T>(&self, mut ask: impl FnMut() -> Result<T, Fault>) -> Result<T, Fault> {
        match ask() {
            Err(Fault::NoAnswer(why)) if refuses_this_device(&why) => {
                self.renew()?;
                ask()
            }
            done => done,
        }
    }

    fn lists(&self) -> MutexGuard<'_, Lists> {
        // The lists are changed only when a whole one was read and checked, so they are good after a panic too.
        self.0.lists.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The lists and the keys of a space as they were read last. It asks nobody.
    pub(super) fn space_as_read(&self, space: SpaceId) -> Option<Arc<SpaceSeen>> {
        self.lists().spaces.get(&space).cloned()
    }

    /// The team log as far as it was read. It asks nobody.
    pub(super) fn team_as_read(&self) -> TeamLog {
        self.lists().team.clone()
    }

    /// The team log, read on to its end.
    pub(super) fn team(&self) -> Result<TeamLog, Fault> {
        let mut lists = self.lists();
        self.read_team(&mut lists.team)?;
        Ok(lists.team.clone())
    }

    fn read_team(&self, team: &mut TeamLog) -> Result<(), Fault> {
        self.asked(|| Ok(block_on(read_team(&self.0.client, team, Reading::Member))??))
    }

    /// The keys of the person of this computer, the newest first.
    pub(super) fn person(&self, team: &TeamLog, now: Stamp) -> Result<Vec<KeyBundle>, Fault> {
        let keys = self.asked(|| {
            Ok(block_on(read_person(
                &self.0.client,
                team,
                &self.0.own,
                now,
            ))??)
        })?;
        if let Some(newest) = keys.first() {
            // drop: the next reading writes it, and without it a computer that is taken out keeps what it could not send
            drop(self.0.folder.keeps_person_key(newest));
        }
        Ok(keys)
    }

    /// What this person opens keys with: her own keys and those of her groups. Somebody can be in a space only by a group, and then the key of the
    /// space is sealed to the key of the group.
    pub(super) fn opens(&self, team: &TeamLog, now: Stamp) -> Result<OpensWith, Fault> {
        self.opens_with(team, &self.person(team, now)?, now)
    }

    /// The same with these keys of the person, the newest first.
    pub(super) fn opens_with(
        &self,
        team: &TeamLog,
        person: &[KeyBundle],
        now: Stamp,
    ) -> Result<OpensWith, Fault> {
        let member = self.member(&team.at(now))?;
        self.asked(|| {
            let own = OpensWith::new(member, person).map_err(NoKeys::from)?;
            Ok(block_on(read_groups(&self.0.client, team, own, now))??)
        })
    }

    /// The person of this computer.
    pub(super) fn member(&self, team: &TeamState) -> Result<MemberId, Fault> {
        let device = team.device(&self.0.own.id());
        let member = device.map(|device| device.member);
        member.ok_or(Fault::NoPersonKey(NoPersonKey::Log(NoEntry::NotIn)))
    }

    /// The lists and the keys of a space.
    ///
    /// # Errors
    ///
    /// They cannot be read, or this computer does not go by what a server has shown.
    pub fn space(&self, space: SpaceId, how: HowNew) -> Result<Arc<SpaceSeen>, Fault> {
        let mut lists = self.lists();
        let known = lists.spaces.get(&space).cloned();
        if let Some(seen) = known
            .as_ref()
            .filter(|seen| seen.at.elapsed() < how.oldest())
        {
            return Ok(Arc::clone(seen));
        }
        self.read_team(&mut lists.team)?;
        let mut list = match &known {
            Some(seen) => seen.list.clone(),
            None => MemberList::new(space, &lists.team),
        };
        let team = &mut lists.team;
        self.asked(|| Ok(block_on(read_space(&self.0.client, &mut list, team))??))?;
        let now = self.now()?;
        let person = self.person(&lists.team, now)?;
        let opens = self.opens_with(&lists.team, &person, now)?;
        let who = who(&lists.team, &list, now)?;
        let keys = self.asked(|| Ok(block_on(read_keys(&self.0.client, &who, &opens))??))?;
        // drop: a phone without the key waits a little longer, and the next reading or another computer gives it one
        drop(self.give_keys(&lists.team, &person, now));
        let seen = Arc::new(SpaceSeen {
            team: lists.team.clone(),
            list,
            keys: Arc::new(keys),
            at: Instant::now(),
        });
        lists.spaces.insert(space, Arc::clone(&seen));
        Ok(seen)
    }

    /// Asks the servers about these authors of another account, and gives the lists that know what was shown of them.
    ///
    /// # Errors
    ///
    /// No server answers, one of them shows what cannot be right, or this computer was taken out. What was shown before that stays known.
    pub(super) fn guests(
        &self,
        seen: &Arc<SpaceSeen>,
        authors: &[(Author, Position)],
    ) -> Result<Arc<SpaceSeen>, Fault> {
        let (client, now) = (&self.0.client, self.now()?);
        self.hears_of_guests(seen, |team, list| {
            let mut who = who(team, list, now)?;
            Ok(block_on(read_guests(client, list, &mut who, authors))??)
        })
    }

    /// Asks the servers for the newest keys of the guests of this space, before somebody makes the next key of it. The lists that it gives say to
    /// which key something may be sealed for each of them (`Who::key_of_guest`).
    ///
    /// # Errors
    ///
    /// As for every question about guests: no server answers, one of them shows what cannot be right, or this computer was taken out.
    pub fn guest_keys(&self, seen: &Arc<SpaceSeen>) -> Result<Arc<SpaceSeen>, Fault> {
        let (client, now) = (&self.0.client, self.now()?);
        self.hears_of_guests(seen, |_, list| {
            Ok(block_on(read_guest_keys(client, list, now))??)
        })
    }

    /// Does something that asks the servers about guests, and keeps what they have shown, also when a later question had no answer.
    fn hears_of_guests(
        &self,
        seen: &Arc<SpaceSeen>,
        mut ask: impl FnMut(&TeamLog, &mut MemberList) -> Result<(), Fault>,
    ) -> Result<Arc<SpaceSeen>, Fault> {
        let space = seen.list.space();
        let mut lists = self.lists();
        // Another part of the program may have read them once more since.
        let before = Arc::clone(lists.spaces.get(&space).unwrap_or(seen));
        let mut list = before.list.clone();
        let asked = self.asked(|| ask(&before.team, &mut list));
        let seen = Arc::new(SpaceSeen {
            team: before.team.clone(),
            list,
            keys: Arc::clone(&before.keys),
            at: before.at,
        });
        lists.spaces.insert(space, Arc::clone(&seen));
        asked.map(|()| seen)
    }
}

/// Whether a server refused because of who asks. A refusal for another reason, for example a full account, says nothing about this computer.
fn refuses_this_device(why: &NotDone) -> bool {
    let status = match why {
        NotDone::Refused(why) | NotDone::NoNode(NoLink::Refused(why)) => why.to_ask_next().status(),
        NotDone::NoNode(NoLink::TurnedAway(status)) => *status,
        // The credential ran out between two questions.
        NotDone::NoNode(NoLink::NoCredential) | NotDone::NoRightAnyMore => return true,
        NotDone::NoNode(
            NoLink::NoneKnown
            | NoLink::OtherNode
            | NoLink::NoProof(_)
            | NoLink::Silent
            | NoLink::Full
            | NoLink::OtherVersion
            | NoLink::Ended
            | NoLink::Network(_)
            | NoLink::BadAddress,
        )
        | NotDone::Later { .. }
        | NotDone::NoAnswer(_)
        | NotDone::Unknown(_)
        | NotDone::Map(_)
        | NotDone::NoMapYet
        | NotDone::NoWord(_)
        | NotDone::Stopped
        | NotDone::Disk(_) => return false,
    };
    matches!(status, Status::Revoked | Status::Forbidden | Status::Locked)
}
