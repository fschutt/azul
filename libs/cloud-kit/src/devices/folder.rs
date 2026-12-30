//! The folder of an account on this computer: whose it is, where the keys are, and the client of its storage.
//!
//! | in the folder | what |
//! |---|---|
//! | `account/account.json` | the line of the storage with the number of the account, and the spaces that this computer knows. No secret. |
//! | `account/credential` | what the servers gave last. It names a key of this computer and is worth nothing without that key. |
//! | `account/people.json` | for which people that this person has invited the six words were compared. No secret. |
//! | `account/client/` | the client: which entries and heads it has seen, and which uploads are on their way |
//! | `account/spaces/<number>/` | the copy of the index of one space |
//! | the keychain ([`AccountFolder::with_keys`]) | the keys of this computer, and a new account or a new person until the servers have it |

use std::{path::PathBuf, sync::Arc, time::Duration};

use azlin_client::{
    enroll::{NewAccount, NoEntry, OwnDevice},
    first::{begin, AccountAddress, AccountNumber, AzlinText, Begun, StorageAddress, Way},
    Client, ClientSettings, NoStart, NotDone, Trouble,
};
use azlin_seams::SpaceId;
use azul_storage::{keyring::KeyringStore, runtime::block_on};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::fault::Fault;
use crate::{
    lock::{HeldLock, LockDir},
    state::{create_private_dir, read_json, write_json, StateDir},
};

const DIR: &str = "account";
const RECORD: &str = "account.json";
const CREDENTIAL: &str = "credential";
const PEOPLE: &str = "people.json";
const CLIENT: &str = "client";
const SPACES: &str = "spaces";
const LOCKS: &str = "locks";

/// The form of `account.json`.
const FORM: u32 = 1;

/// How long a program waits for another one that writes `account.json`.
const OTHER_WRITES: Duration = Duration::from_secs(10);

/// What a program starts its client with: its version, its system, its limits and its cryptography. The folder is handed to it, and the root
/// key and the first servers out of the line of the storage.
pub type Starts = dyn Fn(PathBuf, Way) -> ClientSettings + Send + Sync;

/// Whose folder this is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Here {
    /// Nobody has opened or joined an account here.
    Nobody,
    /// A new account was begun, and nobody knows whether the servers have it.
    Opening(AccountAddress),
    /// Somebody was invited into this account. Her keys are drawn, and whoever invited her has not let her in yet, or nobody knows it.
    Coming(AccountAddress),
    /// Somebody came with the paper or with two cards. This computer was let in with them, and it counts when the wait is over.
    Back(AccountAddress),
    /// This computer is one of the devices of an account. Whether it still is, only the servers know.
    In(Account),
}

/// An account, as this computer knows it without asking anybody.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub address: AccountAddress,
    /// The spaces whose drive this computer can open. The first one came with the account.
    pub spaces: Vec<SpaceId>,
}

/// Looks whose folder this is. It asks no server and opens no keychain.
///
/// # Errors
///
/// The folder cannot be read. That is never "nobody": a program that began anew there would lose an account.
pub fn here(folder: &AccountFolder) -> Result<Here, Fault> {
    let record = folder.record()?;
    Ok(match record {
        None => Here::Nobody,
        Some(Record {
            stage: Stage::Opening,
            address,
            ..
        }) => Here::Opening(address),
        Some(Record {
            stage: Stage::Coming,
            address,
            ..
        }) => Here::Coming(address),
        Some(Record {
            stage: Stage::Back,
            address,
            ..
        }) => Here::Back(address),
        Some(Record {
            stage: Stage::In,
            address,
            spaces,
            ..
        }) => Here::In(Account { address, spaces }),
    })
}

/// The folder in which the client of this account has to be started, from the first contact with the storage on. The client writes there
/// what it has seen, and by that it notices when a server shows it an older state.
#[must_use]
pub fn client_folder(folder: &AccountFolder) -> PathBuf {
    folder.dir().join(CLIENT)
}

/// Starts the client for a storage whose line somebody has given to this program, and accepts the list of its servers. The line has the name
/// of the root key in it, so a server of somebody else is refused.
///
/// A window that shows the person who runs the storage before she says yes uses `azlin_client::first` itself, with [`client_folder`].
///
/// # Errors
///
/// Nobody answers, or another program has the folder open.
pub fn connect(
    folder: &AccountFolder,
    storage: &StorageAddress,
    starts: &Starts,
) -> Result<Arc<Client>, Fault> {
    let settings = starts(client_folder(folder), Way::by_text(storage));
    started(folder, settings)
}

/// Starts the client with these settings, and accepts the list of the servers when this folder has none yet.
pub(super) fn started(
    folder: &AccountFolder,
    settings: ClientSettings,
) -> Result<Arc<Client>, Fault> {
    create_private_dir(&folder.dir()).map_err(|why| Fault::Computer(why.to_string()))?;
    block_on(accepted(settings))?.map(Arc::new)
}

async fn accepted(settings: ClientSettings) -> Result<Client, Fault> {
    let stranger = match begin(settings).await.map_err(not_started)? {
        Begun::Known(client) => return Ok(client),
        Begun::Stranger(stranger) => stranger,
    };
    let met = match stranger.meet().await {
        Ok(met) => met,
        Err(why) => {
            // So that the folder is free for the next try.
            stranger.stop().await;
            return Err(why.into());
        }
    };
    match stranger.accept(met).await {
        Ok(client) => Ok(client),
        Err(not) => {
            let why = not.why.clone();
            not.stranger.stop().await;
            Err(why.into())
        }
    }
}

fn not_started(why: NoStart) -> Fault {
    match why {
        NoStart::Folder(Trouble::InUse) => Fault::InUse,
        NoStart::Folder(why) => Fault::NoAnswer(NotDone::Disk(why)),
        NoStart::Map(why) => Fault::NoAnswer(NotDone::Map(why)),
        NoStart::Limit(_) | NoStart::Tls(_) | NoStart::NoRuntime => {
            Fault::Computer(why.to_string())
        }
    }
}

/// How far this computer has come into the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Stage {
    Opening,
    Coming,
    Back,
    In,
}

/// What stands in `account.json`.
#[derive(Clone, Debug)]
pub(super) struct Record {
    pub(super) address: AccountAddress,
    pub(super) stage: Stage,
    pub(super) spaces: Vec<SpaceId>,
    /// The number of a space that was sent to the servers, without an answer yet.
    pub(super) making: Option<SpaceId>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    form: u32,
    line: String,
    stage: Stage,
    spaces: Vec<String>,
    making: Option<String>,
}

impl Record {
    fn written(&self) -> Written {
        Written {
            form: FORM,
            line: self.address.to_string(),
            stage: self.stage,
            spaces: self.spaces.iter().map(SpaceId::to_string).collect(),
            making: self.making.as_ref().map(SpaceId::to_string),
        }
    }

    /// `None`: this is no record that this program writes.
    fn of(written: &Written) -> Option<Record> {
        if written.form != FORM {
            return None;
        }
        let AzlinText::Account(address) = AzlinText::read(&written.line).ok()? else {
            return None;
        };
        let spaces = written.spaces.iter().map(|space| space.parse().ok());
        let making = match &written.making {
            Some(space) => Some(space.parse().ok()?),
            None => None,
        };
        Some(Record {
            address,
            stage: written.stage,
            spaces: spaces.collect::<Option<_>>()?,
            making,
        })
    }
}

/// Which secret of the account.
#[derive(Clone, Copy)]
enum Named {
    /// A new account that the servers may not have yet, with the code of its paper.
    New,
    /// Somebody who was invited: her keys, the keys of this computer and the code of her paper.
    Person,
    /// The keys of this computer.
    Device,
}

impl Named {
    fn entry(self, address: &AccountAddress) -> String {
        let word = match self {
            Named::New => "new",
            Named::Person => "person",
            Named::Device => "device",
        };
        format!("azlin-account/{}/{word}", address.account)
    }
}

/// The folder of one account on this computer, and the place for its keys. The name of the folder says nothing about the account: at the first
/// contact with a storage nobody knows its number yet.
#[derive(Clone)]
pub struct AccountFolder {
    state: StateDir,
    keys: Arc<dyn KeyringStore>,
}

impl std::fmt::Debug for AccountFolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountFolder")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl AccountFolder {
    /// The keys go into the secrets file of the state folder, which takes them only when the user has allowed it
    /// ([`StateDir::allowing_plain_secrets`]).
    #[must_use]
    pub fn of(state: &StateDir) -> AccountFolder {
        AccountFolder {
            state: state.clone(),
            keys: Arc::new(state.secrets()),
        }
    }

    /// The keys go into this keychain, for example the one of the system.
    #[must_use]
    pub fn with_keys(self, keys: Arc<dyn KeyringStore>) -> AccountFolder {
        AccountFolder { keys, ..self }
    }

    fn dir(&self) -> PathBuf {
        self.state.path().join(DIR)
    }

    pub(super) fn credential(&self) -> PathBuf {
        self.dir().join(CREDENTIAL)
    }

    pub(super) fn people(&self) -> PathBuf {
        self.dir().join(PEOPLE)
    }

    pub(super) fn space(&self, space: SpaceId) -> PathBuf {
        self.dir().join(SPACES).join(space.to_string())
    }

    pub(super) fn locks(&self) -> LockDir {
        LockDir::new(self.dir().join(LOCKS))
    }

    /// Whoever changes the record, the keys or the file of the people holds this.
    pub(super) fn alone(&self) -> Result<HeldLock, Fault> {
        let held = self.locks().lock(RECORD, OTHER_WRITES);
        held.map_err(|why| {
            if why.is_busy() {
                Fault::Busy
            } else {
                Fault::Computer(why.to_string())
            }
        })
    }

    /// What stands in the folder. `None`: there is no account.
    pub(super) fn record(&self) -> Result<Option<Record>, Fault> {
        let path = self.dir().join(RECORD);
        let Some(written) = read_json::<Written>(&path)? else {
            return Ok(None);
        };
        let odd = || {
            Fault::Computer(format!(
                "{} was written by another version of this program",
                path.display()
            ))
        };
        Record::of(&written).ok_or_else(odd).map(Some)
    }

    fn write(&self, record: &Record) -> Result<(), Fault> {
        create_private_dir(&self.dir()).map_err(|why| Fault::Computer(why.to_string()))?;
        Ok(write_json(
            &self.dir().join(RECORD),
            &record.written(),
            true,
        )?)
    }

    /// Changes the record of an account that is here.
    pub(super) fn change(&self, change: impl FnOnce(&mut Record)) -> Result<Record, Fault> {
        let _alone = self.alone()?;
        let mut record = self.record()?.ok_or(Fault::NoAccount)?;
        change(&mut record);
        self.write(&record)?;
        Ok(record)
    }

    /// Writes down a new account before anything of it is sent. When one was begun here before, that one goes on: the servers may have it
    /// already.
    pub(super) fn begin(
        &self,
        storage: &StorageAddress,
        draw: impl FnOnce() -> Result<NewAccount, Fault>,
    ) -> Result<(AccountAddress, NewAccount), Fault> {
        let _alone = self.alone()?;
        match self.record()? {
            Some(Record {
                stage: Stage::In | Stage::Coming | Stage::Back,
                ..
            }) => Err(Fault::HasAccount),
            Some(Record {
                stage: Stage::Opening,
                address,
                ..
            }) => {
                let kept = self
                    .secret(Named::New, &address)?
                    .ok_or(Fault::HalfOpened)?;
                Ok((address, NewAccount::from_secret_bytes(&kept)?))
            }
            None => {
                let new = draw()?;
                let address = address_of(storage, &new);
                // The keys first: a record without keys would be an account that nobody can open.
                self.keep(
                    Named::New,
                    &address,
                    &new.to_secret_bytes().map_err(NoEntry::from)?,
                )?;
                self.write(&Record {
                    address,
                    stage: Stage::Opening,
                    spaces: Vec::new(),
                    making: None,
                })?;
                Ok((address, new))
            }
        }
    }

    /// Writes down the keys of somebody who was invited into the account `address`, before anybody else hears of them. A day can lie between her
    /// answer and the line that lets her in. When there are keys for this account already, those go on: whoever invited her may have
    /// compared their words. `draw` and the answer are what `azlin_client::enroll::NewPerson` keeps.
    pub(super) fn begin_person(
        &self,
        address: AccountAddress,
        draw: impl FnOnce() -> Result<Zeroizing<Vec<u8>>, Fault>,
    ) -> Result<Zeroizing<Vec<u8>>, Fault> {
        self.begin_with(Stage::Coming, Named::Person, address, draw)
    }

    /// The same for the keys of a computer that comes with the paper. They lie here for the days until it counts.
    pub(super) fn begin_back(
        &self,
        address: &AccountAddress,
        draw: impl FnOnce() -> Result<OwnDevice, Fault>,
    ) -> Result<OwnDevice, Fault> {
        let kept = self.begin_with(Stage::Back, Named::Device, *address, || {
            Ok(draw()?.to_secret_bytes())
        })?;
        Ok(OwnDevice::from_secret_bytes(&kept)?)
    }

    /// Keeps a secret and writes down for which account it is, or gives the one that is there for the same account and the same step.
    fn begin_with(
        &self,
        stage: Stage,
        named: Named,
        address: AccountAddress,
        draw: impl FnOnce() -> Result<Zeroizing<Vec<u8>>, Fault>,
    ) -> Result<Zeroizing<Vec<u8>>, Fault> {
        let _alone = self.alone()?;
        match self.record()? {
            Some(there) if there.stage == stage && there.address.account == address.account => {
                self.secret(named, &there.address)?.ok_or(Fault::HalfOpened)
            }
            Some(_) => Err(Fault::HasAccount),
            None => {
                let secret = draw()?;
                // The keys first, as for a new account.
                self.keep(named, &address, &secret)?;
                self.write(&Record {
                    address,
                    stage,
                    spaces: Vec::new(),
                    making: None,
                })?;
                Ok(secret)
            }
        }
    }

    /// Forgets somebody who was invited and does not come, so that the folder is free again. The caller has asked the servers before: they do
    /// not know this computer.
    pub(super) fn forgets_person(&self, address: &AccountAddress) -> Result<(), Fault> {
        self.forgets(Stage::Coming, Named::Person, address)
    }

    /// Forgets the keys with which this computer came with the paper. Somebody in the account has said no to them, so they never count. With the
    /// next try it draws other ones.
    pub(super) fn forgets_back(&self, address: &AccountAddress) -> Result<(), Fault> {
        self.forgets(Stage::Back, Named::Device, address)
    }

    fn forgets(&self, stage: Stage, named: Named, address: &AccountAddress) -> Result<(), Fault> {
        let _alone = self.alone()?;
        match self.record()? {
            Some(there) if there.stage == stage && there.address.account == address.account => {}
            Some(_) | None => return Err(Fault::NoAccount),
        }
        // The record first: one without keys would keep the folder taken for ever.
        std::fs::remove_file(self.dir().join(RECORD))
            .map_err(|why| Fault::Computer(why.to_string()))?;
        self.keys
            .delete(&named.entry(address))
            .map_err(Fault::Keychain)
    }

    /// Writes down that this computer is in an account, with its keys.
    pub(super) fn is_in(
        &self,
        address: AccountAddress,
        own: &OwnDevice,
        spaces: Vec<SpaceId>,
    ) -> Result<(), Fault> {
        let _alone = self.alone()?;
        if let Some(Record {
            stage: Stage::In, ..
        }) = self.record()?
        {
            return Err(Fault::HasAccount);
        }
        self.keep(Named::Device, &address, &own.to_secret_bytes())?;
        self.write(&Record {
            address,
            stage: Stage::In,
            spaces,
            making: None,
        })?;
        // The code of the paper is not kept any longer than it takes to come into the account.
        [Named::New, Named::Person]
            .into_iter()
            .try_for_each(|named| {
                self.keys
                    .delete(&named.entry(&address))
                    .map_err(Fault::Keychain)
            })
    }

    /// The keys of this computer.
    pub(super) fn own_device(&self, address: &AccountAddress) -> Result<OwnDevice, Fault> {
        let kept = self.secret(Named::Device, address)?;
        let kept = kept.ok_or_else(|| {
            Fault::Computer("the keys of this computer are not in its keychain".to_string())
        })?;
        Ok(OwnDevice::from_secret_bytes(&kept)?)
    }

    fn keep(&self, named: Named, address: &AccountAddress, secret: &[u8]) -> Result<(), Fault> {
        let protection = self.keys.protection();
        if !protection.keeps_key_material() {
            return Err(Fault::PlainSecrets(protection.refusal()));
        }
        let text = Zeroizing::new(URL_SAFE_NO_PAD.encode(secret));
        self.keys
            .set(&named.entry(address), &text)
            .map_err(Fault::Keychain)
    }

    fn secret(
        &self,
        named: Named,
        address: &AccountAddress,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, Fault> {
        let kept = self
            .keys
            .get(&named.entry(address))
            .map_err(Fault::Keychain)?;
        let Some(text) = kept.map(Zeroizing::new) else {
            return Ok(None);
        };
        let bytes = URL_SAFE_NO_PAD.decode(text.as_bytes());
        let damaged =
            |_| Fault::Computer("a key in the keychain of this computer is damaged".to_string());
        bytes
            .map(|bytes| Some(Zeroizing::new(bytes)))
            .map_err(damaged)
    }
}

fn address_of(storage: &StorageAddress, new: &NewAccount) -> AccountAddress {
    AccountAddress {
        storage: *storage,
        account: AccountNumber::from_bytes(*new.account().as_bytes()),
    }
}
