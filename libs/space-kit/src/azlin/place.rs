//! A space on an Azlin storage, as this device sees it.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use azcloud_kit::{
    devices::{HowNew as Newer, SpaceSeen, ThisDevice},
    space::SpaceDrive,
};
use azlin_chain::{Home as ChainHome, Position, Restores};
use azlin_client::signed_in::{NoSpaceKey, Who};
use azlin_content::pack::SealKey;
use azlin_known::{Read, Why};
use azlin_regbase::{DocumentKey, EndOfList, FirstHad, Fits, LogName, Place, RecordPlace};
use azlin_seams::{Epoch, SpaceId, Stamp};
use azlin_space_log::{Author, Members, Position as At};
use azlin_spaces::{SpaceRole, TableName};
use azlin_sync_node::DeviceAuthor;
use azlin_wire::body::Body;
use azul_crypto::kdf::{blake3_derive_key, blake3_keyed};
use azul_storage::DriveError;

use super::{
    known::{end_at, fits_in_time, table_for, worse, Home, HowNew, Knows, Tables},
    log::AzlinLog,
    way::{OverClient, Way},
};
use crate::{
    space::Role,
    util::{corrupt, denied, invalid, Result},
};

/// For which use the key of the names is derived from the first key of the space.
const NAMES: &str = "azlin 2026-12 names of the logs in a space v1";
/// The longest name of a log, in bytes.
const NAME_MOST: usize = 255;

/// A space on an Azlin storage, for a program that keeps conversations or projects in it.
///
/// ```no_run
/// use azcloud_kit::devices::ThisDevice;
/// use azlin_space_kit::azlin::{AzlinSpace, Says};
///
/// fn say_hello(device: ThisDevice) -> Result<(), Box<dyn std::error::Error>> {
///     let space = device.spaces()?.first().copied().ok_or("there is no space")?;
///     let space = AzlinSpace::new(device, space, "Anna's laptop");
///     let talk = space.log("talk/holidays")?;
///     talk.post("Shall we go to the sea?")?;
///     for line in talk.look()?.lines {
///         match line.says {
///             Says::Text { text, .. } => println!("{text}"),
///             other => println!("({other:?})"),
///         }
///     }
///     Ok(())
/// }
/// ```
pub struct AzlinSpace {
    home: Arc<OnThisDevice>,
    /// What this device is called in the names of conflict copies.
    device_name: String,
    drive: Mutex<Option<SpaceDrive>>,
    /// Each log is open once, so two windows see the same own messages.
    logs: Mutex<BTreeMap<LogName, Arc<AzlinLog>>>,
}

impl AzlinSpace {
    /// Nothing is asked over the network.
    #[must_use]
    pub fn new(device: ThisDevice, space: SpaceId, device_name: &str) -> AzlinSpace {
        let way = OverClient::new(Arc::clone(device.client()), device.account());
        AzlinSpace {
            home: Arc::new(OnThisDevice { device, space, way, tables: Mutex::new(Tables::new()) }),
            device_name: device_name.to_string(),
            drive: Mutex::new(None),
            logs: Mutex::new(BTreeMap::new()),
        }
    }

    #[must_use]
    pub fn id(&self) -> SpaceId {
        self.home.space
    }

    /// The files of the space. They are in one drive for the whole program.
    ///
    /// # Errors
    ///
    /// The lists or the keys of the space could not be read.
    pub fn drive(&self) -> Result<SpaceDrive> {
        let mut drive = held(&self.drive);
        if let Some(drive) = drive.as_ref() {
            return Ok(drive.clone());
        }
        let device = &self.home.device;
        let opened = device.drive(self.home.space, &self.device_name, Some(device.folder_of(self.home.space)))?;
        *drive = Some(opened.clone());
        Ok(opened)
    }

    /// The log with this name, for example `talk/holidays`. The server learns only a hash that is made with a key of the space.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a name that is none. The keys of the space or the disk cannot be read.
    pub fn log(&self, name: &str) -> Result<Arc<AzlinLog>> {
        if name.is_empty() || name.len() > NAME_MOST || name.chars().any(char::is_control) {
            return Err(invalid(format!("a log has a name of 1 to {NAME_MOST} bytes")));
        }
        let knows = self.home.read(HowNew::Minutes)?;
        let first = match knows.key(Epoch::FIRST) {
            Read::Known(first) => first,
            Read::NotThere => return Err(denied("this device does not get the first key of the space, so it does not find the logs")),
            Read::NotKnown(why) => return Err(DriveError::Transport(why.to_string())),
        };
        self.log_named(log_name(first.key.expose(), name))
    }

    /// The log with this name in the storage, for example one that a notice of the storage names.
    ///
    /// # Errors
    ///
    /// The disk cannot be read.
    pub fn log_named(&self, log: LogName) -> Result<Arc<AzlinLog>> {
        let mut logs = held(&self.logs);
        if let Some(open) = logs.get(&log) {
            return Ok(Arc::clone(open));
        }
        let folder = self.home.device.folder_of(self.home.space);
        let opened = Arc::new(AzlinLog::open(Arc::clone(&self.home) as Arc<dyn Home>, log, Some(&folder))?);
        logs.insert(log, Arc::clone(&opened));
        Ok(opened)
    }

    /// What the person of this device may do in the space now.
    ///
    /// # Errors
    ///
    /// The lists of the space cannot be read, or the person is not in them any more.
    pub fn role(&self) -> Result<Role> {
        let knows = self.home.read(HowNew::Minutes)?;
        let me = knows.me()?;
        let (author, at) = super::judge::author_of(&me);
        match knows.who.ask(|lists| lists.standing(&author, &at)) {
            Read::Known(then) => then.role.map(role).ok_or_else(|| denied("this account is not in the space any more")),
            Read::NotThere => Err(denied("this account is not in the space")),
            Read::NotKnown(why) => Err(DriveError::Transport(why.to_string())),
        }
    }

    /// The folder of this device for the space.
    #[must_use]
    pub fn folder(&self) -> PathBuf {
        self.home.device.folder_of(self.home.space)
    }
}

const fn role(role: SpaceRole) -> Role {
    match role {
        SpaceRole::Manager => Role::Manager,
        SpaceRole::Editor => Role::Editor,
        SpaceRole::Viewer => Role::Viewer,
        SpaceRole::Uploader => Role::Uploader,
    }
}

/// The name of a log in the storage. It stays when the space gets another key: `first` is the first one.
fn log_name(first: &[u8; 32], name: &str) -> LogName {
    let key = blake3_derive_key(NAMES, first);
    let mut short = [0u8; LogName::LEN];
    short.iter_mut().zip(blake3_keyed(&key, name.as_bytes())).for_each(|(to, from)| *to = from);
    LogName::from_bytes(short)
}

fn held<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    // What is behind these locks is changed in one step.
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The space with the lists that this device reads.
struct OnThisDevice {
    device: ThisDevice,
    space: SpaceId,
    way: OverClient,
    tables: Mutex<Tables>,
}

impl OnThisDevice {
    fn read(&self, how: HowNew) -> Result<Now> {
        self.device.ready()?;
        let how = match how {
            HowNew::Minutes => Newer::Minutes,
            HowNew::Now => Newer::Now,
        };
        let seen = self.device.space(self.space, how)?;
        let now = self.device.now()?;
        Ok(Now {
            who: seen.who(now)?,
            seen,
            device: self.device.clone(),
            tables: held(&self.tables).clone(),
            now,
        })
    }
}

impl Home for OnThisDevice {
    fn space(&self) -> SpaceId {
        self.space
    }

    fn knows(&self, how: HowNew) -> Result<Arc<dyn Knows>> {
        Ok(Arc::new(self.read(how)?))
    }

    fn bring_ends(&self, epoch: Epoch) -> Result<()> {
        let knows = self.read(HowNew::Minutes)?;
        let list = knows.who.list().state();
        let Some(which) = table_for(list, epoch) else {
            return Ok(());
        };
        if held(&self.tables).contains_key(&which) {
            return Ok(());
        }
        let named = list.epochs().find(|(number, _)| *number == which).and_then(|(_, key)| key.ends);
        let came = self.way.ends(self.space, which)?;
        let name = match &came {
            Some(table) => Some(TableName::of(&table.write().map_err(|why| corrupt("the ends of the logs", why.to_string()))?)),
            None => None,
        };
        match came {
            Some(table) if name == named => {
                held(&self.tables).insert(which, Arc::new(table.told().clone()));
                Ok(())
            }
            Some(_) | None => Err(corrupt("the ends of the logs", format!("the storage shows another table for key {which} than the one that a manager has signed"))),
        }
    }

    /// No device reads the signed records of the restores yet. Until then a log that was set back says so ([`super::Trouble::RestoreNotRead`]), and keeps its lines.
    fn restores(&self) -> Arc<Restores> {
        Arc::new(Restores::new())
    }

    fn time(&self) -> FirstHad {
        self.device.now().map_or(FirstHad::NotKnown, FirstHad::At)
    }

    fn way(&self) -> &dyn Way {
        &self.way
    }

    fn signer(&self) -> &DocumentKey {
        self.device.signer()
    }
}

/// The lists and the keys at one moment.
struct Now {
    seen: Arc<SpaceSeen>,
    who: Who,
    device: ThisDevice,
    tables: Tables,
    now: Stamp,
}

impl Knows for Now {
    fn members(&self) -> &dyn Members {
        &self.who
    }

    fn fits(&self, at: &Position, first_had: FirstHad) -> Fits {
        let (list, team) = (&self.seen.list, &self.seen.team);
        let end = |last: Option<Place>, signed_at: Option<Stamp>| Some(EndOfList { last: last?, signed_at: signed_at? });
        let list_ends = end(list.place(), list.signed());
        let team_ends = end(team.place(), team.signed());
        worse(
            fits_in_time(&at.space_chain, list, list_ends.as_ref(), first_had),
            fits_in_time(&at.team_log, team, team_ends.as_ref(), first_had),
        )
    }

    fn end(&self, epoch: Epoch, log: &LogName) -> Read<RecordPlace> {
        end_at(self.who.list().state(), &self.tables, epoch, log)
    }

    fn key(&self, epoch: Epoch) -> Read<SealKey> {
        self.seen.keys.numbered(epoch).map(|key| SealKey { epoch: key.epoch, key: key.k_seal() })
    }

    fn newest_key(&self) -> Result<SealKey> {
        match self.seen.keys.newest() {
            Ok(key) => Ok(SealKey { epoch: key.epoch, key: key.k_seal() }),
            // Another device of a manager seals it for this person as soon as it is awake.
            Err(why @ (NoSpaceKey::NoneNamed | NoSpaceKey::NotGiven { .. })) => Err(DriveError::Transport(why.to_string())),
            Err(why @ NoSpaceKey::WrongInside { .. }) => Err(denied(why.to_string())),
        }
    }

    fn me(&self) -> Result<DeviceAuthor> {
        let device = self.device.id();
        let member = self.who.team().device(&device).map(|device| device.member);
        let (Some(space_chain), Some(team_log)) = (self.seen.list.place(), self.seen.team.place()) else {
            return Err(DriveError::Transport(String::from("the lists of the space are empty")));
        };
        Ok(DeviceAuthor {
            home: ChainHome::Here,
            member: member.ok_or_else(|| denied("this device is not in the account any more"))?,
            device,
            signer: self.device.signer().public().id(),
            position: Position { space_chain, team_log },
            key_epoch: self.seen.keys.newest().map_or(Epoch::FIRST, |key| key.epoch),
        })
    }

    fn list_ends(&self) -> Option<Place> {
        self.seen.list.place()
    }

    fn now(&self) -> Stamp {
        self.now
    }
}
