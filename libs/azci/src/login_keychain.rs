//! The login keychain of macOS for the azci without the window, which links no azul. The entries are the ones azul reads and writes:
//! generic passwords with the namespace as the service and the entry name as the account.
//!
//! An entry belongs to the program that made it: macOS asks the person when another program, or another build of an azci without a
//! certificate of Apple ([`signed_by_a_developer`]), reads it. A quiet keychain ([`crate::keychain::Dialogs::Never`]) switches the dialogs of this process off
//! for the time of one operation and answers `Denied` instead.

#[cfg(target_os = "macos")]
use std::sync::{Mutex, PoisonError};

use azul_storage::keyring::KeyringError;
#[cfg(target_os = "macos")]
use azul_storage::{
    keyring::{KeyringStore, Protection, ENTRY_LOCK_WAIT},
    lock::{self, HeldLock, LockDir},
};
#[cfg(target_os = "macos")]
use security_framework::{
    os::macos::keychain::SecKeychain,
    passwords::{delete_generic_password, get_generic_password, set_generic_password},
};

/// There is no such entry (`errSecItemNotFound`).
const NOT_FOUND: i32 = -25300;
/// The person said no, or the system would have had to ask and must not: `errSecUserCanceled`, `errSecAuthFailed`,
/// `errSecInteractionNotAllowed`, `errSecInteractionRequired`.
const REFUSED: [i32; 4] = [-128, -25293, -25308, -25315];
/// This session has no keychain: `errSecNotAvailable`, `errSecNoSuchKeychain`, `errSecNoDefaultKeychain`.
const NO_KEYCHAIN: [i32; 3] = [-25291, -25294, -25307];

/// What the answer `status` of the system (an OSStatus) means. `None`: there is no such entry.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn meaning(status: i32) -> Option<KeyringError> {
    match status {
        NOT_FOUND => None,
        status if REFUSED.contains(&status) => Some(KeyringError::Denied),
        status if NO_KEYCHAIN.contains(&status) => Some(KeyringError::Unavailable),
        status => Some(KeyringError::Failed(format!("the login keychain answered {status}"))),
    }
}

/// The signatures that macOS names by their team in the partition list of an entry (`teamid:`): the Mac App Store, Developer ID, and Apple's
/// certificates for Mac development and distribution. The next version of such a program is the same one to macOS. Any other signature, an
/// ad hoc one and one with a certificate of one's own, is named by the hash of the file (`cdhash:`), so each build is another program and
/// the person is asked again. The rule is `partitionIdForProcess` in securityd/src/clientid.cpp of Apple's Security sources; the check of
/// the list comes on top of the one of the designated requirement (`validatePartition`, securityd/src/acls.cpp).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const NAMED_BY_TEAM: &str = "anchor apple generic and (certificate leaf[field.1.2.840.113635.100.6.1.9] \
    or (certificate 1[field.1.2.840.113635.100.6.2.6] and certificate leaf[field.1.2.840.113635.100.6.1.13]) \
    or (certificate 1[field.1.2.840.113635.100.6.2.1] and (certificate leaf[field.1.2.840.113635.100.6.1.12] or certificate leaf[field.1.2.840.113635.100.6.1.7])))";

/// Whether this program has such a signature.
#[cfg(target_os = "macos")]
pub fn signed_by_a_developer() -> bool {
    use security_framework::os::macos::code_signing::{Flags, SecCode, SecRequirement};
    let Ok(requirement) = NAMED_BY_TEAM.parse::<SecRequirement>() else { return false };
    SecCode::for_self(Flags::NONE).and_then(|code| code.check_validity(Flags::NONE, &requirement)).is_ok()
}

/// The dialogs are switched for the whole process, so the operations of its threads take turns.
#[cfg(target_os = "macos")]
static TURN: Mutex<()> = Mutex::new(());

/// The entries of one service in the login keychain.
#[cfg(target_os = "macos")]
pub struct LoginKeychain {
    service: String,
    quiet: bool,
}

#[cfg(target_os = "macos")]
impl LoginKeychain {
    pub fn new(service: &str, quiet: bool) -> LoginKeychain {
        LoginKeychain { service: service.to_string(), quiet }
    }

    fn run<T>(&self, op: impl FnOnce() -> Result<T, security_framework::base::Error>) -> Result<Option<T>, KeyringError> {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        // on again when this value is dropped, before the turn passes
        let _dialogs_off = if self.quiet {
            // a dialog that cannot be switched off is one that would be shown
            Some(SecKeychain::disable_user_interaction().map_err(|_| KeyringError::Denied)?)
        } else {
            None
        };
        match op() {
            Ok(done) => Ok(Some(done)),
            Err(error) => meaning(error.code()).map_or(Ok(None), Err),
        }
    }
}

#[cfg(target_os = "macos")]
impl KeyringStore for LoginKeychain {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        match self.run(|| get_generic_password(&self.service, key))? {
            None => Ok(None),
            Some(bytes) => String::from_utf8(bytes).map(Some).map_err(|_| KeyringError::Failed("the entry is not text".to_string())),
        }
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.run(|| set_generic_password(&self.service, key, secret.as_bytes()))?
            .ok_or_else(|| KeyringError::Failed("the login keychain did not take the entry".to_string()))
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.run(|| delete_generic_password(&self.service, key)).map(|_| ())
    }

    fn protection(&self) -> Protection {
        Protection::Os
    }

    /// The locks of the entries that azul's keyring of the same service takes, so that azci and the apps take turns.
    fn hold(&self, key: &str) -> Result<HeldLock, KeyringError> {
        match lock::user_config_dir() {
            Some(config) => LockDir::new(lock::keyring_lock_root(&config).join(lock::namespace_folder(&self.service))).lock(key, ENTRY_LOCK_WAIT),
            None => lock::in_process(key, ENTRY_LOCK_WAIT),
        }
        .map_err(|e| KeyringError::Failed(e.to_string()))
    }
}

#[cfg(test)]
#[path = "login_keychain_test.rs"]
mod tests;
