//! The login keychain of macOS for the keys of a machine, without a dialog. The entries are generic passwords with the namespace as the
//! service and the entry name as the account, as azul's.
//!
//! An entry belongs to the program that made it. An azci that is signed with a certificate of Apple ([`signed_by_a_developer`]) makes and reads
//! its entries itself: its next version is the same program to macOS. Any other azci is another program with each build, so it goes through
//! Apple's own tool (`azul_storage::security_tool`), which stays the same. An azci that gets a certificate one day finds the entries of
//! the time before through the tool ([`OwnThenTool`]).
//!
//! The operations of this process show no dialog: they switch them off for their time and answer `Denied` instead. The tool is not started while
//! the keychain is locked ([`is_open`]). One dialog is left: the tool asks the person for an entry that a signed azci made, when an azci without a
//! certificate wants it, and is ended after ten seconds.
//!
//! Every operation names the login keychain by its file.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, SystemTime},
};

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
use security_framework::os::macos::keychain::SecKeychain;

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

/// The login keychain of this user by its file, never the default one: a signing step of a build changes the default.
#[cfg(target_os = "macos")]
fn login_keychain() -> Result<SecKeychain, KeyringError> {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty()).ok_or(KeyringError::Unavailable)?;
    let file = azul_storage::security_tool::login_keychain_of(std::path::Path::new(&home));
    if !file.is_file() {
        return Err(KeyringError::Unavailable);
    }
    SecKeychain::open(&file).map_err(|_| KeyringError::Unavailable)
}

/// Runs `op` on the login keychain with the dialogs of this process off. The inner error is the answer of the system.
#[cfg(target_os = "macos")]
fn quietly<T>(op: impl FnOnce(&SecKeychain) -> Result<T, security_framework::base::Error>) -> Result<Result<T, i32>, KeyringError> {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    // On again when this value is dropped, before the turn passes. A dialog that cannot be switched off is one that would be shown.
    let _dialogs_off = SecKeychain::disable_user_interaction().map_err(|_| KeyringError::Denied)?;
    let keychain = login_keychain()?;
    Ok(op(&keychain).map_err(|error| error.code()))
}

/// The entry belongs to another program: the keychain is open and refuses it (`errSecAuthFailed`). A locked one answers `errSecInteractionNotAllowed`.
#[cfg(target_os = "macos")]
const OF_ANOTHER_PROGRAM: i32 = -25293;

/// Whether the login keychain is open, asked before the entry `key` of `service` is asked for through the tool. The entry itself tells it when it
/// is there. Else a small entry goes in and out again; its name is new each time, because an entry of another build would be refused for that
/// reason.
#[cfg(target_os = "macos")]
fn is_open(service: &str, key: &str) -> bool {
    match quietly(|keychain| keychain.find_generic_password(service, key).map(|_| ())) {
        Ok(Ok(()) | Err(OF_ANOTHER_PROGRAM)) => return true,
        Ok(Err(_)) => {}
        Err(_) => return false,
    }
    let moment = SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_nanos());
    let name = format!("open/{}-{moment}", std::process::id());
    let went_in = quietly(|keychain| {
        keychain.add_generic_password("io.azlin.azci", &name, b"open")?;
        keychain.find_generic_password("io.azlin.azci", &name).map(|(_, entry)| entry.delete())
    });
    matches!(went_in, Ok(Ok(())))
}

/// How long an answer about the login keychain holds. It may lock itself after some minutes without use, or when the computer sleeps.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const ANSWER_HOLDS: Duration = Duration::from_secs(30);

/// The last answer of `ask`, asked again when it is older than `holds`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Remembered<F> {
    ask: F,
    holds: Duration,
    /// By the clock of the day: the other one stands still while the computer sleeps.
    last: Mutex<Option<(SystemTime, bool)>>,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl<F: Fn(&str) -> bool> Remembered<F> {
    fn new(holds: Duration, ask: F) -> Remembered<F> {
        Remembered { ask, holds, last: Mutex::new(None) }
    }

    fn get(&self, key: &str) -> bool {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        match *last {
            Some((when, answer)) if when.elapsed().is_ok_and(|age| age < self.holds) => answer,
            _ => {
                let answer = (self.ask)(key);
                *last = Some((SystemTime::now(), answer));
                answer
            }
        }
    }
}

/// The keyring for the keys of a machine in the service `service`.
#[cfg(target_os = "macos")]
pub fn machine_keys(service: &str) -> Arc<dyn KeyringStore> {
    let of = service.to_string();
    let open = Remembered::new(ANSWER_HOLDS, move |key: &str| is_open(&of, key));
    let tool = Arc::new(SecurityTool::new(service, Arc::new(move |key: &str| open.get(key))));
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

    /// What `op` gives; `None`: there is no such entry.
    fn run<T>(&self, op: impl FnOnce(&SecKeychain) -> Result<T, security_framework::base::Error>) -> Result<Option<T>, KeyringError> {
        match quietly(op)? {
            Ok(done) => Ok(Some(done)),
            Err(status) => meaning(status).map_or(Ok(None), Err),
        }
    }
}

#[cfg(target_os = "macos")]
impl KeyringStore for LoginKeychain {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        match self.run(|keychain| keychain.find_generic_password(&self.service, key).map(|(secret, _)| secret.to_vec()))? {
            None => Ok(None),
            Some(bytes) => String::from_utf8(bytes).map(Some).map_err(|_| KeyringError::Failed("the entry is not text".to_string())),
        }
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.run(|keychain| keychain.set_generic_password(&self.service, key, secret.as_bytes()))?
            .ok_or_else(|| KeyringError::Failed("the login keychain did not take the entry".to_string()))
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.run(|keychain| keychain.find_generic_password(&self.service, key).map(|(_, entry)| entry.delete()))?;
        // the call that deletes says nothing: whether the entry is gone does
        match self.get(key)? {
            None => Ok(()),
            Some(_) => Err(KeyringError::Failed("the login keychain keeps the entry".to_string())),
        }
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
