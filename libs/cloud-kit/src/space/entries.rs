//! The entries of the signed log that this device has taken or made. It keeps all of them: after a restore the storage does not have the
//! newest ones any more, and only this device can still say what stood in them.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

use azlin_client::Found;
use azlin_known::{bytes_of, Read, Why};
use azlin_seams::Hash48;
use azlin_space_log::EntryRef;
use azlin_wire::ids::RepositoryName;
use azul_storage::{crypto::DriveKey, durable, meta::Sealer};

use super::{note::Hex, objects::Objects};

const CONTEXT: &str = "azlin 2026-12 entry of a space on a device v1";

/// The longest entry that is read from the disk: 1,024 packs with their sums are about 200 KB.
const LONGEST: u64 = 4 * 1024 * 1024;

/// How many entries stay in memory besides.
const HELD: usize = 1024;

pub(super) struct Entries {
    objects: Arc<Objects>,
    /// `None`: only in memory.
    dir: Option<PathBuf>,
    key: DriveKey,
    held: Mutex<HashMap<Hash48, Arc<Vec<u8>>>>,
}

impl Entries {
    pub(super) fn new(objects: Arc<Objects>, dir: Option<PathBuf>, key: DriveKey) -> Entries {
        Entries {
            objects,
            dir,
            key,
            held: Mutex::new(HashMap::new()),
        }
    }

    /// The opened bytes of an entry, from this device or else from the storage. Nothing in them is believed: whoever asked compares them
    /// with the hash.
    pub(super) async fn opened(&self, entry: &EntryRef) -> Read<Vec<u8>> {
        if let Some(bytes) = self.here(entry) {
            return Read::Known(bytes);
        }
        let Ok(name) = RepositoryName::parse(&entry.object()) else {
            return Read::NotKnown(Why::Unreadable);
        };
        let sealed = match self.objects.sealed(&name).await {
            Ok(Found::Here(sealed)) => sealed,
            Ok(Found::NotThere) => return Read::NotThere,
            Err(_) => return Read::NotKnown(Why::NoAnswer),
        };
        let opened = self.objects.seals().open(&name, &sealed);
        // Only what belongs to the hash is kept. A wrong one from the storage would hide the right one for ever.
        if let Read::Known(bytes) = &opened {
            if azlin_space_log::entry::hash_of(bytes) == entry.hash() {
                self.keep(entry, bytes);
            }
        }
        opened
    }

    fn here(&self, entry: &EntryRef) -> Option<Vec<u8>> {
        let hash = entry.hash();
        if let Some(bytes) = self.held().get(&hash) {
            return Some(bytes.as_ref().clone());
        }
        let sealed = match bytes_of(&self.file(&hash)?, LONGEST) {
            Read::Known(sealed) => sealed,
            // The storage has it too, except for the last ones after a restore.
            Read::NotThere | Read::NotKnown(_) => return None,
        };
        let plain = self.key.open(context(&hash).as_bytes(), &sealed).ok()?;
        self.hold(hash, &plain);
        Some(plain)
    }

    /// Keeps an entry on this device.
    pub(super) fn keep(&self, entry: &EntryRef, bytes: &[u8]) {
        let hash = entry.hash();
        self.hold(hash, bytes);
        let Some(file) = self.file(&hash) else {
            return;
        };
        if let Ok(sealed) = self.key.seal(context(&hash).as_bytes(), bytes) {
            let folder = file.parent().map(durable::create_private_dirs);
            if let Some(Ok(())) = folder {
                // drop: a disk that is full costs one more question to the storage later
                let _ = durable::replace_cache_private(&file, &sealed);
            }
        }
    }

    fn hold(&self, hash: Hash48, bytes: &[u8]) {
        let mut held = self.held();
        if held.len() >= HELD {
            held.clear();
        }
        held.insert(hash, Arc::new(bytes.to_vec()));
    }

    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<Hash48, Arc<Vec<u8>>>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn file(&self, hash: &Hash48) -> Option<PathBuf> {
        let name = Hex::of(hash.as_bytes()).0;
        let dir = self.dir.as_ref()?.join("entries").join(&name[..2]);
        Some(dir.join(name))
    }
}

fn context(hash: &Hash48) -> String {
    format!("{CONTEXT} {}", Hex::of(hash.as_bytes()).0)
}
