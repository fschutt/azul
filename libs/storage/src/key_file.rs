//! A private key that a program looks for at a path, kept in the keyring.
//!
//! The first versions of several programs kept a private key as a file (mode 0600). Every program
//! of the user could read it, and so could a backup. Here the key is in the keyring, and the file holds
//! a reference to it, with no secret:
//!
//! ```text
//! azlin-key-ref 1
//! store=keyring
//! item=mesh/keys/5f3a..        the entry in the keyring
//! part=node                    the key in that entry
//! id=5f3a..                    the public id of the key
//! ```
//!
//! What this gives:
//!
//! - The key is never made a second time. Where the reference is and the keyring does not answer, the
//!   program says so and stops ([`KeyFileError::Keyring`]). A version from before reads the reference as a
//!   file it does not know and stops as well.
//! - The public id is read without the keyring ([`peek`]), so a list or a status asks the person nothing.
//! - The keys of one program are one entry with several parts, so reading them is one question of the system
//!   at most.
//!
//! The move of an old file ([`load`]): the key is checked, put into the keyring, read back and compared, and
//! then the reference replaces the file in one rename. A stop at any point leaves the file, or the file
//! and the same key in the keyring, or the reference; the next [`load`] goes on from there. Whatever the
//! keyring refuses leaves the file as it was, and [`Loaded::kept`] says why.
//!
//! A computer without a keyring (a server, a headless runner) keeps the key as a file with mode 0600.
//! [`Loaded::kept`] says that too, and the program tells the person: a file like that is readable by
//! every program of its user.
//!
//! The blocks of a file that was replaced stay on the disk until the system writes over them, and a
//! backup made before the move still holds the key. A key that must not be there is made anew.

use std::{
    collections::BTreeMap,
    fmt,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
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
/// The most bytes one entry of the keyring takes: the Credential Manager of Windows keeps at most 2560.
pub const MAX_ENTRY_BYTES: usize = 2560;
/// The longest name of an entry, a part or an id.
const MAX_NAME_BYTES: usize = 200;

/// Where a key is in the keyring, and its public id. No secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyName {
    /// The entry of the keyring. The keys of one program share one.
    pub item: String,
    /// The key in that entry.
    pub part: String,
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
}

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reason::NoKeyring => f.write_str("this program reaches no keyring here"),
            Reason::NotOpened => f.write_str("the keyring is not opened yet"),
            Reason::Refused => f.write_str("the keyring was not opened"),
            Reason::Failed(why) => write!(f, "the keyring failed: {why}"),
        }
    }
}

impl From<KeyringError> for Reason {
    fn from(error: KeyringError) -> Reason {
        match error {
            KeyringError::Unavailable => Reason::NoKeyring,
            KeyringError::Deferred => Reason::NotOpened,
            KeyringError::Denied => Reason::Refused,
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
    /// The file refers to an entry that is not in the keyring of this user.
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
                "{}: the keyring of this computer has no entry {item} any more. No new key was made; remove this file to start with a new key",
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
    let (mut store, mut item, mut part, mut id) = (None, None, None, None);
    for line in text.lines().skip(1) {
        match line.split_once('=') {
            Some(("store", v)) => store = Some(v.trim()),
            Some(("item", v)) => item = Some(v.trim().to_string()),
            Some(("part", v)) => part = Some(v.trim().to_string()),
            Some(("id", v)) => id = Some(v.trim().to_string()),
            _ => {}
        }
    }
    let name = KeyName { item: item?, part: part?, id: id? };
    let plain = plain_name(&name.item) && plain_name(&name.part) && plain_name(&name.id);
    (store == Some("keyring") && plain).then_some(name)
}

fn write_reference(path: &Path, name: &KeyName) -> Result<(), KeyFileError> {
    let text = format!(
        "{REFERENCE_HEADER}\nstore=keyring\nitem={}\npart={}\nid={}\n",
        name.item, name.part, name.id
    );
    durable::replace(path, text.as_bytes(), Mode::Private).map_err(|e| io_error(path, &e))
}

/// The keys of one entry, by part.
type Parts = BTreeMap<String, Zeroizing<String>>;

fn parts_of(entry: &str) -> Option<Parts> {
    let map: BTreeMap<String, String> = serde_json::from_str(entry).ok()?;
    Some(map.into_iter().map(|(part, text)| (part, Zeroizing::new(text))).collect())
}

fn entry_of(parts: &Parts) -> Result<Zeroizing<String>, KeyringError> {
    let map: BTreeMap<&str, &str> = parts.iter().map(|(part, text)| (part.as_str(), text.as_str())).collect();
    serde_json::to_string(&map)
        .map(Zeroizing::new)
        .map_err(|_| KeyringError::Failed(String::from("the entry could not be written as text")))
}

fn entry(ring: &dyn KeyringStore, item: &str) -> Result<Parts, KeyringError> {
    match ring.get(item)?.map(Zeroizing::new) {
        None => Ok(Parts::new()),
        Some(text) => parts_of(&text).ok_or_else(|| {
            KeyringError::Failed(format!("the entry {item} holds something else and was left as it is"))
        }),
    }
}

/// Puts the key `text` into the keyring under `name` and reads it back. The name it has there: an entry
/// that would grow past [`MAX_ENTRY_BYTES`] is left as it is, and the key gets an entry of its own.
fn keep(ring: &dyn KeyringStore, name: &KeyName, text: &str) -> Result<KeyName, KeyringError> {
    let _held = ring.hold(&name.item)?;
    let mut parts = entry(ring, &name.item)?;
    match parts.get(&name.part) {
        Some(there) if there.as_str() == text => return Ok(name.clone()),
        Some(_) => {
            return Err(KeyringError::Failed(format!(
                "the entry {} holds a different key under {} and was left as it is",
                name.item, name.part
            )))
        }
        None => {}
    }
    let others = !parts.is_empty();
    parts.insert(name.part.clone(), Zeroizing::new(text.to_string()));
    let whole = entry_of(&parts)?;
    if others && whole.len() > MAX_ENTRY_BYTES {
        let own = KeyName { item: format!("{}/{}", name.item, name.part), ..name.clone() };
        return keep(ring, &own, text);
    }
    ring.set(&name.item, &whole)?;
    let back = entry(ring, &name.item)?;
    if back.get(&name.part).map(|t| t.as_str()) == Some(text) {
        Ok(name.clone())
    } else {
        Err(KeyringError::Failed(String::from("it took the key and did not give it back")))
    }
}

fn from_ring(ring: &dyn KeyringStore, path: &Path, name: &KeyName, check: Check<'_>) -> Result<Loaded, KeyFileError> {
    let mut parts = entry(ring, &name.item).map_err(|error| KeyFileError::Keyring {
        path: path.to_path_buf(),
        item: name.item.clone(),
        why: error.into(),
    })?;
    let text = parts.remove(&name.part).ok_or_else(|| KeyFileError::Gone {
        path: path.to_path_buf(),
        item: name.item.clone(),
    })?;
    let found = check(&text).map_err(|why| damaged(path, format!("the key in the keyring (entry {}): {why}", name.item)))?;
    if found.id != name.id {
        return Err(damaged(path, format!("the entry {} of the keyring holds the key {}, not {}", name.item, found.id, name.id)));
    }
    Ok(Loaded { text: SecretText::new(text.as_str().to_string()), kept: Kept::Keyring, moved: false })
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

/// The key of `path`; `None` when there is none. A key in the clear moves into the keyring first.
///
/// # Errors
///
/// See [`KeyFileError`]. A keyring that refuses is an error only when the key is in it: a key that is still
/// in its file is given, and [`Loaded::kept`] says why it stayed there.
pub fn load(ring: &dyn KeyringStore, path: &Path, check: Check<'_>) -> Result<Option<Loaded>, KeyFileError> {
    match read(path)? {
        None => return Ok(None),
        Some(Content::Reference(name)) => return from_ring(ring, path, &name, check).map(Some),
        Some(Content::Key(_)) => {}
    }
    let _turn = turn(path)?;
    // Another program may have moved it while this one waited.
    let text = match read(path)? {
        None => return Ok(None),
        Some(Content::Reference(name)) => return from_ring(ring, path, &name, check).map(Some),
        Some(Content::Key(text)) => text,
    };
    let name = check(text.expose()).map_err(|why| damaged(path, why))?;
    let kept = match keep(ring, &name, text.expose()) {
        Ok(at) => match write_reference(path, &at) {
            Ok(()) => Kept::Keyring,
            Err(why) => Kept::File(Reason::Failed(why.to_string())),
        },
        Err(why) => Kept::File(why.into()),
    };
    let moved = kept == Kept::Keyring;
    Ok(Some(Loaded { text, kept, moved }))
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
    match keep(ring, &name, text.expose()) {
        Ok(at) => write_reference(path, &at).map(|()| Kept::Keyring),
        Err(KeyringError::Unavailable) => durable::replace(path, text.expose().as_bytes(), Mode::Private)
            .map(|()| Kept::File(Reason::NoKeyring))
            .map_err(|e| io_error(path, &e)),
        Err(why) => Err(KeyFileError::Keyring { path: path.to_path_buf(), item: name.item, why: why.into() }),
    }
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
