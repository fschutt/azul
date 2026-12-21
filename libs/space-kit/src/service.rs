//! A device's connection to an account: the drive the account lives on, the keys of this device, and
//! the people log.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use azlin_seams::{AccountId, DeviceId, Hash32, MemberId, SpaceId};
use azul_crypto::{hash::blake3_256, kdf::blake3_keyed, recovery_code};
use azul_storage::{keyring::{KeyringError, KeyringStore}, meta::RestoreSource, Drive, DriveError, Limit, ListRequest};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    keys::{id16, SecretKeys, StoredKeys},
    people::{People, PeopleOp, INVITE_SECS},
    space::{KeyNote, Space},
    util::{b64, conflict, corrupt, denied, hex, invalid, missing, now, random, read, seal, unb64, unhex, unseal, Result},
};

/// What a join code starts with.
pub const JOIN_PREFIX: &str = "azlin-space-join:";
/// The longest join code that is read.
const JOIN_CODE_MAX: usize = 4096;
/// The longest name of a member.
pub const MEMBER_NAME_MAX: usize = 255;
/// How often making a space starts over while other devices change the account.
const CREATE_ATTEMPTS: usize = 8;
/// The most spaces of an account that one device reads.
pub const SPACES_MAX: usize = 100_000;
/// The largest package of an invitation: some 250 bytes for each space.
const INVITE_LIMIT: Limit = Limit::new("the keys of an invitation", 32 << 20);

/// What the program gives: where the account is and where this device keeps what it knows.
#[derive(Clone)]
pub struct Host {
    /// The drive the account lives on. It needs conditional writes (`put_if`).
    pub drive: Arc<dyn Drive>,
    /// Where the keys of this device are kept: the keyring of the system.
    pub keyring: Arc<dyn KeyringStore>,
    /// A folder of this device for what is no secret: the newest entries of the logs it has seen.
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
struct Seen {
    /// The number and the hash of the newest entry of the people log.
    #[serde(default)]
    people: Option<(u64, String)>,
    /// The same for the chain of each space.
    #[serde(default)]
    spaces: BTreeMap<String, (u64, String)>,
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
    /// The name.
    pub name: String,
    /// Whether it is an owner of the account.
    pub owner: bool,
    /// The ids of its devices that may act now.
    pub devices: Vec<String>,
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

/// What an invitation carries, sealed to its key.
#[derive(Serialize, Deserialize)]
struct Package {
    names: String,
    spaces: BTreeMap<String, KeyNote>,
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

fn load_seen(host: &Host) -> Result<Seen> {
    let path = seen_file(host);
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| corrupt(&path.display().to_string(), e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Seen::default()),
        Err(e) => Err(DriveError::Io(format!("{}: {e}", path.display()))),
    }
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

fn check_name(name: &str) -> Result<()> {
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
    fn seal_name(&self, member: &MemberId, name: &str) -> Result<String> {
        seal_name(&self.names, member, name)
    }

    fn open_name(&self, member: &MemberId, sealed: &str) -> Result<String> {
        let what = "a member's name";
        let plain = unseal(what, &self.names, member.as_bytes(), &unb64(what, sealed)?)?;
        String::from_utf8(plain.to_vec()).map_err(|_| corrupt(what, "it is no text"))
    }

    /// The id of the space `name`: a keyed hash, so the drive does not learn the name.
    pub(crate) fn space_id(&self, name: &str) -> SpaceId {
        let mut input = b"azlin-space-kit space name v1\0".to_vec();
        input.extend_from_slice(name.as_bytes());
        let hash = blake3_keyed(&self.names, &input);
        let mut id = [0u8; 16];
        id.copy_from_slice(hash.get(..16).unwrap_or(&[0; 16]));
        SpaceId::from_bytes(id)
    }
}

fn seal_name(names: &[u8; 32], member: &MemberId, name: &str) -> Result<String> {
    seal("a member's name", names, member.as_bytes(), name.as_bytes()).map(|sealed| b64(&sealed))
}

/// The remembered head `(number, hash)` is still in the log on the drive: `found` is the hash the
/// drive has at that number now.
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
    /// not hold the account this device knows, and what the drive or the keyring says.
    pub fn connect(host: Host, login: &str) -> Result<Service> {
        check_name(login)?;
        let known = load_stored(&host)?;
        let people = People::load(host.drive.as_ref())?;
        match (known, people) {
            (None, None) => Service::found(host, login, None),
            (None, Some(_)) => Err(DriveError::Locked { drive: host.service }),
            // A first connection stopped between the keyring and the account. Its keys opened
            // nothing yet, unless the account is the one they made.
            (Some(stored), None) if stored.account.is_empty() => Service::found(host, login, Some(stored)),
            (Some(mut stored), Some(people)) if stored.account.is_empty() => {
                let keys = SecretKeys::from_stored(&stored.keys)?;
                if people.founder != keys.id {
                    host.keyring.delete(&entry_of(&host.service)).map_err(keyring)?;
                    return Err(DriveError::Locked { drive: host.service });
                }
                stored.account = hex(people.account.as_bytes());
                save_stored(&host, &stored)?;
                Service::connect(host, login)
            }
            (Some(_), None) => Err(corrupt(&host.service, "the account this device knows is not there any more")),
            (Some(stored), Some(people)) => {
                if stored.account != hex(people.account.as_bytes()) {
                    return Err(corrupt(&host.service, "it holds another account than the one this device joined"));
                }
                if let Some(pin) = &load_seen(&host)?.people {
                    check_pin("the account", pin, People::hash_at(host.drive.as_ref(), pin.0)?)?;
                }
                let (keys, member, names) = stored.open()?;
                let account = people.account;
                Service::over(host, Me { keys, member, names, account }, people)
            }
        }
    }

    fn over(host: Host, me: Me, people: People) -> Result<Service> {
        let service = Service { inner: Arc::new(Inner { host, me, people: Mutex::new(people), checked: Mutex::new(None) }) };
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
                match People::load(host.drive.as_ref())? {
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
        Service::over(host, Me { keys, member, names, account }, people)
    }

    /// Whether `text` has the form of a join code of this crate.
    #[must_use]
    pub fn is_join_code(text: &str) -> bool {
        text.trim().starts_with(JOIN_PREFIX)
    }

    /// Joins the account with the code another device made. The code works once.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a text that is no code, `Denied` for a code that was used, has expired or
    /// is of another account, `Conflict` when this device is in an account of this service already.
    pub fn join(host: Host, code: &str) -> Result<Service> {
        let bad = || invalid("this is not a join code");
        if code.len() > JOIN_CODE_MAX {
            return Err(bad());
        }
        let body = code.trim().strip_prefix(JOIN_PREFIX).ok_or_else(bad)?;
        let bytes = Zeroizing::new(unb64("the join code", body).map_err(|_| bad())?);
        let text: JoinText = serde_json::from_slice(&bytes).map_err(|_| bad())?;
        let secret = Zeroizing::new(unhex::<32>("the join code", &text.secret).map_err(|_| bad())?);
        if text.v != 1 {
            return Err(invalid("this join code is of a newer version: update this program"));
        }
        let invite = SecretKeys::of_secret(&secret)?;
        let mut people = People::load(host.drive.as_ref())?.ok_or_else(|| missing("the account"))?;
        if hex(people.account.as_bytes()) != text.account {
            return Err(denied("this code is of another account"));
        }
        let before = match load_stored(&host)? {
            None => None,
            Some(stored) if stored.account != text.account => {
                return Err(conflict("this device (it holds the keys of another account of this service)"));
            }
            Some(stored) => {
                let device = stored.open()?.0.id;
                if !people.devices.contains_key(&device) {
                    // A join that stopped: its keys are used again.
                    Some(stored)
                } else if people.is_removed(&device) {
                    None
                } else {
                    return Err(conflict("this device (it has joined this account already)"));
                }
            }
        };
        let id = hex(invite.id.as_bytes());
        let at = invite_key(&id);
        let sealed = read(host.drive.as_ref(), &at, INVITE_LIMIT)?.ok_or_else(|| denied("this code was used already, or taken back"))?;
        let what = "the keys of the invitation";
        let package: Package = serde_json::from_slice(&invite.open(what, at.as_bytes(), &sealed)?)
            .map_err(|e| corrupt(what, e.to_string()))?;
        let names = Zeroizing::new(unhex::<32>(what, &package.names)?);

        let member = people.invited(&invite.id).ok_or_else(|| denied("this invitation is not of this account"))?;
        let keys = match &before {
            Some(stored) => stored.open()?.0,
            None => SecretKeys::generate()?,
        };
        // The keyring first: a code that was used up for keys nobody kept would be lost.
        let stored = Stored {
            v: 1,
            account: text.account,
            member: hex(member.as_bytes()),
            names: hex(names.as_slice()),
            keys: keys.to_stored(),
        };
        save_stored(&host, &stored)?;
        let joined = PeopleOp::Join { invite: id, keys: keys.public.clone() };
        if let Err(e) = people.append(host.drive.as_ref(), &joined, &keys, Some(&invite)) {
            if matches!(e, DriveError::Denied { .. }) {
                // Not in, for good. The refusal is what matters, not an entry that stays.
                let _ = host.keyring.delete(&entry_of(&host.service));
            }
            return Err(e);
        }
        for (space, sealed) in &package.spaces {
            sealed.keep_for(&host, space, &keys)?;
        }
        // The package opens with the code only, and the code is used up. A delete that fails leaves
        // a sealed object that nobody needs.
        let _ = host.drive.delete(&at);
        let account = people.account;
        Service::over(host, Me { keys, member, names, account }, people)
    }

    /// A code that adds one more device of this member. It works once, for seven days.
    ///
    /// # Errors
    ///
    /// `Denied` while this device may not act, and what the drive says.
    pub fn invite_device(&self) -> Result<Zeroizing<String>> {
        let inner = &self.inner;
        let owner = {
            let people = inner.people()?;
            people.members.get(&inner.me.member).is_some_and(|m| m.owner)
        };
        let mut spaces = BTreeMap::new();
        for id in self.space_ids()? {
            if let Some(space) = Space::open_id(self, id)? {
                if let Some(sealed) = space.package()? {
                    spaces.insert(hex(id.as_bytes()), sealed);
                }
            }
        }
        inner.invite(inner.me.member, None, owner, spaces)
    }

    /// A code for a new member of the account, called `name`. The member sees no space until a
    /// manager grants it a role there.
    ///
    /// # Errors
    ///
    /// `Conflict` for a name that is taken, `Denied` for a device whose member is no owner.
    pub fn invite_member(&self, name: &str) -> Result<Zeroizing<String>> {
        check_name(name)?;
        if self.members()?.iter().any(|m| m.name == name) {
            return Err(conflict(format!("the name \"{name}\"")));
        }
        self.inner.invite(MemberId::from_bytes(random::<16>()?), Some(name), false, BTreeMap::new())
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
                    name: self.inner.me.open_name(id, &m.name)?,
                    owner: m.owner,
                    devices: people.active_devices(id).iter().map(|(d, _)| hex(d.as_bytes())).collect(),
                })
            })
            .collect()
    }

    /// Takes a member out of the account: its devices are refused, its roles end, and every space
    /// it could read gets a new key.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that is no member, `Denied` for a device whose member is no owner.
    pub fn remove_member(&self, name: &str) -> Result<()> {
        let id = self.inner.member_named(name)?;
        self.inner.append(&PeopleOp::RemoveMember { member: hex(id.as_bytes()) }, None)?;
        // The role first, then the key: also where ending the role failed.
        let ended = self.on_every_space(|space| space.end_role_of(&id));
        self.settle().and(ended)
    }

    /// Takes one device out of the account, by its id, and gives every space it could read a new
    /// key.
    ///
    /// # Errors
    ///
    /// `NotFound` for an id that is no device, `Denied` when this device may not remove it.
    pub fn remove_device(&self, device: &str) -> Result<()> {
        id16("a device id", device).map_err(|_| invalid("a device id has 32 hex digits"))?;
        self.inner.append(&PeopleOp::RemoveDevice { device: device.to_string() }, None)?;
        self.settle()
    }

    /// Brings every space this device can open up to date: a key that a device knows which may not
    /// act any more is replaced.
    fn settle(&self) -> Result<()> {
        self.on_every_space(Space::settle)
    }

    /// Makes the recovery code of the account. It is shown once and kept nowhere. An account has one
    /// code; `old` is the code it has, to replace it.
    ///
    /// # Errors
    ///
    /// `Conflict` when there is a code and `old` is none, `Denied` for a wrong `old` or a device
    /// whose member is no owner.
    pub fn new_recovery_code(&self, old: Option<&str>) -> Result<Zeroizing<String>> {
        let has = self.inner.people()?.recovery.clone();
        let old = match (has, old) {
            (Some(_), None) => return Err(conflict("the recovery code (the account has one: it is needed to replace it)")),
            (Some(has), Some(old)) => {
                let keys = recovery_keys(old)?;
                if keys.public != has {
                    return Err(denied("this is not the recovery code of the account"));
                }
                Some(keys)
            }
            (None, _) => None,
        };
        let code = Zeroizing::new(random::<{ recovery_code::CODE_BYTES }>()?);
        let keys = SecretKeys::of_secret(&code)?;
        self.inner.append(&PeopleOp::Recovery { keys: keys.public.clone() }, old.as_ref())?;
        self.settle()?;
        Ok(recovery_code::code_to_text(&code))
    }

    /// Refuses every device but this one until the recovery code cancels it, and gives every space
    /// a new key that only this device and the recovery code open.
    ///
    /// # Errors
    ///
    /// `Denied` for a device whose member is no owner, and for an account without a recovery code:
    /// nobody could cancel the lockdown. `Conflict` while one is on.
    pub fn lockdown(&self) -> Result<()> {
        if self.inner.people()?.recovery.is_none() {
            return Err(denied("make a recovery code first: only the code cancels a lockdown"));
        }
        self.inner.append(&PeopleOp::Lockdown, None)?;
        self.settle()
    }

    /// Cancels the lockdown with the recovery code. Every device of the account that is not removed
    /// may act again. Works on a device the lockdown refuses, too.
    ///
    /// # Errors
    ///
    /// `Denied` for another code, `InvalidConfig` for a text that is no code, `Conflict` when the
    /// account is not locked down.
    pub fn lockdown_cancel(&self, code: &str) -> Result<()> {
        let keys = recovery_keys(code)?;
        let inner = &self.inner;
        {
            let mut people = inner.lock();
            people.refresh(inner.host.drive.as_ref())?;
            if people.recovery.as_ref() != Some(&keys.public) {
                return Err(denied("this is not the recovery code of the account"));
            }
            let what = PeopleOp::LockdownCancel { device: hex(inner.me.keys.id.as_bytes()) };
            people.append(inner.host.drive.as_ref(), &what, &keys, None)?;
        }
        inner.remember_people()?;
        for id in self.space_ids()? {
            Space::reopen_with(self, id, &keys)?;
        }
        Ok(())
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
        let id = self.inner.me.space_id(name);
        let mut last = missing(format!("the space {name}"));
        for _ in 0..CREATE_ATTEMPTS {
            if let Some(space) = Space::open_id(self, id)? {
                return Ok(space);
            }
            if !create {
                return Err(last);
            }
            match Space::create(self, id, name) {
                // Another device made it, or the account changed under it: look again.
                Err(e @ DriveError::Conflict { .. }) => last = e,
                other => return other,
            }
        }
        Err(last)
    }

    /// Runs `f` on every space this member has a role in. A space that fails does not keep `f` from the
    /// others: a removal or a lockdown reaches all it can. The first error is the answer.
    fn on_every_space(&self, f: impl Fn(&Space) -> Result<()>) -> Result<()> {
        let mut first = Ok(());
        for id in self.space_ids()? {
            let done = Space::open_id(self, id).and_then(|space| space.as_ref().map_or(Ok(()), &f));
            if first.is_ok() {
                first = done;
            }
        }
        first
    }

    /// The names of the spaces this member has a role in, sorted.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn space_names(&self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        for id in self.space_ids()? {
            if let Some(space) = Space::open_id(self, id)? {
                names.push(space.name().to_string());
            }
        }
        names.sort();
        Ok(names)
    }

    /// The ids of every space on the drive.
    fn space_ids(&self) -> Result<Vec<SpaceId>> {
        let mut ids = Vec::new();
        let mut request = ListRequest::folder("s/");
        loop {
            let page = self.inner.host.drive.list(&request)?;
            for folder in &page.folders {
                let name = folder.trim_start_matches("s/").trim_end_matches('/');
                // Something that is no space is none of ours.
                if let Ok(id) = id16("a space", name) {
                    ids.push(SpaceId::from_bytes(id));
                }
            }
            if ids.len() > SPACES_MAX {
                return Err(invalid(format!("the account has more than {SPACES_MAX} spaces")));
            }
            match page.next {
                Some(next) => request = request.with_continuation(next),
                None => return Ok(ids),
            }
        }
    }
}

fn invite_key(id: &str) -> String {
    format!("people/i/{id}.box")
}

fn recovery_keys(code: &str) -> Result<SecretKeys> {
    let secret = recovery_code::code_from_text(code).map_err(|_| invalid("this is not a recovery code"))?;
    SecretKeys::of_secret(secret.expose())
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, People> {
        self.people.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The people log as it is now. An error when this device may not act.
    pub(crate) fn people(&self) -> Result<MutexGuard<'_, People>> {
        let mut people = self.lock();
        let mut checked = self.checked.lock().unwrap_or_else(PoisonError::into_inner);
        if checked.is_none_or(|at| at.elapsed() >= self.host.recheck) {
            if people.refresh(self.host.drive.as_ref())? {
                self.remember(&people)?;
            }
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

    fn remember_people(&self) -> Result<()> {
        self.remember(&self.lock())
    }

    fn remember(&self, people: &People) -> Result<()> {
        let pin = (people.next.saturating_sub(1), hex(people.head.as_bytes()));
        change_seen(&self.host, |seen| {
            // Another window of this device may be ahead.
            if seen.people.as_ref().is_none_or(|have| have.0 <= pin.0) {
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

    fn append(&self, what: &PeopleOp, second: Option<&SecretKeys>) -> Result<()> {
        let mut people = self.people()?;
        people.append(self.host.drive.as_ref(), what, &self.me.keys, second)?;
        self.remember(&people)
    }

    fn invite(
        &self,
        member: MemberId,
        name: Option<&str>,
        owner: bool,
        spaces: BTreeMap<String, KeyNote>,
    ) -> Result<Zeroizing<String>> {
        let secret = Zeroizing::new(random::<32>()?);
        let invite = SecretKeys::of_secret(&secret)?;
        let id = hex(invite.id.as_bytes());
        let at = invite_key(&id);
        let package = Package { names: hex(self.me.names.as_slice()), spaces };
        let plain = serde_json::to_vec(&package).map(Zeroizing::new).map_err(|e| corrupt("an invitation", e.to_string()))?;
        let sealed = invite.public.seal("an invitation", at.as_bytes(), &plain)?;
        self.host.drive.put(&at, &sealed)?;
        let what = PeopleOp::Invite {
            invite: invite.public.clone(),
            member: hex(member.as_bytes()),
            name: name.map(|name| self.me.seal_name(&member, name)).transpose()?,
            owner,
            until: now() + INVITE_SECS,
        };
        if let Err(e) = self.append(&what, None) {
            // Nobody can use the package without the entry. The refusal is what matters.
            let _ = self.host.drive.delete(&at);
            return Err(e);
        }
        let text = JoinText { v: 1, account: hex(self.me.account.as_bytes()), secret: hex(secret.as_slice()) };
        let json = serde_json::to_vec(&text).map(Zeroizing::new).map_err(|e| corrupt("an invitation", e.to_string()))?;
        Ok(Zeroizing::new(format!("{JOIN_PREFIX}{}", b64(&json))))
    }

    /// The id of the member called `name`.
    pub(crate) fn member_named(&self, name: &str) -> Result<MemberId> {
        let people = self.people()?;
        for (id, member) in &people.members {
            if people.is_member(id, people.next) && self.me.open_name(id, &member.name)? == name {
                return Ok(*id);
            }
        }
        Err(missing(format!("the member {name}")))
    }

    /// The name of a member, one that was removed too.
    pub(crate) fn name_of(&self, people: &People, id: &MemberId) -> Result<String> {
        let member = people.members.get(id).ok_or_else(|| missing("the member"))?;
        self.me.open_name(id, &member.name)
    }

    pub(crate) fn device_id(&self) -> DeviceId {
        self.me.keys.id
    }
}
