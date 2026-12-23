//! A private key that a program looks for at a path, kept in the keyring.
//!
//! The first versions of several programs kept a private key as a file (mode 0600). Every program
//! of the user could read it, and so could a backup. Here the key is an entry of the keyring, and the file
//! holds a reference to it, with no secret:
//!
//! ```text
//! azlin-key-ref 1
//! store=keyring
//! item=mesh/node/5f3a..        the entry in the keyring; its name holds the id of the key
//! id=5f3a..                    the public id of the key
//! ```
//!
//! # A key is never lost and never made a second time
//!
//! - An entry is written once. Its name holds the id of the key, so no other key is ever written over it.
//! - Where the reference is and the keyring does not give the key, the program says so and stops
//!   ([`KeyFileError`]). It makes no new key. A version from before reads the reference as a file it does not
//!   know and stops as well.
//! - An old file moves in two calls of [`load`]. The first one puts the key into the keyring, reads it back and
//!   compares it, and leaves the file. A later one, [`CONFIRM_AFTER`] or more after the first, finds the entry,
//!   compares it again, and only then the reference replaces the file, in one rename. A keyring that takes a key and
//!   has not written it to the disk when the power goes does not cost the key.
//! - A stop at any point leaves the file, or the file and the same key in the keyring, or the reference with the
//!   key in the keyring. The next [`load`] goes on from there.
//! - A keyring that keeps nothing for the next run ([`Protection::Memory`]: a test's, a debug build's) is no keyring here.
//! - [`restore`] puts a key back into its file.
//! - Whatever the keyring refuses leaves the file as it was. [`Loaded::kept`] says where the key is and why.
//!
//! The public id is read without the keyring ([`peek`]), so a list or a status asks the person nothing.
//!
//! A computer without a keyring (a server, a headless runner) keeps the key as a file with mode 0600.
//! [`Loaded::kept`] says that too, and the program tells the person: a file like that is readable by
//! every program of its user.
//!
//! The blocks of a file that was replaced stay on the disk until the system writes over them, and a
//! backup made before the move still holds the key. A key that must not be there is made anew.

use std::{
    fmt,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use zeroize::Zeroizing;

use crate::{
    durable::{self, Mode},
    keyring::{KeyringError, KeyringStore, Protection, ENTRY_LOCK_WAIT},
    lock::{HeldLock, LockDir},
    secret::SecretText,
};

/// The first line of a reference.
pub const REFERENCE_HEADER: &str = "azlin-key-ref 1";
/// The longest key file that is read, in bytes.
pub const MAX_KEY_FILE_BYTES: usize = 16 << 10;
/// How long a key is in the keyring and in the file before the file goes.
pub const CONFIRM_AFTER: Duration = Duration::from_secs(60);
/// The longest name of an entry or an id.
const MAX_NAME_BYTES: usize = 200;

/// Where a key is in the keyring, and its public id. No secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyName {
    /// The entry of the keyring. It holds the id of the key, so that no two keys share one.
    pub item: String,
    /// The public id of the key.
    pub id: String,
}

/// Reads the text of a key: its name, or why it is no key. The reason must not quote the text.
pub type Check<'a> = &'a dyn Fn(&str) -> Result<KeyName, String>;

/// Why a key is a file and not an entry of the keyring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// This computer has no keyring.
    NoKeyring,
    /// The program has not opened the keyring yet: nothing the person did needs it so far.
    NotOpened,
    /// The keyring was not opened: the person or the system refused.
    Refused,
    /// The keyring failed.
    Failed(String),
    /// The keyring has the key too, since less than [`CONFIRM_AFTER`]: the file goes with a later call.
    Moving,
    /// The caller reads the key and leaves it where it is ([`load_in_place`]).
    NotAsked,
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reason::NoKeyring => f.write_str("this program reaches no keyring here"),
            Reason::NotOpened => f.write_str("the keyring is not opened yet"),
            Reason::Refused => f.write_str("the keyring was not opened"),
            Reason::Failed(why) => write!(f, "the keyring failed: {why}"),
            Reason::Moving => f.write_str("the keyring has it since a moment ago, and the file goes with a later call"),
            Reason::NotAsked => f.write_str("another program keeps it there"),
        }
    }
}

impl From<KeyringError> for Reason {
    fn from(error: KeyringError) -> Reason {
        match error {
            KeyringError::Unavailable => Reason::NoKeyring,
            KeyringError::Deferred => Reason::NotOpened,
            KeyringError::Denied | KeyringError::NotAsked | KeyringError::Closed | KeyringError::WrongPassword | KeyringError::LockedOut => Reason::Refused,
            KeyringError::Failed(why) => Reason::Failed(why),
        }
    }
}

/// Where a key is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// In the keyring; the file holds the reference.
    Keyring,
    /// In the file, readable by every program of this user, and why.
    File(Reason),
}

/// A key and where it is kept.
pub struct Loaded {
    pub text: SecretText,
    pub kept: Kept,
    /// This call moved the key from the file into the keyring.
    pub moved: bool,
}

/// What is at the path of a key, read without the keyring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Peek {
    /// A reference: the key is in the keyring.
    Reference(KeyName),
    /// A key in the clear.
    Key,
}

/// Why a key cannot be had. No text of a key is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyFileError {
    /// The file cannot be read or written.
    Io { path: PathBuf, why: String },
    /// The file is open to other users of the computer.
    Open { path: PathBuf, mode: u32 },
    /// The file, or the entry it refers to, holds no key.
    Damaged { path: PathBuf, why: String },
    /// The key is in the keyring, and the keyring did not give it.
    Keyring { path: PathBuf, item: String, why: Reason },
    /// The file refers to an entry that the keyring does not show.
    Gone { path: PathBuf, item: String },
    /// There is a key at the path already ([`create`]).
    Exists { path: PathBuf },
}

impl fmt::Display for KeyFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyFileError::Io { path, why } | KeyFileError::Damaged { path, why } => {
                write!(f, "{}: {why}", path.display())
            }
            KeyFileError::Open { path, mode } => write!(
                f,
                "{} has the mode {mode:04o}: a key file is for this user alone (`chmod 600 {}` closes it)",
                path.display(),
                path.display()
            ),
            KeyFileError::Keyring { path, item, why } => write!(
                f,
                "{}: the key is in the keyring of this computer (entry {item}), and {why}. No new key was made",
                path.display()
            ),
            KeyFileError::Gone { path, item } => write!(
                f,
                "{}: the keyring of this computer did not show the entry {item}. It may be locked, or the keyring of another user or computer. No new key was made. If the key is lost for good, move this file away to start with a new one",
                path.display()
            ),
            KeyFileError::Exists { path } => {
                write!(f, "{} exists; a key is never overwritten", path.display())
            }
        }
    }
}

impl std::error::Error for KeyFileError {}

/// A public id for a key that has no public half at hand: eight bytes of a digest of `purpose` and the key. The key
/// cannot be found from it, because a key is random.
#[must_use]
pub fn public_id(purpose: &str, key: &[u8]) -> [u8; 8] {
    let mut hasher = azul_crypto::hash::Blake3Hasher::new();
    hasher.update(b"azlin-key-id 1\0");
    hasher.update(purpose.as_bytes());
    hasher.update(b"\0");
    hasher.update(key);
    let digest = hasher.snapshot();
    let mut id = [0u8; 8];
    id.copy_from_slice(&digest[..8]);
    id
}

/// What a path holds.
enum Content {
    Reference(KeyName),
    Key(SecretText),
}

fn io_error(path: &Path, error: &io::Error) -> KeyFileError {
    KeyFileError::Io { path: path.to_path_buf(), why: error.to_string() }
}

fn damaged(path: &Path, why: impl Into<String>) -> KeyFileError {
    KeyFileError::Damaged { path: path.to_path_buf(), why: why.into() }
}

/// Refuses a file that the group or the others can open. On Windows the folder of the user decides.
fn check_private(path: &Path, file: &File) -> Result<(), KeyFileError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = file.metadata().map_err(|e| io_error(path, &e))?.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(KeyFileError::Open { path: path.to_path_buf(), mode });
        }
    }
    #[cfg(not(unix))]
    let _ = (path, file);
    Ok(())
}

fn read(path: &Path) -> Result<Option<Content>, KeyFileError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error(path, &e)),
    };
    // Room for the longest file from the start: a buffer that grows leaves copies behind.
    let mut text = Zeroizing::new(String::with_capacity(MAX_KEY_FILE_BYTES + 1));
    let read = (&file).take(MAX_KEY_FILE_BYTES as u64 + 1).read_to_string(&mut text);
    match read {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::InvalidData => return Err(damaged(path, "it is not text")),
        Err(e) => return Err(io_error(path, &e)),
    }
    if text.len() > MAX_KEY_FILE_BYTES {
        return Err(damaged(path, format!("it is longer than {MAX_KEY_FILE_BYTES} bytes, a key file is smaller")));
    }
    if text.lines().next().map(str::trim) == Some(REFERENCE_HEADER) {
        return parse_reference(&text)
            .map(|name| Some(Content::Reference(name)))
            .ok_or_else(|| damaged(path, "the reference to the keyring is damaged"));
    }
    check_private(path, &file)?;
    Ok(Some(Content::Key(SecretText::new(text.as_str().to_string()))))
}

fn plain_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_NAME_BYTES
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b))
}

fn parse_reference(text: &str) -> Option<KeyName> {
    let (mut store, mut item, mut id) = (None, None, None);
    for line in text.lines().skip(1) {
        match line.split_once('=') {
            Some(("store", v)) => store = Some(v.trim()),
            Some(("item", v)) => item = Some(v.trim().to_string()),
            Some(("id", v)) => id = Some(v.trim().to_string()),
            _ => {}
        }
    }
    let name = KeyName { item: item?, id: id? };
    let plain = plain_name(&name.item) && plain_name(&name.id);
    (store == Some("keyring") && plain).then_some(name)
}

fn write_reference(path: &Path, name: &KeyName) -> Result<(), KeyFileError> {
    let text = format!(
        "{REFERENCE_HEADER}\nstore=keyring\nitem={}\nid={}\n",
        name.item, name.id
    );
    durable::replace(path, text.as_bytes(), Mode::Private).map_err(|e| io_error(path, &e))
}

/// What the entry of a key holds.
enum Entry {
    Absent,
    /// This key.
    Same,
    /// Something else. It is left as it is.
    Other,
}

fn entry(ring: &dyn KeyringStore, name: &KeyName, text: &str) -> Result<Entry, KeyringError> {
    Ok(match ring.get(&name.item)?.map(Zeroizing::new) {
        None => Entry::Absent,
        Some(there) if there.as_str() == text => Entry::Same,
        Some(_) => Entry::Other,
    })
}

fn other_key(name: &KeyName) -> KeyringError {
    KeyringError::Failed(format!("the entry {} holds something else and was left as it is", name.item))
}

/// Puts the key `text` into the keyring under `name` and reads it back. What is there is never written over.
fn keep(ring: &dyn KeyringStore, name: &KeyName, text: &str) -> Result<(), KeyringError> {
    if !plain_name(&name.item) || !plain_name(&name.id) {
        return Err(KeyringError::Failed(String::from("the name of the key is no name of an entry")));
    }
    let _held = ring.hold(&name.item)?;
    match entry(ring, name, text)? {
        Entry::Same => return Ok(()),
        Entry::Other => return Err(other_key(name)),
        Entry::Absent => {}
    }
    ring.set(&name.item, text)?;
    match entry(ring, name, text)? {
        Entry::Same => Ok(()),
        Entry::Absent | Entry::Other => Err(KeyringError::Failed(String::from("it took the key and did not give it back"))),
    }
}

fn from_ring(ring: &dyn KeyringStore, path: &Path, name: &KeyName, check: Check<'_>) -> Result<Loaded, KeyFileError> {
    let refused = |error: KeyringError| KeyFileError::Keyring {
        path: path.to_path_buf(),
        item: name.item.clone(),
        why: error.into(),
    };
    let gone = || KeyFileError::Gone { path: path.to_path_buf(), item: name.item.clone() };
    let text = SecretText::new(ring.get(&name.item).map_err(refused)?.ok_or_else(gone)?);
    let found = check(text.expose()).map_err(|why| damaged(path, format!("the key in the keyring (entry {}): {why}", name.item)))?;
    if found.id != name.id {
        return Err(damaged(path, format!("the entry {} of the keyring holds the key {}, not {}", name.item, found.id, name.id)));
    }
    Ok(Loaded { text, kept: Kept::Keyring, moved: false })
}

/// Takes turns with the other programs of this user at the key of `path`.
fn turn(path: &Path) -> Result<HeldLock, KeyFileError> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    LockDir::new(folder.join("locks"))
        .lock_best_effort(&name, ENTRY_LOCK_WAIT)
        .map_err(|e| KeyFileError::Io { path: path.to_path_buf(), why: e.to_string() })
}

/// What is at `path`, read without the keyring; `None` when there is nothing.
///
/// # Errors
///
/// The file cannot be read, is open to others, or is a damaged reference.
pub fn peek(path: &Path) -> Result<Option<Peek>, KeyFileError> {
    Ok(read(path)?.map(|content| match content {
        Content::Reference(name) => Peek::Reference(name),
        Content::Key(_) => Peek::Key,
    }))
}

/// The key of `path`; `None` when there is none. A key in the clear moves into the keyring, in two calls (see
/// the module).
///
/// # Errors
///
/// See [`KeyFileError`]. A keyring that refuses is an error only when the key is in it: a key that is still
/// in its file is given, and [`Loaded::kept`] says why it stayed there.
pub fn load(ring: &dyn KeyringStore, path: &Path, check: Check<'_>) -> Result<Option<Loaded>, KeyFileError> {
    load_at(ring, path, check, SystemTime::now())
}

/// [`load`] that moves nothing: for a program that reads a key which another program keeps. That program may
/// have no keyring, and would not find a key that was moved.
///
/// # Errors
///
/// As [`load`].
pub fn load_in_place(ring: &dyn KeyringStore, path: &Path, check: Check<'_>) -> Result<Option<Loaded>, KeyFileError> {
    match read(path)? {
        None => Ok(None),
        Some(Content::Reference(name)) => from_ring(ring, path, &name, check).map(Some),
        Some(Content::Key(text)) => {
            check(text.expose()).map_err(|why| damaged(path, why))?;
            Ok(Some(Loaded { text, kept: Kept::File(Reason::NotAsked), moved: false }))
        }
    }
}

/// [`load`] at the time `now`.
fn load_at(ring: &dyn KeyringStore, path: &Path, check: Check<'_>, now: SystemTime) -> Result<Option<Loaded>, KeyFileError> {
    let text = match read(path)? {
        None => return Ok(None),
        Some(Content::Reference(name)) => return from_ring(ring, path, &name, check).map(Some),
        Some(Content::Key(text)) => text,
    };
    let name = check(text.expose()).map_err(|why| damaged(path, why))?;
    let stays = |text: SecretText, why: Reason| Ok(Some(Loaded { text, kept: Kept::File(why), moved: false }));
    if ring.protection() == Protection::Memory {
        return stays(text, Reason::NoKeyring);
    }
    match entry(ring, &name, text.expose()) {
        // nothing is written on a computer without a keyring, not even a lock
        Err(why) => stays(text, why.into()),
        Ok(Entry::Other) => stays(text, other_key(&name).into()),
        Ok(Entry::Absent) => {
            // Before the entry is there: a program that finds it, and a start after a stop between the two, have to see a new time.
            // An old file whose time stayed old would go at once.
            if !note_copied(path, now) {
                return stays(text, Reason::Failed(String::from("the time of the file cannot be set, and the move goes by it")));
            }
            match keep(ring, &name, text.expose()) {
                Ok(()) => stays(text, Reason::Moving),
                Err(why) => stays(text, why.into()),
            }
        }
        Ok(Entry::Same) if !copied_long_ago(path, now) => stays(text, Reason::Moving),
        Ok(Entry::Same) => match replace_file(path, &name, &text) {
            Ok(()) => Ok(Some(Loaded { text, kept: Kept::Keyring, moved: true })),
            Err(why) => stays(text, Reason::Failed(why.to_string())),
        },
    }
}

/// Notes in the time of the file that the key goes into the keyring now. `false`: the file does not take the time.
fn note_copied(path: &Path, now: SystemTime) -> bool {
    File::options().write(true).open(path).and_then(|file| file.set_modified(now)).is_ok()
}

/// Whether the file has the time of a copy made [`CONFIRM_AFTER`] or longer ago. A time in the future is noted anew.
fn copied_long_ago(path: &Path, now: SystemTime) -> bool {
    let Ok(modified) = std::fs::metadata(path).and_then(|meta| meta.modified()) else { return false };
    match now.duration_since(modified) {
        Ok(age) => age >= CONFIRM_AFTER,
        Err(_) => {
            let _ = note_copied(path, now);
            false
        }
    }
}

/// Replaces the file, which still holds `text`, by the reference.
fn replace_file(path: &Path, name: &KeyName, text: &SecretText) -> Result<(), KeyFileError> {
    let _turn = turn(path)?;
    let plain_file = std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file());
    if !plain_file {
        // the reference would replace the link and leave the key where the link points
        return Err(damaged(path, "it is a link, and a key moves from a plain file only"));
    }
    match read(path)? {
        Some(Content::Key(there)) if there.expose() == text.expose() => write_reference(path, name),
        // another program did it while this one waited
        Some(Content::Reference(there)) if there == *name => Ok(()),
        _ => Err(damaged(path, "it changed while the key was moved")),
    }
}

/// Keeps the new key `text`: in the keyring, with the reference at `path`; on a computer without a keyring as
/// the file `path` with mode 0600.
///
/// # Errors
///
/// [`KeyFileError::Exists`] when there is something at `path` (nothing is changed), and
/// [`KeyFileError::Keyring`] when there is a keyring and it did not take the key (no file is written).
pub fn create(ring: &dyn KeyringStore, path: &Path, text: &SecretText, check: Check<'_>) -> Result<Kept, KeyFileError> {
    let name = check(text.expose()).map_err(|why| damaged(path, why))?;
    let _turn = turn(path)?;
    if std::fs::symlink_metadata(path).is_ok() {
        return Err(KeyFileError::Exists { path: path.to_path_buf() });
    }
    let kept = if ring.protection() == Protection::Memory {
        Err(KeyringError::Unavailable)
    } else {
        keep(ring, &name, text.expose())
    };
    match kept {
        Ok(()) => write_reference(path, &name).map(|()| Kept::Keyring),
        Err(KeyringError::Unavailable) => durable::replace(path, text.expose().as_bytes(), Mode::Private)
            .map(|()| Kept::File(Reason::NoKeyring))
            .map_err(|e| io_error(path, &e)),
        Err(why) => Err(KeyFileError::Keyring { path: path.to_path_buf(), item: name.item, why: why.into() }),
    }
}

/// Puts the key that the file `path` refers to back into the file (mode 0600): the way back of [`load`]. The entry stays in the keyring.
/// `Ok(false)`: there is no file, or the key is in it already.
///
/// # Errors
///
/// The keyring does not give the key, or the file cannot be written. The reference stays then.
pub fn restore(ring: &dyn KeyringStore, path: &Path, check: Check<'_>) -> Result<bool, KeyFileError> {
    let _turn = turn(path)?;
    let Some(Content::Reference(name)) = read(path)? else { return Ok(false) };
    let loaded = from_ring(ring, path, &name, check)?;
    durable::replace(path, loaded.text.expose().as_bytes(), Mode::Private).map_err(|e| io_error(path, &e))?;
    Ok(true)
}

/// The keyring of a computer that has none: every operation answers [`KeyringError::Unavailable`].
#[derive(Debug, Clone, Copy, Default)]
pub struct NoKeyring;

impl KeyringStore for NoKeyring {
    fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
        Err(KeyringError::Unavailable)
    }

    fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Unavailable)
    }

    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Unavailable)
    }

    fn protection(&self) -> Protection {
        // it keeps nothing
        Protection::Memory
    }
}

#[cfg(test)]
#[path = "key_file_test.rs"]
mod tests;
