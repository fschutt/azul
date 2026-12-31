//! The folder of an account on this computer: whose it is, where the keys are, and the client of its storage.
//!
//! | in the folder | what |
//! |---|---|
//! | `account/account.json` | the line of the storage with the number of the account, and the spaces that this computer knows. No secret. |
//! | `account/credential` | what the servers gave last. It names a key of this computer and is worth nothing without that key. |
//! | `account/people.json` | for which people that this person has invited the six words were compared. No secret. |
//! | `account/person-key` | the public key of the person. When somebody takes this computer out, it seals to this key what exists only here |
//! | `account/client/` | the client: which entries and heads it has seen, and which uploads are on their way |
//! | `account/spaces/<number>/` | the copy of the index of one space |
//! | `account/months/` | the orders and the months of the account, sealed with a key in the keychain ([`months`](super::months)) |
//! | `account-left/` | the same after somebody has signed out here, until it is deleted |
//! | `account-erased/<device>/` | what a computer that was taken out does, and what it has sealed ([`taken_out`](super::taken_out)) |
//! | the keychain ([`AccountFolder::with_keys`]) | the keys of this computer, and a new account or a new person until the servers have it |

use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use azlin_client::{
    enroll::{NewAccount, NoEntry, NoKeys, OwnDevice},
    first::{begin, AccountAddress, AccountNumber, AzlinText, Begun, StorageAddress, Way},
    Client, ClientSettings, NoStart, NotDone, Trouble,
};
use azlin_keys::strong::{KeyBundle, StrongKeys, StrongPublic};
use azlin_seams::{DeviceId, MemberId, SpaceId};
use azul_storage::{
    footprint::KeyEntry,
    keyring::{KeyringNamespace, KeyringStore},
    runtime::block_on,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::fault::Fault;
use crate::{
    lock::{HeldLock, LockDir},
    shared::SharedKeyring,
    state::{create_private_dir, read_json, write_atomic, write_json, StateDir},
    vault::{LocalVault, VaultSeal},
};

const DIR: &str = "account";
const LEFT: &str = "account-left";
const ERASED: &str = "account-erased";
const RECORD: &str = "account.json";
const CREDENTIAL: &str = "credential";
const PEOPLE: &str = "people.json";
const PERSON: &str = "person-key";
const CLIENT: &str = "client";
const SPACES: &str = "spaces";
const LOCKS: &str = "locks";
const MONTHS: &str = "months";

/// The form of `account.json`.
const FORM: u32 = 1;

/// How long a program waits for another one that writes `account.json`.
const OTHER_WRITES: Duration = Duration::from_secs(10);

/// How long one waits for another one that asks the site which takes the money.
const SITE_ASKED: Duration = Duration::from_secs(120);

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
    /// Somebody who is in the account has let this computer in, and it counts when a wait is over. [`ThisDevice::open`](super::ThisDevice::open)
    /// goes on with it.
    LetIn(AccountAddress),
    /// Somebody came with the paper or with two cards. This computer was let in with them, and it counts when the wait is over.
    Back(AccountAddress),
    /// This computer is one of the devices of an account. Whether it still is, only the servers know.
    In(Account),
}

/// An account, as this computer knows it without asking anybody.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub address: AccountAddress,
    /// The person whose computer this is.
    pub member: MemberId,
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
            stage: Stage::LetIn,
            address,
            ..
        }) => Here::LetIn(address),
        Some(Record {
            stage: Stage::Back,
            address,
            ..
        }) => Here::Back(address),
        Some(Record {
            stage: Stage::In,
            address,
            member,
            spaces,
            ..
        }) => Here::In(Account {
            address,
            member: member.ok_or_else(|| folder.odd_record())?,
            spaces,
        }),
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
    LetIn,
    Back,
    In,
}

/// What stands in `account.json`.
#[derive(Clone, Debug)]
pub(super) struct Record {
    pub(super) address: AccountAddress,
    pub(super) stage: Stage,
    /// Known when this computer is in the account.
    pub(super) member: Option<MemberId>,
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
    member: Option<String>,
    spaces: Vec<String>,
    making: Option<String>,
}

impl Record {
    fn written(&self) -> Written {
        Written {
            form: FORM,
            line: self.address.to_string(),
            stage: self.stage,
            member: self.member.as_ref().map(MemberId::to_string),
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
        let member = match &written.member {
            Some(member) => Some(member.parse().ok()?),
            None => None,
        };
        Some(Record {
            address,
            stage: written.stage,
            member,
            spaces: spaces.collect::<Option<_>>()?,
            making,
        })
    }
}

/// Whose folder it is ([`AccountFolder::is_of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum IsOf {
    This,
    Another,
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
    fn word(self) -> &'static str {
        match self {
            Named::New => "new",
            Named::Person => "person",
            Named::Device => "device",
        }
    }
}

/// The folder of one account on this computer, and the place for its keys. The name of the folder says nothing about the account: at the first
/// contact with a storage nobody knows its number yet.
#[derive(Clone)]
pub struct AccountFolder {
    state: StateDir,
    keys: Arc<dyn KeyringStore>,
    program: Option<&'static str>,
}

impl std::fmt::Debug for AccountFolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountFolder")
            .field("state", &self.state)
            .field("program", &self.program)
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
            program: None,
        }
    }

    /// The keys go into this keychain, for example the one of the system.
    #[must_use]
    pub fn with_keys(self, keys: Arc<dyn KeyringStore>) -> AccountFolder {
        AccountFolder { keys, ..self }
    }

    /// The keys get the name of this program in the keychain. A program needs that when it shares the keychain with AzDrive and is a device of its
    /// own. Example: AzDrive and AzMail of one person are two devices in the same account. Under one name, the one that signs in later would write
    /// its keys over those of the other, and AzDrive would start the next time with the keys of AzMail.
    ///
    /// The name stays the same for as long as the program exists: under another one it does not find its keys any more.
    #[must_use]
    pub fn of_program(self, program: &'static str) -> AccountFolder {
        AccountFolder {
            program: Some(program),
            ..self
        }
    }

    /// The name of a secret in the keychain.
    fn entry(&self, named: Named, address: &AccountAddress) -> String {
        let (account, word) = (address.account, named.word());
        match self.program {
            Some(program) => format!("azlin-account/{account}/{program}/{word}"),
            None => format!("azlin-account/{account}/{word}"),
        }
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

    /// Keeps the public key of the person, for the day on which somebody takes this computer out. No server gives it a key any more then.
    pub(super) fn keeps_person_key(&self, newest: &KeyBundle) -> Result<(), Fault> {
        let keys = StrongKeys::from_bundle(newest).and_then(|keys| keys.public());
        let public = keys.map_err(NoKeys::from)?.to_bytes();
        let file = self.dir().join(PERSON);
        if std::fs::read(&file).is_ok_and(|kept| kept == public) {
            return Ok(());
        }
        write_atomic(&file, &public, true).map_err(|why| Fault::Computer(why.to_string()))
    }

    /// The public key of the person, as this computer has seen it last. `None`: it has never read her keys, or the file is damaged.
    pub(super) fn person_key(&self) -> Option<StrongPublic> {
        let kept = std::fs::read(self.dir().join(PERSON)).ok()?;
        StrongPublic::from_bytes(&kept).ok()
    }

    /// Where the computers that were taken out here have a folder each. It lies beside the folder of the account, because that one is deleted.
    pub(super) fn erased(&self) -> PathBuf {
        self.state.path().join(ERASED)
    }

    /// Whether `other` lies in the folder of this program's own files, or the other way round.
    pub(super) fn overlaps(&self, other: &Path) -> bool {
        self.state.overlaps(other)
    }

    /// What was paid for `address`, as this computer has it, and its name.
    pub(super) fn months(&self, address: &AccountAddress) -> (String, LocalVault) {
        let id = self.months_name(address);
        let dir = self.dir().join(MONTHS);
        let keys = SharedKeyring::with_lock_root(
            Arc::clone(&self.keys),
            KeyringNamespace::azlin_shared(),
            &dir.join(LOCKS),
        );
        let vault = LocalVault::new(&dir, dir.join(format!("{id}.json")), &id);
        (id, vault.sealed(VaultSeal::new(keys)))
    }

    /// Two programs with one keychain have a file each, and so a key each.
    fn months_name(&self, address: &AccountAddress) -> String {
        match self.program {
            Some(program) => format!("{}-{program}", address.account),
            None => address.account.to_string(),
        }
    }

    /// Whoever asks the site about the orders and the months of this account holds this.
    pub(super) fn alone_with_months(&self) -> Result<HeldLock, Fault> {
        self.held(MONTHS, SITE_ASKED)
    }

    /// Where this account keeps the names of the map keys that signed prices.
    pub(super) fn keys(&self) -> &Arc<dyn KeyringStore> {
        &self.keys
    }

    pub(super) fn space(&self, space: SpaceId) -> PathBuf {
        self.dir().join(SPACES).join(space.to_string())
    }

    pub(super) fn locks(&self) -> LockDir {
        LockDir::new(self.dir().join(LOCKS))
    }

    /// Whoever changes the record, the keys or the file of the people holds this.
    pub(super) fn alone(&self) -> Result<HeldLock, Fault> {
        self.held(RECORD, OTHER_WRITES)
    }

    fn held(&self, what: &str, wait: Duration) -> Result<HeldLock, Fault> {
        self.locks().lock(what, wait).map_err(|why| {
            if why.is_busy() {
                Fault::Busy
            } else {
                Fault::Computer(why.to_string())
            }
        })
    }

    /// What stands in the folder. `None`: there is no account.
    pub(super) fn record(&self) -> Result<Option<Record>, Fault> {
        self.record_in(&self.dir())
    }

    fn record_in(&self, dir: &Path) -> Result<Option<Record>, Fault> {
        let Some(written) = read_json::<Written>(&dir.join(RECORD))? else {
            return Ok(None);
        };
        let record = Record::of(&written).ok_or_else(|| self.odd_record())?;
        Ok(Some(record))
    }

    fn odd_record(&self) -> Fault {
        Fault::Computer(format!(
            "{} was written by another version of this program",
            self.dir().join(RECORD).display()
        ))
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
        let alone = self.alone()?;
        self.clears(&alone)?;
        match self.record()? {
            Some(Record {
                stage: Stage::In | Stage::Coming | Stage::LetIn | Stage::Back,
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
                    member: None,
                    spaces: Vec::new(),
                    making: None,
                })?;
                Ok((address, new))
            }
        }
    }

    /// Keeps the new account of this folder with other rules, before the servers hear of them. Its keys and its paper are the same.
    ///
    /// # Errors
    ///
    /// Another program has opened the account of this folder since, or has given it up.
    pub(super) fn begins_with_rules(
        &self,
        address: &AccountAddress,
        new: &NewAccount,
    ) -> Result<(), Fault> {
        let _alone = self.alone()?;
        match self.record()? {
            Some(Record {
                stage: Stage::Opening,
                address: there,
                ..
            }) if there.account == address.account => self.keep(
                Named::New,
                address,
                &new.to_secret_bytes().map_err(NoEntry::from)?,
            ),
            Some(_) => Err(Fault::HasAccount),
            None => Err(Fault::NoAccount),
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

    /// Keeps the keys of a computer that was let in and has to wait. When this program ends today, the next one goes on with them tomorrow: with
    /// new keys it would have to wait anew.
    pub(super) fn waits(&self, address: &AccountAddress, own: &OwnDevice) -> Result<(), Fault> {
        let mine = own.to_secret_bytes();
        let kept = self.begin_with(Stage::LetIn, Named::Device, *address, || Ok(mine.clone()))?;
        if *kept == *mine {
            Ok(())
        } else {
            // An earlier try waits here already, and it is nearer to its end.
            Err(Fault::HasAccount)
        }
    }

    /// Forgets them. Whoever let this computer in has taken it out again, or the person gives up.
    pub(super) fn forgets_let_in(&self, address: &AccountAddress) -> Result<(), Fault> {
        self.forgets(Stage::LetIn, Named::Device, address)
    }

    /// Keeps a secret and writes down for which account it is, or gives the one that is there for the same account and the same step.
    fn begin_with(
        &self,
        stage: Stage,
        named: Named,
        address: AccountAddress,
        draw: impl FnOnce() -> Result<Zeroizing<Vec<u8>>, Fault>,
    ) -> Result<Zeroizing<Vec<u8>>, Fault> {
        let alone = self.alone()?;
        self.clears(&alone)?;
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
                    member: None,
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
            .delete(&self.entry(named, address))
            .map_err(Fault::Keychain)
    }

    /// Deletes what this computer has of the account: its keys, the credential, what the client has seen, and the copies of the indexes. The
    /// files of a synced folder lie elsewhere and stay. Nobody has the folder open: the client is stopped.
    pub(super) fn leaves(&self) -> Result<(), Fault> {
        self.lays_aside()?;
        self.clears(&self.alone()?)
    }

    /// Goes on with [`AccountFolder::leaves`] when the program ended in the middle of it.
    pub(super) fn finishes_leaving(&self) -> Result<(), Fault> {
        self.clears(&self.alone()?)
    }

    /// In one step of the disk the folder belongs to nobody. If the parts were deleted one by one and the program ended in between, there would be an
    /// account here that has no keys.
    pub(super) fn lays_aside(&self) -> Result<(), Fault> {
        self.finishes_leaving()?;
        std::fs::rename(self.dir(), self.left_behind())
            .map_err(|why| Fault::Computer(why.to_string()))
    }

    fn left_behind(&self) -> PathBuf {
        self.state.path().join(LEFT)
    }

    /// Deletes what [`AccountFolder::lays_aside`] has left. It is done before new keys are written, also in [`AccountFolder::is_in`]: for the same
    /// account they have the same names in the keychain, and later this would delete the new ones.
    fn clears(&self, _alone: &HeldLock) -> Result<(), Fault> {
        let left = self.left_behind();
        if let Some(record) = self.record_in(&left)? {
            for named in [Named::New, Named::Person, Named::Device] {
                let gone = self.keys.delete(&self.entry(named, &record.address));
                gone.map_err(Fault::Keychain)?;
            }
            let months = KeyEntry::VaultKey.name(&self.months_name(&record.address));
            self.keys.delete(&months).map_err(Fault::Keychain)?;
        }
        match std::fs::remove_dir_all(&left) {
            Err(why) if why.kind() != ErrorKind::NotFound => Err(Fault::Computer(why.to_string())),
            Ok(()) | Err(_) => Ok(()),
        }
    }

    /// Writes down that this computer is in an account, with its keys and whose computer it is.
    pub(super) fn is_in(
        &self,
        address: AccountAddress,
        (own, member): (&OwnDevice, MemberId),
        spaces: Vec<SpaceId>,
    ) -> Result<(), Fault> {
        let alone = self.alone()?;
        self.clears(&alone)?;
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
            member: Some(member),
            spaces,
            making: None,
        })?;
        // The code of the paper is not kept any longer than it takes to come into the account.
        [Named::New, Named::Person]
            .into_iter()
            .try_for_each(|named| {
                self.keys
                    .delete(&self.entry(named, &address))
                    .map_err(Fault::Keychain)
            })
    }

    /// Whether the folder still belongs to this computer as `device`. Somebody can have signed out here since, and come in anew as another one.
    pub(super) fn is_of(&self, address: &AccountAddress, device: DeviceId) -> Result<IsOf, Fault> {
        match self.record()? {
            Some(there) if there.stage == Stage::In && there.address.account == address.account => {
            }
            Some(_) | None => return Ok(IsOf::Another),
        }
        // Without its keys it can only be this one: a new one writes its keys before the record.
        Ok(match self.secret(Named::Device, address)? {
            Some(kept) if OwnDevice::from_secret_bytes(&kept)?.id() != device => IsOf::Another,
            Some(_) | None => IsOf::This,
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
            .set(&self.entry(named, address), &text)
            .map_err(Fault::Keychain)
    }

    fn secret(
        &self,
        named: Named,
        address: &AccountAddress,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, Fault> {
        let kept = self
            .keys
            .get(&self.entry(named, address))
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

#[cfg(test)]
#[path = "folder_test.rs"]
mod tests;
