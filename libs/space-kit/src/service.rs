//! A device's connection to an account: the drive the account lives on, the keys of this device, and
//! the people log.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use azlin_seams::{AccountId, DeviceId, Hash32, MemberId, SpaceId};
use azul_crypto::{hash::blake3_256, kdf::blake3_derive_key, recovery_code};
use azul_storage::{
    keyring::{KeyringError, KeyringStore},
    lock::HeldLock,
    meta::RestoreSource,
    ops::list_all,
    Drive, DriveError, Limit, ListRequest,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    keys::{id16, SecretKeys, StoredKeys},
    people::{InviteState, People, PeopleOp, Rank, INVITE_SECS},
    places::{Added, Kept},
    space::{Ended, KeyNote, Space},
    uploads,
    util::{b64, conflict, corrupt, denied, hex, invalid, missing, now, of_the_drive, random, read, seal, unb64, unhex, unseal, Result},
};

/// What a join code starts with.
pub const JOIN_PREFIX: &str = "azlin-space-join:";
/// The longest join code that is read.
const JOIN_CODE_MAX: usize = 4096;
/// The longest name of a space.
pub const SPACE_NAME_MAX: usize = 255;
/// The longest name of a member.
pub const MEMBER_NAME_MAX: usize = 255;
/// How often making a space starts over while other devices change the account.
const CREATE_ATTEMPTS: usize = 8;
/// The largest package of an invitation: some 250 bytes for each space.
const INVITE_LIMIT: Limit = Limit::new("the keys of an invitation", 32 << 20);

/// What the program gives: where the account is and where this device keeps what it knows.
#[derive(Clone)]
pub struct Host {
    /// The drive the account lives on. It needs conditional writes (`put_if`) that hold between
    /// programs: a folder is a [`crate::ServiceFolder`], not a plain `LocalDrive`.
    pub drive: Arc<dyn Drive>,
    /// Where the keys of this device are kept: the keyring of the system.
    pub keyring: Arc<dyn KeyringStore>,
    /// A folder of this device for what is no secret: the newest entries of the logs it has seen, and copies of them, to put back what the drive loses.
    pub state: PathBuf,
    /// The name of the service, as the program connects to it. The keys are kept under it.
    pub service: String,
    /// This device, as conflict copies name it.
    pub device: String,
    /// Where the copies of the spaces' indexes are kept between runs. `None`: in memory.
    pub cache: Option<PathBuf>,
    /// Where a restore of the whole drive is announced.
    pub restore: RestoreSource,
    /// What a link begins with: the address of the service, or `folder:<path>`.
    pub link_base: String,
    /// How long an answer about members and roles is good. Zero asks before every call, which suits
    /// a folder; a drive behind a network takes a few seconds.
    pub recheck: Duration,
}

/// What the keyring keeps for a service. Small: some systems keep 2,560 bytes and no more.
#[derive(Serialize, Deserialize)]
struct Stored {
    v: u32,
    account: String,
    member: String,
    names: String,
    keys: StoredKeys,
}

/// The newest entries this device has seen, in a file beside its other state. A service that shows
/// less later was rolled back.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Seen {
    /// The number and the hash of the newest entry of the people log.
    #[serde(default)]
    pub(crate) people: Option<(u64, String)>,
    /// The same for the chain of each space.
    #[serde(default)]
    spaces: BTreeMap<String, (u64, String)>,
    /// The newest epoch this device has read the index of a space in, sealed under its key.
    #[serde(default)]
    indexes: BTreeMap<String, u32>,
    /// How often this device has found out that what it had read of a log was not the right history.
    #[serde(default)]
    turns: BTreeMap<String, u32>,
    /// The last line of each log that counts, under `space/log`.
    #[serde(default)]
    logs: BTreeMap<String, crate::log::Seen>,
    /// The losses after which the logs of each space were closed: the numbers in the chain and in the people log, with the hashes there.
    #[serde(default)]
    closed: BTreeMap<String, String>,
    /// How many entries of the people log this device has gone over the spaces for.
    #[serde(default)]
    passed: u64,
}

/// Who this device is.
pub(crate) struct Me {
    pub(crate) keys: SecretKeys,
    pub(crate) member: MemberId,
    pub(crate) names: Zeroizing<[u8; 32]>,
    pub(crate) account: AccountId,
}

pub(crate) struct Inner {
    pub(crate) host: Host,
    pub(crate) me: Me,
    people: Mutex<People>,
    checked: Mutex<Option<Instant>>,
    unfinished: Mutex<BTreeMap<Work, DriveError>>,
}

/// Work that a device does by itself beside what it was asked for, and that somebody could take for done. The texts are the id of the space, and the
/// folder of the log.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Work {
    /// To put back on the drive what is damaged or gone in the list of the members.
    MendMembers,
    /// The same in the signed entries of a space: its members and keys.
    MendSpace {
        /// The space.
        space: String,
    },
    /// The same in a log.
    MendLog {
        /// The space.
        space: String,
        /// The log.
        log: String,
    },
    /// To take away what this device wrote into the list of the members on top of a history that was not the right one.
    TakeBackMembers,
    /// The same in a space.
    TakeBackSpace {
        /// The space.
        space: String,
    },
    /// To say once more what was lost with such a history: a removal, a lower rank.
    SayAgainMembers,
    /// The same in a space: the end of a role or of a link.
    SayAgainSpace {
        /// The space.
        space: String,
    },
    /// The same in a log: a line.
    SayAgainLog {
        /// The space.
        space: String,
        /// The log.
        log: String,
    },
    /// To bring what this device wrote into the index of a space, after another index came to lie there. Until then files that it added are missing in the space.
    TakeInIndex {
        /// The space.
        space: String,
    },
    /// To decide between two histories of the list of the members, with the word of an owner.
    SettleMembers,
    /// The same in a space.
    SettleSpace {
        /// The space.
        space: String,
    },
    /// The same of a log, with a line of an owner: until then this device goes on with the lines that it has read.
    SettleLog {
        /// The space.
        space: String,
        /// The log.
        log: String,
    },
    /// To raise the version of the account.
    RaiseVersion,
    /// To end the join codes that are too old.
    EndOldCodes,
    /// To give every space a new key after somebody went.
    NewKeys,
    /// To close the logs of a space for somebody who lost a right: until then he can sign lines as of before.
    CloseLogs {
        /// The space.
        space: String,
    },
    /// To note a line that this device wrote.
    NoteLine {
        /// The space.
        space: String,
        /// The log.
        log: String,
    },
}

/// Work that failed the last time ([`Service::unfinished`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfinished {
    /// What there is to do.
    pub work: Work,
    /// What failed.
    pub why: DriveError,
}

/// A device's connection to an account.
#[derive(Clone)]
pub struct Service {
    pub(crate) inner: Arc<Inner>,
}

impl std::fmt::Debug for Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Service({}, {:?})", self.inner.host.service, self.inner.me.keys)
    }
}

/// A member, as an app lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberInfo {
    /// The id, in hexadecimal digits: it is never given again, a name is.
    pub id: String,
    /// The name.
    pub name: String,
    /// Whether it is an owner of the account.
    pub owner: bool,
    /// What it may do with the account; `owner` says the highest one.
    pub rank: Rank,
    /// The ids of its devices that may act now.
    pub devices: Vec<String>,
}

/// A device of the account that was not removed, as an app lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Its id, for [`Service::remove_device`].
    pub id: String,
    /// The name of the member it belongs to.
    pub member: String,
    /// When it joined, in seconds since 1970.
    pub joined: u64,
    /// Whether it is the device that asks.
    pub own: bool,
}

/// A join code that nobody has used yet, as an app lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invitation {
    /// Its id, for [`Service::withdraw`]. Not the code: nobody joins with it.
    pub id: String,
    /// The name of the member who joins with it.
    pub member: String,
    /// The name of the member who made it.
    pub by: String,
    /// The id of the device that made it.
    pub device: String,
    /// When it was made, in seconds since 1970.
    pub made: u64,
    /// Until when it can be used.
    pub until: u64,
}

/// What the account says of itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountInfo {
    /// The id of the account.
    pub account: String,
    /// The name of the member this device belongs to.
    pub member: String,
    /// The id of this device.
    pub device: String,
    /// Whether the account is locked down.
    pub locked_down: bool,
    /// Whether this device may act.
    pub active: bool,
    /// Whether the account has a recovery code.
    pub recovery: bool,
}

#[derive(Serialize, Deserialize)]
struct JoinText {
    v: u32,
    account: String,
    secret: String,
}

/// How long a join code is without its letters: the account and the secret.
pub const CODE_BYTES: usize = 16 + 32;

/// What the package of an invitation is sealed with: a key that comes out of the secret of the code.
const PACKAGE_KEY: &str = "azlin-space-kit invitation package v1";

/// What a join code says.
pub(crate) struct Code {
    /// The account it is for.
    pub(crate) account: String,
    /// The keys that it stands for: the signed list names them.
    pub(crate) keys: SecretKeys,
    /// The key of its package. The list names the public half of `keys`, so everybody can seal something to them. Only
    /// who has the code has this one: another member cannot put a package there that names an older state of a space.
    package: Zeroizing<[u8; 32]>,
}

pub(crate) fn opened_code(code: &str) -> Result<Code> {
    let (account, secret) = read_code(code)?;
    Ok(Code { account, keys: SecretKeys::of_secret(&secret)?, package: blake3_derive_key(PACKAGE_KEY, secret.as_slice()) })
}

/// The account and the secret of a join code.
fn read_code(code: &str) -> Result<(String, Zeroizing<[u8; 32]>)> {
    let bad = || invalid("this is not a join code");
    if code.len() > JOIN_CODE_MAX {
        return Err(bad());
    }
    let body = code.trim().strip_prefix(JOIN_PREFIX).ok_or_else(bad)?;
    let bytes = Zeroizing::new(unb64("the join code", body).map_err(|_| bad())?);
    let mut text: JoinText = serde_json::from_slice(&bytes).map_err(|_| bad())?;
    let digits = Zeroizing::new(std::mem::take(&mut text.secret));
    if text.v != 1 {
        return Err(invalid("this join code is of a newer version: update this program"));
    }
    let secret = Zeroizing::new(unhex::<32>("the join code", &digits).map_err(|_| bad())?);
    Ok((text.account, secret))
}

/// The join code with this secret, for the account with this id.
fn write_code(account: &str, secret: &[u8; 32]) -> Result<Zeroizing<String>> {
    let mut text = JoinText { v: 1, account: account.to_string(), secret: hex(secret) };
    let json = serde_json::to_vec(&text).map(Zeroizing::new).map_err(|e| corrupt("an invitation", e.to_string()));
    let _cleared = Zeroizing::new(std::mem::take(&mut text.secret));
    let json = json?;
    Ok(Zeroizing::new(format!("{JOIN_PREFIX}{}", b64(&json))))
}

/// What an invitation carries, sealed to its key.
#[derive(Serialize, Deserialize)]
struct Package {
    names: String,
    spaces: BTreeMap<String, KeyNote>,
}

/// The most logs whose newest line a device remembers.
const LOGS_SEEN_MAX: usize = 10_000;

fn log_place(space: &SpaceId, log: &str) -> String {
    format!("{}/{log}", hex(space.as_bytes()))
}

pub(crate) fn entry_of(service: &str) -> String {
    let hash = blake3_256(service.as_bytes());
    format!("azul-storage/spaces/{}", hex(hash.get(..16).unwrap_or(&hash)))
}

fn load_stored(host: &Host) -> Result<Option<Stored>> {
    let what = "the keys of this device";
    let text = host.keyring.get(&entry_of(&host.service)).map_err(keyring)?;
    text.map(Zeroizing::new)
        .map(|text| serde_json::from_str::<Stored>(&text).map_err(|e| corrupt(what, e.to_string())))
        .transpose()?
        .map(|stored| if stored.v == 1 { Ok(stored) } else { Err(corrupt(what, "they are of a newer version")) })
        .transpose()
}

fn save_stored(host: &Host, stored: &Stored) -> Result<()> {
    let text = serde_json::to_string(stored).map(Zeroizing::new).map_err(|e| corrupt("the keys of this device", e.to_string()))?;
    host.keyring.set(&entry_of(&host.service), &text).map_err(keyring)
}

fn seen_file(host: &Host) -> PathBuf {
    let entry = entry_of(&host.service);
    host.state.join(format!("seen-{}.json", entry.rsplit('/').next().unwrap_or(&entry)))
}

/// The copies of the signed logs of the account, for this device: one that joins again starts over, whatever it was shown before.
fn kept(host: &Host, stored: &Stored) -> Result<Kept> {
    let entry = entry_of(&host.service);
    let device = hex(stored.open()?.0.id.as_bytes());
    Ok(Kept::at(host.state.join(format!("kept-{}", entry.rsplit('/').next().unwrap_or(&entry))).join(&stored.account).join(device)))
}

pub(crate) fn load_seen(host: &Host) -> Result<Seen> {
    let path = seen_file(host);
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| corrupt(&path.display().to_string(), e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Seen::default()),
        Err(e) => Err(DriveError::Io(format!("{}: {e}", path.display()))),
    }
}

/// Keeps the other programs of this device from making or joining an account of the service at the same
/// time: two that found no keys would both make some, and the second would write over the first.
fn hold_connect(host: &Host) -> Result<HeldLock> {
    host.keyring.hold(&format!("{}/connect", entry_of(&host.service))).map_err(keyring)
}

/// Refuses a drive that cannot keep two devices apart.
fn check_drive(host: &Host) -> Result<()> {
    if host.drive.conditional_writes() {
        Ok(())
    } else {
        Err(DriveError::Unsupported(String::from(
            "an account needs a drive that writes only when nothing else did in between",
        )))
    }
}

/// The folders that only an account has.
const OF_AN_ACCOUNT: [&str; 3] = ["people/", "s/", "links/"];

/// Asked where the list of the members has no first entry: `NotArrived` when a part of an account lies there. Example: the folder of the account is a synced
/// one, and is still being copied to this computer. An account that is made now would get into the way of the one that arrives.
pub(crate) fn check_empty(drive: &dyn Drive) -> Result<()> {
    for folder in OF_AN_ACCOUNT {
        let page = drive.list(&ListRequest::recursive(folder).with_max_keys(1).refreshed())?;
        if !page.objects.is_empty() || page.next.is_some() {
            return Err(DriveError::NotArrived { key: crate::people::key_of(0), what: "the list of the members of this account" });
        }
    }
    Ok(())
}

/// Changes what this device has seen, one process at a time.
fn change_seen(host: &Host, change: impl FnOnce(&mut Seen)) -> Result<()> {
    let _held = host.keyring.hold(&entry_of(&host.service)).map_err(keyring)?;
    let mut seen = load_seen(host)?;
    change(&mut seen);
    let path = seen_file(host);
    let failed = |e: std::io::Error| DriveError::Io(format!("{}: {e}", path.display()));
    std::fs::create_dir_all(&host.state).map_err(failed)?;
    let bytes = serde_json::to_vec(&seen).map_err(|e| corrupt("the state of this device", e.to_string()))?;
    azcloud_kit::state::write_atomic(&path, &bytes, true).map_err(failed)
}

fn keyring(e: KeyringError) -> DriveError {
    match e {
        KeyringError::Unavailable => invalid(
            "this computer has no keyring for the keys of an account; on a server, name a file for them with the variable \
             AZLIN_KEY_FILE",
        ),
        e => denied(e.to_string()),
    }
}

/// Whether a text has the form of an id. Such a text is never a name: what is meant for an id that is nobody's any more must not go to whoever took it
/// as a name.
fn is_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn check_name(name: &str) -> Result<()> {
    if is_id(name) {
        return Err(invalid("32 hexadecimal digits are the id of a member, and no name"));
    }
    if name.trim().is_empty() || name.len() > MEMBER_NAME_MAX || name.chars().any(char::is_control) {
        return Err(invalid(format!("a member has a name of 1 to {MEMBER_NAME_MAX} bytes, without control characters")));
    }
    Ok(())
}

impl Stored {
    fn open(&self) -> Result<(SecretKeys, MemberId, Zeroizing<[u8; 32]>)> {
        Ok((
            SecretKeys::from_stored(&self.keys)?,
            MemberId::from_bytes(id16("this member", &self.member)?),
            Zeroizing::new(unhex::<32>("the name key", &self.names)?),
        ))
    }
}

impl Me {
    pub(crate) fn seal_name(&self, member: &MemberId, name: &str) -> Result<String> {
        seal_name(&self.names, member, name)
    }

    fn open_name(&self, member: &MemberId, sealed: &str) -> Result<String> {
        open_name(&self.names, member, sealed)
    }

    /// The name of a member, or the id where the name does not open. Whoever lets a member in writes its name, and one that nobody can read must
    /// not keep the others from being listed, or that one from being removed.
    fn shown_name(&self, member: &MemberId, sealed: &str) -> String {
        self.open_name(member, sealed).unwrap_or_else(|_| hex(member.as_bytes()))
    }
}

fn seal_name(names: &[u8; 32], member: &MemberId, name: &str) -> Result<String> {
    seal("a member's name", names, member.as_bytes(), name.as_bytes()).map(|sealed| b64(&sealed))
}

fn open_name(names: &[u8; 32], member: &MemberId, sealed: &str) -> Result<String> {
    let what = "a member's name";
    let plain = unseal(what, names, member.as_bytes(), &unb64(what, sealed)?)?;
    String::from_utf8(plain.to_vec()).map_err(|_| corrupt(what, "it is no text"))
}

/// The remembered head `(number, hash)` is the one that the log has at that number: `found`, as it was
/// computed from the places up to there.
pub(crate) fn check_pin(what: &str, pin: &(u64, String), found: Option<Hash32>) -> Result<()> {
    match found {
        Some(hash) if hex(hash.as_bytes()) == pin.1 => Ok(()),
        _ => Err(corrupt(
            what,
            "the service shows an older or another state than this device has seen: it was rolled back or replaced",
        )),
    }
}

impl Service {
    /// Connects this device. On a drive without an account a new account is made, `login` is the
    /// name of its first member, and this is its first device.
    ///
    /// # Errors
    ///
    /// `Locked` when the drive holds an account this device has not joined, `Corrupt` when it does
    /// not hold the account this device knows, `NotArrived` when only a part of an account is there yet, and what the drive or the keyring says.
    pub fn connect(host: Host, login: &str) -> Result<Service> {
        check_name(login)?;
        check_drive(&host)?;
        // A device that has joined makes nothing, and waits for nobody.
        let _held = match load_stored(&host)? {
            Some(stored) if !stored.account.is_empty() => None,
            _ => Some(hold_connect(&host)?),
        };
        let known = load_stored(&host)?;
        let copies = known.as_ref().filter(|stored| !stored.account.is_empty()).map(|stored| kept(&host, stored)).transpose()?;
        let people = People::load(host.drive.as_ref(), copies.unwrap_or_default())?;
        match (known, people) {
            (None, None) => {
                check_empty(host.drive.as_ref())?;
                Service::found(host, login, None)
            }
            (None, Some(_)) => Err(DriveError::Locked { drive: host.service }),
            // A first connection stopped between the keyring and the account. Its keys opened
            // nothing yet, unless the account is the one they made.
            (Some(stored), None) if stored.account.is_empty() => {
                check_empty(host.drive.as_ref())?;
                Service::found(host, login, Some(stored))
            }
            (Some(mut stored), Some(people)) if stored.account.is_empty() => {
                let keys = SecretKeys::from_stored(&stored.keys)?;
                if people.founder != keys.id {
                    host.keyring.delete(&entry_of(&host.service)).map_err(keyring)?;
                    return Err(DriveError::Locked { drive: host.service });
                }
                stored.account = hex(people.account.as_bytes());
                save_stored(&host, &stored)?;
                Service::known(host, &stored, people)
            }
            (Some(_), None) => Err(corrupt(&host.service, "the account this device knows is not there any more")),
            (Some(stored), Some(people)) => Service::known(host, &stored, people),
        }
    }

    /// Connects this device to the account that it is in, and makes none.
    ///
    /// # Errors
    ///
    /// `Locked` for a device that has not joined, `Corrupt` when the drive does not hold the account this device knows, and what the
    /// drive or the keyring says.
    pub fn open(host: Host) -> Result<Service> {
        check_drive(&host)?;
        let Some(stored) = load_stored(&host)?.filter(|stored| !stored.account.is_empty()) else {
            return Err(DriveError::Locked { drive: host.service });
        };
        let Some(people) = People::load(host.drive.as_ref(), kept(&host, &stored)?)? else {
            return Err(corrupt(&host.service, "the account this device knows is not there any more"));
        };
        Service::known(host, &stored, people)
    }

    /// Deletes the keys of this device and its copies of the account and the spaces, after the device was removed from the account. It can join again with
    /// a new code, and then gets new keys. If the function returns an error, call it again: parts that are already deleted are skipped.
    ///
    /// # Errors
    ///
    /// `Denied` if the device is still in the account, also during a lockdown. `Conflict` if the list of the account has two different histories and no
    /// owner has decided which one is right. Also the errors of the drive, the keyring and the disk.
    pub fn forget_device(&self) -> Result<()> {
        let inner = &self.inner;
        let mut people = inner.lock();
        people.refresh(inner.host.drive.as_ref())?;
        if !people.is_removed(&inner.me.keys.id) {
            return Err(denied("this device is still in the account"));
        }
        // If the list has two histories, the device may still be a member in the other one, so it keeps its keys until an owner has decided.
        people.is_mended()?;
        if people.is_forked() {
            return Err(conflict(String::from("the list of the account, which has two histories")));
        }
        let host = &inner.host;
        let entry = entry_of(&host.service);
        let kept = host.state.join(format!("kept-{}", entry.rsplit('/').next().unwrap_or(&entry)));
        let cache = host.cache.as_ref().map(|dir| dir.join(hex(inner.me.account.as_bytes())));
        for folder in std::iter::once(kept).chain(cache) {
            match std::fs::remove_dir_all(&folder) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(DriveError::Io(format!("{}: {e}", folder.display()))),
                Ok(()) | Err(_) => {}
            }
        }
        // Delete the keys last: they are needed to connect, and so to call this function again after an error.
        host.keyring.delete(&entry).map_err(keyring)
    }

    /// The connection of a device that has the keys `stored`.
    fn known(host: Host, stored: &Stored, people: People) -> Result<Service> {
        if stored.account != hex(people.account.as_bytes()) {
            return Err(corrupt(&host.service, "it holds another account than the one this device joined"));
        }
        // A device that has copies has compared them.
        if let Some(pin) = load_seen(&host)?.people.filter(|_| !people.was_known).as_ref() {
            check_pin("the account", pin, people.head_as_of(pin.0 + 1))?;
        }
        let (keys, member, names) = stored.open()?;
        let account = people.account;
        let service = Service::over(host, Me { keys, member, names, account }, people)?;
        service.go_on();
        Ok(service)
    }

    /// Ends the join codes that are too old. And when somebody went and an owner has not gone over the
    /// spaces since (the program stopped in between, or a member took its own device out), an owner does.
    /// What fails keeps nobody from connecting: a space says it again when it is opened.
    fn go_on(&self) {
        let (drive, keys) = (self.inner.host.drive.as_ref(), &self.inner.me.keys);
        let taken = self.inner.people().and_then(|mut people| people.take_back(drive, &keys.id));
        self.inner.note(Work::TakeBackMembers, &taken);
        if self.inner.is_owner().unwrap_or(false) {
            let settled = self.inner.people().and_then(|mut people| people.settle_fork(drive, keys));
            self.inner.note(Work::SettleMembers, &settled);
        }
        self.inner.say_again();
        self.inner.note(Work::RaiseVersion, &self.raise());
        self.inner.note(Work::EndOldCodes, &self.inner.end_old_codes());
        let due = || -> Result<bool> {
            // A device that is out, or locked out, has nothing to do here.
            let Ok(people) = self.inner.people() else { return Ok(false) };
            let owner = people.members.get(&self.inner.me.member).is_some_and(crate::people::Member::is_owner);
            Ok(owner && people.taken.is_some_and(|seq| Some(seq) >= load_seen(&self.inner.host).ok().map(|seen| seen.passed)))
        };
        if due().unwrap_or(false) {
            // drop: it is in `Service::unfinished`, and is due again with the next connection and the next removal
            let _ = self.settle();
        }
    }

    /// What this device could not finish, of the work that it does by itself. An app shows it: a removal whose keys are not changed yet is none for the
    /// files that come. It is tried again when a space is opened or read, when this device writes, and when it connects.
    #[must_use]
    pub fn unfinished(&self) -> Vec<Unfinished> {
        let unfinished = self.inner.unfinished.lock().unwrap_or_else(PoisonError::into_inner);
        unfinished.iter().map(|(work, why)| Unfinished { work: work.clone(), why: why.clone() }).collect()
    }

    /// Raises the version of an older account, when this device is one of an owner. Older programs say then that they have to be updated.
    fn raise(&self) -> Result<()> {
        if !self.inner.is_owner()? || self.inner.people()?.format >= crate::people::FORMAT {
            return Ok(());
        }
        let mut people = self.inner.people()?;
        people.raise(self.inner.host.drive.as_ref(), &self.inner.me.keys)?;
        self.inner.remember(&people)
    }

    fn over(host: Host, me: Me, people: People) -> Result<Service> {
        let service = Service { inner: Arc::new(Inner { host, me, people: Mutex::new(people), checked: Mutex::new(None), unfinished: Mutex::default() }) };
        service.inner.note(Work::MendMembers, &service.inner.lock().is_mended());
        service.inner.remember_people()?;
        Ok(service)
    }

    /// Makes the account. `before` is what a first connection that stopped has left: its entry may
    /// still arrive, so its keys are used again.
    fn found(host: Host, login: &str, before: Option<Stored>) -> Result<Service> {
        let mut stored = match before {
            Some(stored) => stored,
            None => Stored {
                v: 1,
                account: String::new(),
                member: hex(&random::<16>()?),
                names: hex(&*Zeroizing::new(random::<32>()?)),
                keys: SecretKeys::generate()?.to_stored(),
            },
        };
        // The keyring first: an account whose only keys were never kept would be lost.
        save_stored(&host, &stored)?;
        let (keys, member, names) = stored.open()?;
        let name = seal_name(&names, &member, login)?;
        let people = match People::create(host.drive.as_ref(), &keys, member, name) {
            Ok(people) => people,
            Err(DriveError::Conflict { .. }) => {
                // An account is there. It is this device's own when an earlier answer was lost.
                match People::load(host.drive.as_ref(), Kept::default())? {
                    Some(people) if people.founder == keys.id => people,
                    _ => {
                        host.keyring.delete(&entry_of(&host.service)).map_err(keyring)?;
                        return Err(DriveError::Locked { drive: host.service });
                    }
                }
            }
            Err(e) => return Err(e),
        };
        stored.account = hex(people.account.as_bytes());
        save_stored(&host, &stored)?;
        let account = people.account;
        let people = People::load(host.drive.as_ref(), kept(&host, &stored)?)?.unwrap_or(people);
        let service = Service::over(host, Me { keys, member, names, account }, people)?;
        service.inner.note(Work::RaiseVersion, &service.raise());
        Ok(service)
    }

    /// Whether `text` has the form of a join code of this crate.
    #[must_use]
    pub fn is_join_code(text: &str) -> bool {
        text.trim().starts_with(JOIN_PREFIX)
    }

    /// The bytes of a join code, for a carrier with little room (a picture to scan). They are as secret as the code.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a text that is no code.
    pub fn code_bytes(code: &str) -> Result<Zeroizing<[u8; CODE_BYTES]>> {
        let (account, secret) = read_code(code)?;
        let account = id16("the join code", &account).map_err(|_| invalid("this is not a join code"))?;
        let mut out = Zeroizing::new([0u8; CODE_BYTES]);
        for (to, from) in out.iter_mut().zip(account.iter().chain(secret.iter())) {
            *to = *from;
        }
        Ok(out)
    }

    /// The join code that [`Service::code_bytes`] was made of.
    ///
    /// # Errors
    ///
    /// None for any bytes that a code can have.
    pub fn code_of_bytes(bytes: &[u8; CODE_BYTES]) -> Result<Zeroizing<String>> {
        let (account, rest) = bytes.split_at(16);
        let mut secret = Zeroizing::new([0u8; 32]);
        secret.copy_from_slice(rest);
        write_code(&hex(account), &secret)
    }

    /// Joins the account with the code another device made. The code works once.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a text that is no code, `Denied` for a code that was used, has expired or
    /// is of another account, `Conflict` when this device is in an account of this service already, `NotArrived` when only a part of the account is there yet.
    pub fn join(host: Host, code: &str) -> Result<Service> {
        let Code { account: its_account, keys: invite, package: package_key } = opened_code(code)?;
        check_drive(&host)?;
        let _held = hold_connect(&host)?;
        let Some(mut people) = People::load(host.drive.as_ref(), Kept::default())? else {
            check_empty(host.drive.as_ref())?;
            return Err(missing("the account"));
        };
        if hex(people.account.as_bytes()) != its_account {
            return Err(denied("this code is of another account"));
        }
        let before = match load_stored(&host)? {
            None => None,
            Some(stored) if stored.account != its_account => {
                return Err(conflict("this device (it holds the keys of another account of this service)"));
            }
            Some(stored) => {
                let device = stored.open()?.0.id;
                if !people.devices.contains_key(&device) {
                    // A join that stopped: its keys are used again.
                    Some(stored)
                } else if people.is_removed(&device) || People::load(host.drive.as_ref(), kept(&host, &stored)?)?.is_some_and(|people| people.is_forked()) {
                    // It was taken out, or it has read another list than the others and adds nothing any more: it starts over.
                    None
                } else {
                    return Err(conflict("this device (it has joined this account already)"));
                }
            }
        };
        let id = hex(invite.id.as_bytes());
        let at = invite_key(&id);
        let Some(sealed) = read(host.drive.as_ref(), &at, INVITE_LIMIT)? else {
            // drop: whether or not the others can be told, the code opens nothing any more, and that is the answer
            let _ = crate::codes::note_second_use(host.drive.as_ref(), &people, &invite);
            return Err(denied("this code was used already, or taken back"));
        };
        let what = "the keys of the invitation";
        let package: Package = serde_json::from_slice(&unseal(what, &package_key, at.as_bytes(), &sealed)?)
            .map_err(|e| corrupt(what, e.to_string()))?;
        let names = Zeroizing::new(unhex::<32>(what, &package.names)?);

        let member = people.invited(&invite.id).ok_or_else(|| denied("this invitation is not of this account"))?;
        // The name of the member is in the signed log: only the account's own key for names opens it.
        let own_name = people.members.get(&member).ok_or_else(|| missing("the member"))?;
        open_name(&names, &member, &own_name.name).map_err(|_| corrupt(what, "they are not of this account"))?;
        let keys = match &before {
            Some(stored) => stored.open()?.0,
            None => SecretKeys::generate()?,
        };
        // The keyring first: a code that was used up for keys nobody kept would be lost.
        let stored = Stored {
            v: 1,
            account: its_account,
            member: hex(member.as_bytes()),
            names: hex(names.as_slice()),
            keys: keys.to_stored(),
        };
        save_stored(&host, &stored)?;
        // What an earlier device of this computer has seen says nothing about this one. What the inviting device has seen does: a
        // drive that shows this one an older list of a space is refused, and nothing new is sealed for somebody who is out. It is
        // written before the code is used up, or a stop in between would forget it.
        let spaces = package.spaces.iter().map(|(space, note)| (space.clone(), note.newest.clone())).collect();
        change_seen(&host, |seen| *seen = Seen { spaces, ..Seen::default() })?;
        let joined = PeopleOp::Join { invite: id, keys: keys.public.clone() };
        // A drive that sends a write again can refuse the second one because the first is there.
        let is_in = || -> Result<bool> {
            Ok(People::load(host.drive.as_ref(), Kept::default())?.is_some_and(|people| people.devices.contains_key(&keys.id)))
        };
        match people.say(host.drive.as_ref(), &joined, &keys, Some(&invite)) {
            Ok(Added::Done) => {}
            Ok(Added::Refused(why)) => {
                if !is_in()? {
                    // drop: somebody else was a moment earlier; the refusal is the answer, also when they cannot be told
                    let _ = crate::codes::note_second_use(host.drive.as_ref(), &people, &invite);
                    // Not in, for good. The refusal is what matters, not an entry that stays.
                    let _ = host.keyring.delete(&entry_of(&host.service));
                    return Err(why);
                }
            }
            // The drive refused the entry, or gave no answer. The keys stay: the same code goes on with them when the drive takes entries again.
            Err(why) => {
                if !is_in()? {
                    return Err(why);
                }
            }
        }
        for (space, sealed) in &package.spaces {
            sealed.keep_for(&host, space, &keys)?;
        }
        // The package opens with the code only, and the code is used up. A delete that fails leaves
        // a sealed object that nobody needs.
        let _ = host.drive.delete(&at);
        let people = People::load(host.drive.as_ref(), kept(&host, &stored)?)?.ok_or_else(|| missing("the account"))?;
        let account = people.account;
        Service::over(host, Me { keys, member, names, account }, people)
    }

    /// A code that adds one more device of this member. It works once, for seven days. It carries the keys
    /// of the spaces the member reads: a code that ends without a device costs each of them a new key.
    ///
    /// # Errors
    ///
    /// `Denied` while this device may not act, and what the drive says.
    pub fn invite_device(&self) -> Result<Zeroizing<String>> {
        let inner = &self.inner;
        let mut spaces = BTreeMap::new();
        for id in self.space_ids()? {
            // A space this device cannot open, or that is damaged, keeps nobody from adding a device: the
            // new one gets that key from a device that has it.
            match Space::open_id(self, id).and_then(|space| space.map_or(Ok(None), |space| space.package())) {
                Ok(Some(sealed)) => drop(spaces.insert(hex(id.as_bytes()), sealed)),
                Err(e) if of_the_drive(&e) => return Err(e),
                Ok(None) | Err(_) => {}
            }
        }
        inner.invite(inner.me.member, None, spaces)
    }

    /// A code for a new member of the account, called `name`. The member sees no space until a
    /// manager grants it a role there. Somebody of that name whose code was taken back or has ended, and who never came, is invited anew.
    ///
    /// # Errors
    ///
    /// `Conflict` for a name that is taken, `Denied` for a device whose member is a plain member, `InvalidConfig` for a name that is none.
    pub fn invite_member(&self, name: &str) -> Result<Zeroizing<String>> {
        check_name(name)?;
        self.inner.end_old_codes()?;
        let never_came = self.inner.invited_in_vain(name)?;
        for id in &never_came {
            // Nobody can join as this one any more: every code for it is over.
            self.inner.append(&PeopleOp::RemoveMember { member: hex(id.as_bytes()) }, None)?;
        }
        if !never_came.is_empty() {
            self.settle()?;
        }
        self.inner.invite(MemberId::from_bytes(random::<16>()?), Some(name), BTreeMap::new())
    }

    /// The devices of the account that were not removed, the oldest first.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn devices(&self) -> Result<Vec<DeviceInfo>> {
        let people = self.inner.people()?;
        let mut out = people
            .devices
            .iter()
            .filter(|(id, _)| !people.is_removed(id))
            .map(|(id, d)| {
                Ok(DeviceInfo {
                    id: hex(id.as_bytes()),
                    member: self.inner.name_of(&people, &d.member)?,
                    joined: d.joined,
                    own: *id == self.inner.device_id(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        out.sort_by(|a, b| (a.joined, &a.id).cmp(&(b.joined, &b.id)));
        Ok(out)
    }

    /// The join codes that can still be used.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn invitations(&self) -> Result<Vec<Invitation>> {
        let _ = self.inner.end_old_codes();
        let people = self.inner.people()?;
        let now = now();
        people
            .invites
            .iter()
            .filter(|(_, i)| i.state == InviteState::Open && !i.is_over(now))
            .map(|(id, i)| {
                let maker = people.devices.get(&i.by).ok_or_else(|| missing("the device"))?.member;
                Ok(Invitation {
                    id: hex(id.as_bytes()),
                    member: self.inner.name_of(&people, &i.member)?,
                    by: self.inner.name_of(&people, &maker)?,
                    device: hex(i.by.as_bytes()),
                    made: i.made,
                    until: i.until,
                })
            })
            .collect()
    }

    /// Takes a join code back that nobody has used. Whoever has it does not join any more, and the spaces
    /// whose keys it carries get new ones. Answers as [`Service::remove_member`].
    ///
    /// # Errors
    ///
    /// `NotFound` for an id that is no invitation, `Conflict` for one that was used or is over,
    /// `Denied` for a member that is no owner and neither made it nor joins with it.
    pub fn withdraw(&self, id: &str) -> Result<Vec<String>> {
        let device = DeviceId::from_bytes(id16("an invitation", id).map_err(|_| invalid("the id of an invitation has 32 hex digits"))?);
        if self.inner.people()?.invited(&device).is_none() {
            return Err(missing("the invitation"));
        }
        self.inner.append(&PeopleOp::Withdraw { invite: id.to_string() }, None)?;
        self.settle()
    }

    /// The members of the account.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn members(&self) -> Result<Vec<MemberInfo>> {
        let people = self.inner.people()?;
        people
            .members
            .iter()
            .filter(|(id, _)| people.is_member(id, people.next))
            .map(|(id, m)| {
                Ok(MemberInfo {
                    id: hex(id.as_bytes()),
                    name: self.inner.me.shown_name(id, &m.name),
                    owner: m.is_owner(),
                    rank: m.rank(),
                    devices: people.active_devices(id).iter().map(|(d, _)| hex(d.as_bytes())).collect(),
                })
            })
            .collect()
    }

    /// Makes the member called `name` an owner, an administrator or a plain member; the id of the member serves for the name, here and in every call
    /// that takes one. A lower rank ends the join codes it made for others, and the recovery code when it was the owner who set it: make a new one
    /// ([`AccountInfo::recovery`]). Its roles in the spaces are another thing: they stay.
    ///
    /// An owner may give up his own rank so. First it looks that nobody loses anything: it refuses, and does nothing, when only the recovery code that
    /// ends could still open some spaces.
    ///
    /// Answers as [`Service::remove_member`]. Called again, it goes on where it stopped.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that is no member, `Conflict` for one that several have, `Denied` for a device whose member is no owner, for the last
    /// owner, and for a member that has not joined yet.
    pub fn set_rank(&self, name: &str, rank: Rank) -> Result<Vec<String>> {
        let id = self.inner.member_named(name)?;
        let before = self.inner.people()?.members.get(&id).map(crate::people::Member::rank);
        if before != Some(rank) {
            if rank < Rank::Owner && self.inner.people()?.code_is_of(&id) {
                let (_, closed) = self.closed_without(|_, _| false, true)?;
                refuse(
                    closed,
                    "only the recovery code opens some spaces, and it ends with the rank. Open them on a device first, with the code. They are",
                )?;
            }
            self.raise()?;
            self.inner.append(&PeopleOp::Rank { member: hex(id.as_bytes()), rank }, None)?;
        }
        if before.is_none_or(|before| rank <= before) {
            return self.settle();
        }
        Ok(Vec::new())
    }

    /// Takes a member out of the account: its devices are refused, its roles and links end, the join codes
    /// it made and those made for it are over, and every space it could read gets a new key.
    ///
    /// Answers the names of the spaces that did not get one yet, because this member does not manage them.
    /// In those nobody writes until one of their managers has opened the space, and until then the chain of the space can still get an entry
    /// that the removed member signed as of before. An owner that finds a space without any manager left becomes its manager.
    ///
    /// The recovery code of an owner who goes ends: make a new one.
    ///
    /// First it looks that nobody who stays loses anything: uploads that wait are taken into the spaces, and
    /// it refuses, and does nothing, when nobody else could open some spaces any more, or when files wait
    /// where this member cannot take them in. `at_once` does not look: the first thing that happens is that
    /// the member is out.
    ///
    /// Called again for a member that is out already, it goes on where it stopped.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that never was a member, `Denied` for a device whose member may not remove it, and
    /// for the refusal above: it names the spaces. After any other error call it again.
    pub fn remove_member(&self, name: &str, at_once: bool) -> Result<Vec<String>> {
        match self.inner.member_named(name) {
            Ok(id) => {
                let code_leaves = self.inner.people()?.code_is_of(&id);
                let left = if at_once { Vec::new() } else { self.before_leaving(&id, code_leaves, |_, member| *member == id)? };
                let entry = self.inner.append(&PeopleOp::RemoveMember { member: hex(id.as_bytes()) }, None)?;
                let noted = note_late(&left, id, entry);
                let waiting = self.settle()?;
                take_in_late(&left);
                return noted.map(|()| waiting);
            }
            Err(DriveError::NotFound { .. }) if self.inner.was_member(name)? => {}
            Err(e) => return Err(e),
        }
        self.settle()
    }

    /// Takes one device out of the account, by its id, ends the join codes it made, and gives every space
    /// it could read a new key. Answers and refuses as [`Service::remove_member`], and goes on as it does.
    ///
    /// For a device that is replaced: the links that take files, and those to one document, that this member made on it go on,
    /// signed by the device that asks. With `at_once`, for one that is stolen, they take no more files and open no document:
    /// whoever has the device could have made some for itself.
    ///
    /// # Errors
    ///
    /// `NotFound` for an id that is no device, `Denied` when this device may not remove it, and for the
    /// only device of a member: it could not come back.
    pub fn remove_device(&self, device: &str, at_once: bool) -> Result<Vec<String>> {
        let id = DeviceId::from_bytes(id16("a device id", device).map_err(|_| invalid("a device id has 32 hex digits"))?);
        let member = {
            let people = self.inner.people()?;
            if people.is_removed(&id) {
                drop(people);
                return self.settle();
            }
            people.devices.get(&id).ok_or_else(|| missing("the device"))?.member
        };
        let own = id == self.inner.device_id();
        let (mut left, mut links) = (Vec::new(), Vec::new());
        if !at_once {
            left = self.before_leaving(&member, false, |leaves, _| *leaves == id)?;
            for left in left.iter().filter(|_| !own) {
                let made = if left.space.role().is_ok() {
                    left.space.take_over_document_links(&id)?;
                    crate::links::links_made_on(&left.space, &id)?
                } else {
                    Vec::new()
                };
                links.push(made);
            }
        }
        let entry = self.inner.append(&PeopleOp::RemoveDevice { device: device.to_string() }, None)?;
        if own {
            // It has just taken itself out. What is left to do is for those who stay.
            return Ok(Vec::new());
        }
        let mut first = note_late(&left, member, entry);
        for (left, links) in left.iter().zip(&links) {
            first = first.and(crate::links::take_over_links(&left.space, links));
        }
        let waiting = self.settle()?;
        take_in_late(&left);
        first.map(|()| waiting)
    }

    /// What has to happen while a member, or the device of it that `leaves` names, is still here: nobody
    /// else may be left without the key of a space, and the uploads that wait are taken in. Answers the
    /// spaces, and what lay in each before that. A damaged space keeps nobody in the account.
    fn before_leaving(&self, member: &MemberId, code_leaves: bool, leaves: impl Fn(&DeviceId, &MemberId) -> bool) -> Result<Vec<Left>> {
        let mut stuck = Vec::new();
        let (all, closed) = self.closed_without(leaves, code_leaves)?;
        let mut left = Vec::new();
        for space in all.into_iter().filter(|_| closed.is_empty()) {
            let sends = space.takes_from(member)?;
            // Listed before the uploads are taken in: what is not in this list has landed since.
            let had = sends.then(|| uploads::boxes(&space)).transpose()?;
            if !space.take_in_uploads()? && sends {
                stuck.push(space.name().to_string());
            }
            left.push(Left { space, had });
        }
        refuse(
            closed,
            "nobody else has the key of some spaces yet. Open them on a device that stays, or make a recovery code on one \
             that has the key. They are",
        )?;
        refuse(
            stuck,
            "files that were sent wait in some spaces, and this member cannot take them in. One of their managers does \
             it by opening the space. They are",
        )?;
        Ok(left)
    }

    /// The spaces, and the names of those that nobody could open any more without the devices that `leaves` names, and without the recovery code when
    /// `code_leaves`. A damaged space is left out.
    /// The spaces that nobody could open any more when the member `name` (or its id) goes, because nobody else has the key yet. [`Service::remove_member`]
    /// asks this itself, but for `at_once`: whoever wants a member out at once asks here first, or what is in those spaces is lost.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that is no member, and what the drive says.
    pub fn closed_without_member(&self, name: &str) -> Result<Vec<String>> {
        let id = self.inner.member_named(name)?;
        let code_leaves = self.inner.people()?.code_is_of(&id);
        Ok(self.closed_without(|_, member| *member == id, code_leaves)?.1)
    }

    /// The same of one device, by its id.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for what is no id of a device, and what the drive says.
    pub fn closed_without_device(&self, device: &str) -> Result<Vec<String>> {
        let id = DeviceId::from_bytes(id16("a device id", device).map_err(|_| invalid("a device id has 32 hex digits"))?);
        Ok(self.closed_without(|leaves, _| *leaves == id, false)?.1)
    }

    fn closed_without(&self, leaves: impl Fn(&DeviceId, &MemberId) -> bool, code_leaves: bool) -> Result<(Vec<Space>, Vec<String>)> {
        let (mut all, mut closed) = (Vec::new(), Vec::new());
        for id in self.space_ids()? {
            match Space::open_any(self, id).and_then(|space| Ok((space.opens(&leaves, code_leaves)?, space))) {
                Ok((opens, space)) => {
                    if opens == (true, false) {
                        closed.push(space.name().to_string());
                    }
                    all.push(space);
                }
                Err(e) if of_the_drive(&e) => return Err(e),
                Err(_) => {}
            }
        }
        Ok((all, closed))
    }

    /// Goes over every space after somebody went: a key that is known outside is replaced, and the chain of
    /// each gets an entry from after the removal. A space that fails keeps nobody in the others; the first
    /// error is the answer. Otherwise the names of the spaces that wait for one of their managers.
    fn settle(&self) -> Result<Vec<String>> {
        let settled = self.settle_spaces();
        self.inner.note(Work::NewKeys, &settled);
        settled
    }

    fn settle_spaces(&self) -> Result<Vec<String>> {
        let entries = self.inner.people()?.next;
        let mut first = self.inner.end_old_codes().and_then(|()| self.inner.clear_packages());
        let mut waiting = Vec::new();
        let mut spaces = Vec::new();
        for id in self.space_ids()? {
            match Space::open_any(self, id).and_then(|space| Ok((space.settle_keys()?, space))) {
                Ok((waits, space)) => {
                    waiting.extend(waits.then(|| space.name().to_string()));
                    spaces.push(space);
                }
                Err(e) => first = first.and(Err(e)),
            }
        }
        // The keys of all spaces are first: a log can be long.
        for space in spaces {
            first = first.and(space.close_logs());
        }
        // A space that is damaged is so the next time, too: only what the drive failed at is done again.
        if !first.as_ref().is_err_and(of_the_drive) {
            change_seen(&self.inner.host, |seen| seen.passed = seen.passed.max(entries))?;
        }
        first?;
        waiting.sort();
        Ok(waiting)
    }

    /// A new recovery code. It is nobody's yet: show it, let the user write it down and type it, and give
    /// what was typed to [`Service::set_recovery_code`].
    ///
    /// # Errors
    ///
    /// Without random bytes.
    pub fn new_recovery_code() -> Result<Zeroizing<String>> {
        let code = Zeroizing::new(random::<{ recovery_code::CODE_BYTES }>()?);
        Ok(recovery_code::code_to_text(&code))
    }

    /// Makes `code` the recovery code of the account. An account has one; `old` is the code it has, to
    /// replace it. Then every space gets a new key, which the old code does not open. Called again with the
    /// same code, it goes on where it stopped.
    ///
    /// Answers the names of the spaces the code does not open yet, because this device has no key of
    /// them: it opens them when a device that has the key looked.
    ///
    /// # Errors
    ///
    /// `Conflict` when there is another code and `old` is none, `Denied` for a wrong `old` or a device
    /// whose member is no owner, `InvalidConfig` for a text that is no code.
    pub fn set_recovery_code(&self, code: &str, old: Option<&str>) -> Result<Vec<String>> {
        let keys = recovery_keys(code)?;
        let has = self.inner.people()?.recovery.clone();
        let old = match (has, old) {
            (Some(has), _) if has == keys.public => return self.settle_code(),
            (Some(_), None) => return Err(conflict("the recovery code (the account has one: it is needed to replace it)")),
            (Some(has), Some(old)) => {
                let old = recovery_keys(old)?;
                if old.public != has {
                    return Err(denied("this is not the recovery code of the account"));
                }
                Some(old)
            }
            (None, _) => None,
        };
        self.inner.append(&PeopleOp::Recovery { keys: keys.public.clone() }, old.as_ref())?;
        self.settle_code()
    }

    /// [`Service::settle`], and the names of the spaces the recovery code does not open besides.
    fn settle_code(&self) -> Result<Vec<String>> {
        let mut names = self.settle()?;
        for id in self.space_ids()? {
            let space = Space::open_any(self, id)?;
            if space.lacks_code()? {
                names.push(space.name().to_string());
            }
        }
        names.sort();
        names.dedup();
        Ok(names)
    }

    /// Refuses every device but this one until the recovery code cancels it, ends every open join code,
    /// and gives every space this member manages a new key that only this device and the recovery code open.
    ///
    /// Answers the names of the spaces it does not manage: nobody writes in them during the lockdown.
    /// Afterwards the devices that may act again go on there under the key they have; one that was taken out
    /// meanwhile costs them a new key, as always. Called again on the same device, it goes on where it
    /// stopped.
    ///
    /// # Errors
    ///
    /// `Denied` for a device whose member is no owner, and for an account without a recovery code:
    /// nobody could cancel the lockdown.
    pub fn lockdown(&self) -> Result<Vec<String>> {
        let (locked, code) = {
            let people = self.inner.people()?;
            // This device may act, so a lockdown that is on is its own.
            (people.locked_by().is_some(), people.recovery.is_some())
        };
        if !code {
            return Err(denied("make a recovery code first: only the code cancels a lockdown"));
        }
        if !locked {
            self.inner.append(&PeopleOp::Lockdown, None)?;
        }
        self.settle()
    }

    /// Cancels the lockdown with the recovery code. Every device of the account that is not removed
    /// may act again: take the one that was lost out first, on the device that locked the account down.
    /// Works on a device the lockdown refuses, too.
    ///
    /// Then it seals the keys of the spaces, with the code, to the devices that do not have them. When no
    /// lockdown is on it does that alone: it finishes a cancel that stopped, and opens a space whose last
    /// device with a key is lost. Answers the names of the spaces where a device goes without a key,
    /// because the code does not open them.
    ///
    /// # Errors
    ///
    /// `Denied` for another code, `InvalidConfig` for a text that is no code.
    pub fn lockdown_cancel(&self, code: &str) -> Result<Vec<String>> {
        let keys = recovery_keys(code)?;
        let inner = &self.inner;
        {
            let mut people = inner.lock();
            people.refresh(inner.host.drive.as_ref())?;
            if people.recovery.as_ref() != Some(&keys.public) {
                return Err(denied("this is not the recovery code of the account"));
            }
            if people.locked_by().is_some() {
                let what = PeopleOp::LockdownCancel { device: hex(inner.me.keys.id.as_bytes()) };
                people.append(inner.host.drive.as_ref(), &what, &keys, None)?;
            }
        }
        inner.remember_people()?;
        let (mut first, mut without) = (Ok(()), Vec::new());
        for id in self.space_ids()? {
            match Space::open_any(self, id).and_then(|space| Ok((space.reopen_with(&keys)?, space.name().to_string()))) {
                Ok((true, name)) => without.push(name),
                Ok((false, _)) => {}
                Err(e) => first = first.and(Err(e)),
            }
        }
        without.sort();
        first.map(|()| without)
    }

    /// What the account says of itself. Works on a device that may not act.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn info(&self) -> Result<AccountInfo> {
        let inner = &self.inner;
        let mut people = inner.lock();
        people.refresh(inner.host.drive.as_ref())?;
        let member = people.members.get(&inner.me.member).ok_or_else(|| corrupt("the account", "it lost this member"))?;
        Ok(AccountInfo {
            account: hex(people.account.as_bytes()),
            member: inner.me.open_name(&inner.me.member, &member.name)?,
            device: hex(inner.me.keys.id.as_bytes()),
            locked_down: people.locked_by().is_some(),
            active: people.is_active(&inner.me.keys.id, people.next),
            recovery: people.recovery.is_some(),
        })
    }

    /// Opens the space `name`, or makes it when it is not there and `create` says so.
    ///
    /// # Errors
    ///
    /// `NotFound` when there is no such space for this member, `Denied` when it may make none.
    pub fn space(&self, name: &str, create: bool) -> Result<Space> {
        if name.is_empty() || name.len() > SPACE_NAME_MAX || name.chars().any(char::is_control) {
            return Err(invalid(format!("a space has a name of 1 to {SPACE_NAME_MAX} bytes, without control characters")));
        }
        let tag = self.inner.space_tag(name);
        let mut last = missing(format!("the space {name}"));
        for _ in 0..CREATE_ATTEMPTS {
            let there = self.inner.people()?.space_tagged(&tag);
            if let Some(id) = there {
                return match Space::open_id(self, id)? {
                    Some(space) => Ok(space),
                    None if create => Err(denied(format!("there is a space \"{name}\" and this member has no role in it"))),
                    None => Err(last),
                };
            }
            if !create {
                return Err(last);
            }
            match Space::create(self, name) {
                // Another device made it, or the account changed under it: look again.
                Err(e @ DriveError::Conflict { .. }) => last = e,
                other => return other,
            }
        }
        Err(last)
    }

    /// The names of the spaces this member has a role in, sorted. A damaged space that this device has read
    /// before is among them, and says what is wrong when it is opened.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn space_names(&self) -> Result<Vec<String>> {
        self.go_on();
        let mut names = Vec::new();
        for id in self.space_ids()? {
            match Space::open_id(self, id) {
                Ok(Some(space)) => names.push(space.name().to_string()),
                Err(e) if of_the_drive(&e) => return Err(e),
                Err(_) if self.inner.index_seen(&id)? > 0 => names.extend(self.inner.name_of_space(&id)?),
                Ok(None) | Err(_) => {}
            }
        }
        names.sort();
        Ok(names)
    }

    /// The ids of every space of the account.
    fn space_ids(&self) -> Result<Vec<SpaceId>> {
        Ok(self.inner.people()?.spaces.keys().copied().collect())
    }
}

/// A space that somebody leaves, and the uploads that lay there before those that wait were taken in. `None`
/// where the one who leaves sends nothing.
struct Left {
    space: Space,
    had: Option<BTreeSet<String>>,
}

/// Right after the entry `entry` took `member`, or a device of it, out: notes the uploads that landed since
/// they were listed. All spaces are listed first, so that the moment is short for the last one, too.
fn note_late(left: &[Left], member: MemberId, entry: u64) -> Result<()> {
    let listed = left.iter().map(|left| left.had.as_ref().map(|had| uploads::late_boxes(&left.space, had)));
    let listed: Vec<Option<Result<Vec<String>>>> = listed.collect();
    let mut first = Ok(());
    for (left, late) in left.iter().zip(listed) {
        let ended = Ended::Account { member, entry };
        first = first.and(late.map_or(Ok(()), |late| late.and_then(|late| uploads::note(&left.space, &late, &ended))));
    }
    first
}

/// Takes in what was noted, where this device can. Where it cannot the next one that writes there does.
fn take_in_late(left: &[Left]) {
    for left in left.iter().filter(|left| left.had.is_some()) {
        let _ = left.space.take_in_uploads();
    }
}

/// Refuses what would shut the spaces `names`.
fn refuse(mut names: Vec<String>, why: &str) -> Result<()> {
    if names.is_empty() {
        return Ok(());
    }
    names.sort();
    Err(denied(format!("nothing was done, because {why}: {}", names.join(", "))))
}

/// The folder of the packages of the join codes.
const INVITES: &str = "people/i/";

fn invite_key(id: &str) -> String {
    format!("{INVITES}{id}.box")
}

pub(crate) fn recovery_keys(code: &str) -> Result<SecretKeys> {
    let secret = recovery_code::code_from_text(code).map_err(|_| invalid("this is not a recovery code"))?;
    SecretKeys::of_secret(secret.expose())
}

impl Inner {
    /// The people log as this device knows it, without a look at the drive.
    pub(crate) fn lock(&self) -> MutexGuard<'_, People> {
        self.people.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// [`Inner::people`], read from the drive now, however short ago that was.
    pub(crate) fn people_now(&self) -> Result<MutexGuard<'_, People>> {
        *self.checked.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.people()
    }

    /// The people log as it is now. An error when this device may not act.
    pub(crate) fn people(&self) -> Result<MutexGuard<'_, People>> {
        let mut people = self.lock();
        let mut checked = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        if checked.is_none_or(|at| at.elapsed() >= self.host.recheck) {
            if people.refresh(self.host.drive.as_ref())? {
                self.remember(&people)?;
            }
            self.note(Work::MendMembers, &people.is_mended());
            *checked = Some(Instant::now());
        }
        if !people.is_active(&self.me.keys.id, people.next) {
            let gone = people.devices.get(&self.me.keys.id).is_none_or(|_| people.locked_by().is_none());
            return Err(denied(if gone {
                "this device was removed from the account: join again with a new code"
            } else {
                "the account is locked down: only the recovery code cancels it"
            }));
        }
        Ok(people)
    }

    /// Keeps `work` as unfinished when it failed, and takes it off the list when it did not.
    pub(crate) fn note<T>(&self, work: Work, result: &Result<T>) {
        let mut unfinished = self.unfinished.lock().unwrap_or_else(PoisonError::into_inner);
        match result {
            Ok(_) => drop(unfinished.remove(&work)),
            Err(why) => drop(unfinished.insert(work, why.clone())),
        }
    }

    fn remember_people(&self) -> Result<()> {
        self.remember(&self.lock())
    }

    fn remember(&self, people: &People) -> Result<()> {
        let pin = (people.next.saturating_sub(1), hex(people.head.as_bytes()));
        change_seen(&self.host, |seen| {
            if people.was_wrong {
                // What was done in the spaces was done for another list.
                (seen.passed, seen.closed) = (0, BTreeMap::new());
            }
            // Another window of this device may be ahead.
            if people.was_wrong || seen.people.as_ref().is_none_or(|have| have.0 <= pin.0) {
                seen.people = Some(pin);
            }
        })
    }

    /// The newest entry of the chain of `space` this device has seen.
    pub(crate) fn space_pin(&self, space: &SpaceId) -> Result<Option<(u64, String)>> {
        Ok(load_seen(&self.host)?.spaces.get(&hex(space.as_bytes())).cloned())
    }

    pub(crate) fn remember_space(&self, space: &SpaceId, seq: u64, head: &Hash32) -> Result<()> {
        let (space, pin) = (hex(space.as_bytes()), (seq, hex(head.as_bytes())));
        change_seen(&self.host, |seen| {
            if seen.spaces.get(&space).is_none_or(|have| have.0 <= pin.0) {
                seen.spaces.insert(space, pin);
            }
        })
    }

    /// After which losses the logs of `space` were closed last, as far as this device knows.
    pub(crate) fn closed_logs(&self, space: &SpaceId) -> Result<Option<String>> {
        Ok(load_seen(&self.host)?.closed.get(&hex(space.as_bytes())).cloned())
    }

    pub(crate) fn remember_closed_logs(&self, space: &SpaceId, loss: String) -> Result<()> {
        change_seen(&self.host, |seen| {
            seen.closed.insert(hex(space.as_bytes()), loss);
        })
    }

    /// The last line of a log of `space` that this device has read.
    pub(crate) fn seen_log(&self, space: &SpaceId, log: &str) -> Result<(u32, Option<crate::log::Seen>)> {
        let (seen, name) = (load_seen(&self.host)?, log_place(space, log));
        Ok((seen.turns.get(&name).copied().unwrap_or(0), seen.logs.get(&name).cloned()))
    }

    pub(crate) fn forget_log(&self, space: &SpaceId, log: &str) -> Result<()> {
        change_seen(&self.host, |seen| {
            let name = log_place(space, log);
            seen.logs.remove(&name);
            *seen.turns.entry(name).or_default() += 1;
        })
    }

    pub(crate) fn remember_log(&self, space: &SpaceId, log: &str, place: crate::log::Seen) -> Result<()> {
        if self.seen_log(space, log)?.1.is_some_and(|seen| seen.number >= place.number) {
            return Ok(());
        }
        change_seen(&self.host, |seen| {
            let name = log_place(space, log);
            // Another window of this device may be ahead. A device that saw more logs than this goes on without the memory of the others.
            let has_room = seen.logs.len() < LOGS_SEEN_MAX || seen.logs.contains_key(&name);
            if has_room && seen.logs.get(&name).is_none_or(|have| have.number < place.number) {
                seen.logs.insert(name, place);
            }
        })
    }

    /// The newest epoch in which this device has read the index of `space`; 0 for none.
    pub(crate) fn index_seen(&self, space: &SpaceId) -> Result<u32> {
        Ok(load_seen(&self.host)?.indexes.get(&hex(space.as_bytes())).copied().unwrap_or(0))
    }

    pub(crate) fn remember_index(&self, space: &SpaceId, epoch: u32) -> Result<()> {
        if self.index_seen(space)? >= epoch {
            return Ok(());
        }
        change_seen(&self.host, |seen| {
            let have = seen.indexes.entry(hex(space.as_bytes())).or_default();
            *have = epoch.max(*have);
        })
    }

    /// Whether the member of this device is an owner of the account.
    pub(crate) fn is_owner(&self) -> Result<bool> {
        Ok(self.people()?.members.get(&self.me.member).is_some_and(crate::people::Member::is_owner))
    }

    /// Whether somebody called `name` was a member and is out.
    fn was_member(&self, name: &str) -> Result<bool> {
        let people = self.people()?;
        let mut gone = people.members.iter().filter(|(id, _)| !people.is_member(id, people.next));
        Ok(if is_id(name) {
            gone.any(|(id, _)| hex(id.as_bytes()).eq_ignore_ascii_case(name))
        } else {
            gone.any(|(id, member)| self.me.shown_name(id, &member.name) == name)
        })
    }

    /// Ends the join codes that are too old, for good: until an entry says so, a clock that is set back
    /// could still join with one.
    pub(crate) fn end_old_codes(&self) -> Result<()> {
        let (old, at_once) = {
            let people = self.people()?;
            // What is left of the log then is for what an owner does.
            let old = if people.is_nearly_full() { Vec::new() } else { people.too_old() };
            (old, people.format > 1)
        };
        if old.is_empty() {
            return Ok(());
        }
        if at_once {
            return match self.append(&PeopleOp::Expire, None) {
                Ok(_) | Err(DriveError::Conflict { .. }) => self.clear_packages(),
                Err(e) => Err(e),
            };
        }
        for id in old {
            match self.append(&PeopleOp::Withdraw { invite: hex(id.as_bytes()) }, None) {
                // Another device did it, or somebody joined in time.
                Ok(_) | Err(DriveError::Conflict { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        self.clear_packages()
    }

    /// Deletes the packages of the join codes that are over.
    fn clear_packages(&self) -> Result<()> {
        let packages = list_all(self.host.drive.as_ref(), INVITES)?;
        // Read after the list: a package without an entry is of a code that is being made.
        let people = self.people()?;
        for object in packages {
            let id = object.key.strip_prefix(INVITES).and_then(|k| k.strip_suffix(".box")).and_then(|id| id16("", id).ok());
            let invite = id.and_then(|id| people.invites.get(&DeviceId::from_bytes(id)));
            if invite.is_some_and(|i| i.state != InviteState::Open) {
                self.host.drive.delete(&object.key)?;
            }
        }
        Ok(())
    }

    /// Says again what this device said and was lost, because the drive had another list than it had read, and that one was right.
    fn say_again(&self) {
        self.note(Work::SayAgainMembers, &self.try_to_say_again());
    }

    /// An error for the first one that waits for the next time.
    fn try_to_say_again(&self) -> Result<()> {
        let again = self.people()?.to_say_again(&self.me.keys.id);
        let mut waits = Ok(());
        for (key, what) in again {
            let mut people = self.people()?;
            let said = if people.is_to_say_again(&what) { people.say(self.host.drive.as_ref(), &what, &self.me.keys, None) } else { Ok(Added::Done) };
            waits = waits.and(match said {
                Ok(Added::Refused(why)) if people.refuses_for_now(&what) => Err(why),
                Ok(Added::Done | Added::Refused(_)) => people.kept.forget(&key),
                Err(why) => Err(why),
            });
        }
        waits
    }

    /// Appends `what` to the people log and answers its number.
    pub(crate) fn append(&self, what: &PeopleOp, second: Option<&SecretKeys>) -> Result<u64> {
        let (added, number) = self.say(what, second)?;
        added.done().map(|()| number)
    }

    /// [`Inner::append`] for a caller who has to know whether the rules refused it. The number is that of the newest entry.
    pub(crate) fn say(&self, what: &PeopleOp, second: Option<&SecretKeys>) -> Result<(Added, u64)> {
        self.say_again();
        let mut people = self.people()?;
        let added = people.say(self.host.drive.as_ref(), what, &self.me.keys, second)?;
        match added {
            Added::Done => self.remember(&people)?,
            Added::Refused(_) => {}
        }
        Ok((added, people.next - 1))
    }

    fn invite(
        &self,
        member: MemberId,
        name: Option<&str>,
        spaces: BTreeMap<String, KeyNote>,
    ) -> Result<Zeroizing<String>> {
        let secret = Zeroizing::new(random::<32>()?);
        let invite = SecretKeys::of_secret(&secret)?;
        let id = hex(invite.id.as_bytes());
        let at = invite_key(&id);
        let with_keys = !spaces.is_empty();
        let package = Package { names: hex(self.me.names.as_slice()), spaces };
        let plain = serde_json::to_vec(&package).map(Zeroizing::new).map_err(|e| corrupt("an invitation", e.to_string()))?;
        let sealed = seal("an invitation", &blake3_derive_key(PACKAGE_KEY, secret.as_slice()), at.as_bytes(), &plain)?;
        self.host.drive.put(&at, &sealed)?;
        let what = PeopleOp::Invite {
            invite: invite.public.clone(),
            member: hex(member.as_bytes()),
            name: name.map(|name| self.me.seal_name(&member, name)).transpose()?,
            until: now().saturating_add(INVITE_SECS),
            with_keys,
        };
        if let Err(e) = self.append(&what, None) {
            // Nobody can use the package without the entry. The refusal is what matters.
            let _ = self.host.drive.delete(&at);
            return Err(e);
        }
        write_code(&hex(self.me.account.as_bytes()), &secret)
    }

    /// The member with the id `name`, else the one called so. Two of one name are an error: a changed program of an administrator lets a second
    /// one in under a name that is there, and what is meant for the first must not go to it.
    pub(crate) fn member_named(&self, name: &str) -> Result<MemberId> {
        let people = self.people()?;
        let here = || people.members.iter().filter(|(id, _)| people.is_member(id, people.next));
        if is_id(name) {
            let found = here().find(|(id, _)| hex(id.as_bytes()).eq_ignore_ascii_case(name));
            return found.map(|(id, _)| *id).ok_or_else(|| missing(format!("the member {name}")));
        }
        let mut named = here().filter(|(id, member)| self.me.shown_name(id, &member.name) == name).map(|(id, _)| *id);
        match (named.next(), named.next()) {
            (Some(id), None) => Ok(id),
            (None, _) => Err(missing(format!("the member {name}"))),
            (Some(_), Some(_)) => Err(conflict(format!("the name \"{name}\" (several members have it: say which one by its id)"))),
        }
    }

    /// The members called `name` who never came and can come no more, because each code for them is over.
    ///
    /// `Conflict` when somebody of that name is there, or still can come.
    fn invited_in_vain(&self, name: &str) -> Result<Vec<MemberId>> {
        let people = self.people()?;
        let called_so: Vec<MemberId> = people.members.iter().filter(|(id, member)| people.is_member(id, people.next) && self.me.shown_name(id, &member.name) == name).map(|(id, _)| *id).collect();
        let is_there = |id: &MemberId| people.devices.values().any(|device| device.member == *id) || people.invites.values().any(|invite| invite.member == *id && invite.state == InviteState::Open);
        if called_so.iter().any(is_there) {
            return Err(conflict(format!("the name \"{name}\"")));
        }
        Ok(called_so)
    }

    /// The name of a member, one that was removed too.
    pub(crate) fn name_of(&self, people: &People, id: &MemberId) -> Result<String> {
        let member = people.members.get(id).ok_or_else(|| missing("the member"))?;
        Ok(self.me.shown_name(id, &member.name))
    }

    pub(crate) fn device_id(&self) -> DeviceId {
        self.me.keys.id
    }
}
