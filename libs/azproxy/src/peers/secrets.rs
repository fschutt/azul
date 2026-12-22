//! The secrets that a server made for an app (the key of its login cookies): every server that runs the app needs the same ones, or a
//! visitor who is logged in on one is a stranger on the next.
//!
//! The first server that needs one makes it; the others fetch it over the link before they start the app. Two servers that made their own
//! while they could not reach each other end with the one that was made first.
//!
//! Only secrets that azproxy made, and marked, travel. One that a person set (`azproxy set --secret`: a mail password, a key of a service, a
//! database) stays on its server. An app that misses such a secret here does not start here; the server that has it runs the app, and
//! `azproxy status` says what to set. An azproxy before 0.3.0 wrote no marks: what it made gets them once, by its form ([`mark_old_ones`]).

use std::{fs, path::Path, time::UNIX_EPOCH};

use azdrive_cli::tools::perm;
use azlin_sdt::{
    text::{hex, unhex, unhex_vec},
    Suite,
};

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

fn folder(root: &Path, app: &str) -> std::path::PathBuf {
    root.join("secrets").join(app)
}

/// The mark that says azproxy made a secret: it holds the digest of the value, so it says nothing about one that was set later. The marks
/// have a folder of their own (no host starts with a dot): the folder of an app holds its secrets and nothing else.
fn mark(root: &Path, app: &str, name: &str) -> std::path::PathBuf {
    root.join("secrets").join(".made").join(app).join(name)
}

fn mark_text(name: &str, value: &str) -> String {
    hex(&digest(name, value))
}

/// The note that another server (its id is in it) has this secret, set by a person: no value is made up here, also while that server is
/// down and after a restart of this one.
fn elsewhere_file(root: &Path, app: &str, name: &str) -> std::path::PathBuf {
    root.join("secrets").join(".elsewhere").join(app).join(name)
}

/// Keeps or takes away the note that `server` has the secret and this one is to have it from a person.
pub fn note_elsewhere(root: &Path, app: &str, name: &str, server: Option<&str>) {
    let file = elsewhere_file(root, app, name);
    match server {
        Some(server) if elsewhere(root, app, name).as_deref() != Some(server) => {
            let dir = root.join("secrets").join(".elsewhere");
            let _ = perm::make_private_dir(&root.join("secrets")).and_then(|()| perm::make_private_dir(&dir)).and_then(|()| perm::make_private_dir(&dir.join(app))).and_then(|()| perm::write_file(&file, server.as_bytes(), 0o600, true));
        }
        Some(_) => {}
        None if file.is_file() => drop(fs::remove_file(&file)),
        None => {}
    }
}

/// The id of the server that has the secret, by the note of [`note_elsewhere`].
#[must_use]
pub fn elsewhere(root: &Path, app: &str, name: &str) -> Option<String> {
    fs::read_to_string(elsewhere_file(root, app, name)).ok().map(|text| text.trim().to_string()).filter(|id| !id.is_empty())
}

/// Notes that the value of `name` was made here (or by another server of the network).
pub fn mark_made(root: &Path, app: &str, name: &str, value: &str) {
    // A mark that cannot be written costs only that the secret counts as one that a person set.
    let _ = perm::make_private_dir(&root.join("secrets").join(".made")).and_then(|()| perm::make_private_dir(&root.join("secrets").join(".made").join(app)));
    let _ = perm::write_file(&mark(root, app, name), mark_text(name, value).as_bytes(), 0o600, true);
}

/// What [`crate::app::secrets_of`] makes: 32 random bytes in small hex digits.
fn looks_made(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Gives the secrets that an azproxy before 0.3.0 made their mark. It wrote none, and without one the key of the login cookies of a site of
/// that time never reaches the second server, which then does not start the app.
///
/// This happens once, at the first start of a version that does it: what a person sets later is never taken for one of them. Until then only
/// the form tells ([`looks_made`]), so a key of a service with that very form goes to the other servers that run the app, too. `is_kept` says
/// of a site and a name that the secret is one of a database, which stays.
pub fn mark_old_ones(root: &Path, is_kept: impl Fn(&str, &str) -> bool) {
    let dir = root.join("secrets");
    let looked = dir.join(".looked");
    if looked.exists() {
        return;
    }
    let names = |dir: &Path| fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| !name.starts_with('.')).collect::<Vec<_>>();
    for app in names(&dir) {
        for name in names(&dir.join(&app)) {
            if let Some(secret) = Secret::read(root, &app, &name).filter(|secret| secret.made == 0 && looks_made(&secret.value) && !is_kept(&app, &name)) {
                mark_made(root, &app, &name, &secret.value);
            }
        }
    }
    let _ = perm::make_private_dir(&dir).and_then(|()| perm::write_file(&looked, b"", 0o600, true));
}

impl Secret {
    /// The secret `name` of `app`; `None` when it is not there or empty.
    #[must_use]
    pub fn read(root: &Path, app: &str, name: &str) -> Option<Secret> {
        if !name_ok(name) {
            return None;
        }
        let file = folder(root, app).join(name);
        let value = String::from_utf8(perm::read_capped(&file, MOST_VALUE as u64).ok()?).ok()?.trim().to_string();
        if value.is_empty() {
            return None;
        }
        let ours = fs::read_to_string(mark(root, app, name)).is_ok_and(|text| text.trim() == mark_text(name, &value));
        let made = if ours { fs::metadata(&file).and_then(|meta| meta.modified()).ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map_or(0, |at| at.as_secs()) } else { 0 };
        Some(Secret { name: name.to_string(), value, made })
    }

    /// The secrets `names` of `app` that are there.
    #[must_use]
    pub fn all(root: &Path, app: &str, names: &[String]) -> Vec<Secret> {
        names.iter().take(MOST).filter_map(|name| Secret::read(root, app, name)).collect()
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
    pub fn keep(&self, root: &Path, app: &str) -> Result<(), String> {
        perm::make_private_dir(&root.join("secrets")).map_err(|failure| failure.message)?;
        perm::make_private_dir(&folder(root, app)).map_err(|failure| failure.message)?;
        let file = folder(root, app).join(&self.name);
        perm::write_file(&file, self.value.as_bytes(), 0o600, true).map_err(|failure| failure.message)?;
        if let Some(at) = UNIX_EPOCH.checked_add(std::time::Duration::from_secs(self.made)) {
            let _ = fs::OpenOptions::new().write(true).open(&file).and_then(|file| file.set_modified(at));
        }
        mark_made(root, app, &self.name, &self.value);
        Ok(())
    }

    /// Takes away a secret that azproxy made here, because a person set one on another server.
    pub fn drop_made(&self, root: &Path, app: &str) {
        if self.made > 0 {
            let _ = fs::remove_file(folder(root, app).join(&self.name));
            let _ = fs::remove_file(mark(root, app, &self.name));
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
