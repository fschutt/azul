//! The environment of a program, which begins empty.
//!
//! There is no way in here from the environment of this process: no copy, no list of prefixes, no word for "all". Whoever starts a program names each
//! variable and says where its value comes from. A secret has a type of its own, which [`Variables::set`] does not take.

use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fmt, fs, io,
    path::{Path, PathBuf},
};

/// The variables of one program.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Variables {
    all: BTreeMap<OsString, OsString>,
    /// The names whose value is a secret.
    secret: Vec<OsString>,
}

/// Why a variable was not set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotSet {
    /// A name is not empty and has no `=` and no zero byte.
    BadName,
    /// The value has a zero byte.
    BadValue,
    /// Other programs of the user could read the secret, and the person has not agreed.
    OthersCouldRead,
}

/// Who can read the environment of a program from outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readers {
    /// It runs as a user of its own, or in a box that the user's other programs cannot look into.
    Nobody,
    /// Every program of the same user. On a Mac no lock changes that.
    ProgramsOfTheUser(Agreed),
}

/// Whether the person has agreed to it, for the repository that the job comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agreed {
    Yes,
    No,
}

impl Variables {
    #[must_use]
    pub fn none() -> Variables {
        Variables::default()
    }

    /// Sets one variable. A later one with the same name takes its place.
    ///
    /// # Errors
    ///
    /// [`NotSet`] for a name or a value that the system cannot hold.
    pub fn set(&mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Result<(), NotSet> {
        let (name, value) = (name.as_ref(), value.as_ref());
        let bytes = name.as_encoded_bytes();
        if bytes.is_empty() || bytes.contains(&b'=') || bytes.contains(&0) {
            return Err(NotSet::BadName);
        }
        if value.as_encoded_bytes().contains(&0) {
            return Err(NotSet::BadValue);
        }
        self.secret.retain(|there| there != name);
        self.all.insert(name.to_owned(), value.to_owned());
        Ok(())
    }

    /// Sets a variable to a secret, because the workflow itself says so (`env: NAME: ${{ secrets.X }}`). Nothing else is a reason: a file
    /// ([`Secret::file`]) or the door of the job is better. The name goes into [`Variables::secrets`], for the report of the job.
    ///
    /// # Errors
    ///
    /// As [`Variables::set`], and [`NotSet::OthersCouldRead`] where the person has not agreed.
    pub fn set_as_the_workflow_says(&mut self, name: impl AsRef<OsStr>, secret: &Secret, readers: Readers) -> Result<(), NotSet> {
        match readers {
            Readers::Nobody | Readers::ProgramsOfTheUser(Agreed::Yes) => {}
            Readers::ProgramsOfTheUser(Agreed::No) => return Err(NotSet::OthersCouldRead),
        }
        let name = name.as_ref();
        self.set(name, &secret.0)?;
        self.secret.push(name.to_owned());
        Ok(())
    }

    pub fn remove(&mut self, name: impl AsRef<OsStr>) {
        let name = name.as_ref();
        self.all.remove(name);
        self.secret.retain(|there| there != name);
    }

    #[must_use]
    pub fn get(&self, name: impl AsRef<OsStr>) -> Option<&OsStr> {
        self.all.get(name.as_ref()).map(OsString::as_os_str)
    }

    /// In the order of the names.
    pub fn iter(&self) -> impl Iterator<Item = (&OsStr, &OsStr)> {
        self.all.iter().map(|(name, value)| (name.as_os_str(), value.as_os_str()))
    }

    /// The names whose value is a secret.
    pub fn secrets(&self) -> impl Iterator<Item = &OsStr> {
        self.secret.iter().map(OsString::as_os_str)
    }
}

/// The names only: a value may be a secret that nobody declared.
impl fmt::Debug for Variables {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.all.keys()).finish()
    }
}

/// What a name says about its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Looks {
    LikeASecret,
    Plain,
}

/// Words that stand anywhere in the name of a secret.
static ANYWHERE: &[&str] = &["TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASSPHRASE", "CREDENTIAL", "PRIVATE_KEY", "APIKEY"];
/// Whole words between underscores: `GITHUB_PAT` and not `PATH`, `DEPLOY_KEY` and not `KEYBOARD`.
static AS_A_WORD: &[&str] = &["PAT", "KEY", "PASS", "PWD", "AUTH"];

/// Whether a variable with this name probably holds a secret. It is a guess for lists that a person writes, never a wall: what a program must not have
/// is not set at all.
#[must_use]
pub fn looks(name: &str) -> Looks {
    let upper = name.to_ascii_uppercase();
    // the folder that a shell is in
    let known = ["PWD", "OLDPWD"].contains(&upper.as_str());
    let secret = !known && (ANYWHERE.iter().any(|word| upper.contains(word)) || upper.split(['_', '-', '.']).any(|word| AS_A_WORD.contains(&word)));
    if secret { Looks::LikeASecret } else { Looks::Plain }
}

/// Bytes that no log, no command line and no environment gets by accident: this type prints nothing and is not copied.
pub struct Secret(OsString);

impl Secret {
    #[must_use]
    pub fn new(value: OsString) -> Secret {
        Secret(value)
    }

    /// Puts the secret into a new file in `folder`, which the user of this process alone may read. The file goes with the value that is given back.
    ///
    /// No program of others may write in the folder above `folder`: it could put a link to another place where `folder` was.
    ///
    /// # Errors
    ///
    /// The error of the system; also for a file that is there already, and for a link in its place. `Unsupported` on Windows, where nothing here sets who
    /// may read the file.
    pub fn file(&self, folder: &Path, name: &str) -> io::Result<SecretFile> {
        if cfg!(not(unix)) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o400);
        let path = folder.join(name);
        let mut file = options.open(&path)?;
        // from here on it is removed, also when it could not be written
        let kept = SecretFile { path };
        io::Write::write_all(&mut file, self.0.as_encoded_bytes())?;
        Ok(kept)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret")
    }
}

/// A file with a secret. It is there as long as this value.
#[derive(Debug)]
pub struct SecretFile {
    path: PathBuf,
}

impl SecretFile {
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SecretFile {
    fn drop(&mut self) {
        // drop: a program that may write in the folder has removed it already, or the folder is gone with it
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
#[path = "variables_test.rs"]
mod tests;
