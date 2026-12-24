//! The owner's keys on this computer: where they are kept, and how they get there.
//!
//! With a keyring (the build with the cargo feature `keyring`, on a computer that has one) the keys are one
//! entry of the system keyring: service `io.azlin.azproxy`, item `owner-key`. The entry is the text of the key
//! file, versioned by its first line and its suite number. The shelf logic is `azlin_sdt::custody`, which
//! AzDrive's packaging uses too. Without a keyring, the keys are the file `<home>/owner.key` (mode 0600), as in
//! the first version of azproxy.
//!
//! Only the commands that need the owner's keys reach for them (`NEEDS_OWNER_KEYS`: `package`, `deploy`, `connect` and the
//! others that sign, and `serve --file`). The program makes its keyring at start. The gate is open for those commands, because a command the person
//! typed is one explicit action, and closed for every other one. Nothing is asked of the system until a command
//! needs the keys. The build for a server has no keyring at all.
//!
//! One-time move. A computer that has the file of the first version and a keyring gets the keys put into the
//! keyring, read back, and compared. The file goes with a later command, a minute or more after that, which finds the entry and
//! compares it again: a keyring that had not written the key to the disk when the power went does not cost the key. One line on the
//! standard error says each step. If the keyring does not give back what was put, the file stays. If the keyring and the file both hold
//! keys and they differ, nothing is removed or replaced: the command stops and says which two to look at.
//!
//! A system that says it has no keyring (no Secret Service on a Linux server, a headless runner) keeps the
//! keys in the file, and one line says so. Beside the place of the file, `owner.key.ref` and `control.key.ref` say that a
//! key is in the keyring. Where one is there and the keyring is not (a session over ssh on the same computer), the
//! command stops: a second owner key would make pages that the proxies refuse.

use std::{
    any::Any,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{
    custody::{self, Custody, KeyShelf, ShelfError},
    keys::MAX_KEY_FILE_BYTES,
    OwnerKeys, Suite,
};
use azul_crypto::{rng::OsRng, Rng};
use azul_storage::{
    key_file::CONFIRM_AFTER,
    keyring::{KeyringError, KeyringStore, Protection},
};
use zeroize::Zeroizing;

use crate::home::Home;

/// The service of the owner's keys in a keyring (`io.azlin.azproxy`) and the item of the owner key: the owner key and the control key
/// ([`CONTROL_ITEM`]) are its items. A program that hands azproxy its own keyring ([`Keychain::in_keyring`]) opens it under
/// this service, so the command line and that program share the keys.
pub use azlin_sdt::custody::{OWNER_ITEM, OWNER_SERVICE};

/// The commands that reach for the owner's keys: the key that signs pages (`package`, `deploy`, `connect`) and the
/// control key that signs records (`control-key`, `site`, `set`, `deploy`, `preview`, `rollback`) and the deploy keys of a site (`deploy-key`), and `install`, which hands the
/// public half of the control key to the proxy; `network` and `remove` sign the list of the servers when its members change. `serve` is no command of this list: it reaches for the key only with `--file`
/// (a folder is packaged for a look), see [`needs_owner_key`].
pub static NEEDS_OWNER_KEYS: [&str; 12] = ["package", "deploy", "connect", "install", "control-key", "site", "set", "preview", "rollback", "network", "remove", "deploy-key"];

/// Whether the command that `arguments` name reaches for the owner's keys: a command of [`NEEDS_OWNER_KEYS`], and `serve` when
/// it is given `--file`. A `serve` that runs a server asks the system for no key.
#[must_use]
pub fn needs_owner_key(arguments: &[String]) -> bool {
    match arguments.first().map(String::as_str) {
        Some("serve") => arguments.iter().skip(1).any(|word| word == "--file" || word.starts_with("--file=")),
        Some(command) => NEEDS_OWNER_KEYS.contains(&command),
        None => false,
    }
}

/// The item of the control key in the keyring, beside the owner key.
pub const CONTROL_ITEM: &str = "control-key";

/// Where the owner's keys live on this computer.
#[derive(Clone, Default)]
pub struct Keychain {
    /// The keyring, when there is one. `None`: the keys are a file.
    store: Option<Arc<dyn KeyringStore>>,
}

impl std::fmt::Debug for Keychain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.store.is_some() { "Keychain(keyring)" } else { "Keychain(file)" })
    }
}

/// The owner's keys and what was done to get them, in words for the person.
#[derive(Debug)]
pub struct Held {
    pub keys: OwnerKeys,
    /// One sentence for each thing that was done on the way (a file moved, a keyring that is not there).
    pub notes: Vec<String>,
}

/// The control key and what was done to get it.
pub struct HeldControl {
    pub keys: azul_crypto::sig::SigningKeys,
    /// One sentence for each thing that was done on the way (a keyring that is not there).
    pub notes: Vec<String>,
}

impl std::fmt::Debug for HeldControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HeldControl(..)")
    }
}

impl std::ops::Deref for Held {
    type Target = OwnerKeys;

    fn deref(&self) -> &OwnerKeys {
        &self.keys
    }
}

impl Keychain {
    /// The keys are a file. This is what a computer without a keyring does, and what the build for a server
    /// is.
    #[must_use]
    pub fn files() -> Keychain {
        Keychain { store: None }
    }

    /// The keys are in `store`, a keyring that somebody else made (a test's, or AzDrive's).
    #[must_use]
    pub fn in_keyring(store: Arc<dyn KeyringStore>) -> Keychain {
        Keychain { store: Some(store) }
    }

    /// The keyring of the system for a command the person typed: its gate is open from the start, because the
    /// whole run is one explicit action. Nothing is asked of the system here.
    #[cfg(any(feature = "keyring", feature = "keyring-static"))]
    #[must_use]
    pub fn for_command(why: &'static str) -> Keychain {
        let keyrings = azul_storage_azul::azul_keyring::AppKeyrings::opened_in(OWNER_SERVICE, why);
        Keychain::in_keyring(keyrings.user())
    }

    /// The keyring of the system behind a gate that stays closed: it answers `Deferred` to every call and asks
    /// the system nothing. For a caller that holds a keychain and has not run a command of the person yet.
    #[cfg(any(feature = "keyring", feature = "keyring-static"))]
    #[must_use]
    pub fn closed(why: &'static str) -> Keychain {
        // The background keyring, not the person's: the person's keyring opens the gate with its first call, which is
        // the one thing this keychain must not do.
        let keyrings = azul_storage_azul::azul_keyring::AppKeyrings::closed_in(OWNER_SERVICE, why);
        Keychain::in_keyring(keyrings.background())
    }

    /// The keychain of this build for the command `arguments` name. A command that reaches for the owner's keys
    /// ([`NEEDS_OWNER_KEYS`]) gets the keyring behind an open gate. Every other command gets it behind a closed
    /// gate, so that a call it should not make is turned away before the system is asked. A build without the
    /// feature `keyring` has the file.
    #[must_use]
    pub fn of_this_build(arguments: &[String]) -> Keychain {
        #[cfg(any(feature = "keyring", feature = "keyring-static"))]
        {
            if needs_owner_key(arguments) {
                Keychain::for_command("an azproxy command that needs the owner key")
            } else {
                Keychain::closed("an azproxy command that needs no key")
            }
        }
        #[cfg(not(any(feature = "keyring", feature = "keyring-static")))]
        {
            let _ = arguments;
            Keychain::files()
        }
    }

    /// Whether the keys of this keychain are in a keyring.
    #[must_use]
    pub fn has_keyring(&self) -> bool {
        self.store.is_some()
    }

    /// The owner's keys. With `create` they are made when there are none.
    ///
    /// # Errors
    ///
    /// A failure (2) when there are none and `create` is false, (77) when the person declined the keyring's
    /// prompt, (78) for keys that are damaged, a file that is open to others, or a keyring and a file that hold
    /// different keys, (1) or (74) for the keyring and the disk.
    pub fn owner_keys(&self, home: &Home, create: bool) -> Result<Held, Failure> {
        let mut notes = Vec::new();
        let file = home.owner_key_file();
        let Some(store) = &self.store else {
            if is_in_keyring(&file) {
                return Err(not_reached("owner key"));
            }
            let keys = file_keys(&file, create, &mut OsRng)?;
            return Ok(Held { keys, notes });
        };
        let ring = Ring(store.as_ref());
        match ring.get() {
            Err(ShelfError::Unavailable) if is_in_keyring(&file) => Err(not_reached("owner key")),
            Err(ShelfError::Unavailable) => {
                notes.push(format!("this computer has no keyring: the owner key is kept in {} (readable by you only)", file.display()));
                let keys = file_keys(&file, create, &mut OsRng)?;
                Ok(Held { keys, notes })
            }
            Err(error) => Err(failure(Custody::Shelf(error))),
            Ok(Some(text)) => {
                let keys = OwnerKeys::from_text(&text).map_err(|error| failure(Custody::Damaged(error)))?;
                if file.is_file() {
                    settle_old_file(&file, &text, store.protection(), &mut notes)?;
                } else if store.protection() != Protection::Memory {
                    // the key is had: a folder that takes no note (read-only, full) is no reason to stop
                    let _ = note_in_keyring(&file, OWNER_ITEM);
                }
                Ok(Held { keys, notes })
            }
            Ok(None) if file.is_file() => {
                let keys = read_file(&file)?;
                // the note first: its time is the start of the wait
                note_again(&file, OWNER_ITEM)?;
                if let Err(error) = custody::keep(&ring, &keys) {
                    let _ = fs::remove_file(reference_of(&file));
                    return Err(failure(error));
                }
                notes.push(copied("owner key", &file, OWNER_ITEM));
                Ok(Held { keys, notes })
            }
            Ok(None) if is_in_keyring(&file) => Err(entry_gone("owner key", &file)),
            // a debug build and a test: the key would be gone with the process
            Ok(None) if create && store.protection() == Protection::Memory => {
                notes.push(in_memory("owner key", &file));
                let keys = file_keys(&file, create, &mut OsRng)?;
                Ok(Held { keys, notes })
            }
            Ok(None) => {
                let keys = custody::owner_keys(&ring, create, &mut OsRng).map_err(failure)?;
                note_in_keyring(&file, OWNER_ITEM)?;
                Ok(Held { keys, notes })
            }
        }
    }
}

impl Keychain {
    /// Whether this computer has an owner key, without making one and without moving it: the entry of the keyring, else
    /// (the keyring has none, or this computer has no keyring) the file of the first version in `home`. For a program
    /// that asks before it runs a command that would make the key (`deploy` of a folder packages it with `create`).
    ///
    /// # Errors
    ///
    /// The keyring did not answer: (77) the person declined its prompt, (1) it is closed or failed.
    pub fn has_owner_key(&self, home: &Home) -> Result<bool, Failure> {
        let file = home.owner_key_file();
        let Some(store) = &self.store else { return Ok(file.is_file()) };
        match Ring(store.as_ref()).get() {
            Ok(Some(_)) => Ok(true),
            Err(ShelfError::Unavailable) if is_in_keyring(&file) => Err(not_reached("owner key")),
            Ok(None) | Err(ShelfError::Unavailable) => Ok(file.is_file()),
            Err(error) => Err(failure(Custody::Shelf(error))),
        }
    }

    /// Makes the owner key in the keyring when there is none. Never a file: a computer without a keyring gets none here.
    ///
    /// # Errors
    ///
    /// As [`Keychain::owner_keys`]; (1) too when there is no keyring, or when the entry that `home` names is gone from it.
    pub fn make_owner_key(&self, home: &Home) -> Result<(), Failure> {
        let file = home.owner_key_file();
        let Some(store) = &self.store else { return Err(failure(Custody::Shelf(ShelfError::Unavailable))) };
        if file.is_file() {
            // a key of the first version: it is the one that counts, and this moves it
            return self.owner_keys(home, false).map(|_held| ());
        }
        let ring = Ring(store.as_ref());
        if ring.get().map_err(|error| failure(Custody::Shelf(error)))?.is_none() && is_in_keyring(&file) {
            return Err(entry_gone("owner key", &file));
        }
        custody::owner_keys(&ring, true, &mut OsRng).map_err(failure)?;
        // a keyring in memory is gone with the process: there is nothing to note
        if store.protection() == Protection::Memory { Ok(()) } else { note_in_keyring(&file, OWNER_ITEM) }
    }

    /// The keys that this computer has, by their names in the keyring, as `home` notes it. The keyring is not asked.
    #[must_use]
    pub fn noted(home: &Home) -> Vec<&'static str> {
        [(home.owner_key_file(), OWNER_ITEM), (home.control_key_file(), CONTROL_ITEM)].into_iter().filter(|(file, _)| file.is_file() || is_in_keyring(file)).map(|(_, item)| item).collect()
    }

    /// Keeps the owner key `text` (the text of a key file, as pasted: the line ends may be spaces) in the keyring. It is
    /// checked first; the same key again changes nothing. Never a file.
    ///
    /// # Errors
    ///
    /// (78) the text is no owner key, or the keyring holds a different one (nothing is changed); (1) there is no keyring,
    /// or it does not keep the key; (77) the person declined its prompt.
    pub fn import_owner_key(&self, text: &str) -> Result<(), Failure> {
        let Some(store) = &self.store else { return Err(failure(Custody::Shelf(ShelfError::Unavailable))) };
        let ring = Ring(store.as_ref());
        // the look and the write are one step for every program of this person
        let _held = ring.hold().map_err(|error| failure(Custody::Shelf(error)))?;
        let Some(keys) = self.new_owner_key(text)? else { return Ok(()) };
        custody::keep(&ring, &keys).map_err(failure)
    }

    /// The checks of [`Keychain::import_owner_key`] without the write: the key, or `None` when the keyring holds it already.
    ///
    /// # Errors
    ///
    /// As [`Keychain::import_owner_key`].
    pub fn new_owner_key(&self, text: &str) -> Result<Option<OwnerKeys>, Failure> {
        let Some(store) = &self.store else { return Err(failure(Custody::Shelf(ShelfError::Unavailable))) };
        if text.len() > MAX_KEY_FILE_BYTES {
            return Err(Failure::config("owner-key", format!("this is no owner key: a key file is at most {MAX_KEY_FILE_BYTES} bytes")));
        }
        // the words in pairs, one pair a line: `azproxy-owner-key 1`, `suite 3`, `root HEX`, ... The text never grows past
        // its capacity, so no copy of it is left behind unwiped.
        let mut lines = Zeroizing::new(String::with_capacity(text.len() + 1));
        for (at, word) in text.split_whitespace().enumerate() {
            if at > 0 {
                lines.push(if at % 2 == 0 { '\n' } else { ' ' });
            }
            lines.push_str(word);
        }
        lines.push('\n');
        let keys = OwnerKeys::from_text(&lines).map_err(|error| Failure::config("owner-key", format!("this is no owner key: {}", error.detail)))?;
        match Ring(store.as_ref()).get() {
            Ok(Some(there)) if *there == *keys.to_text() => Ok(None),
            Ok(Some(_)) => Err(Failure::config("owner-key-twice", format!("the keyring of this computer holds a different owner key (service {OWNER_SERVICE}, item {OWNER_ITEM}). Nothing was changed"))),
            Ok(None) => Ok(Some(keys)),
            Err(error) => Err(failure(Custody::Shelf(error))),
        }
    }

    /// Keeps the control key `text` (the text of a key file) in the keyring.
    ///
    /// # Errors
    ///
    /// (78) a text that is no control key, `control-key-twice` when the keyring holds another one; the keyring (1, 77).
    pub fn import_control_key(&self, text: &str) -> Result<(), Failure> {
        let Some(store) = &self.store else { return Err(failure(Custody::Shelf(ShelfError::Unavailable))) };
        let _held = store.hold(CONTROL_ITEM).map_err(|error| failure(Custody::Shelf(shelf_error(error))))?;
        if self.is_new_control_key(text)? {
            keep_control(store.as_ref(), text)?;
        }
        Ok(())
    }

    /// The checks of [`Keychain::import_control_key`] without the write: `false` when the keyring holds the key already.
    ///
    /// # Errors
    ///
    /// As [`Keychain::import_control_key`].
    pub fn is_new_control_key(&self, text: &str) -> Result<bool, Failure> {
        let Some(store) = &self.store else { return Err(failure(Custody::Shelf(ShelfError::Unavailable))) };
        crate::records::secret_from_text(text).map_err(|refusal| Failure::config("control-key", format!("this is no control key: {refusal}")))?;
        match store.get(CONTROL_ITEM) {
            Ok(Some(there)) if there.split_whitespace().eq(text.split_whitespace()) => Ok(false),
            Ok(Some(_)) => Err(Failure::config("control-key-twice", format!("the keyring of this computer holds a different control key (service {OWNER_SERVICE}, item {CONTROL_ITEM}). Nothing was changed"))),
            Ok(None) => Ok(true),
            Err(error) => Err(failure(Custody::Shelf(shelf_error(error)))),
        }
    }

    /// The control key that signs records. With `create` it is made when there is none.
    ///
    /// With a keyring it is the entry `control-key` of the service of the owner key; a `control.key` file found while the
    /// entry is empty moves into it, as the owner key does. Without a keyring, or on a computer whose system has none, it is
    /// the file `control.key` of the home folder (mode 0600).
    ///
    /// # Errors
    ///
    /// A refusal (2) when there is none and `create` is false, (77) when the person declined the keyring's prompt, (78) for a
    /// key that is damaged or a file that is open to others, (1) or (74) for the keyring and the disk.
    pub fn control_keys(&self, home: &Home, create: bool) -> Result<HeldControl, Failure> {
        let file = home.control_key_file();
        let mut notes = Vec::new();
        let text = match &self.store {
            None if is_in_keyring(&file) => return Err(not_reached("control key")),
            None => control_file_text(&file, create)?,
            Some(store) => match store.get(CONTROL_ITEM) {
                Ok(Some(text)) => {
                    let text = Zeroizing::new(text);
                    if !file.is_file() {
                        let _ = note_in_keyring(&file, CONTROL_ITEM);
                    } else if read_text(&file).is_ok_and(|old| same_control_key(&old, &text)) {
                        finish_move("control key", &file, CONTROL_ITEM, store.protection(), &mut notes)?;
                    }
                    // a file with another key, or one that cannot be read, stays: the keyring's key is the one in use
                    text
                }
                Ok(None) if file.is_file() => {
                    let text = read_text(&file)?;
                    crate::records::secret_from_text(&text).map_err(|refusal| Failure::config("control-key", format!("the control key in {} is damaged and was left as it is: {refusal}", file.display())))?;
                    note_again(&file, CONTROL_ITEM)?;
                    if let Err(error) = keep_control(store.as_ref(), &text) {
                        let _ = fs::remove_file(reference_of(&file));
                        return Err(error);
                    }
                    notes.push(copied("control key", &file, CONTROL_ITEM));
                    text
                }
                Ok(None) if is_in_keyring(&file) => return Err(entry_gone("control key", &file)),
                Ok(None) if create && store.protection() == Protection::Memory => {
                    notes.push(in_memory("control key", &file));
                    control_file_text(&file, create)?
                }
                Ok(None) if create => {
                    let text = first_control_key(store.as_ref())?;
                    note_in_keyring(&file, CONTROL_ITEM)?;
                    text
                }
                Ok(None) => return Err(no_control_key()),
                Err(KeyringError::Unavailable) if is_in_keyring(&file) => return Err(not_reached("control key")),
                Err(KeyringError::Unavailable) => {
                    notes.push(format!("this computer has no keyring: the control key is kept in {} (readable by you only)", file.display()));
                    control_file_text(&file, create)?
                }
                Err(error) => return Err(failure(Custody::Shelf(shelf_error(error)))),
            },
        };
        let keys = crate::records::secret_from_text(&text).map_err(|refusal| Failure::config("control-key", format!("the control key is damaged and was left as it is: {refusal}")))?;
        Ok(HeldControl { keys, notes })
    }
}

/// The file beside the place of the key file `file` that says the key is in the keyring. No secret.
fn reference_of(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_os_string();
    name.push(".ref");
    PathBuf::from(name)
}

fn is_in_keyring(file: &Path) -> bool {
    !file.is_file() && reference_of(file).is_file()
}

/// Notes that the key of `file` is the entry `item` of the keyring.
fn note_in_keyring(file: &Path, item: &str) -> Result<(), Failure> {
    let reference = reference_of(file);
    if reference.is_file() {
        return Ok(());
    }
    perm::write_file(&reference, format!("azlin-key-ref 1\nstore=keyring\nservice={OWNER_SERVICE}\nitem={item}\n").as_bytes(), 0o600, true)
}

/// Notes it anew, with the time of now: a move of the key of `file` starts.
fn note_again(file: &Path, item: &str) -> Result<(), Failure> {
    let reference = reference_of(file);
    match fs::remove_file(&reference) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(Failure::io(&reference.display().to_string(), &error)),
    }
    note_in_keyring(file, item)
}

/// Whether the note for `file` was made [`CONFIRM_AFTER`] or longer ago.
fn noted_long_ago(file: &Path) -> bool {
    let modified = fs::metadata(reference_of(file)).and_then(|meta| meta.modified());
    modified.is_ok_and(|at| at.elapsed().is_ok_and(|age| age >= CONFIRM_AFTER))
}

fn in_memory(what: &str, file: &Path) -> String {
    format!("this build keeps its keyring in memory: the {what} is kept in {} (readable by you only)", file.display())
}

fn copied(what: &str, file: &Path, item: &str) -> String {
    format!("the {what} is in the keyring of this computer now (service {OWNER_SERVICE}, item {item}); a later command removes the file {}", file.display())
}

/// A new control key in the keyring, or the one that another program made while this one waited for its turn.
fn first_control_key(store: &dyn KeyringStore) -> Result<Zeroizing<String>, Failure> {
    let refused = |error: KeyringError| failure(Custody::Shelf(shelf_error(error)));
    let _held = store.hold(CONTROL_ITEM).map_err(refused)?;
    if let Some(text) = store.get(CONTROL_ITEM).map_err(refused)? {
        return Ok(Zeroizing::new(text));
    }
    let text = new_control_text()?;
    keep_control(store, &text)?;
    Ok(text)
}

fn not_reached(what: &str) -> Failure {
    Failure::new(exit::FAILED, "keyring-unavailable", format!("the {what} is in the keyring of this computer, and this program reaches no keyring here. No new key was made. Run the command in a session of the desktop"))
}

fn entry_gone(what: &str, file: &Path) -> Failure {
    let reference = reference_of(file);
    Failure::config("keyring-entry-gone", format!("the {what} was in the keyring of this computer (service {OWNER_SERVICE}), which does not show it now. The keyring may be locked, or the keyring of another user. No new key was made. If the key is lost for good, move {} away to start with a new one", reference.display()))
}

/// Keeps the control key `text` in the keyring and reads it back.
fn keep_control(store: &dyn KeyringStore, text: &str) -> Result<(), Failure> {
    store.set(CONTROL_ITEM, text).map_err(|error| failure(Custody::Shelf(shelf_error(error))))?;
    match store.get(CONTROL_ITEM) {
        Ok(Some(back)) if back == text => Ok(()),
        Ok(_) => Err(Failure::new(exit::FAILED, "keyring-not-kept", "the keyring took the control key and did not give it back, so it was not kept")),
        Err(error) => Err(failure(Custody::Shelf(shelf_error(error)))),
    }
}

fn no_control_key() -> Failure {
    Failure::new(exit::REFUSED, "no-control-key", "there is no control key on this computer yet: azproxy control-key makes it and prints its public half")
}

/// The text of a new control key.
fn new_control_text() -> Result<Zeroizing<String>, Failure> {
    let (_, secret) = crate::records::generate_control_key(&mut OsRng).map_err(|refusal| Failure::new(exit::FAILED, "entropy", refusal.text))?;
    Ok(crate::records::secret_text(&secret))
}

/// The text of the control key file (made when there is none and `create` is true).
fn control_file_text(path: &Path, create: bool) -> Result<Zeroizing<String>, Failure> {
    if !path.is_file() {
        if !create {
            return Err(no_control_key());
        }
        let text = new_control_text()?;
        perm::write_file(path, text.as_bytes(), 0o600, false)?;
        return Ok(text);
    }
    read_text(path)
}

/// The entry of the owner's keys in a keyring, as a shelf.
struct Ring<'a>(&'a dyn KeyringStore);

fn shelf_error(error: KeyringError) -> ShelfError {
    match error {
        KeyringError::Deferred => ShelfError::Deferred,
        KeyringError::Denied | KeyringError::NotAsked | KeyringError::Closed | KeyringError::WrongPassword | KeyringError::LockedOut => ShelfError::Denied,
        KeyringError::Unavailable => ShelfError::Unavailable,
        KeyringError::Failed(why) => ShelfError::Failed(why),
    }
}

impl KeyShelf for Ring<'_> {
    fn get(&self) -> Result<Option<Zeroizing<String>>, ShelfError> {
        self.0.get(OWNER_ITEM).map(|found| found.map(Zeroizing::new)).map_err(shelf_error)
    }

    fn put(&self, text: &str) -> Result<(), ShelfError> {
        self.0.set(OWNER_ITEM, text).map_err(shelf_error)
    }

    fn hold(&self) -> Result<Box<dyn Any>, ShelfError> {
        self.0.hold(OWNER_ITEM).map(|held| Box::new(held) as Box<dyn Any>).map_err(shelf_error)
    }
}

/// The words and the exit status for a custody problem.
fn failure(error: Custody) -> Failure {
    match &error {
        Custody::Missing => Failure::new(exit::REFUSED, "no-owner-key", "there is no owner key on this computer yet: it is made when the first page is packaged"),
        Custody::Shelf(ShelfError::Denied) => Failure::new(exit::DENIED, "keyring-denied", "the keyring was not opened: the prompt was declined. Run the command again and accept it"),
        Custody::Shelf(ShelfError::Deferred) => Failure::new(exit::FAILED, "keyring-closed", "the keyring is closed: this command reaches for a key of the owner and the program did not open it"),
        Custody::Shelf(ShelfError::Unavailable) => Failure::new(exit::FAILED, "keyring-unavailable", "this computer has no keyring"),
        Custody::Shelf(ShelfError::Failed(why)) => Failure::new(exit::FAILED, "keyring-failed", format!("the keyring failed: {why}")),
        Custody::Damaged(error) => Failure::config("owner-key", format!("the owner key in the keyring is damaged and was left as it is: {}", error.detail)),
        Custody::Entropy(error) => Failure::new(exit::FAILED, "entropy", error.detail.clone()),
        Custody::NotKept => Failure::new(exit::FAILED, "keyring-not-kept", "the keyring took the owner key and did not give it back, so it was not kept. Nothing was removed"),
    }
}

/// The owner's keys from a file (made when there is none and `create` is true).
fn file_keys(path: &Path, create: bool, rng: &mut dyn Rng) -> Result<OwnerKeys, Failure> {
    if !path.is_file() {
        if !create {
            return Err(Failure::new(exit::REFUSED, "no-owner-key", format!("there is no owner key at {}: it is made when the first page is packaged", path.display())));
        }
        let keys = OwnerKeys::generate(Suite::DEFAULT, rng).map_err(|error| Failure::new(exit::FAILED, "entropy", error.detail))?;
        perm::write_file(path, keys.to_text().as_bytes(), 0o600, false)?;
        return Ok(keys);
    }
    read_file(path)
}

/// The text of a key file: capped, private, text.
pub(crate) fn read_text(path: &Path) -> Result<Zeroizing<String>, Failure> {
    let bytes = perm::read_capped(path, MAX_KEY_FILE_BYTES as u64)?;
    perm::check_private(path, "it holds the keys of the owner")?;
    String::from_utf8(bytes).map(Zeroizing::new).map_err(|_| Failure::config("owner-key", format!("{} is not text", path.display())))
}

fn read_file(path: &Path) -> Result<OwnerKeys, Failure> {
    let text = read_text(path)?;
    OwnerKeys::from_text(&text).map_err(|error| Failure::config("owner-key", format!("{}: {}", path.display(), error.detail)))
}

/// The keyring holds the owner key and a file of the first version is still there. The same key is a move that is under way
/// ([`finish_move`]); different keys mean two owners and stop.
fn settle_old_file(file: &Path, in_keyring: &str, protection: Protection, notes: &mut Vec<String>) -> Result<(), Failure> {
    // the keys are compared, not the texts: a file that an editor saved with other line ends holds the same key
    let kept = OwnerKeys::from_text(in_keyring).map_err(|error| failure(Custody::Damaged(error)))?;
    if *read_file(file)?.to_text() != *kept.to_text() {
        return Err(Failure::config("owner-key-twice", format!("the keyring of this computer and {} both hold an owner key, and they are different keys. Nothing was changed. Move {} to a safe place if the keyring has the key you use, then run the command again", file.display(), file.display())));
    }
    finish_move("owner key", file, OWNER_ITEM, protection, notes)
}

fn same_control_key(one: &str, other: &str) -> bool {
    let key = |text: &str| crate::records::secret_from_text(text).ok().map(|keys| crate::records::secret_text(&keys));
    matches!((key(one), key(other)), (Some(one), Some(other)) if *one == *other)
}

/// The file and the keyring hold the same key, compared by the caller. The file goes when the key was put into the keyring
/// [`CONFIRM_AFTER`] or longer ago, and when that keyring keeps it for the next run.
fn finish_move(what: &str, file: &Path, item: &str, protection: Protection, notes: &mut Vec<String>) -> Result<(), Failure> {
    if protection == Protection::Memory {
        return Ok(());
    }
    if !reference_of(file).is_file() {
        // an earlier version put it there and was stopped, or this version was before its note: the wait starts now
        return note_in_keyring(file, item);
    }
    if !noted_long_ago(file) {
        return Ok(());
    }
    match fs::remove_file(file) {
        Ok(()) => notes.push(format!("the {what} is in the keyring of this computer (service {OWNER_SERVICE}, item {item}): the old file {} is removed", file.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(Failure::io(&file.display().to_string(), &error)),
    }
    Ok(())
}

#[cfg(test)]
#[path = "keychain_test.rs"]
pub(crate) mod tests;
