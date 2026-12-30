//! A new identity key of the metadata group, between the moment in which a server makes it and the moment in which it counts.
//!
//! ```text
//!  this server makes it ──► AzCtl shows its public half ──► the operator signs a map that names it ──► it comes into the registry
//! ```
//!
//! The operator can take a day for the third step. Until then the secret half lies here, sealed to this server. When the key is in the
//! registry, sealed to every voter, this copy goes.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use azlin_keys::OsEntropy;
use azlin_proto::keys::{seal_strong, BoxKey};
use azlin_proto::placement::address::fingerprint;
use azlin_proto::placement::ServerId;
use azlin_regbase::{DocumentKey, SignerPublic};
use azlin_registry::keys::KeyRows;
use azlin_registry::rows::KeyKind;

use crate::util::durable::DurableFile;

/// The name of the file in the home of the node's state.
pub const FILE: &str = "group-identity.sealed";

/// What the sealed key is, so that it opens as nothing else.
const LABEL: &[u8] = b"azlin waiting identity key v1";
/// More bytes than the file ever has: a key of 66 bytes and the 1,733 of its envelope.
const FILE_MAX: u64 = 4096;

/// The key that waits, if there is one.
pub struct Waiting {
    place: PathBuf,
    key: BoxKey,
    context: Vec<u8>,
    /// The public half of the key in the file.
    public: Mutex<Option<SignerPublic>>,
}

impl Waiting {
    /// Reads the file in `home`. One that does not open is said once and counts as none: its key is lost, and the next question makes
    /// another one, which the operator then signs.
    pub fn open(home: &Path, key: &BoxKey, me: ServerId) -> Waiting {
        let waiting = Waiting {
            place: home.join(FILE),
            key: key.clone(),
            context: [LABEL, &me.to_be_bytes()[..]].concat(),
            public: Mutex::new(None),
        };
        match waiting.read() {
            Ok(found) => {
                let public = found.map(|key| key.public().clone());
                if let Some(public) = &public {
                    say(public, "waits for a signed map");
                }
                *waiting.public.lock().unwrap_or_else(PoisonError::into_inner) = public;
            }
            Err(why) => crate::event!(
                log::Level::Error,
                "group_keys",
                "the identity key that waits for the signed map does not open ({why}); a new one is made when it is needed"
            ),
        }
        waiting
    }

    /// The public half of the key that waits. When there is none, one is made and is on the disk before this returns: the operator signs
    /// a map with it, and a key that a restart forgets would have to be signed again.
    ///
    /// # Errors
    /// No random bytes, or the disk.
    pub fn public(&self) -> Result<SignerPublic, String> {
        let mut public = self.public.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(public) = &*public {
            return Ok(public.clone());
        }
        let key = DocumentKey::generate(&mut OsEntropy).map_err(|why| why.to_string())?;
        let sealed = seal_strong(&self.key.public_b64(), &self.context, &key.secret());
        let sealed = sealed.map_err(|why| why.to_string())?;
        let written = DurableFile::secret(&self.place).replace(&sealed);
        written.map_err(|why| format!("{}: {why}", self.place.display()))?;
        say(key.public(), "is new");
        Ok(public.insert(key.public().clone()).clone())
    }

    /// The key that waits, with its secret half: for the one entry that brings it into the registry.
    ///
    /// # Errors
    /// The file does not open.
    pub fn key(&self) -> Result<Option<DocumentKey>, String> {
        let _one_at_a_time = self.public.lock().unwrap_or_else(PoisonError::into_inner);
        self.read()
    }

    /// Removes the file when `rows` have the key: each voter has a sealed copy there.
    pub fn is_in(&self, rows: &KeyRows) {
        let mut public = self.public.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(waiting) = &*public else { return };
        if !rows
            .of_kind(KeyKind::Identity)
            .any(|row| row.public == *waiting)
        {
            return;
        }
        match DurableFile::secret(&self.place).remove() {
            Ok(()) => *public = None,
            // the next look tries again
            Err(why) => {
                log::warn!(target: "azlin::group_keys", "{}: {why}", self.place.display());
            }
        }
    }

    fn read(&self) -> Result<Option<DocumentKey>, String> {
        let sealed = match std::fs::metadata(&self.place) {
            Ok(meta) if meta.len() > FILE_MAX => return Err("it is too long".into()),
            Ok(_) => std::fs::read(&self.place).map_err(|why| why.to_string())?,
            Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(why) => return Err(why.to_string()),
        };
        let secret = self.key.open_strong(&self.context, &sealed);
        let secret = secret.map_err(|why| why.to_string())?;
        let key = DocumentKey::from_secret(&secret).map_err(|why| why.to_string())?;
        Ok(Some(key))
    }
}

/// The check code of a key, for example `3F7A-91C2-0B5D-77E0-A41C`. AzCtl shows the same one beside the key that it was told, and the operator
/// compares the two before he signs a map with it.
pub fn code(key: &SignerPublic) -> String {
    fingerprint(&azlin_proto::hex(key.id().as_bytes()))
}

fn say(key: &SignerPublic, what: &str) {
    log::info!(target: "azlin::group_keys", "the identity key {} of the metadata group, made by this server, {what}", code(key));
}

#[cfg(test)]
#[path = "identity_test.rs"]
mod tests;
