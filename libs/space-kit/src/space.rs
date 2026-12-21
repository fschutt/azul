//! A space: a drive of its own with its own key, and the members that hold a role in it.
//!
//! Everything of a space is under `s/<id>/` of the account's drive:
//!
//! | key | what |
//! |---|---|
//! | `c/<number>.json` | the chain: who has which role, which key each epoch has (`chain`) |
//! | `k/<epoch>-<key>/<device>.box` | the space key of an epoch, sealed to one device |
//! | `k/<epoch>-<key>/recovery.box` | the same, sealed to the recovery code |
//! | `name` | the name of the space, sealed under the account's name key |
//! | `.azlin/`, `data/` | an encrypted drive of azlin-storage: the index with its history, the files |
//! | `d/` | uploads of members that cannot read, and of links (`uploads`) |
//! | `l/<log>/<number>.rec` | the logs (`log`) |
//!
//! A new key (a member or a device that could read is gone) goes in this order, so that a stop at
//! any point leaves a space that the next manager's device finishes: the new key sealed to those
//! who stay; the old key under the new one in the key chain; the signed entry that makes the new
//! key the space's; the index sealed under it.

use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Instant,
};

use azlin_seams::{MemberId, SpaceId};
use azlin_spaces::{role_caps, RekeyReason, SpaceRole};
use azul_crypto::kdf::blake3_derive_key;
use azul_storage::{
    crypto::{
        keys::{KeyChain, CHAIN_KEY_FILE},
        DriveKey,
    },
    encrypted::{EncryptedDrive, IndexProvider},
    meta::{IndexProfile, MetaIndexProvider, ReclaimOptions},
    rotation::rewrap_index_with,
    Drive, DriveError, Limit, ListRequest, Precondition, ScopedDrive,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    chain::{Chain, ChainOp},
    keys::{PublicKeys, SecretKeys},
    people::People,
    service::{check_pin, Host, Inner, Service},
    uploads,
    util::{conflict, corrupt, denied, hex, key32, missing, read, seal, unhex, unseal, Result},
};

/// The bucket of a space: the part of the account's drive below `s/<id>/`.
pub(crate) type Bucket = Arc<dyn Drive>;
/// The files of a space, encrypted.
pub(crate) type Files = EncryptedDrive<Bucket>;

/// How often a call starts over when the members or the key change under it.
const READY_ATTEMPTS: usize = 8;
const KEY_LIMIT: Limit = Limit::new("a sealed key", 16 * 1024);
const CHAIN_LIMIT: Limit = Limit::new("the key chain of a space", 256 * 1024);
const COMMITMENT: &str = "azlin-space-kit space key commitment v1";
const UPLOADS_SEED: &str = "azlin-space-kit space key: uploads v1";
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
fn commitment(key: &DriveKey) -> [u8; 32] {
    *blake3_derive_key(COMMITMENT, key.as_bytes())
}

/// The keys uploads are sealed to: who holds the space key derives the secret half.
pub(crate) fn uploads_keys(key: &DriveKey) -> Result<SecretKeys> {
    SecretKeys::of_secret(&*blake3_derive_key(UPLOADS_SEED, key.as_bytes()))
}

fn bucket_of(drive: &Arc<dyn Drive>, space: &SpaceId) -> Result<Bucket> {
    Ok(Arc::new(ScopedDrive::new(Arc::clone(drive), &format!("s/{}/", hex(space.as_bytes())), true)?))
}

fn key_folder(epoch: u32, commitment: &[u8; 32]) -> String {
    format!("k/{epoch:08}-{}/", hex(commitment.get(..16).unwrap_or(commitment)))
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
}

#[derive(Clone)]
struct Open {
    epoch: u32,
    key: DriveKey,
    older: Vec<DriveKey>,
    files: Arc<Files>,
}

/// A space, opened.
pub struct Space {
    pub(crate) svc: Arc<Inner>,
    pub(crate) id: SpaceId,
    pub(crate) bucket: Bucket,
    name: String,
    provider: MetaIndexProvider,
    live: Mutex<Live>,
    /// The uploads that were looked at and stay, and the numbers of the two logs then.
    left: Mutex<Left>,
}

#[derive(Default)]
struct Left {
    numbers: (u64, u64),
    boxes: BTreeSet<String>,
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
    pub(crate) older: Vec<DriveKey>,
    pub(crate) files: Arc<Files>,
}

impl Space {
    fn over(service: &Service, id: SpaceId, name: String, chain: Chain) -> Result<Space> {
        let host = &service.inner.host;
        let provider = MetaIndexProvider::new(IndexProfile {
            device_name: host.device.clone(),
            cache_root: host.cache.as_ref().map(|dir| dir.join(hex(service.inner.me.account.as_bytes()))),
            lazy: false,
            packing: false,
            restore: host.restore.clone(),
            reclaim: ReclaimOptions::shadow(),
        });
        Ok(Space {
            svc: Arc::clone(&service.inner),
            id,
            bucket: bucket_of(&host.drive, &id)?,
            name,
            provider,
            live: Mutex::new(Live { chain, open: None, looked: (0, 0), checked: None, look: true }),
            left: Mutex::default(),
        })
    }

    /// The space `id`, or `None` when it does not exist or this member has no role in it.
    pub(crate) fn open_id(service: &Service, id: SpaceId) -> Result<Option<Space>> {
        let inner = &service.inner;
        let drive = inner.host.drive.as_ref();
        let pin = inner.space_pin(&id)?;
        if let Some(pin) = &pin {
            check_pin("the space", pin, Chain::hash_at(drive, &id, pin.0)?)?;
        }
        let chain = {
            let mut people = inner.people()?;
            Chain::load(drive, &mut people, id)?
        };
        let Some(chain) = chain.filter(|c| c.role(&inner.me.member).is_some()) else {
            return Ok(None);
        };
        let what = "the name of a space";
        let bucket = bucket_of(&inner.host.drive, &id)?;
        let sealed = read(bucket.as_ref(), "name", KEY_LIMIT)?.ok_or_else(|| corrupt(what, "it is gone"))?;
        let name = inner.open_space_name(&id, &sealed)?;
        inner.remember_space(&id, chain.next - 1, &chain.head)?;
        Space::over(service, id, name, chain).map(Some)
    }

    pub(crate) fn create(service: &Service, id: SpaceId, name: &str) -> Result<Space> {
        let inner = &service.inner;
        let drive = inner.host.drive.as_ref();
        let bucket = bucket_of(&inner.host.drive, &id)?;
        let key = DriveKey::generate().map_err(|e| corrupt("a new space key", e.to_string()))?;
        let chain = {
            let mut people = inner.people()?;
            if Chain::load(drive, &mut people, id)?.is_some() {
                return Err(denied(format!("there is a space \"{name}\" and this member has no role in it")));
            }
            if !people.members.get(&inner.me.member).is_some_and(|m| m.owner) {
                return Err(denied("only an owner of the account makes a space"));
            }
            for (device, keys) in people.active_devices(&inner.me.member) {
                put_key(&bucket, &id, 1, &key, &hex(device.as_bytes()), &keys)?;
            }
            if let Some(recovery) = &people.recovery {
                put_key(&bucket, &id, 1, &key, RECOVERY, recovery)?;
            }
            bucket.put("name", &inner.seal_space_name(&id, name)?)?;
            let what = ChainOp::Create {
                manager: hex(inner.me.member.as_bytes()),
                key: hex(&commitment(&key)),
                uploads: uploads_keys(&key)?.public.kem,
            };
            Chain::create(drive, &mut people, id, &inner.me.keys, what)?
        };
        inner.remember_space(&id, chain.next - 1, &chain.head)?;
        Space::over(service, id, name.to_string(), chain)
    }

    /// The name of the space.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    fn lock(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The chain as it is now, and this member's role. `Denied` when it has none any more.
    fn current(&self, live: &mut Live) -> Result<Role> {
        let due = live.checked.is_none_or(|at| at.elapsed() >= self.svc.host.recheck);
        let mut people = self.svc.people()?;
        if due && live.chain.refresh(self.svc.host.drive.as_ref(), &mut people)? {
            self.svc.remember_space(&self.id, live.chain.next - 1, &live.chain.head)?;
        }
        if due {
            live.checked = Some(Instant::now());
            live.look = true;
        }
        live.chain.role(&self.svc.me.member).map(Role::from).ok_or_else(|| {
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

    /// Whether an upload was looked at and stays.
    pub(crate) fn is_left(&self, key: &str) -> bool {
        self.left.lock().unwrap_or_else(PoisonError::into_inner).boxes.contains(key)
    }

    /// Notes that an upload stays.
    pub(crate) fn leave(&self, key: String) {
        self.left.lock().unwrap_or_else(PoisonError::into_inner).boxes.insert(key);
    }

    /// Looks at the uploads that stay once more when the members changed.
    fn look_again(&self, numbers: (u64, u64)) {
        let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        if left.numbers != numbers {
            *left = Left { numbers, boxes: BTreeSet::new() };
        }
    }

    /// The key and the files as of now, for a member that reads. Two managers that change the key at
    /// the same time: one is first, and the other goes on with the key of the first.
    pub(crate) fn ready(&self) -> Result<Ready> {
        for _ in 0..READY_ATTEMPTS {
            match self.ready_once() {
                Err(DriveError::Conflict { .. }) => {}
                other => return other,
            }
        }
        self.ready_once()
    }

    /// The key and the files as of now, for a member that reads. Finishes what a stopped key change
    /// left, and changes the key when a device that must not read any more knows it.
    fn ready_once(&self) -> Result<Ready> {
        let mut live = self.lock();
        let role = self.current(&mut live)?;
        if role == Role::Uploader {
            return Err(denied("an uploader adds files and reads none"));
        }
        let mut open = self.opened(&mut live, role)?;
        if role == Role::Manager {
            if self.key_is_known_outside(&live)? {
                open = self.rekey(&mut live, &open)?;
            }
            self.look_over_keys(&mut live, &open)?;
        }
        let numbers = (self.svc.people()?.next, live.chain.next);
        self.look_again(numbers);
        Ok(Ready { role, epoch: open.epoch, key: open.key, older: open.older, files: open.files })
    }

    /// The files of the space for a member's role: read-only for a viewer, write-only for an
    /// uploader. The value is good until the epoch or the role changes ([`Space::stamp`]).
    ///
    /// # Errors
    ///
    /// `Denied` without a role, `Locked` when no device has sealed the key to this one yet.
    pub fn drive(&self) -> Result<Arc<dyn Drive>> {
        if self.role()? == Role::Uploader {
            return Ok(Arc::new(uploads::UploadDrive::of_member(self)?));
        }
        let ready = self.ready()?;
        if std::mem::take(&mut self.lock().look) {
            if matches!(ready.role, Role::Manager | Role::Editor) {
                uploads::adopt(self, &ready)?;
            }
            // Another device may have written since: the index looks now.
            ready.files.list(&ListRequest::folder("").with_max_keys(1).refreshed())?;
        }
        let files: Arc<dyn Drive> = ready.files;
        Ok(if ready.role == Role::Viewer { Arc::new(ScopedDrive::new(files, "", false)?) } else { files })
    }

    /// Changes when a drive of [`Space::drive`] must be asked for again: the epoch and the role.
    ///
    /// # Errors
    ///
    /// `Denied` without a role.
    pub fn stamp(&self) -> Result<(u32, Role)> {
        let mut live = self.lock();
        let role = self.current(&mut live)?;
        Ok((live.chain.epoch(), role))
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
        if let Some(open) = live.open.as_ref().filter(|open| open.epoch == epoch) {
            return Ok(open.clone());
        }
        let key = self.own_key(&live.chain, &self.svc.me.keys, &hex(self.svc.device_id().as_bytes()))?;
        let open = self.open_with(epoch, key, role)?;
        live.open = Some(open.clone());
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

    fn open_with(&self, epoch: u32, key: DriveKey, role: Role) -> Result<Open> {
        let drive = hex(self.id.as_bytes());
        let older = match read(self.bucket.as_ref(), CHAIN_KEY_FILE, CHAIN_LIMIT)? {
            Some(bytes) => KeyChain::parse(&bytes).map(|chain| chain.open(&drive, &key)).unwrap_or_default(),
            None => Vec::new(),
        };
        let index = match self.provider.open_index(&drive, Arc::clone(&self.bucket), &key) {
            Ok(index) => index,
            // The key is the space's and the index is not sealed under it: a key change stopped
            // before its last step. A device that writes finishes it.
            Err(first) => match older.split_first() {
                Some((previous, before)) if role != Role::Viewer => {
                    self.provider.rekey(&drive, Arc::clone(&self.bucket), previous, &key)?;
                    let index = self.provider.open_index(&drive, Arc::clone(&self.bucket), &key)?;
                    rewrap_index_with(index.as_ref(), previous, before, &key)?;
                    index
                }
                _ => return Err(first),
            },
        };
        let files = Arc::new(
            EncryptedDrive::new(Arc::clone(&self.bucket), key.clone(), index)
                .with_older_keys(older.clone())
                .with_reclaim(self.provider.reclaim_mode(&drive)),
        );
        Ok(Open { epoch, key, older, files })
    }

    /// Whether a device that must not read any more had the newest key: it could read when the
    /// key was made, or was given a role since, and is removed or locked out now.
    fn key_is_known_outside(&self, live: &Live) -> Result<bool> {
        if live.chain.rekey_due().is_some() {
            return Ok(true);
        }
        let people = self.svc.people()?;
        let since = live.chain.epoch_people();
        Ok(people.devices.iter().any(|(id, device)| {
            live.chain.role(&device.member).is_some_and(|role| role_caps(role).can_read())
                && !people.is_active(id, people.next)
                && people.was_active_since(id, since)
        }))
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

    /// Gives the space a new key. See the module documentation for the order.
    fn rekey(&self, live: &mut Live, old: &Open) -> Result<Open> {
        let drive = hex(self.id.as_bytes());
        let key = DriveKey::generate().map_err(|e| corrupt("a new space key", e.to_string()))?;
        let next = old.epoch + 1;
        {
            let mut people = self.svc.people()?;
            for (holder, to) in Space::holders(&live.chain, &people) {
                put_key(&self.bucket, &self.id, next, &key, &holder, &to)?;
            }
            let sealed_for = (live.chain.next, people.next);
            self.chain_old_key(live, &mut people, old, &key)?;
            let what = ChainOp::Rekey {
                epoch: next,
                key: hex(&commitment(&key)),
                uploads: uploads_keys(&key)?.public.kem,
                why: RekeyReason::Removal.as_str().to_string(),
            };
            live.chain.append(self.svc.host.drive.as_ref(), &mut people, &self.svc.me.keys, |chain, people| {
                // Who the key was sealed to is right only for the state it was worked out from.
                if (chain.next, people.next) == sealed_for {
                    Ok(what.clone())
                } else {
                    Err(conflict(format!("the space {} (its members changed just now: try again)", self.name)))
                }
            })?;
            // Another device that lost the race may have written the key chain in between.
            self.store_old_key(old, &key)?;
        }
        self.svc.remember_space(&self.id, live.chain.next - 1, &live.chain.head)?;
        live.open = None;
        self.provider.rekey(&drive, Arc::clone(&self.bucket), &old.key, &key)?;
        let open = self.open_with(next, key, Role::Manager)?;
        rewrap_index_with(open.files.index().as_ref(), &old.key, &old.older, &open.key)?;
        live.open = Some(open.clone());
        self.forget_old_boxes(next);
        Ok(open)
    }

    /// Writes the old key under the new one, as long as the epoch is still the old one's.
    fn chain_old_key(&self, live: &mut Live, people: &mut People, old: &Open, new: &DriveKey) -> Result<()> {
        live.chain.refresh(self.svc.host.drive.as_ref(), people)?;
        if live.chain.epoch() != old.epoch {
            return Err(conflict(format!("the space {} (another device changed its key just now)", self.name)));
        }
        self.store_old_key(old, new)
    }

    fn store_old_key(&self, old: &Open, new: &DriveKey) -> Result<()> {
        let drive = hex(self.id.as_bytes());
        for _ in 0..32 {
            let tag = match self.bucket.head(CHAIN_KEY_FILE) {
                Ok(info) => info.etag.map_or(Precondition::Absent, Precondition::Matches),
                Err(DriveError::NotFound { .. }) => Precondition::Absent,
                Err(e) => return Err(e),
            };
            let bytes = read(self.bucket.as_ref(), CHAIN_KEY_FILE, CHAIN_LIMIT)?;
            let mut chain = match &bytes {
                Some(bytes) => KeyChain::parse(bytes).map_err(|e| corrupt(CHAIN_KEY_FILE, e.to_string()))?,
                None => KeyChain::new(),
            };
            if chain.open(&drive, new).first() == Some(&old.key) {
                return Ok(());
            }
            chain.add(&drive, &old.key, new).map_err(|e| corrupt(CHAIN_KEY_FILE, e.to_string()))?;
            match self.bucket.put_if(CHAIN_KEY_FILE, &chain.to_bytes(), &tag) {
                Ok(_) | Err(DriveError::Conflict { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        Err(conflict(CHAIN_KEY_FILE))
    }

    /// Takes the sealed keys of older epochs away. They open nothing new; a box that stays is no
    /// failure.
    fn forget_old_boxes(&self, epoch: u32) {
        let Ok(boxes) = azul_storage::ops::list_all(self.bucket.as_ref(), "k/") else { return };
        let keep = format!("k/{epoch:08}-");
        for object in boxes.iter().filter(|o| !o.key.starts_with(&keep)) {
            let _ = self.bucket.delete(&object.key);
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
            azul_storage::ops::list_all(self.bucket.as_ref(), &folder)?.into_iter().map(|o| o.key).collect();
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
        Ok(Some(KeyNote { epoch: ready.epoch, key: hex(ready.key.as_bytes()) }))
    }

    /// Changes the key when it is known outside, for a manager. Another role leaves it.
    pub(crate) fn settle(&self) -> Result<()> {
        if self.role()? == Role::Manager {
            self.ready()?;
        }
        Ok(())
    }

    /// After a cancelled lockdown: the key from the recovery code's box, sealed to every device
    /// that should have it.
    pub(crate) fn reopen_with(service: &Service, id: SpaceId, recovery: &SecretKeys) -> Result<()> {
        let Some(space) = Space::open_id(service, id)? else { return Ok(()) };
        let mut live = space.lock();
        space.current(&mut live)?;
        let key = space.own_key(&live.chain, recovery, RECOVERY)?;
        let epoch = live.chain.epoch();
        let people = space.svc.people()?;
        for (holder, to) in Space::holders(&live.chain, &people) {
            put_key(&space.bucket, &space.id, epoch, &key, &holder, &to)?;
        }
        Ok(())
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
            .map(|(id, role)| Ok(SpaceMember { name: self.svc.name_of(&people, &id)?, role: role.into() }))
            .collect()
    }

    /// Gives the member called `name` a role, in place of the one it has.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that is no member of the account, `Denied` for a member that is no
    /// manager and for the last manager.
    pub fn grant(&self, name: &str, role: Role) -> Result<()> {
        let id = self.svc.member_named(name)?;
        self.sign(&ChainOp::Grant { member: hex(id.as_bytes()), role: role.word().to_string() })?;
        self.settle()
    }

    /// Takes the role of the member called `name` away. The space gets a new key, so the member
    /// reads nothing that is written from now on. The links it made here end.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name that is no member or has no role here, `Denied` as [`Space::grant`].
    pub fn revoke(&self, name: &str) -> Result<()> {
        let id = self.svc.member_named(name)?;
        if self.with_chain(|chain, _| Ok(chain.role(&id)))?.is_none() {
            return Err(missing(format!("a role of {name} in the space {}", self.name)));
        }
        self.end_role_of(&id)?;
        if id == self.svc.me.member {
            return Ok(());
        }
        self.settle()
    }

    /// Ends the role of a member, when it has one.
    pub(crate) fn end_role_of(&self, id: &MemberId) -> Result<()> {
        if self.with_chain(|chain, _| Ok(chain.role(id)))?.is_none() {
            return Ok(());
        }
        crate::links::end_links_of(self, id)?;
        self.sign(&ChainOp::Revoke { member: hex(id.as_bytes()) })
    }

    fn sign(&self, what: &ChainOp) -> Result<()> {
        let mut live = self.lock();
        self.current(&mut live)?;
        {
            let mut people = self.svc.people()?;
            live.chain.append(self.svc.host.drive.as_ref(), &mut people, &self.svc.me.keys, |_, _| Ok(what.clone()))?;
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

impl Inner {
    fn seal_space_name(&self, id: &SpaceId, name: &str) -> Result<Vec<u8>> {
        seal("the name of a space", &self.me.names, id.as_bytes(), name.as_bytes())
    }

    fn open_space_name(&self, id: &SpaceId, sealed: &[u8]) -> Result<String> {
        let what = "the name of a space";
        let plain: Zeroizing<Vec<u8>> = unseal(what, &self.me.names, id.as_bytes(), sealed)?;
        let name = String::from_utf8(plain.to_vec()).map_err(|_| corrupt(what, "it is no text"))?;
        if self.me.space_id(&name) != *id {
            return Err(corrupt(what, "it is the name of another space"));
        }
        Ok(name)
    }
}
