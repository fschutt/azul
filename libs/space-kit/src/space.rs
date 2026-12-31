//! A space: a drive of its own with its own key, and the members that hold a role in it.
//!
//! Everything of a space is under `s/<id>/` of the account's drive:
//!
//! | key | what |
//! |---|---|
//! | `c/<number>.json` | the chain: who has which role, which key each epoch has (`chain`) |
//! | `k/<epoch>-<key>/<device>.box` | the space key of an epoch, sealed to one device |
//! | `k/<epoch>-<key>/recovery.box` | the same, sealed to the recovery code |
//! | `o/<epoch>-<key>.box` | the keys of the epochs before, sealed under this one (`older`) |
//! | `o/<epoch>-<key>/<stray>.box` | a key from a history of the chain that gave way, sealed under this one ([`Space::strays`]) |
//! | `.azlin/`, `data/` | an encrypted drive of azlin-storage: the index with its history, the files |
//! | `d/` | uploads of members that cannot read, and of links (`uploads`) |
//! | `h/` | those that a manager decides about (`held`) |
//! | `l/<log>/<number>.rec` | the logs (`log`) |
//!
//! The people log says which spaces there are, under which name, and how the chain of each begins. A
//! folder under `s/` that it does not name is no space.
//!
//! # A new key
//!
//! Somebody who must not read any more knows the key ([`Chain::known_outside`]). Then nobody writes
//! under it, and the next device of a manager makes a new one:
//!
//! 1. the new key sealed to those who stay, and the older keys sealed under the new one: new files,
//!    which nothing names yet;
//! 2. the signed entry that makes the new key the space's (`rekey`), with the revision the index has, and the name key
//!    sealed under the new one (`names`);
//! 3. the index sealed under the new key, and the keys of the files in it;
//! 4. the signed entry that says so (`sealed`), and the boxes of older epochs go.
//!
//! After a stop before 2 nothing has happened: the next manager begins again. After a stop between 2
//! and 4 the next manager goes on with 3, and nobody else does; until then the others read the index
//! under the key before, and write nothing. From 4 on an index under an older key is one that somebody
//! put back, and is refused. A computer that has a copy of the newer one puts that back ([`crate::own_index`]).
//!
//! There is one case more. Two managers can change the key at the same time, both without a network. Then one of the two lists holds, and the index that
//! lies there can be the one that the other manager sealed under his key. A signed entry of him names that key ([`Chain::keys_that_gave_way`]), and the
//! next manager's device makes a new key and goes on with 3 from there.
//!
//! The index that lies there afterwards names the files of one of the two computers. The other computer brings in what it has added, renamed and deleted
//! since the two went apart ([`crate::own_index`]). It does the same when nobody has changed the key: each of the two folders had an index of its own.
//!
//! 3 and 4 need the file with the older keys. While it is missing the change stays open and the boxes of older epochs
//! stay where they are, because one of them may hold the last copy of a key.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    time::{Duration, Instant},
};

use azlin_seams::{DeviceId, Hash48, MemberId, SpaceId};
use azlin_spaces::{role_caps, RekeyReason, SpaceRole};
use azul_crypto::kdf::{blake3_derive_key, blake3_keyed};
use azul_storage::{
    crypto::DriveKey,
    encrypted::{EncryptedDrive, IndexProvider},
    meta::{
        join::{is_sealed_by, join_states, put_back, Joined},
        keys::MANIFEST,
        repo::cached_floor,
        Bucket as _, DriveBucket, IndexProfile, Manifest, MetaIndexProvider, MetaRepo, MetaStore, ReclaimOptions,
    },
    ops::list_all,
    rotation::rewrap_index_with,
    Drive, DriveError, Limit, ListRequest, ScopedDrive,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    chain::{Chain, ChainOp, GaveWay, Outside, Whose, NOTED_MAX},
    guard::GuardedDrive,
    held::Looked,
    keys::{id16, PublicKeys, SecretKeys},
    log::Reached,
    names::{Carried, NameKey, NameRule, Names},
    older::{not_arrived, KeyOf, Older},
    own_index::{opened, LostChanges, NotedDrive, OwnIndex, WhyLost},
    people::{People, PeopleOp},
    places::{Added, Kept},
    service::{check_pin, Host, Inner, Service, Work},
    uploads,
    util::{b64, conflict, corrupt, denied, hex, key32, missing, of_the_drive, random, read, seal, unb64, unhex, unseal, Result},
    versions::of_meta,
};

/// The bucket of a space: the part of the account's drive below `s/<id>/`.
pub(crate) type Bucket = Arc<dyn Drive>;
/// The files of a space, encrypted.
pub(crate) type Files = EncryptedDrive<Bucket>;

/// How often a call starts over when the members or the key change under it.
const READY_ATTEMPTS: u32 = 8;
/// How long the wait before the next try grows.
const READY_WAIT: Duration = Duration::from_millis(400);
const KEY_LIMIT: Limit = Limit::new("a sealed key", 16 * 1024);
/// The older keys: 32 bytes for each epoch. The people log is full before this is.
const OLDER_LIMIT: Limit = Limit::new("the older keys of a space", 4 << 20);
/// How long a manager's device waits before it tries again to close logs of which one is damaged.
const CLOSE_AGAIN: Duration = Duration::from_secs(60);
/// The most places of one log at which it is remembered what the lines before it reach.
const LOG_PLACES_MAX: usize = 64;
/// The most logs of a space of which that is remembered.
const LOGS_KNOWN_MAX: usize = 1_000;
const COMMITMENT: &str = "azlin-space-kit space key commitment v1";
const UPLOADS_SEED: &str = "azlin-space-kit space key: uploads v1";
const OLDER_KEY: &str = "azlin-space-kit space key: older keys v1";
const STRAY_KEY: &str = "azlin-space-kit space key: stray keys v1";
/// The most boxes that are opened in one search for stray keys.
const STRAYS_MAX: usize = 64;
const NAME_TAG: &[u8] = b"azlin-space-kit space name v1\0";
/// The name of the recovery code's copy of a key, in the place of a device id.
const RECOVERY: &str = "recovery";

/// What a member may do in a space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Reads, writes and manages the members.
    Manager,
    /// Reads and writes.
    Editor,
    /// Reads.
    Viewer,
    /// Adds files and reads none.
    Uploader,
}

impl From<SpaceRole> for Role {
    fn from(role: SpaceRole) -> Role {
        match role {
            SpaceRole::Manager => Role::Manager,
            SpaceRole::Editor => Role::Editor,
            SpaceRole::Viewer => Role::Viewer,
            SpaceRole::Uploader => Role::Uploader,
        }
    }
}

impl Role {
    fn word(self) -> &'static str {
        match self {
            Role::Manager => SpaceRole::Manager,
            Role::Editor => SpaceRole::Editor,
            Role::Viewer => SpaceRole::Viewer,
            Role::Uploader => SpaceRole::Uploader,
        }
        .as_str()
    }
}

/// A member of a space and its role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceMember {
    /// The id of the member, in hexadecimal digits: it is never given again, a name is.
    pub id: String,
    /// The name of the member.
    pub name: String,
    /// What it may do.
    pub role: Role,
}

/// A space key as an invitation carries it (the whole invitation is sealed).
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct KeyNote {
    epoch: u32,
    key: String,
    /// The number and the hash of the newest signed entry of the space that the inviting device has seen.
    pub(crate) newest: (u64, String),
}

impl KeyNote {
    fn key(&self) -> Result<DriveKey> {
        Ok(DriveKey::from_bytes(unhex::<32>("a space key", &self.key)?))
    }

    /// Seals the key to the device that has just joined.
    pub(crate) fn keep_for(&self, host: &Host, space: &str, keys: &SecretKeys) -> Result<()> {
        let space = SpaceId::from_bytes(unhex::<16>("a space", space)?);
        let bucket = bucket_of(&host.drive, &space)?;
        put_key(&bucket, &space, self.epoch, &self.key()?, &hex(keys.id.as_bytes()), &keys.public)
    }
}

/// What a signed entry says about a key without telling it.
pub(crate) fn commitment(key: &DriveKey) -> [u8; 32] {
    *blake3_derive_key(COMMITMENT, key.as_bytes())
}

/// The keys uploads are sealed to: who holds the space key derives the secret half.
pub(crate) fn uploads_keys(key: &DriveKey) -> Result<SecretKeys> {
    SecretKeys::of_secret(&*blake3_derive_key(UPLOADS_SEED, key.as_bytes()))
}

fn bucket_of(drive: &Arc<dyn Drive>, space: &SpaceId) -> Result<Bucket> {
    Ok(Arc::new(ScopedDrive::new(Arc::clone(drive), &format!("s/{}/", hex(space.as_bytes())), true)?))
}

/// What a key is called in the names of its files.
fn file_name(epoch: u32, commitment: &[u8; 32]) -> String {
    format!("{epoch:08}-{}", short(commitment))
}

fn short(commitment: &[u8; 32]) -> String {
    hex(commitment.get(..16).unwrap_or(commitment))
}

fn key_folder(epoch: u32, commitment: &[u8; 32]) -> String {
    format!("k/{}/", file_name(epoch, commitment))
}

/// Where the older keys are, sealed under the key of `epoch`.
fn older_at(epoch: u32, commitment: &[u8; 32]) -> String {
    format!("o/{}.box", file_name(epoch, commitment))
}

/// Where the stray keys are ([`Space::strays`]), each in a file of its own, sealed under the key of `epoch`.
fn strays_at(epoch: u32, commitment: &[u8; 32]) -> String {
    format!("o/{}/", file_name(epoch, commitment))
}

fn stray_context(space: &SpaceId, stray: &str) -> Vec<u8> {
    format!("space/{}/stray/{stray}", hex(space.as_bytes())).into_bytes()
}

fn older_context(space: &SpaceId, epoch: u32) -> Vec<u8> {
    format!("space/{}/epoch/{epoch}/older", hex(space.as_bytes())).into_bytes()
}

/// Why nobody writes in a space now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Waits {
    /// Somebody who must not read any more has its key.
    Outside(Outside),
    /// The new key is signed and the index is not sealed under it yet.
    Unfinished,
    /// The file with the older keys is still on its way. The space needs a new key, and the box of the new key has to hold the older ones, too.
    OlderKeys(String),
}

/// What a writer hears then.
pub(crate) fn waiting(name: &str, why: &Waits) -> DriveError {
    let why = match why {
        Waits::Outside(Outside::Gone) => "somebody who had its key is gone, and it gets a new one when a manager opens it",
        Waits::Outside(Outside::UnusedCode) => {
            "a join code that carried its key was not used, and it gets a new one when a manager opens it"
        }
        Waits::Outside(Outside::OldCode) => {
            "the recovery code that opened it was replaced, and it gets a new key when a manager opens it"
        }
        Waits::Unfinished => "its new key is not finished, which a manager does by opening it",
        Waits::OlderKeys(file) => return not_arrived(file),
    };
    denied(format!("the space \"{name}\" waits for one of its managers: {why}"))
}

fn key_context(space: &SpaceId, epoch: u32, holder: &str) -> Vec<u8> {
    format!("space/{}/epoch/{epoch}/for/{holder}", hex(space.as_bytes())).into_bytes()
}

fn put_key(bucket: &Bucket, space: &SpaceId, epoch: u32, key: &DriveKey, holder: &str, to: &PublicKeys) -> Result<()> {
    let sealed = to.seal("a space key", &key_context(space, epoch, holder), key.as_bytes())?;
    bucket.put(&format!("{}{holder}.box", key_folder(epoch, &commitment(key))), &sealed)
}

/// What is open of a space now.
struct Live {
    chain: Chain,
    /// The key and the files in the epoch they were opened for.
    open: Option<Open>,
    /// The numbers of the two logs when the sealed keys were last looked over.
    looked: (u64, u64),
    /// When the chain was last read.
    checked: Option<Instant>,
    /// Whether the uploads and the index are due for a look.
    look: bool,
    /// The newest epoch a call has waited for a manager to finish.
    waited: u32,
}

/// Reads what came since, and answers this member's role.
fn look(svc: &Inner, id: &SpaceId, live: &mut Live) -> Result<Option<Role>> {
    let due = live.checked.is_none_or(|at| at.elapsed() >= svc.host.recheck);
    let mut people = svc.people()?;
    if due && live.chain.refresh(svc.host.drive.as_ref(), &mut people)? {
        svc.remember_space(id, live.chain.next - 1, &live.chain.head)?;
    }
    if due {
        svc.note(Work::FixSpace { space: hex(id.as_bytes()) }, &live.chain.is_fixed());
        live.checked = Some(Instant::now());
        live.look = true;
    }
    Ok(live.chain.role(&svc.me.member).map(Role::from))
}

/// How the closing of the logs of a space ended ([`Space::close_logs`]).
enum Closing {
    /// Every log has a line from after the last loss, or there is none to close for this device.
    Closed,
    /// One could not be closed a moment ago. It is tried again after a while.
    TriedJustNow,
    /// The others are closed, and this one is damaged.
    Damaged(DriveError),
}

/// The state of a space and of its account.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moment {
    /// How many entries the chain of the space has, and the hash of the newest one.
    pub(crate) chain: u64,
    pub(crate) chain_head: Hash48,
    /// How many it had after the last one that took a role from somebody, or a part of it; 0 without one.
    pub(crate) chain_loss: u64,
    /// The same of the people log, and of the last entry that took a device, a member or a rank away.
    pub(crate) people: u64,
    pub(crate) people_head: Hash48,
    pub(crate) people_loss: u64,
}

/// Whether a member writes lines in the logs of a space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MayWrite {
    Yes,
    No,
}

/// Asked before each write of a drive that was handed out: whether what it was made for still holds.
pub(crate) struct Gate {
    svc: Arc<Inner>,
    id: SpaceId,
    name: String,
    live: Arc<Mutex<Live>>,
    stamp: Stamp,
}

/// What ended when files were noted ([`uploads::note`]).
pub(crate) enum Ended {
    /// The entry with the number `entry` of the chain ended or changed the role of this member.
    Role { member: MemberId, entry: u64 },
    /// The entry with the number `entry` of the people log took this member, or a device of it, out.
    Account { member: MemberId, entry: u64 },
}

impl Gate {
    /// Whether a file that was just left at `at` is taken: read from the drive now, however short ago that was.
    pub(crate) fn still_sends(&self, at: &str) -> Result<bool> {
        match self.svc.people_now() {
            Ok(_) => {}
            Err(e) if of_the_drive(&e) => return Err(e),
            // This device is out, or locked out.
            Err(_) => return Ok(false),
        }
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        live.checked = None;
        let role = look(&self.svc, &self.id, &mut live)?;
        let noted = live.chain.notes_of(at).iter().any(|noted| noted.whose == Whose::Member(self.svc.me.member));
        Ok(noted || role.is_some_and(|role| role != Role::Viewer))
    }

    /// The gate of `space` as it is now.
    pub(crate) fn of(space: &Space) -> Result<Gate> {
        let (svc, live, name) = (Arc::clone(&space.svc), Arc::clone(&space.live), space.name.clone());
        Ok(Gate { stamp: space.stamp()?, svc, id: space.id, name, live })
    }

    pub(crate) fn ask(&self) -> Result<()> {
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let role = look(&self.svc, &self.id, &mut live)?;
        let outside = live.chain.known_outside(&*self.svc.people()?);
        if let (Some(why), Role::Editor | Role::Uploader) = (outside, self.stamp.role) {
            return Err(waiting(&self.name, &Waits::Outside(why)));
        }
        if role == Some(self.stamp.role) && live.chain.epoch() == self.stamp.epoch && outside.is_none() {
            return Ok(());
        }
        Err(denied(format!("the members of the space \"{}\" changed just now: try again", self.name)))
    }
}

#[derive(Clone)]
struct Open {
    epoch: u32,
    key: DriveKey,
    older: Older,
    names: Names,
    files: Arc<Files>,
    /// Whether the index is still under the key before, because a manager has not finished the change.
    behind: bool,
}

/// What a [`Space::drive`] was made for: it is good while this stays the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// The epoch of the key.
    pub epoch: u32,
    /// The role of this member.
    pub role: Role,
    /// Whether the space waits for a manager to change its key. Nobody writes until then.
    pub waits: bool,
}

/// A space, opened.
pub struct Space {
    pub(crate) svc: Arc<Inner>,
    pub(crate) id: SpaceId,
    pub(crate) bucket: Bucket,
    /// What this device wrote last into the index.
    own_index: OwnIndex,
    name: String,
    provider: MetaIndexProvider,
    live: Arc<Mutex<Live>>,
    /// The uploads that were looked at and stay, and the numbers of the two logs then.
    left: Mutex<Left>,
    /// How far the lines of each log were looked at, by its folder.
    logs: Mutex<BTreeMap<String, KnownLog>>,
    /// Whether the logs are being closed just now, and after which losses that was tried last, when, and whether all of them are.
    closing: AtomicBool,
    closed: Mutex<Option<(String, Instant, bool)>>,
    /// The files that are held, as far as they were looked at.
    pub(crate) held: Mutex<Looked>,
}

/// What this run knows of a log.
#[derive(Default)]
struct KnownLog {
    /// How often the history was exchanged since the first run.
    turn: u32,
    points: BTreeMap<u64, Reached>,
    is_looked_over: bool,
    end: Option<u64>,
    /// The last place with something that did not follow.
    doubt: Option<u64>,
    /// Whether lines of this device that were lost are being written once more.
    is_saying_again: bool,
    /// Whether a line of this device is to decide between two histories.
    settles: bool,
}

#[derive(Default)]
struct Left {
    numbers: (u64, u64),
    /// Each with whether it stays for good.
    boxes: BTreeMap<String, bool>,
}

impl std::fmt::Debug for Space {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Space({}, {})", self.name, hex(self.id.as_bytes()))
    }
}

/// What a call may use, as of now.
pub(crate) struct Ready {
    pub(crate) role: Role,
    pub(crate) epoch: u32,
    pub(crate) key: DriveKey,
    pub(crate) older: Older,
    pub(crate) names: Names,
    pub(crate) files: Arc<Files>,
    /// The key the index is sealed under: the one before while a key change is not finished.
    pub(crate) index_key: DriveKey,
    /// Why nothing is written now.
    waits: Option<Waits>,
}

impl Ready {
    pub(crate) fn key_of(&self, epoch: u32) -> KeyOf<'_> {
        self.older.key_of((self.epoch, &self.key), epoch)
    }
}

/// Why a space was not made. The entry in the people log is written last, and it is what makes the folder a space.
#[derive(Debug)]
pub(crate) enum NotMade {
    /// The entry is not there, and does not come: it was not sent, or the rules of the account refused it. The folder can be deleted.
    Unnamed(DriveError),
    /// The drive did not say what became of the entry, or refused it. A drive that is slow can show it a minute later, and then the space needs its
    /// folder. So the folder stays.
    Unclear(DriveError),
}

/// An error from before the entry is sent. (A drive that does not answer now deletes no folder now, either.)
impl From<DriveError> for NotMade {
    fn from(why: DriveError) -> NotMade {
        match why {
            DriveError::Conflict { .. } | DriveError::Denied { .. } => NotMade::Unnamed(why),
            _ => NotMade::Unclear(why),
        }
    }
}

impl Space {
    fn over(service: &Service, id: SpaceId, name: String, chain: Chain) -> Result<Space> {
        let host = &service.inner.host;
        let provider = MetaIndexProvider::new(IndexProfile {
            device_name: host.device.clone(),
            cache_root: host.cache.as_ref().map(|dir| dir.join(hex(service.inner.me.account.as_bytes()))),
            lazy: false,
            packing: false,
            new_files: azul_storage::content::NewFiles::Objects,
            restore: host.restore.clone(),
            reclaim: ReclaimOptions::shadow(),
        });
        let own_index = OwnIndex::new(service.inner.lock().kept.clone(), hex(id.as_bytes()), host.restore.clone());
        Ok(Space {
            svc: Arc::clone(&service.inner),
            id,
            bucket: Arc::new(NotedDrive::new(bucket_of(&host.drive, &id)?, own_index.clone())),
            own_index,
            name,
            provider,
            live: Arc::new(Mutex::new(Live { chain, open: None, looked: (0, 0), checked: None, look: true, waited: 0 })),
            left: Mutex::default(),
            logs: Mutex::default(),
            closing: AtomicBool::new(false),
            closed: Mutex::default(),
            held: Mutex::default(),
        })
    }

    /// The space `id`, or `None` when the account has none or this member has no role in it.
    pub(crate) fn open_id(service: &Service, id: SpaceId) -> Result<Option<Space>> {
        let space = Space::open_any(service, id)?;
        let has_role = space.lock().chain.role(&service.inner.me.member).is_some();
        Ok(has_role.then_some(space))
    }

    /// The space `id` of the account, whether or not this member has a role in it.
    pub(crate) fn open_any(service: &Service, id: SpaceId) -> Result<Space> {
        let inner = &service.inner;
        let drive = inner.host.drive.as_ref();
        let (name, chain) = {
            let mut people = inner.people()?;
            let record = people.spaces.get(&id).cloned().ok_or_else(|| missing("the space"))?;
            let name = inner.open_space_name(&id, &record.name)?;
            let mut chain = Chain::load(drive, &mut people, id, &record.first)?
                .ok_or_else(|| corrupt("the space", format!("the chain of \"{name}\" is gone, or is another one")))?;
            // It is no reason to show nothing when some of that fails.
            let (at, keys) = (hex(id.as_bytes()), &inner.me.keys);
            inner.note(Work::TakeBackSpace { space: at.clone() }, &chain.take_back(drive, &mut people, &keys.id));
            inner.note(Work::SayAgainSpace { space: at.clone() }, &chain.say_again(drive, &mut people, keys));
            inner.note(Work::SettleSpace { space: at.clone() }, &chain.settle_fork(drive, &mut people, keys));
            inner.note(Work::FixSpace { space: at }, &chain.is_fixed());
            (name, chain)
        };
        // A device that has copies has compared them.
        if let Some(pin) = inner.space_pin(&id)?.filter(|_| !chain.was_known).as_ref() {
            check_pin("the space", pin, chain.head_as_of(pin.0 + 1))?;
        }
        inner.remember_space(&id, chain.next - 1, &chain.head)?;
        Space::over(service, id, name, chain)
    }

    /// Makes the space `name`: its files first, then the entry in the people log that makes it one of
    /// the account. `Conflict` when another device was first; what was written for this one goes.
    pub(crate) fn create(service: &Service, name: &str) -> Result<Space> {
        let id = SpaceId::from_bytes(random::<16>()?);
        Space::create_as(service, id, name).map_err(|not_made| match not_made {
            NotMade::Unnamed(why) => {
                // drop: files that no entry names are no space, and a folder that stays is in nobody's list
                let _ = service.inner.host.drive.delete_folder(&format!("s/{}/", hex(id.as_bytes())));
                why
            }
            NotMade::Unclear(why) => why,
        })
    }

    pub(crate) fn create_as(service: &Service, id: SpaceId, name: &str) -> std::result::Result<Space, NotMade> {
        let inner = &service.inner;
        let drive = inner.host.drive.as_ref();
        let bucket = bucket_of(&inner.host.drive, &id)?;
        let key = DriveKey::generate().map_err(|e| corrupt("a new space key", e.to_string()))?;
        let chain = {
            let mut people = inner.people()?;
            if people.space_tagged(&inner.space_tag(name)).is_some() {
                return Err(conflict(format!("the space \"{name}\"")).into());
            }
            if !people.members.get(&inner.me.member).is_some_and(crate::people::Member::is_owner) {
                return Err(denied("only an owner of the account makes a space").into());
            }
            for (device, keys) in people.active_devices(&inner.me.member) {
                put_key(&bucket, &id, 1, &key, &hex(device.as_bytes()), &keys)?;
            }
            if let Some(recovery) = &people.recovery {
                put_key(&bucket, &id, 1, &key, RECOVERY, recovery)?;
            }
            let what = ChainOp::Create {
                manager: hex(inner.me.member.as_bytes()),
                key: hex(&commitment(&key)),
                uploads: uploads_keys(&key)?.public.kem,
                names: NameRule::NameKey(NameKey::of(&key).commitment()),
            };
            Chain::create(drive, &mut people, id, &inner.me.keys, what)?
        };
        let first = chain.first;
        let space = Space::over(service, id, name.to_string(), chain)?;
        // The index is there before the space is: a space without one has lost it.
        space.opened(&mut space.lock(), Role::Manager)?;
        let what = PeopleOp::Space {
            space: hex(id.as_bytes()),
            tag: inner.space_tag(name),
            name: inner.seal_space_name(&id, name)?,
            first: hex(first.as_bytes()),
        };
        let not_made = match inner.say(&what, None) {
            Ok((Added::Done, _)) => return Ok(space),
            Ok((Added::Refused(why), _)) => NotMade::Unnamed(why),
            // Each place that was tried has an entry of somebody else.
            Err(why @ DriveError::Conflict { .. }) => NotMade::Unnamed(why),
            Err(why) => NotMade::Unclear(why),
        };
        // The entry is this one's when an earlier answer was lost.
        if inner.people_now().map_err(NotMade::Unclear)?.spaces.contains_key(&id) { Ok(space) } else { Err(not_made) }
    }

    /// The name of the space.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    fn lock(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads what came since, and answers this member's role.
    fn look(&self, live: &mut Live) -> Result<Option<Role>> {
        look(&self.svc, &self.id, live)
    }

    /// The chain as it is now, and this member's role. `Denied` when it has none any more.
    fn current(&self, live: &mut Live) -> Result<Role> {
        self.look(live)?.ok_or_else(|| {
            live.open = None;
            denied(format!("this member has no role in the space \"{}\" any more", self.name))
        })
    }

    /// This member's role now.
    ///
    /// # Errors
    ///
    /// `Denied` when it has none any more.
    pub fn role(&self) -> Result<Role> {
        self.current(&mut self.lock())
    }

    /// Whether the role of this member lets it write lines. A member that was taken out of the space has no role.
    pub(crate) fn may_write(&self) -> Result<MayWrite> {
        Ok(match self.look(&mut self.lock())? {
            Some(Role::Manager | Role::Editor) => MayWrite::Yes,
            Some(Role::Viewer | Role::Uploader) | None => MayWrite::No,
        })
    }

    /// The state of the space and of the account, read from the drive now, however short ago that was.
    pub(crate) fn moment(&self) -> Result<Moment> {
        drop(self.svc.people_now()?);
        self.lock().checked = None;
        self.facts(|chain, people| {
            Ok(Moment {
                chain: chain.next,
                chain_head: chain.head,
                chain_loss: chain.lost,
                people: people.next,
                people_head: people.head,
                people_loss: people.lost.map_or(0, |at| at + 1),
            })
        })
    }

    /// Runs `f` with the chain and the people as they are now, for a member without a role here, too.
    pub(crate) fn facts<T>(&self, f: impl FnOnce(&Chain, &People) -> Result<T>) -> Result<T> {
        let mut live = self.lock();
        self.look(&mut live)?;
        let people = self.svc.people()?;
        f(&live.chain, &people)
    }

    /// Runs `f` with the chain and the people as this device knows them, without a look at the drive.
    pub(crate) fn facts_known<T>(&self, f: impl FnOnce(&Chain, &People) -> T) -> T {
        f(&self.lock().chain, &self.svc.lock())
    }

    /// The copies that this device keeps of what it has read.
    pub(crate) fn kept(&self) -> Kept {
        self.svc.lock().kept.clone()
    }

    /// The newest point of a log up to the place `lines` that was read before, in this run.
    pub(crate) fn log_point(&self, log: &str, lines: u64) -> Option<Reached> {
        let logs = self.logs.lock().unwrap_or_else(PoisonError::into_inner);
        logs.get(log)?.points.range(..=lines).next_back().map(|(_, reached)| *reached)
    }

    /// Notes what the first lines of a log reach.
    pub(crate) fn log_reached(&self, log: &str, reached: Reached) {
        self.with_log(log, |known| {
            if known.points.len() >= LOG_PLACES_MAX {
                known.points.pop_first();
            }
            known.points.insert(reached.lines, reached);
        });
    }

    /// Whether this is the first look at a log in this run.
    pub(crate) fn is_first_look(&self, log: &str) -> bool {
        self.with_log(log, |known| !std::mem::replace(&mut known.is_looked_over, true))
    }

    /// Whether something that does not follow at the place `number` is new to this run.
    pub(crate) fn is_first_doubt(&self, log: &str, number: u64) -> bool {
        self.with_log(log, |known| known.doubt.replace(number) != Some(number))
    }

    /// The next look at the log goes over the whole of it.
    pub(crate) fn look_over_again(&self, log: &str) {
        self.with_log(log, |known| known.is_looked_over = false);
    }

    /// Notes with `now` that a line of this device, which is one of an owner, decides between two histories of a log. Without it: whether there is one to
    /// write, once.
    pub(crate) fn settles_log(&self, folder: &str, now: bool) -> bool {
        self.with_log(folder, |known| std::mem::replace(&mut known.settles, now))
    }

    /// Whether nobody in this run is writing lost lines of a log once more just now: writing one goes over the log, too.
    pub(crate) fn begins_to_say_again(&self, folder: &str) -> bool {
        self.with_log(folder, |known| !std::mem::replace(&mut known.is_saying_again, true))
    }

    pub(crate) fn ends_saying_again(&self, folder: &str) {
        self.with_log(folder, |known| known.is_saying_again = false);
    }

    /// Forgets what this device has read of a log: the drive was right.
    pub(crate) fn forget_log(&self, log: &str) -> Result<()> {
        self.svc.forget_log(&self.id, log)?;
        self.seen_log(log).map(|_| ())
    }

    /// Where this device found the end of a log, with nothing behind it.
    pub(crate) fn end_of_log(&self, log: &str) -> Option<u64> {
        self.with_log(log, |known| known.end)
    }

    pub(crate) fn log_ends(&self, log: &str, end: u64) {
        self.with_log(log, |known| known.end = Some(end));
    }

    fn with_log<T>(&self, log: &str, f: impl FnOnce(&mut KnownLog) -> T) -> T {
        let mut logs = self.logs.lock().unwrap_or_else(PoisonError::into_inner);
        if logs.len() >= LOGS_KNOWN_MAX && !logs.contains_key(log) {
            logs.clear();
        }
        f(logs.entry(log.to_string()).or_default())
    }

    /// Whether this device writes a line in the state `moment`: it is the state that is known now, and the role and the device are still there. With a
    /// text: the key `epoch` is still the newest one, and known to nobody outside.
    pub(crate) fn writes_in(&self, moment: &Moment, epoch: Option<u32>) -> Result<bool> {
        let me = &self.svc.me;
        self.facts(|chain, people| {
            let is_now = chain.next == moment.chain && people.next == moment.people && people.is_active(&me.keys.id, people.next);
            let writes = matches!(chain.role(&me.member).map(Role::from), Some(Role::Manager | Role::Editor));
            let owner = people.members.get(&me.member).is_some_and(crate::people::Member::is_owner);
            Ok(is_now
                && match epoch {
                    Some(epoch) => writes && chain.epoch() == epoch && chain.known_outside(people).is_none(),
                    None => writes || owner,
                })
        })
    }

    /// The last line of a log that this device has read in any run.
    pub(crate) fn seen_log(&self, log: &str) -> Result<Option<crate::log::Seen>> {
        let (turn, seen) = self.svc.seen_log(&self.id, log)?;
        // Another window of this device can have found out that the drive had another history, and that one was right.
        self.with_log(log, |known| {
            if known.turn != turn {
                *known = KnownLog { turn, doubt: known.doubt, is_saying_again: known.is_saying_again, settles: known.settles, ..KnownLog::default() };
            }
        });
        Ok(seen)
    }

    pub(crate) fn remember_log(&self, log: &str, seen: crate::log::Seen) -> Result<()> {
        self.svc.remember_log(&self.id, log, seen)
    }

    /// Writes a line that says nothing into every log that has none from after the last time somebody lost a right: after that line whoever lost it
    /// signs nothing that counts. For a manager, and for an owner. A log that is damaged keeps the others from nothing.
    pub(crate) fn close_logs(&self) -> Result<()> {
        if self.closing.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let closed = self.close_logs_once();
        self.closing.store(false, Ordering::Release);
        let work = Work::CloseLogs { space: hex(self.id.as_bytes()) };
        match closed {
            Ok(Closing::Closed) => self.svc.note(work, &Ok(())),
            // What was noted the last time holds.
            Ok(Closing::TriedJustNow) => {}
            // One that is damaged is read by nobody, and keeps the caller from nothing.
            Ok(Closing::Damaged(why)) => self.svc.note::<()>(work, &Err(why)),
            Err(why) => {
                self.svc.note::<()>(work, &Err(why.clone()));
                return Err(why);
            }
        }
        Ok(())
    }

    fn close_logs_once(&self) -> Result<Closing> {
        let me = self.svc.me.member;
        let (may, has_lost, loss) = self.facts(|chain, people| {
            let manages = chain.role(&me) == Some(SpaceRole::Manager);
            let owner = people.members.get(&me).is_some_and(crate::people::Member::is_owner);
            let lost = (chain.lost, people.lost.map_or(0, |at| at + 1));
            // With their hashes: the numbers could be those of a history that was not the right one (`places`).
            let hash = |hash: Option<Hash48>| hash.map(|hash| hex(hash.as_bytes())).unwrap_or_default();
            let loss = format!("{} {} {} {}", lost.0, hash(chain.head_as_of(lost.0)), lost.1, hash(people.head_as_of(lost.1)));
            Ok((manages || owner, lost != (0, 0), loss))
        })?;
        // Whoever has no right to it has nothing to finish here.
        if !may {
            return Ok(Closing::Closed);
        }
        if !has_lost {
            return Ok(Closing::Closed);
        }
        let tried = self.closed.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some((_, at, are_closed)) = tried.filter(|(of, _, _)| *of == loss) {
            if are_closed {
                return Ok(Closing::Closed);
            }
            if at.elapsed() < CLOSE_AGAIN {
                return Ok(Closing::TriedJustNow);
            }
        }
        let note = |are_closed: bool| *self.closed.lock().unwrap_or_else(PoisonError::into_inner) = Some((loss.clone(), Instant::now(), are_closed));
        if self.svc.closed_logs(&self.id)?.as_ref() == Some(&loss) {
            note(true);
            return Ok(Closing::Closed);
        }
        let moment = self.moment()?;
        let mut damaged = None;
        for folder in self.facts(|chain, _| Ok(chain.logs()))? {
            match self.log_in(&folder).close(&moment) {
                Err(e) if of_the_drive(&e) => return Err(e),
                Err(e) => damaged = damaged.or(Some(e)),
                Ok(()) => {}
            }
        }
        note(damaged.is_none());
        if let Some(why) = damaged {
            return Ok(Closing::Damaged(why));
        }
        self.svc.remember_closed_logs(&self.id, loss.clone())?;
        Ok(Closing::Closed)
    }

    /// Whether an upload was looked at and stays.
    pub(crate) fn is_left(&self, key: &str) -> bool {
        self.left.lock().unwrap_or_else(PoisonError::into_inner).boxes.contains_key(key)
    }

    /// Whether it stays for good: it is no upload, or it may not come in. Another one stays because this device
    /// could not take it in.
    pub(crate) fn is_left_for_good(&self, key: &str) -> bool {
        self.left.lock().unwrap_or_else(PoisonError::into_inner).boxes.get(key) == Some(&true)
    }

    /// Notes that an upload stays.
    pub(crate) fn leave(&self, key: String, for_good: bool) {
        self.left.lock().unwrap_or_else(PoisonError::into_inner).boxes.insert(key, for_good);
    }

    /// Looks at the uploads that stay once more when the members changed.
    fn look_again(&self, numbers: (u64, u64)) {
        let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        if left.numbers != numbers {
            *left = Left { numbers, boxes: BTreeMap::new() };
        }
    }

    /// Runs `f` again while another device changes the space under it.
    fn again<T>(&self, f: impl Fn() -> Result<T>) -> Result<T> {
        for n in 0..READY_ATTEMPTS {
            match f() {
                Err(DriveError::Conflict { .. }) => std::thread::sleep(READY_WAIT * n / READY_ATTEMPTS),
                other => return other,
            }
        }
        f()
    }

    /// The key and the files as of now, for a member that reads. Two managers that change the key at
    /// the same time: one is first, and the other goes on with the key of the first. Where a manager has
    /// begun and not finished, a call waits a moment, once for each key.
    pub(crate) fn ready(&self) -> Result<Ready> {
        let ready = self.ready_now()?;
        if ready.role == Role::Manager {
            // drop: what fails is in `Service::unfinished`, and the next look tries it again. It is no reason to show no files
            let _ = self.close_logs();
        }
        Ok(ready)
    }

    fn ready_now(&self) -> Result<Ready> {
        for n in 0..READY_ATTEMPTS {
            match self.ready_once() {
                Err(DriveError::Conflict { .. }) => {}
                Ok(ready) if ready.waits == Some(Waits::Unfinished) && self.lock().waited < ready.epoch => {}
                other => return other,
            }
            std::thread::sleep(READY_WAIT * n / READY_ATTEMPTS);
        }
        let ready = self.ready_once()?;
        self.lock().waited = ready.epoch;
        Ok(ready)
    }

    /// [`Space::ready`] for a call that writes. `refused` is what a viewer hears.
    pub(crate) fn ready_to_write(&self, refused: &str) -> Result<Ready> {
        let ready = self.ready()?;
        if !matches!(ready.role, Role::Manager | Role::Editor) {
            return Err(denied(refused));
        }
        match &ready.waits {
            Some(why) => Err(waiting(&self.name, why)),
            None => Ok(ready),
        }
    }

    fn ready_once(&self) -> Result<Ready> {
        let mut live = self.lock();
        let had = self.current(&mut live)?;
        let role = self.put_in_order(&mut live, Some(had))?.ok_or_else(|| missing("the role of this member"))?;
        if role == Role::Uploader {
            return Err(denied("an uploader adds files and reads none"));
        }
        let kept = self.keep_key(&mut live, role);
        if matches!(kept, Err(DriveError::Locked { .. })) {
            self.has_no_damage(&live.chain)?;
        }
        let (open, missing) = kept?;
        self.note_seen(&mut live, role)?;
        let people = self.svc.people()?;
        self.look_again((people.next, live.chain.judging()));
        let outside = live.chain.known_outside(&people).map(Waits::Outside);
        let waits = missing.map(Waits::OlderKeys).or(outside).or(open.behind.then_some(Waits::Unfinished));
        let index_key = if open.behind { open.older.known().first().unwrap_or(&open.key) } else { &open.key }.clone();
        Ok(Ready { role, epoch: open.epoch, key: open.key, older: open.older, names: open.names, files: open.files, index_key, waits })
    }

    /// The damage as an error, when one of the two lists has one. It can be the reason why this device finds no key.
    ///
    /// Example: Ben becomes a viewer, so the space gets a new key and the boxes of the old one go. Somebody deletes the entry before that. A
    /// computer that has not read it yet knows only of the old key, and its box is gone. No other device can give it one until the list is whole.
    fn has_no_damage(&self, chain: &Chain) -> Result<()> {
        let drive = self.svc.host.drive.as_ref();
        let people = self.svc.people()?;
        people.has_no_damage(drive)?;
        chain.has_no_damage(drive, &people)
    }

    /// What a removal leaves to do in the chain, as far as this member may do it: the roles of those
    /// who are out of the account end with their links, and a space whose managers are all gone gets
    /// the owner who looks. Answers this member's role.
    fn put_in_order(&self, live: &mut Live, role: Option<Role>) -> Result<Option<Role>> {
        let owner = self.svc.is_owner()?;
        if !owner && role != Some(Role::Manager) {
            return Ok(role);
        }
        let gone: Vec<MemberId> = {
            let people = self.svc.people()?;
            live.chain.roles().into_iter().map(|(id, _)| id).filter(|id| !people.is_member(id, people.next)).collect()
        };
        for id in gone {
            // The role first. Without it the links open for nobody, whatever becomes of their records.
            self.sign_in(live, |chain, _| {
                Ok(chain.role(&id).map(|_| ChainOp::Revoke { member: hex(id.as_bytes()) }))
            })?;
            crate::links::end_links_of(self, &id, live.chain.end_of(&id))?;
        }
        if owner && self.with_people(live, Chain::orphaned)? {
            let me = self.svc.me.member;
            self.sign_in(live, |chain, people| {
                let take_over = ChainOp::Grant { member: hex(me.as_bytes()), role: Role::Manager.word().to_string() };
                Ok(chain.orphaned(people).then_some(take_over))
            })?;
        }
        Ok(live.chain.role(&self.svc.me.member).map(Role::from))
    }

    /// Opens the space for `role`. A manager's device changes a key that is known outside and
    /// finishes a change that stopped; every device that has the key seals it to those the signed chain
    /// says should have it. Answers the file with the older keys, too, when it is missing and the key
    /// cannot be changed for that.
    fn keep_key(&self, live: &mut Live, role: Role) -> Result<(Open, Option<String>)> {
        let mut open = self.opened(live, role)?;
        let due = role == Role::Manager && self.with_people(live, |chain, people| chain.known_outside(people).is_some())?;
        if due {
            self.svc.end_old_codes()?;
            match &open.older {
                Older::All(older) => {
                    let index = self.index_revision(&open.key, live.chain.index_floor())?;
                    self.rekey(live, (open.epoch, &open.key, &open.names), older, index)?;
                    open = self.opened(live, role)?;
                }
                // The new key would lose them for good.
                Older::NotArrived { .. } => {}
            }
        }
        let is_open = due || live.chain.sealed() < open.epoch;
        let missing = open.older.missing_file().filter(|_| is_open).map(String::from);
        match role {
            Role::Manager | Role::Editor => self.look_over_keys(live, &open)?,
            // A viewer has the key, too, and may be the only one left who has it. Where a server gives a
            // viewer no way to write, another device does it.
            Role::Viewer => drop(self.look_over_keys(live, &open)),
            Role::Uploader => {}
        }
        Ok((open, missing))
    }

    /// Writes an entry from after a removal into the chain, where a device that is gone had a say.
    fn note_seen(&self, live: &mut Live, role: Role) -> Result<()> {
        if (role == Role::Manager || self.svc.is_owner()?) && self.with_people(live, Chain::seen_due)? {
            self.sign_in(live, |chain, people| Ok(chain.seen_due(people).then_some(ChainOp::Seen)))?;
        }
        Ok(())
    }

    /// Brings the space up to date after a removal, as far as this member may. Answers whether the
    /// space still waits for one of its managers.
    pub(crate) fn settle(&self) -> Result<bool> {
        let waits = self.settle_keys()?;
        self.close_logs()?;
        Ok(waits)
    }

    /// [`Space::settle`] without the logs: whoever goes over many spaces closes them when every space has its key.
    pub(crate) fn settle_keys(&self) -> Result<bool> {
        self.again(|| self.settle_once())
    }

    fn settle_once(&self) -> Result<bool> {
        let mut live = self.lock();
        let role = self.look(&mut live)?;
        let owner = self.svc.is_owner()?;
        if role.is_none() && !owner {
            // It has no say here. What is left to do waits for one of the managers, and the caller hears of it.
            return self.with_people(&live, |chain, people| chain.waits_for_a_manager(people));
        }
        let role = self.put_in_order(&mut live, role)?;
        if let Some(role) = role.filter(|role| *role != Role::Uploader) {
            match self.keep_key(&mut live, role) {
                // No device has sealed the key to this one yet: another one has to go on.
                Ok(_) | Err(DriveError::Locked { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        self.note_seen(&mut live, role.unwrap_or(Role::Uploader))?;
        if owner || role == Some(Role::Manager) {
            return self.with_people(&live, |chain, people| chain.known_outside(people).is_some());
        }
        self.with_people(&live, |chain, people| chain.waits_for_a_manager(people))
    }

    /// Asks the chain something about the people as they are now.
    fn with_people(&self, live: &Live, ask: impl FnOnce(&Chain, &People) -> bool) -> Result<bool> {
        Ok(ask(&live.chain, &*self.svc.people()?))
    }

    /// The files of the space for a member's role: read-only for a viewer, write-only for an
    /// uploader, read-only for everybody while the space waits for a manager. The value is good
    /// until [`Space::stamp`] changes. It asks before each write whether that is so, and refuses the
    /// write when it is not: one that has begun is finished.
    ///
    /// # Errors
    ///
    /// `Denied` without a role, `Locked` when no device has sealed the key to this one yet, `Corrupt` when one of the two lists is damaged and this
    /// device has no key for that reason.
    pub fn drive(&self) -> Result<Arc<dyn Drive>> {
        if self.role()? == Role::Uploader {
            return Ok(Arc::new(uploads::UploadDrive::of_member(self)?));
        }
        let ready = self.ready()?;
        if std::mem::take(&mut self.lock().look) {
            if matches!(ready.role, Role::Manager | Role::Editor) && ready.waits.is_none() {
                uploads::adopt(self, &ready)?;
            }
            // Another device may have written since: the index looks now.
            ready.files.list(&ListRequest::folder("").with_max_keys(1).refreshed())?;
        }
        if ready.role == Role::Viewer {
            let files: Arc<dyn Drive> = ready.files;
            return Ok(Arc::new(ScopedDrive::new(files, "", false)?.because("a viewer writes no files")));
        }
        if let Some(why) = &ready.waits {
            let files: Arc<dyn Drive> = ready.files;
            return Ok(Arc::new(ScopedDrive::new(files, "", false)?.because(refusal_text(waiting(&self.name, why)))));
        }
        // The gate of what was opened: something may have changed since.
        let stamp = Stamp { epoch: ready.epoch, role: ready.role, waits: false };
        Ok(Arc::new(GuardedDrive::new(ready.files, Gate { stamp, ..Gate::of(self)? })))
    }

    /// Takes the uploads that wait into the space while those who left them may still do so: before somebody
    /// goes, or a link ends. `false` when some wait and this member cannot take them in.
    pub(crate) fn take_in_uploads(&self) -> Result<bool> {
        if uploads::waiting_boxes(self)?.is_empty() && self.lock().chain.noted().is_empty() {
            return Ok(true);
        }
        match self.ready_to_write("a viewer takes nothing in") {
            Ok(ready) => uploads::adopt_all(self, &ready).map(|()| true),
            Err(e) if of_the_drive(&e) => Err(e),
            Err(_) => Ok(false),
        }
    }

    /// Whether the member `id` may send files to the space, itself or through links it made.
    pub(crate) fn takes_from(&self, id: &MemberId) -> Result<bool> {
        let mut live = self.lock();
        self.look(&mut live)?;
        Ok(live.chain.role(id).is_some_and(|role| role_caps(role).can_send_files()))
    }

    /// [`Space::take_in_uploads`] before the member `id` may send nothing here any more.
    fn take_in_from(&self, id: &MemberId) -> Result<()> {
        if self.take_in_uploads()? || !self.takes_from(id)? {
            return Ok(());
        }
        Err(denied(format!(
            "files that were sent wait in the space \"{}\", and this device has no key to take them in: open the space on \
             another device first",
            self.name
        )))
    }

    /// Whether a device or the recovery code can open the space, and whether one still can when those
    /// that `leaves` names are gone, and the recovery code when `code_leaves`.
    pub(crate) fn opens(&self, leaves: impl Fn(&DeviceId, &MemberId) -> bool, code_leaves: bool) -> Result<(bool, bool)> {
        let mut live = self.lock();
        self.look(&mut live)?;
        let Some(folder) = live.chain.commitment().map(|c| key_folder(live.chain.epoch(), &c)) else { return Ok((false, false)) };
        let people = self.svc.people()?;
        let (mut now, mut then) = (false, false);
        for object in list_all(self.bucket.as_ref(), &folder)? {
            let Some(holder) = object.key.strip_prefix(&folder).and_then(|h| h.strip_suffix(".box")) else { continue };
            let stays = if holder == RECOVERY {
                if people.recovery.is_none() || people.code_replaced_since(live.chain.epoch_people()) {
                    continue;
                }
                !code_leaves
            } else {
                let Ok(id) = id16("a device", holder).map(DeviceId::from_bytes) else { continue };
                let Some(device) = people.devices.get(&id).filter(|_| !people.is_removed(&id)) else { continue };
                if !live.chain.role(&device.member).is_some_and(|role| role_caps(role).can_read()) {
                    continue;
                }
                !leaves(&id, &device.member)
            };
            now = true;
            then |= stays;
        }
        Ok((now, then))
    }

    /// Refuses a change of roles after which nobody could open the space any more.
    fn check_opens_without(&self, id: &MemberId) -> Result<()> {
        match self.opens(|_, member| member == id, false)? {
            (true, false) => Err(denied(format!(
                "nobody else has the key of the space \"{}\" yet: open it on a device of another member or make a recovery \
                 code first",
                self.name
            ))),
            _ => Ok(()),
        }
    }

    /// Whether the recovery code of the account does not open the space yet: no device that has the
    /// key has looked since the code was made.
    pub(crate) fn lacks_code(&self) -> Result<bool> {
        let mut live = self.lock();
        self.look(&mut live)?;
        if self.svc.people()?.recovery.is_none() {
            return Ok(false);
        }
        let Some(folder) = live.chain.commitment().map(|c| key_folder(live.chain.epoch(), &c)) else { return Ok(true) };
        match self.bucket.head(&format!("{folder}{RECOVERY}.box")) {
            Ok(_) => Ok(false),
            Err(DriveError::NotFound { .. }) => Ok(true),
            Err(e) => Err(e),
        }
    }

    /// Changes when a drive of [`Space::drive`] must be asked for again.
    ///
    /// # Errors
    ///
    /// `Denied` without a role.
    pub fn stamp(&self) -> Result<Stamp> {
        let mut live = self.lock();
        let role = self.current(&mut live)?;
        Ok(Stamp { epoch: live.chain.epoch(), role, waits: self.with_people(&live, |chain, people| chain.known_outside(people).is_some() || chain.sealed() < chain.epoch())? })
    }

    /// Whether this member's writes are readable for it, and files can be listed.
    ///
    /// # Errors
    ///
    /// As [`Space::role`].
    pub fn reads(&self) -> Result<bool> {
        Ok(self.role()? != Role::Uploader)
    }

    fn opened(&self, live: &mut Live, role: Role) -> Result<Open> {
        let epoch = live.chain.epoch();
        // (Two managers can both have made the key of an epoch. When the other list holds, the epoch has the same number and another key.)
        let is_newest = |open: &&Open| open.epoch == epoch && live.chain.commitment() == Some(commitment(&open.key));
        if let Some(open) = live.open.as_ref().filter(is_newest) {
            return Ok(open.clone());
        }
        let key = self.own_key(&live.chain, &self.svc.me.keys, &hex(self.svc.device_id().as_bytes()))?;
        let open = self.open_with(live, key, role)?;
        // One that is behind is asked for again each time, until the manager is done. The same while the file with the older keys is
        // missing: when it arrives, the next call has it.
        live.open = (!open.behind && open.older.missing_file().is_none()).then(|| open.clone());
        Ok(open)
    }

    /// The key of the newest epoch from the box of `holder`, checked against the signed entry.
    fn own_key(&self, chain: &Chain, keys: &SecretKeys, holder: &str) -> Result<DriveKey> {
        let epoch = chain.epoch();
        let folder = chain.commitment().map(|c| key_folder(epoch, &c)).ok_or_else(|| corrupt("the space", "it has no key"))?;
        let at = format!("{folder}{holder}.box");
        let Some(sealed) = read(self.bucket.as_ref(), &at, KEY_LIMIT)? else {
            return Err(DriveError::Locked { drive: self.name.clone() });
        };
        let plain = keys.open("a space key", &key_context(&self.id, epoch, holder), &sealed)?;
        let key = DriveKey::from_bytes(*key32("a space key", &plain)?);
        if !chain.is_authorized(epoch, &commitment(&key)) {
            return Err(DriveError::KeyRefused {
                drive: self.name.clone(),
                reason: String::from("no manager signed for this key"),
            });
        }
        Ok(key)
    }

    fn id_text(&self) -> String {
        hex(self.id.as_bytes())
    }

    /// The keys of the epochs before, from the box under the newest key. Each is one that a signed entry names.
    fn older_keys(&self, chain: &Chain, key: &DriveKey) -> Result<Older> {
        let epoch = chain.epoch();
        if epoch <= 1 {
            return Ok(Older::All(Vec::new()));
        }
        let at = older_at(epoch, &commitment(key));
        let Some(sealed) = read(self.bucket.as_ref(), &at, OLDER_LIMIT)? else { return Ok(Older::NotArrived { file: at }) };
        let keys = self.open_older(epoch, key, &sealed)?;
        let named = |(key, back): (&DriveKey, u32)| {
            epoch.checked_sub(back).is_some_and(|epoch| chain.is_authorized(epoch, &commitment(key)))
        };
        if !keys.iter().zip(1..).all(named) {
            return Err(corrupt(&at, "it holds a key that no manager signed for"));
        }
        // (A box that lacks some of them counts as missing: the next one would lack them, too.)
        Ok(if keys.len() + 1 == epoch as usize { Older::All(keys) } else { Older::NotArrived { file: at } })
    }

    /// The keys in the box `sealed` under `key`, the one of `epoch`.
    fn open_older(&self, epoch: u32, key: &DriveKey, sealed: &[u8]) -> Result<Vec<DriveKey>> {
        let what = "the older keys of a space";
        let under = blake3_derive_key(OLDER_KEY, key.as_bytes());
        let plain = unseal(what, &under, &older_context(&self.id, epoch), sealed)?;
        plain.chunks(32).map(|k| Ok(DriveKey::from_bytes(*key32(what, k)?))).collect()
    }

    /// The revision of the index under `key`. An index older than `floor` is one that was put back.
    fn index_revision(&self, key: &DriveKey, floor: u64) -> Result<u64> {
        let bucket = DriveBucket::new(Arc::clone(&self.bucket));
        let store = MetaStore::open_above(bucket, key.clone(), &self.svc.host.device, floor).map_err(of_meta)?;
        Ok(store.state().revision)
    }

    /// The newest revision this device's own copy of the index has seen under `key`.
    fn seen_revision(&self, key: &DriveKey) -> u64 {
        self.provider.drive_cache_dir(&self.id_text()).map_or(0, |dir| cached_floor(&dir, key))
    }

    /// Opens the space under `key`, the key of the newest epoch.
    fn open_with(&self, live: &mut Live, key: DriveKey, role: Role) -> Result<Open> {
        let drive = self.id_text();
        let epoch = live.chain.epoch();
        let older = self.older_keys(&live.chain, &key)?;
        let names = Names::find((&self.id, epoch), &key, &older, &live.chain.name_rule, &live.chain.carried);
        let gave_way = live.chain.keys_that_gave_way(&*self.svc.people()?);
        let foreign = live.chain.keys_of_other_histories();
        // The index only grows, through a key change too. This device may have seen more than the
        // entry of the change says. (Not when the index can be the one of another history: it has a count of its own.)
        let seen = older.known().first().filter(|_| gave_way.is_empty()).map_or(0, |previous| self.seen_revision(previous));
        let floor = seen.max(live.chain.index_floor());
        self.bring_in_own_index(live, (epoch, &key), &older, (role, floor));
        if epoch > 1 || !foreign.is_empty() {
            if let Err(e) = self.index_revision(&key, floor) {
                if let Some((under, revision)) = self.index_that_gave_way(&gave_way)? {
                    if role != Role::Manager {
                        return Err(waiting(&self.name, &Waits::Unfinished));
                    }
                    // Some devices have read another index under the newest key, and hold this one for an older state of it. So this one gets a new key, and
                    // the entry of that key says which revision it has.
                    if live.chain.sealed() >= epoch || revision < live.chain.index_floor() {
                        match &older {
                            Older::All(older) => self.rekey(live, (epoch, &key, &names), older, revision)?,
                            Older::NotArrived { file } => return Err(not_arrived(file)),
                        }
                        return self.opened(live, role);
                    }
                    self.provider.rekey(&drive, Arc::clone(&self.bucket), &under, &key)?;
                } else if !(self.put_own_index_back(&key, (&older, &foreign), (role, floor))? || self.finish_change(live, (&key, older.known()), floor, role, e)?) {
                    return self.open_behind(epoch, key, older, names);
                }
                // The index lies under the newest key only now.
                self.bring_in_own_index(live, (epoch, &key), &older, (role, floor));
            }
            if !gave_way.is_empty() {
                live.chain.forget_keys_that_gave_way();
            }
        }
        let index = self.provider.open_index(&drive, Arc::clone(&self.bucket), &key)?;
        if live.chain.sealed() < epoch && role == Role::Manager {
            match &older {
                Older::All(older) => {
                    if let Some((previous, before)) = older.split_first() {
                        // (The files of an index that was taken over have their keys under the key that gave way.)
                        let strays = self.strays_beside((epoch, &key), &live.chain.named_keys())?;
                        rewrap_index_with(index.as_ref(), previous, &[before, &strays].concat(), &key)?;
                    }
                    self.sign_in(live, |chain, _| {
                        Ok((chain.epoch() == epoch && chain.sealed() < epoch).then_some(ChainOp::Sealed { epoch }))
                    })?;
                    self.forget_old_boxes(&live.chain);
                }
                // The change stays open, and the boxes of older epochs stay on the drive.
                Older::NotArrived { .. } => {}
            }
        }
        self.svc.remember_index(&self.id, epoch)?;
        let files = Arc::new(
            EncryptedDrive::new(Arc::clone(&self.bucket), key.clone(), index)
                .with_older_keys(older.known().to_vec())
                .with_reclaim(self.provider.reclaim_mode(&drive)),
        );
        Ok(Open { epoch, key, older, names, files, behind: false })
    }

    /// Brings what this device wrote into the index, where another one came to lie in its place ([`crate::own_index`]). `key` is the newest key, the one of
    /// `epoch`, and `floor` the revision that the index had at least. What fails is in [`Service::unfinished`], and the next opening tries it again: a space
    /// opens all the same.
    fn bring_in_own_index(&self, live: &Live, (epoch, key): (u32, &DriveKey), older: &Older, (role, floor): (Role, u64)) {
        let done = match role {
            Role::Manager | Role::Editor => self.try_bring_in(live, (epoch, key), older, floor),
            Role::Viewer | Role::Uploader => self.note_what_stays_out(live, (epoch, key), older),
        };
        self.svc.note(Work::TakeInIndex { space: self.id_text() }, &done);
        self.tell_lost_changes();
    }

    /// Whoever wrote without a connection and has lost the right to write meanwhile brings nothing in. What he wrote waits on this device, and he hears that.
    fn note_what_stays_out(&self, live: &Live, (epoch, key): (u32, &DriveKey), older: &Older) -> Result<()> {
        let Some(newest) = self.own_index.newest() else { return Ok(()) };
        let bucket = DriveBucket::new(Arc::clone(&self.bucket));
        let Some((there, _)) = bucket.read(MANIFEST).map_err(of_meta)? else { return Ok(()) };
        if newest == there || !is_sealed_by(&there, key) {
            return Ok(());
        }
        self.own_index.set_aside()?;
        let mut waiting = self.own_index.waiting();
        waiting.retain(|(at, _)| !self.own_index.is_noted(at));
        if waiting.is_empty() {
            return Ok(());
        }
        let keys = [std::slice::from_ref(key), older.known(), &self.strays_beside((epoch, key), &live.chain.named_keys())?].concat();
        let mut done = Vec::new();
        for (at, own) in waiting {
            match self.what_is_lost(&own, &keys, key)? {
                None => done.push(at),
                Some(lost) => self.own_index.lose(&at, LostChanges { why: WhyLost::MayNotWrite, ..lost })?,
            }
        }
        if done.is_empty() {
            return Ok(());
        }
        self.settle_own_index(&done, &there, key)
    }

    /// The index has what the copies `done` name, and `there` is its manifest under `key`. This device goes on from that one as from one of its own, so it
    /// keeps the step that says the last change of it, too.
    fn settle_own_index(&self, done: &[String], there: &[u8], key: &DriveKey) -> Result<()> {
        let manifest: Manifest = opened(key, MANIFEST, there).ok_or_else(|| corrupt(MANIFEST, "it does not open under the key of the space"))?;
        let steps = manifest.log.iter().rev().map(|step| &step.key).chain(manifest.checkpoint.iter().map(|checkpoint| &checkpoint.key));
        for at in steps {
            if self.own_index.last_change(&manifest, key).is_some() {
                break;
            }
            // One that has gone since: another device wrote on meanwhile, and the next opening looks again.
            let Some((step, _)) = DriveBucket::new(Arc::clone(&self.bucket)).read(at).map_err(of_meta)? else { return Err(missing(at.as_str())) };
            self.own_index.keep_step(at, &step)?;
        }
        self.own_index.settle(done, there)
    }

    /// What the person has to hear about the copy `own` of the index, whose parts the drive does not have any more. `None` when nothing of it is lost: the
    /// index went on from it, and another device sealed it again since, or made one part of many.
    fn what_is_lost(&self, own: &[u8], keys: &[DriveKey], key: &DriveKey) -> Result<Option<LostChanges>> {
        let Some((own, under)) = keys.iter().find_map(|under| Some((opened::<Manifest>(under, MANIFEST, own)?, under))) else {
            return Ok(Some(LostChanges { at: None, why: WhyLost::NotKnown }));
        };
        // Nothing was ever written into that one.
        if own.head_seq == 0 {
            return Ok(None);
        }
        let at = Some(own.updated_at);
        let Some(change) = self.own_index.last_change(&own, under) else {
            return Ok(Some(LostChanges { at, why: WhyLost::NotKnown }));
        };
        let device = &self.svc.host.device;
        let index = MetaRepo::open(DriveBucket::new(Arc::clone(&self.bucket)), key.clone(), device, device).map_err(of_meta)?;
        Ok((!index.holds_published(&change)).then_some(LostChanges { at, why: WhyLost::ClearedAway }))
    }

    /// The changes that this device made to the files of this space, and that are not in it: another state of the space took the place of the one that had
    /// them, or the person lost the right to write before they came in. The list stays until [`Space::lost_changes_are_known`].
    #[must_use]
    pub fn lost_changes(&self) -> Vec<LostChanges> {
        self.own_index.lost()
    }

    /// The person has read [`Space::lost_changes`].
    ///
    /// # Errors
    ///
    /// Those of the disk of this device.
    pub fn lost_changes_are_known(&self) -> Result<()> {
        self.own_index.lost_is_known()?;
        self.tell_lost_changes();
        Ok(())
    }

    fn tell_lost_changes(&self) {
        let told = match self.lost_changes().len() {
            0 => Ok(()),
            _ => Err(missing("changes of this device in the space")),
        };
        self.svc.note(Work::TellLostChanges { space: self.id_text() }, &told);
    }

    fn try_bring_in(&self, live: &Live, (epoch, key): (u32, &DriveKey), older: &Older, floor: u64) -> Result<()> {
        let bucket = DriveBucket::new(Arc::clone(&self.bucket));
        let Some((there, _)) = bucket.read(MANIFEST).map_err(of_meta)? else { return Ok(()) };
        let newest = self.own_index.newest();
        if newest.as_deref() == Some(there.as_slice()) && self.own_index.waiting().is_empty() {
            return Ok(());
        }
        self.own_index.set_aside()?;
        // Where the index lies under another key, or somebody who is out has the newest one, a manager's device changes that first. Nobody writes before.
        if !is_sealed_by(&there, key) || self.with_people(live, |chain, people| chain.known_outside(people).is_some())? {
            return Ok(());
        }
        let waiting = self.own_index.waiting();
        // This device may have read a newer index than any that it wrote itself. The computer that wrote it brings that one in.
        let floor = floor.max(self.seen_revision(key));
        // This device can have written one of them under a key from before, or under one of the list that gave way.
        let others = if waiting.iter().all(|(_, own)| is_sealed_by(own, key)) {
            Vec::new()
        } else {
            [older.known(), &self.strays_beside((epoch, key), &live.chain.named_keys())?].concat()
        };
        let mut done = Vec::new();
        for (at, own) in waiting {
            let joined = match std::iter::once(key).chain(&others).find(|under| is_sealed_by(&own, *under)) {
                _ if own == there => Joined::Follows,
                Some(under) => {
                    let joined = join_states(&bucket, (&own, under), key, &self.svc.host.device, floor).map_err(of_meta)?;
                    if matches!(joined, Joined::Follows | Joined::Both) && commitment(under) != commitment(key) {
                        // The files that came in have their keys under the old one, and whoever joins later has the newest one.
                        let index = self.provider.open_index(&self.id_text(), Arc::clone(&self.bucket), key)?;
                        rewrap_index_with(index.as_ref(), under, &others, key)?;
                    }
                    joined
                }
                // The file with the older keys can still arrive.
                None if older.missing_file().is_some() => continue,
                None => Joined::Gone,
            };
            match joined {
                Joined::Follows | Joined::Both => {
                    self.own_index.found_again(&at)?;
                    done.push(at);
                }
                Joined::Gone => {
                    let keys = [std::slice::from_ref(key), &others].concat();
                    if let Some(lost) = self.what_is_lost(&own, &keys, key)? {
                        self.own_index.lose(&at, lost)?;
                    }
                    done.push(at);
                }
                Joined::Older => {}
            }
        }
        if newest.is_some() && done.is_empty() {
            return Ok(());
        }
        let Some((there, _)) = bucket.read(MANIFEST).map_err(of_meta)? else { return Ok(()) };
        self.settle_own_index(&done, &there, key)
    }

    /// Puts the index that this device wrote last under the newest key back, where another one lies that is not the index of this space any more. It is under
    /// one of the `older` keys, or under one of `foreign`, the keys of lists that gave way.
    ///
    /// Example: Anna put Cleo out, and her computer sealed the index under a new key. Ben's computer was on a train and wrote under the old key. A sync program
    /// kept the index of Ben. Anna's computer puts hers back, and Ben's brings in what he wrote.
    ///
    /// `false` when this device has no such copy, or something that the copy names is not there. The same when it does not know the key of the index: that can
    /// be a newer key, whose signed entry is still on its way.
    ///
    /// The same when this device has read a newer index than the one it wrote last. Example: Ben added a file, Anna's computer read that and wrote nothing
    /// afterwards. Its copy lacks the file of Ben, and everybody who has not seen that file would take the copy for the newest index. Ben's computer has the
    /// newest one, and puts that back.
    fn put_own_index_back(&self, key: &DriveKey, (older, foreign): (&Older, &[(u32, [u8; 32])]), (role, floor): (Role, u64)) -> Result<bool> {
        if !matches!(role, Role::Manager | Role::Editor) {
            return Ok(false);
        }
        let bucket = DriveBucket::new(Arc::clone(&self.bucket));
        let Some((there, version)) = bucket.read(MANIFEST).map_err(of_meta)? else { return Ok(false) };
        let mut is_old = older.known().iter().any(|older| is_sealed_by(&there, older));
        for (epoch, commitment) in foreign {
            is_old = is_old || self.boxed(*epoch, &file_name(*epoch, commitment))?.is_some_and(|foreign| is_sealed_by(&there, &foreign));
        }
        if !is_old {
            return Ok(false);
        }
        self.own_index.set_aside()?;
        let floor = floor.max(self.seen_revision(key));
        for (_, own) in self.own_index.waiting().iter().filter(|(_, own)| is_sealed_by(own, key)) {
            if put_back(&bucket, own, key, floor, &version).map_err(of_meta)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The key that the index lies under, when it is one of `gave_way` and this device has it, and the revision of the index.
    fn index_that_gave_way(&self, gave_way: &[GaveWay]) -> Result<Option<(DriveKey, u64)>> {
        for one in gave_way {
            let Some(key) = self.boxed(one.epoch, &file_name(one.epoch, &one.key))?.filter(|key| commitment(key) == one.key) else { continue };
            // One that does not open under this key lies under another one.
            if let Ok(revision) = self.index_revision(&key, one.index) {
                return Ok(Some((key, revision)));
            }
        }
        Ok(None)
    }

    /// Opens the space for a member that waits for a manager to finish a key change: the index as it was
    /// left, under the key before.
    fn open_behind(&self, epoch: u32, key: DriveKey, older: Older, names: Names) -> Result<Open> {
        if let Older::NotArrived { file } = &older {
            return Err(not_arrived(file));
        }
        let Some((previous, before)) = older.known().split_first() else { return Err(waiting(&self.name, &Waits::Unfinished)) };
        let index = self.provider.open_index(&self.id_text(), Arc::clone(&self.bucket), previous)?;
        let files = EncryptedDrive::new(Arc::clone(&self.bucket), previous.clone(), index).with_older_keys(before.to_vec());
        Ok(Open { epoch, key, files: Arc::new(files), older, names, behind: true })
    }

    /// Seals the index under the new key, where a key change stopped before that. `why` is what the
    /// index said to the new key. Only a manager does it, only while no entry says it was done, and
    /// never on a device that has read the index under the new key already: an index under the old
    /// key was put back then. `false` for another member: the index is under the key before.
    fn finish_change(
        &self,
        live: &Live,
        (key, older): (&DriveKey, &[DriveKey]),
        floor: u64,
        role: Role,
        why: DriveError,
    ) -> Result<bool> {
        let epoch = live.chain.epoch();
        if live.chain.sealed() >= epoch || self.svc.index_seen(&self.id)? >= epoch {
            return Err(why);
        }
        let previous = older.first().ok_or(why)?;
        match self.index_revision(previous, floor) {
            Ok(_) if role == Role::Manager => {
                self.provider.rekey(&self.id_text(), Arc::clone(&self.bucket), previous, key).map(|()| true)
            }
            Ok(_) => Ok(false),
            // Another manager's device did it in between.
            Err(e) => self.index_revision(key, floor).map(|_| true).map_err(|_| e),
        }
    }

    /// Who holds the newest key: the devices of the members that read, and the recovery code.
    fn holders(chain: &Chain, people: &People) -> Vec<(String, PublicKeys)> {
        let mut out = Vec::new();
        for (member, role) in chain.roles() {
            if role_caps(role).can_read() {
                out.extend(people.active_devices(&member).into_iter().map(|(id, keys)| (hex(id.as_bytes()), keys)));
            }
        }
        if let Some(recovery) = &people.recovery {
            out.push((RECOVERY.to_string(), recovery.clone()));
        }
        out
    }

    /// Makes a new key and signs the entry that makes it the space's (1 and 2 of the module
    /// documentation). `index` is the revision that the index has. What is written before the entry has
    /// names of its own, so two devices that do this at once do not touch each other's files.
    fn rekey(&self, live: &mut Live, (epoch, old, names): (u32, &DriveKey, &Names), older: &[DriveKey], index: u64) -> Result<()> {
        let next = epoch + 1;
        let key = DriveKey::generate().map_err(|e| corrupt("a new space key", e.to_string()))?;
        let sealed_for = {
            let people = self.svc.people()?;
            for (holder, to) in Space::holders(&live.chain, &people) {
                put_key(&self.bucket, &self.id, next, &key, &holder, &to)?;
            }
            (live.chain.next, people.next)
        };
        let mut plain = Zeroizing::new(Vec::with_capacity(32 * epoch as usize));
        for key in std::iter::once(old).chain(older) {
            plain.extend_from_slice(key.as_bytes());
        }
        let under = blake3_derive_key(OLDER_KEY, key.as_bytes());
        let sealed = seal("the older keys of a space", &under, &older_context(&self.id, next), &plain)?;
        self.bucket.put(&older_at(next, &commitment(&key)), &sealed)?;
        for stray in self.strays_under(epoch, old)? {
            self.put_stray(next, &key, &stray)?;
        }
        let names = match names {
            Names::NameKey(names) => names.carried(&self.id, next, &key)?,
            Names::OlderVersion => Carried::Unsaid,
            Names::NotArrived { file } => return Err(not_arrived(file)),
        };
        let what = ChainOp::Rekey {
            epoch: next,
            key: hex(&commitment(&key)),
            uploads: uploads_keys(&key)?.public.kem,
            why: RekeyReason::Removal.as_str().to_string(),
            index,
            names,
        };
        self.sign_in(live, |chain, people| {
            // Who the key was sealed to is right only for the state it was worked out from.
            if (chain.next, people.next) == sealed_for {
                Ok(Some(what.clone()))
            } else {
                Err(conflict(format!("the space {} (its members changed just now: try again)", self.name)))
            }
        })?;
        live.open = None;
        Ok(())
    }

    /// Takes the sealed keys away that this device has read out of the box under the newest key: the keys that the list names for the epochs before.
    /// They open nothing new; a box that stays is no failure.
    ///
    /// The boxes of a key that the list does not name stay. Example: two managers have changed the key at the same time without a network, and the list of
    /// one of them holds now. Lines were written under the key of the other one, and its boxes are the only ones that open them.
    fn forget_old_boxes(&self, chain: &Chain) {
        let epoch = chain.epoch();
        let Some(newest) = chain.commitment().map(|key| strays_at(epoch, &key)) else { return };
        let old: BTreeSet<String> = chain.named_keys().iter().filter(|(of, _)| *of < epoch).map(|(of, key)| file_name(*of, key)).collect();
        for folder in ["k/", "o/"] {
            let Ok(boxes) = list_all(self.bucket.as_ref(), folder) else { continue };
            let there: BTreeSet<&str> = boxes.iter().map(|object| object.key.as_str()).collect();
            for key in &there {
                let mut parts = key.strip_prefix(folder).unwrap_or_default().split('/');
                let is_old = parts.next().is_some_and(|of| old.contains(of.trim_end_matches(".box")));
                // A stray key goes when it lies under the newest key, too.
                let is_carried = folder == "k/" || parts.next().is_none_or(|stray| there.contains(format!("{newest}{stray}").as_str()));
                if is_old && is_carried {
                    // drop: a box that stays opens the old lines only, and the next change of the key takes it away
                    let _ = self.bucket.delete(key);
                }
            }
        }
    }

    /// The keys that this space had in a history of its list that gave way to another one, as far as this device can open them.
    ///
    /// Example: Anna and Ben are managers, and both are without a network. Anna puts Cleo out, Ben puts Dora out, and each of the two computers makes a new
    /// key and writes under it. When the lists meet, one of them holds, and the key of the other one is in no entry any more. It lies in the boxes that the
    /// other computer made, one for each device that could read then. Whoever joins later has none of these boxes: for them such a key is sealed under the
    /// newest one ([`Space::share_stray`]).
    pub(crate) fn strays(&self) -> Result<Vec<DriveKey>> {
        let ready = self.ready()?;
        let named = self.facts_known(|chain, _| chain.named_keys());
        self.strays_beside((ready.epoch, &ready.key), &named)
    }

    /// [`Space::strays`], where the newest key is `key`, the one of `epoch`, and the list names the keys `named`.
    fn strays_beside(&self, (epoch, key): (u32, &DriveKey), named: &[(u32, [u8; 32])]) -> Result<Vec<DriveKey>> {
        let mut out = self.strays_under(epoch, key)?;
        let named: BTreeSet<String> = named.iter().map(|(epoch, key)| file_name(*epoch, key)).collect();
        let mine = format!("/{}.box", hex(self.svc.device_id().as_bytes()));
        let boxes = list_all(self.bucket.as_ref(), "k/")?;
        let of = |key: &str| key.strip_prefix("k/").and_then(|key| key.strip_suffix(&mine)).map(str::to_string);
        // (The newest first.)
        for name in boxes.iter().rev().filter_map(|object| of(&object.key)).filter(|name| !named.contains(name)).take(STRAYS_MAX) {
            let Some(epoch) = name.get(..8).and_then(|epoch| epoch.parse::<u32>().ok()) else { continue };
            let Some(key) = self.boxed(epoch, &name)? else { continue };
            // The keys before that one: some of them can be of that history, too.
            if let Some(sealed) = read(self.bucket.as_ref(), &older_at(epoch, &commitment(&key)), OLDER_LIMIT)? {
                out.extend(self.open_older(epoch, &key, &sealed).unwrap_or_default());
            }
            out.push(key);
        }
        Ok(out)
    }

    /// The key in the box of this device in the folder `k/<name>/`, when it is the key of `epoch` that the folder is named by.
    fn boxed(&self, epoch: u32, name: &str) -> Result<Option<DriveKey>> {
        let me = hex(self.svc.device_id().as_bytes());
        let Some(sealed) = read(self.bucket.as_ref(), &format!("k/{name}/{me}.box"), KEY_LIMIT)? else { return Ok(None) };
        let key = self.svc.me.keys.open("a space key", &key_context(&self.id, epoch, &me), &sealed).and_then(|key| key32("a space key", &key));
        Ok(key.ok().map(|key| DriveKey::from_bytes(*key)).filter(|key| file_name(epoch, &commitment(key)) == name))
    }

    /// The stray keys that are sealed under `key`, the one of `epoch`.
    fn strays_under(&self, epoch: u32, key: &DriveKey) -> Result<Vec<DriveKey>> {
        let folder = strays_at(epoch, &commitment(key));
        let under = blake3_derive_key(STRAY_KEY, key.as_bytes());
        let mut out = Vec::new();
        for object in list_all(self.bucket.as_ref(), &folder)?.iter().take(STRAYS_MAX) {
            let Some(name) = object.key.strip_prefix(&folder).and_then(|name| name.strip_suffix(".box")) else { continue };
            let Some(sealed) = read(self.bucket.as_ref(), &object.key, KEY_LIMIT)? else { continue };
            let what = "a stray key of a space";
            let stray = unseal(what, &under, &stray_context(&self.id, name), &sealed).and_then(|stray| key32(what, &stray));
            out.extend(stray.map(|stray| DriveKey::from_bytes(*stray)).into_iter().filter(|stray| short(&commitment(stray)) == name));
        }
        Ok(out)
    }

    fn put_stray(&self, epoch: u32, key: &DriveKey, stray: &DriveKey) -> Result<()> {
        let name = short(&commitment(stray));
        let under = blake3_derive_key(STRAY_KEY, key.as_bytes());
        let sealed = seal("a stray key of a space", &under, &stray_context(&self.id, &name), stray.as_bytes())?;
        self.bucket.put(&format!("{}{name}.box", strays_at(epoch, &commitment(key))), &sealed)
    }

    /// Seals a stray key, which something in this space needs, under the newest key: then everybody has it who reads here, and whoever joins later.
    pub(crate) fn share_stray(&self, stray: &DriveKey) -> Result<()> {
        let ready = self.ready()?;
        let at = format!("{}{}.box", strays_at(ready.epoch, &commitment(&ready.key)), short(&commitment(stray)));
        match self.bucket.head(&at) {
            Ok(_) => Ok(()),
            Err(DriveError::NotFound { .. }) => self.put_stray(ready.epoch, &ready.key, stray),
            Err(e) => Err(e),
        }
    }

    /// Seals the newest key to the devices that should have it and do not: a device that joined
    /// later, a member that was given a role before it had a device.
    fn look_over_keys(&self, live: &mut Live, open: &Open) -> Result<()> {
        let people = self.svc.people()?;
        let numbers = (people.next, live.chain.next);
        if live.looked == numbers {
            return Ok(());
        }
        let folder = key_folder(open.epoch, &commitment(&open.key));
        let there: BTreeSet<String> =
            list_all(self.bucket.as_ref(), &folder)?.into_iter().map(|o| o.key).collect();
        for (holder, to) in Space::holders(&live.chain, &people) {
            if !there.contains(&format!("{folder}{holder}.box")) {
                put_key(&self.bucket, &self.id, open.epoch, &open.key, &holder, &to)?;
            }
        }
        live.looked = numbers;
        Ok(())
    }

    /// The key as an invitation of a further device carries it; `None` for a member that does not
    /// read.
    pub(crate) fn package(&self) -> Result<Option<KeyNote>> {
        if !self.reads()? {
            return Ok(None);
        }
        let ready = self.ready()?;
        let newest = {
            let live = self.lock();
            (live.chain.next - 1, hex(live.chain.head.as_bytes()))
        };
        Ok(Some(KeyNote { epoch: ready.epoch, key: hex(ready.key.as_bytes()), newest }))
    }

    /// Seals the key to every device that should have it and does not, with the key from the recovery
    /// code's box. Answers whether a device goes without, because the code does not open the space.
    pub(crate) fn reopen_with(&self, recovery: &SecretKeys) -> Result<bool> {
        let mut live = self.lock();
        self.look(&mut live)?;
        let holders = {
            let people = self.svc.people()?;
            Space::holders(&live.chain, &people)
        };
        let Some(folder) = live.chain.commitment().map(|c| key_folder(live.chain.epoch(), &c)) else { return Ok(true) };
        let there: BTreeSet<String> = list_all(self.bucket.as_ref(), &folder)?.into_iter().map(|o| o.key).collect();
        let without: Vec<_> = holders.iter().filter(|(who, _)| !there.contains(&format!("{folder}{who}.box"))).collect();
        if without.is_empty() || !there.contains(&format!("{folder}{RECOVERY}.box")) {
            return Ok(without.iter().any(|(who, _)| who != RECOVERY));
        }
        let key = self.own_key(&live.chain, recovery, RECOVERY)?;
        for (holder, to) in without {
            put_key(&self.bucket, &self.id, live.chain.epoch(), &key, holder, to)?;
        }
        Ok(false)
    }

    /// The members of the space.
    ///
    /// # Errors
    ///
    /// `Denied` without a role.
    pub fn members(&self) -> Result<Vec<SpaceMember>> {
        let mut live = self.lock();
        self.current(&mut live)?;
        let people = self.svc.people()?;
        live.chain
            .roles()
            .into_iter()
            .filter(|(id, _)| people.is_member(id, people.next))
            .map(|(id, role)| Ok(SpaceMember { id: hex(id.as_bytes()), name: self.svc.name_of(&people, &id)?, role: role.into() }))
            .collect()
    }

    /// The id of the member who made the space, as the first signed entry of its chain says.
    ///
    /// # Errors
    ///
    /// `Denied` without a role.
    pub fn maker(&self) -> Result<String> {
        self.with_chain(|chain, _| chain.done.first().map(|first| hex(first.by.as_bytes())).ok_or_else(|| missing(format!("the maker of the space {}", self.name))))
    }

    /// Gives the member called `name` a role, in place of the one it has.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that is no member of the account, `Denied` for a member that is no
    /// manager and for the last manager. A role that writes less is refused as [`Space::revoke`].
    pub fn grant(&self, name: &str, role: Role) -> Result<()> {
        let id = self.svc.member_named(name)?;
        if role == Role::Uploader {
            self.check_opens_without(&id)?;
        }
        let what = ChainOp::Grant { member: hex(id.as_bytes()), role: role.word().to_string() };
        if matches!(role, Role::Manager | Role::Editor) {
            self.sign(&what)?;
            return self.settle().map(|_| ());
        }
        // Its links end, and a viewer sends nothing any more.
        let had = uploads::boxes(self)?;
        self.take_in_from(&id)?;
        let noted = self.end_role(&id, &what, &had)?;
        self.settle()?;
        // What landed in that moment is noted: another device takes it in when this one does not.
        let _ = self.take_in_uploads();
        noted
    }

    /// Writes the entry `what`, which ends or lowers the role of the member `id`, and then notes the uploads
    /// that landed since `had` was listed. The error inside is that of the note: the role has ended.
    fn end_role(&self, id: &MemberId, what: &ChainOp, had: &BTreeSet<String>) -> Result<Result<()>> {
        let sent = self.takes_from(id)?;
        let entry = self.sign(what)?;
        if !sent {
            return Ok(Ok(()));
        }
        Ok(uploads::late_boxes(self, had).and_then(|late| uploads::note(self, &late, &Ended::Role { member: *id, entry })))
    }

    /// Takes the role of the member called `name` away. The space gets a new key, so the member
    /// reads nothing that is written from now on. The links it made here end.
    ///
    /// Uploads that wait are taken in first. Answers whether the space waits for a manager to change the
    /// key: a member that leaves by itself changes none, and neither does a manager whose device has no
    /// key of the space yet. Then nobody writes until one looked.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that is no member or has no role here, `Denied` as [`Space::grant`], and when
    /// nobody else has the key of the space or this device cannot take in what was sent.
    pub fn revoke(&self, name: &str) -> Result<bool> {
        let id = self.svc.member_named(name)?;
        if self.with_chain(|chain, _| Ok(chain.role(&id)))?.is_none() {
            return Err(missing(format!("a role of {name} in the space {}", self.name)));
        }
        self.check_opens_without(&id)?;
        let had = uploads::boxes(self)?;
        self.take_in_from(&id)?;
        // The links after the role: a member that may not end the role ends no links. Until they are
        // ended they open for nobody, because their maker has no role.
        let noted = self.end_role(&id, &ChainOp::Revoke { member: hex(id.as_bytes()) }, &had)?;
        let ended = self.lock().chain.end_of(&id);
        crate::links::end_links_of(self, &id, ended)?;
        self.settle()?;
        // What landed in that moment is noted: another device takes it in when this one does not.
        let _ = self.take_in_uploads();
        noted?;
        let live = self.lock();
        self.with_people(&live, |chain, people| chain.known_outside(people).is_some())
    }

    /// Appends `what` and answers its number.
    pub(crate) fn sign(&self, what: &ChainOp) -> Result<u64> {
        let mut live = self.lock();
        self.current(&mut live)?;
        self.sign_in(&mut live, |_, _| Ok(Some(what.clone())))?;
        Ok(live.chain.next - 1)
    }

    /// Appends `what` for a member without a role here, too, where the rules allow it.
    pub(crate) fn sign_by_right(&self, what: &ChainOp) -> Result<()> {
        self.sign_in(&mut self.lock(), |_, _| Ok(Some(what.clone())))
    }

    /// Notes files that landed when somebody's right to send ended. Nothing where this member manages nothing (any
    /// more): it has just left by itself, or it is an owner of the account. Those files are held (`held`).
    pub(crate) fn sign_arrived(&self, boxes: &BTreeMap<String, String>, ended: &Ended) -> Result<()> {
        let me = self.svc.me.member;
        self.sign_in(&mut self.lock(), |chain, all| {
            let (whose, people, before) = match ended {
                Ended::Role { member, entry } => (member, all.next, Some(*entry)),
                // The role is still there, or another device that looked has ended it meanwhile.
                Ended::Account { member, entry } if chain.role(member).is_some() => (member, *entry, Some(chain.next)),
                Ended::Account { member, entry } => (member, *entry, chain.end_of(member)),
            };
            let manages = chain.role(&me) == Some(SpaceRole::Manager);
            Ok(before
                .filter(|_| manages)
                .map(|before| ChainOp::Arrived { whose: hex(whose.as_bytes()), boxes: boxes.clone(), people, before }))
        })
    }

    /// Says that the notes of the boxes `looked` are used up, for a manager: each with how many notes it had when it
    /// was looked at. One that got another note since is looked at again.
    pub(crate) fn sign_taken(&self, looked: &[(String, usize)]) -> Result<()> {
        let me = self.svc.me.member;
        for some in looked.chunks(NOTED_MAX) {
            self.sign_in(&mut self.lock(), |chain, _| {
                let done = some.iter().filter(|(at, notes)| *notes > 0 && chain.notes_of(at).len() == *notes);
                let boxes: Vec<String> = done.map(|(at, _)| at.clone()).collect();
                let manages = chain.role(&me) == Some(SpaceRole::Manager);
                Ok((manages && !boxes.is_empty()).then_some(ChainOp::Taken { boxes }))
            })?;
        }
        Ok(())
    }

    /// Says that the uploads `boxes` are in the space, or were refused. None of them is taken in again, whoever puts it back.
    pub(crate) fn sign_taken_in(&self, boxes: &[String]) -> Result<()> {
        boxes.chunks(NOTED_MAX).try_for_each(|some| {
            self.sign_in(&mut self.lock(), |chain, _| {
                let new: Vec<String> = some.iter().filter(|at| !chain.is_taken_in(at)).cloned().collect();
                Ok((!new.is_empty()).then_some(ChainOp::TakenIn { boxes: new }))
            })
        })
    }

    /// Lets the permission links to documents go on that this member made on `device`: this device signs them too. For before `device` is removed, or what a
    /// guest writes in the meantime counts for nobody.
    pub(crate) fn take_over_document_links(&self, device: &DeviceId) -> Result<()> {
        let mine = self.svc.device_id();
        let links = self.with_chain(|chain, people| Ok(chain.links_to_take_over(people, device, &mine)))?;
        links.iter().try_for_each(|link| {
            self.sign_in(&mut self.lock(), |chain, people| {
                Ok(chain.links_to_take_over(people, device, &mine).contains(link).then(|| link.clone()))
            })
        })
    }

    /// Appends what `make` answers to the chain; `None` appends nothing.
    fn sign_in(&self, live: &mut Live, make: impl FnMut(&Chain, &People) -> Result<Option<ChainOp>>) -> Result<()> {
        let before = live.chain.next;
        {
            let mut people = self.svc.people()?;
            live.chain.append(self.svc.host.drive.as_ref(), &mut people, &self.svc.me.keys, make)?;
        }
        if live.chain.next == before {
            return Ok(());
        }
        self.svc.remember_space(&self.id, live.chain.next - 1, &live.chain.head)
    }

    /// Runs `f` with the chain and the people as they are now.
    pub(crate) fn with_chain<T>(&self, f: impl FnOnce(&Chain, &People) -> Result<T>) -> Result<T> {
        let mut live = self.lock();
        self.current(&mut live)?;
        let people = self.svc.people()?;
        f(&live.chain, &people)
    }

    /// Lets go of the open files, so that the next call reads the index again.
    pub(crate) fn forget_open(&self) {
        self.lock().open = None;
    }

    /// The folder of this device's own copies, for a caller that keeps more beside them.
    #[must_use]
    pub fn cache(&self) -> Option<&Path> {
        self.svc.host.cache.as_deref()
    }
}

/// The text of a refusal, for a drive that says it at each write.
fn refusal_text(e: DriveError) -> String {
    match e {
        DriveError::Denied { message } => message,
        other => other.to_string(),
    }
}

impl Inner {
    fn seal_space_name(&self, id: &SpaceId, name: &str) -> Result<String> {
        seal("the name of a space", &self.me.names, id.as_bytes(), name.as_bytes()).map(|sealed| b64(&sealed))
    }

    fn open_space_name(&self, id: &SpaceId, sealed: &str) -> Result<String> {
        let what = "the name of a space";
        let plain = unseal(what, &self.me.names, id.as_bytes(), &unb64(what, sealed)?)?;
        String::from_utf8(plain.to_vec()).map_err(|_| corrupt(what, "it is no text"))
    }

    /// The name of the space `id` of the account.
    pub(crate) fn name_of_space(&self, id: &SpaceId) -> Result<Option<String>> {
        let sealed = self.people()?.spaces.get(id).map(|record| record.name.clone());
        sealed.map(|sealed| self.open_space_name(id, &sealed)).transpose()
    }

    /// What the people log calls the space `name`: a keyed hash, so the drive does not learn the name
    /// and no two spaces have the same one.
    pub(crate) fn space_tag(&self, name: &str) -> String {
        hex(&blake3_keyed(&self.me.names, &[NAME_TAG, name.as_bytes()].concat()))
    }
}
