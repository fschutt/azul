//! The secrets that a server made for an app (the key of its login cookies): every server that runs the app needs the same ones, or a
//! visitor who is logged in on one is a stranger on the next.
//!
//! The first server that needs one makes it; the others fetch it over the link before they start the app. Two servers that made their own
//! while they could not reach each other end with the one that was made first.
//!
//! Only secrets that azproxy made, and marked, travel. One that a person set (`azproxy set --secret`: a mail password, a key of a service, a
//! database) stays on its server. An app that misses such a secret here does not start here; the server that has it runs the app, and
//! `azproxy status` says what to set.

use std::{fs, io, path::Path, time::UNIX_EPOCH};

use azdrive_cli::tools::{exit::Failure, perm};
use azlin_sdt::{
    text::{hex, unhex, unhex_vec},
    Suite,
};

use crate::store::Store;

/// The most secrets of an app, and the most bytes of one.
pub const MOST: usize = 64;
pub const MOST_VALUE: usize = 4096;

/// One secret of an app on this server.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret {
    pub name: String,
    pub value: String,
    /// When azproxy made it (seconds since 1970); 0 for one without its mark, which is never handed out.
    pub made: u64,
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Secret").field("name", &self.name).field("made", &self.made).finish_non_exhaustive()
    }
}

/// What a server says about a secret it has: its name and, when azproxy made it, when that was and a digest. Of one that a person set it
/// says the name alone: from the digest of a weak password the password could be guessed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    pub name: String,
    pub made: Option<(u64, [u8; 16])>,
}

impl Told {
    #[must_use]
    pub fn to_word(&self) -> String {
        match self.made {
            Some((at, digest)) => format!("{}:{at}:{}", self.name, hex(&digest)),
            None => self.name.clone(),
        }
    }

    #[must_use]
    pub fn parse(word: &str) -> Option<Told> {
        let parts: Vec<&str> = word.split(':').collect();
        let (name, made) = match parts.as_slice() {
            [name] => (*name, None),
            [name, at, digest] => (*name, Some((at.parse().ok().filter(|at| *at > 0)?, unhex::<16>(digest)?))),
            _ => return None,
        };
        name_ok(name).then(|| Told { name: name.to_string(), made })
    }
}

/// The name at the start of a word about a secret that [`Told::parse`] does not know.
#[must_use]
pub fn name_in(word: &str) -> Option<&str> {
    word.split(':').next().filter(|name| name_ok(name))
}

fn name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn digest(name: &str, value: &str) -> [u8; 32] {
    Suite::DEFAULT.digest(&[b"azproxy-app-secret\0", name.as_bytes(), b"\0", value.as_bytes()])
}

fn folder(store: &Store, app: &str) -> std::path::PathBuf {
    store.secrets_dir().join(app)
}

/// The mark that says azproxy made a secret: it holds the digest of the value, so it says nothing about one that was set later. The marks
/// have a folder of their own (no host starts with a dot): the folder of an app holds its secrets and nothing else.
fn mark(store: &Store, app: &str, name: &str) -> std::path::PathBuf {
    store.secrets_dir().join(".made").join(app).join(name)
}

fn mark_text(name: &str, value: &str) -> String {
    hex(&digest(name, value))
}

/// The note that another server (its id is in it) has this secret, set by a person: no value is made up here, also while that server is
/// down and after a restart of this one.
fn elsewhere_file(store: &Store, app: &str, name: &str) -> std::path::PathBuf {
    store.secrets_dir().join(".elsewhere").join(app).join(name)
}

/// Keeps or takes away the note that `server` has the secret and this one is to have it from a person.
pub fn note_elsewhere(store: &Store, app: &str, name: &str, server: Option<&str>) {
    let file = elsewhere_file(store, app, name);
    match server {
        Some(server) if elsewhere(store, app, name).ok().flatten().as_deref() != Some(server) => {
            let dir = store.secrets_dir().join(".elsewhere");
            let _ = perm::make_private_dir(&store.secrets_dir()).and_then(|()| perm::make_private_dir(&dir)).and_then(|()| perm::make_private_dir(&dir.join(app))).and_then(|()| perm::write_file(&file, server.as_bytes(), 0o600, true));
        }
        Some(_) => {}
        None if file.is_file() => drop(fs::remove_file(&file)),
        None => {}
    }
}

/// The id of the server that has the secret, by the note of [`note_elsewhere`].
///
/// # Errors
///
/// An IO failure (74) for a note that cannot be read. Without it a server would make a secret of its own that a person has set elsewhere.
pub fn elsewhere(store: &Store, app: &str, name: &str) -> Result<Option<String>, Failure> {
    text_in(&elsewhere_file(store, app, name))
}

/// The text of a file, `None` when it is not there or empty.
fn text_in(file: &Path) -> Result<Option<String>, Failure> {
    match perm::read_capped(file, MOST_VALUE as u64) {
        Ok(bytes) => Ok(String::from_utf8(bytes).ok().map(|text| text.trim().to_string()).filter(|text| !text.is_empty())),
        Err(failure) if failure.code == "file-missing" => Ok(None),
        Err(failure) => Err(failure),
    }
}

/// Notes that the value of `name` was made here (or by another server of the network).
pub fn mark_made(store: &Store, app: &str, name: &str, value: &str) {
    // A mark that cannot be written costs only that the secret counts as one that a person set.
    let _ = perm::make_private_dir(&store.secrets_dir().join(".made")).and_then(|()| perm::make_private_dir(&store.secrets_dir().join(".made").join(app)));
    let _ = perm::write_file(&mark(store, app, name), mark_text(name, value).as_bytes(), 0o600, true);
}

/// Whether azproxy marked this value of `name` as made by itself.
///
/// # Errors
///
/// An IO failure (74) for a mark that cannot be read: nobody knows then whether a person set the secret.
pub fn is_marked(store: &Store, app: &str, name: &str, value: &str) -> Result<bool, Failure> {
    text_in(&mark(store, app, name)).map(|text| text.is_some_and(|text| text == mark_text(name, value)))
}

/// The secrets of `app` that azproxy made and that are still the ones it made.
///
/// # Errors
///
/// An IO failure (74) for a folder or a file that cannot be read. Without the secret the app reads nothing that it encrypted, so nobody may take that for none.
pub fn made(store: &Store, app: &str) -> Result<Vec<Secret>, Failure> {
    let dir = store.secrets_dir().join(".made").join(app);
    let failed = |error: &io::Error| Failure::io(&dir.display().to_string(), error);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(failed(&error)),
    };
    let mut found = Vec::new();
    for entry in entries.take(MOST) {
        let Ok(name) = entry.map_err(|error| failed(&error))?.file_name().into_string() else { continue };
        let Some(value) = text_of(store, app, &name)? else { continue };
        if is_marked(store, app, &name, &value)? {
            found.extend(Secret::read(store, app, &name));
        }
    }
    Ok(found)
}

/// Copies the secrets that azproxy made for `app` in the network before into the folder of the one of now, and says how many. One that is here already stays.
///
/// # Errors
///
/// As [`made`], and the failure of a file that cannot be written.
pub fn bring(before: &Store, now: &Store, app: &str) -> Result<usize, Failure> {
    let mut brought = 0;
    for secret in made(before, app)? {
        if text_of(now, app, &secret.name)?.is_none() {
            secret.keep(now, app).map_err(|why| Failure::new(azdrive_cli::tools::exit::IO, "io", why))?;
            brought += 1;
        }
    }
    Ok(brought)
}

/// The text of a secret; `None` when it is not there or empty.
fn text_of(store: &Store, app: &str, name: &str) -> Result<Option<String>, Failure> {
    text_in(&folder(store, app).join(name))
}

/// Which of the secrets `names` of `app` are not here and come from a person alone: the password of a database, one that he set on another server, and one that
/// he had set in the network before, whose folder is `before`. azproxy makes the others when the app starts.
///
/// # Errors
///
/// An IO failure (74) for a file that cannot be read.
pub fn lacks(store: &Store, app: &str, names: &[String], before: &Store) -> Result<Vec<String>, Failure> {
    // The relay gives the app the password of its database, and reads the one of the database itself.
    let relay = crate::relay::store::secrets_named(&store.site(app)?.relay_dir());
    let has_relay = !relay.names.is_empty();
    let mut missing = Vec::new();
    for name in relay.names.iter().chain(names.iter().filter(|name| !relay.names.contains(name))) {
        let is_from_the_relay = has_relay && name == "DB_PASSWORD" && !relay.names.contains(name);
        if is_from_the_relay || !name_ok(name) || text_of(store, app, name)?.is_some() {
            continue;
        }
        let set_before = match text_of(before, app, name)? {
            Some(value) => !is_marked(before, app, name, &value)?,
            None => false,
        };
        if relay.names.contains(name) || crate::takeaway::is_database_password(name) || elsewhere(store, app, name)?.is_some() || set_before {
            missing.push(name.clone());
        }
    }
    Ok(missing)
}

impl Secret {
    /// The secret `name` of `app`; `None` when it is not there or empty.
    #[must_use]
    pub fn read(store: &Store, app: &str, name: &str) -> Option<Secret> {
        if !name_ok(name) {
            return None;
        }
        let file = folder(store, app).join(name);
        let value = String::from_utf8(perm::read_capped(&file, MOST_VALUE as u64).ok()?).ok()?.trim().to_string();
        if value.is_empty() {
            return None;
        }
        // One whose mark cannot be read counts as one that a person set, and is handed to nobody.
        let ours = is_marked(store, app, name, &value).unwrap_or(false);
        let made = if ours { fs::metadata(&file).and_then(|meta| meta.modified()).ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map_or(0, |at| at.as_secs()) } else { 0 };
        Some(Secret { name: name.to_string(), value, made })
    }

    /// The secrets `names` of `app` that are there.
    #[must_use]
    pub fn all(store: &Store, app: &str, names: &[String]) -> Vec<Secret> {
        names.iter().take(MOST).filter_map(|name| Secret::read(store, app, name)).collect()
    }

    #[must_use]
    pub fn digest(&self) -> [u8; 16] {
        let mut out = [0u8; 16];
        out.copy_from_slice(&digest(&self.name, &self.value)[..16]);
        out
    }

    #[must_use]
    pub fn told(&self) -> Told {
        Told { name: self.name.clone(), made: (self.made > 0).then(|| (self.made, self.digest())) }
    }

    /// Whether the secret that another server made (when, its digest) takes the place of this one.
    #[must_use]
    pub fn gives_way_to(&self, theirs: (u64, [u8; 16])) -> bool {
        self.made > 0 && theirs.0 > 0 && theirs.1 != self.digest() && theirs < (self.made, self.digest())
    }

    #[must_use]
    pub fn to_text(&self) -> String {
        format!("{} {} {}\n", self.made, self.name, hex(self.value.as_bytes()))
    }

    /// Reads what [`Secret::to_text`] wrote at the time `now`, for the secret `name`. A date that is none or lies ahead is refused.
    #[must_use]
    pub fn parse(text: &str, name: &str, now: u64) -> Option<Secret> {
        let words: Vec<&str> = text.strip_suffix('\n')?.split(' ').collect();
        let [made, have, value] = words.as_slice() else { return None };
        let made = made.parse::<u64>().ok().filter(|made| *made > 0 && *made <= now.saturating_add(86_400))?;
        let value = String::from_utf8(unhex_vec(value)?).ok()?;
        let fine = *have == name && name_ok(name) && !value.is_empty() && value.len() <= MOST_VALUE && !value.contains(['\n', '\r', '\0']);
        fine.then(|| Secret { name: name.to_string(), value, made })
    }

    /// Writes the secret that another server made here, with its date.
    ///
    /// # Errors
    ///
    /// The words of the disk.
    pub fn keep(&self, store: &Store, app: &str) -> Result<(), String> {
        perm::make_private_dir(&store.secrets_dir()).map_err(|failure| failure.message)?;
        perm::make_private_dir(&folder(store, app)).map_err(|failure| failure.message)?;
        let file = folder(store, app).join(&self.name);
        perm::write_file(&file, self.value.as_bytes(), 0o600, true).map_err(|failure| failure.message)?;
        if let Some(at) = UNIX_EPOCH.checked_add(std::time::Duration::from_secs(self.made)) {
            let _ = fs::OpenOptions::new().write(true).open(&file).and_then(|file| file.set_modified(at));
        }
        mark_made(store, app, &self.name, &self.value);
        Ok(())
    }

    /// Takes away a secret that azproxy made here, because a person set one on another server.
    pub fn drop_made(&self, store: &Store, app: &str) {
        if self.made > 0 {
            let _ = fs::remove_file(folder(store, app).join(&self.name));
            let _ = fs::remove_file(mark(store, app, &self.name));
        }
    }
}

/// What a server does about a secret that an app names and that is not here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    /// It is here now: another server had it.
    Fetched,
    /// This server makes it.
    Make,
    /// Another server has it or makes it: the app starts when it came.
    Wait,
    /// The server of that name has one that no azproxy marked: it stays there, and a person sets it here.
    Set(String),
}

#[cfg(test)]
#[path = "secrets_test.rs"]
mod tests;
