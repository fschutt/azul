//! The small files the program keeps for itself in an account's folder, and what reading one comes to.
//!
//! Such a file is one JSON object that says the version of its contents. Only one that nobody wrote yet starts empty: what is in
//! a file that cannot be read would be gone once a new one is written over it, and nobody would know.

use std::fmt;

use serde::{de::DeserializeOwned, Serialize};
use serde_json::{Map, Value};

use crate::store::MailStore;

/// The contents of such a file.
pub trait Contents: Serialize + DeserializeOwned + Default {
    /// The name of the file.
    const FILE: &'static str;
    /// Goes up with every change that a program of before would read wrongly.
    const VERSION: u64;
}

/// The member that says the version.
const VERSION: &str = "version";

/// What reading a file came to.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum Kept<T> {
    /// Nobody wrote it yet.
    NotThereYet,
    Read(T),
    /// It is there, and what it holds is not known.
    Unusable(Unusable),
}

/// A file that is there and has to stay as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
    CannotBeRead {
        file: &'static str,
        fault: Fault,
    },
    /// A newer program wrote it.
    Newer {
        file: &'static str,
        version: u64,
    },
}

impl Unusable {
    /// The file it is about.
    #[must_use]
    pub fn file(&self) -> &'static str {
        match self {
            Unusable::CannotBeRead { file, .. } | Unusable::Newer { file, .. } => file,
        }
    }
}

/// Why a file cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The disk did not give it.
    Disk(String),
    /// It is no JSON object, or a cut one.
    NotJson(String),
    /// It does not say its version.
    NoVersion,
    /// It is of a version that nobody reads any more.
    Older(u64),
    /// Its version is right and something in it is missing or of another kind.
    Contents(String),
}

/// A file that could not be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotWritten {
    pub file: &'static str,
    pub why: String,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::Disk(why) | Fault::NotJson(why) | Fault::Contents(why) => f.write_str(why),
            Fault::NoVersion => f.write_str("it does not say its version"),
            Fault::Older(version) => write!(f, "version {version} is not read any more"),
        }
    }
}

impl fmt::Display for Unusable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unusable::CannotBeRead { file, fault } => write!(f, "{file}: {fault}"),
            Unusable::Newer { file, version } => {
                write!(f, "{file}: a newer program wrote it (version {version})")
            }
        }
    }
}

impl fmt::Display for NotWritten {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file, self.why)
    }
}

impl std::error::Error for Unusable {}
impl std::error::Error for NotWritten {}

impl From<Unusable> for String {
    fn from(why: Unusable) -> String {
        why.to_string()
    }
}

impl From<NotWritten> for String {
    fn from(why: NotWritten) -> String {
        why.to_string()
    }
}

impl<T: Default> Kept<T> {
    /// The contents to go on with: those of the file, or empty ones when nobody wrote it yet.
    ///
    /// # Errors
    ///
    /// The file is there and cannot be used. Whoever goes on without it must not write it.
    pub fn or_empty(self) -> Result<T, Unusable> {
        match self {
            Kept::NotThereYet => Ok(T::default()),
            Kept::Read(contents) => Ok(contents),
            Kept::Unusable(why) => Err(why),
        }
    }
}

/// Reads the file of `T` in `folder`.
pub fn read<T: Contents>(folder: &MailStore) -> Kept<T> {
    let bytes = match folder.get(T::FILE) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Kept::NotThereYet,
        Err(e) => return cannot(T::FILE, Fault::Disk(e.to_string())),
    };
    let object: Map<String, Value> = match serde_json::from_slice(&bytes) {
        Ok(object) => object,
        Err(e) => return cannot(T::FILE, Fault::NotJson(e.to_string())),
    };
    match object.get(VERSION).and_then(Value::as_u64) {
        None => cannot(T::FILE, Fault::NoVersion),
        Some(version) if version > T::VERSION => Kept::Unusable(Unusable::Newer {
            file: T::FILE,
            version,
        }),
        Some(version) if version < T::VERSION => cannot(T::FILE, Fault::Older(version)),
        Some(_) => match serde_json::from_value(Value::Object(object)) {
            Ok(contents) => Kept::Read(contents),
            Err(e) => cannot(T::FILE, Fault::Contents(e.to_string())),
        },
    }
}

fn cannot<T>(file: &'static str, fault: Fault) -> Kept<T> {
    Kept::Unusable(Unusable::CannotBeRead { file, fault })
}

/// Writes the file of `T` in `folder`, whole or not at all.
///
/// # Errors
///
/// [`NotWritten`]; what was there before is still there.
pub fn write<T: Contents>(folder: &MailStore, contents: &T) -> Result<(), NotWritten> {
    let not = |why: String| NotWritten { file: T::FILE, why };
    let mut value = serde_json::to_value(contents).map_err(|e| not(e.to_string()))?;
    let Some(object) = value.as_object_mut() else {
        return Err(not("its contents are no object".to_string()));
    };
    object.insert(VERSION.to_string(), T::VERSION.into());
    folder
        .put(T::FILE, value.to_string().as_bytes())
        .map_err(|e| not(e.to_string()))
}

#[cfg(test)]
#[path = "kept_test.rs"]
mod kept_test;
