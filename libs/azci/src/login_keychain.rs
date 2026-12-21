//! The login keychain of macOS for the keys of a machine, without a dialog. The entries are generic passwords with the namespace as the
//! service and the entry name as the account, as azul's.
//!
//! An entry belongs to the program that made it. An azci that is signed with a certificate of Apple ([`signed_by_a_developer`]) makes and reads
//! its entries itself: its next version is the same program to macOS. Any other azci is another program with each build, so it goes through
//! Apple's own tool (`azul_storage::security_tool`), which stays the same. An azci that gets a certificate one day finds the entries of
//! the time before through the tool ([`OwnThenTool`]).
//!
//! No operation shows a dialog: the ones of this process switch them off for their time and answer `Denied` instead, and the tool is not
//! started while the keychain is locked ([`is_open`]).

use std::sync::Arc;
#[cfg(target_os = "macos")]
use std::sync::{Mutex, PoisonError};

#[cfg(not(target_os = "macos"))]
use azul_storage::{
    keyring::{KeyringError, KeyringStore, Protection},
    lock::HeldLock,
};
#[cfg(target_os = "macos")]
use azul_storage::{
    security_tool::SecurityTool,
    keyring::{hold_entry_of, KeyringError, KeyringStore, Protection},
    lock::HeldLock,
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

/// The keyring `own` of a program, and Apple's tool for the entries that were made through it. What `own` gives is good. An entry that `own`
/// does not have, or does not give because it belongs to the tool, is asked of the tool. New entries go into `own`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct OwnThenTool {
    pub own: Arc<dyn KeyringStore>,
    pub tool: Arc<dyn KeyringStore>,
}

impl KeyringStore for OwnThenTool {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        let own = match self.own.get(key) {
            // nothing the person did needs a keyring so far: the tool is one as well
            Ok(Some(text)) => return Ok(Some(text)),
            Err(KeyringError::Deferred) => return Err(KeyringError::Deferred),
            own => own,
        };
        match (own, self.tool.get(key)) {
            (_, Ok(Some(text))) => Ok(Some(text)),
            (own, Ok(None)) | (own @ Err(_), Err(_)) => own,
            // "not there" of one of them is no "not there" while the other one did not answer
            (Ok(_), Err(why)) => Err(why),
        }
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.own.set(key, secret)
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.own.delete(key).and(self.tool.delete(key))
    }

    fn protection(&self) -> Protection {
        self.own.protection()
    }

    fn hold(&self, key: &str) -> Result<HeldLock, KeyringError> {
        self.own.hold(key)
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

/// Whether the login keychain is open: a small entry goes in and out again, with the dialogs off. Its name is new each time, because an
/// entry of another build would be refused for that reason.
#[cfg(target_os = "macos")]
pub fn is_open() -> bool {
    let probe = LoginKeychain::new("io.azlin.azci");
    let moment = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_nanos());
    let name = format!("open/{}-{moment}", std::process::id());
    let open = probe.set(&name, "open").is_ok();
    if open {
        let _ = probe.delete(&name);
    }
    open
}

/// The keyring for the keys of a machine in the service `service`.
#[cfg(target_os = "macos")]
pub fn machine_keys(service: &str) -> Arc<dyn KeyringStore> {
    let once = std::sync::OnceLock::new();
    let tool = Arc::new(SecurityTool::new(service, Arc::new(move || *once.get_or_init(is_open))));
    if signed_by_a_developer() {
        Arc::new(OwnThenTool { own: Arc::new(LoginKeychain::new(service)), tool })
    } else {
        tool
    }
}

/// The entries of one service in the login keychain.
#[cfg(target_os = "macos")]
pub struct LoginKeychain {
    service: String,
}

#[cfg(target_os = "macos")]
impl LoginKeychain {
    pub fn new(service: &str) -> LoginKeychain {
        LoginKeychain { service: service.to_string() }
    }

    fn run<T>(&self, op: impl FnOnce() -> Result<T, security_framework::base::Error>) -> Result<Option<T>, KeyringError> {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        // On again when this value is dropped, before the turn passes. A dialog that cannot be switched off is one that would be shown.
        let _dialogs_off = SecKeychain::disable_user_interaction().map_err(|_| KeyringError::Denied)?;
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

    fn hold(&self, key: &str) -> Result<HeldLock, KeyringError> {
        hold_entry_of(&self.service, key)
    }
}

#[cfg(test)]
#[path = "login_keychain_test.rs"]
mod tests;
