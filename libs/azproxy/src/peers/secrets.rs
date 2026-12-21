//! The secrets that a server made for an app (the key of its login cookies): every server that runs the app needs the same ones, or a
//! visitor who is logged in on one is a stranger on the next.
//!
//! The first server that needs one makes it; the others fetch it over the link before they start the app. Two servers that made their own
//! while they could not reach each other end with the one that was made first.
//!
//! Only secrets that azproxy made, and marked, travel. One that a person set (`azproxy set --secret`: a mail password, a key of a service, a
//! database) stays on its server, and so does one that an azproxy before 0.3.0 made, because nothing tells the two apart. An app that
//! misses such a secret here does not start here; the server that has it runs the app, and `azproxy status` says what to set.

use std::{fs, path::Path, time::UNIX_EPOCH};

use azdrive_cli::tools::perm;
use azlin_sdt::{
    text::{hex, unhex_vec},
    Suite,
};

/// The most secrets of an app, and the most bytes of one.
pub const MOST: usize = 64;
pub const MOST_VALUE: usize = 4096;

/// The secrets of an app on this server.
#[derive(Clone, PartialEq, Eq)]
pub struct Held {
    /// When the first of them was made (seconds since 1970); 0 when one of them has no mark of azproxy: these are never handed out.
    pub made: u64,
    pub values: Vec<(String, String)>,
}

impl std::fmt::Debug for Held {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Held").field("made", &self.made).field("names", &self.values.iter().map(|(name, _)| name).collect::<Vec<_>>()).finish()
    }
}

fn digest(values: &[(String, String)]) -> [u8; 32] {
    let text: String = values.iter().map(|(name, value)| format!("{name} {}\n", hex(value.as_bytes()))).collect();
    Suite::DEFAULT.digest(&[b"azproxy-app-secrets", text.as_bytes()])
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
    hex(&digest(&[(name.to_string(), value.to_string())]))
}

/// Notes that the value of `name` was made here (or by another server of the network).
pub fn mark_made(root: &Path, app: &str, name: &str, value: &str) {
    // A mark that cannot be written costs only that the secret counts as one that a person set.
    let _ = perm::make_private_dir(&root.join("secrets").join(".made")).and_then(|()| perm::make_private_dir(&root.join("secrets").join(".made").join(app)));
    let _ = perm::write_file(&mark(root, app, name), mark_text(name, value).as_bytes(), 0o600, true);
}

impl Held {
    /// The secrets `names` of `app`; `None` when one of them is not there.
    #[must_use]
    pub fn read(root: &Path, app: &str, names: &[String]) -> Option<Held> {
        if names.is_empty() || names.len() > MOST {
            return None;
        }
        let mut held = Held { made: u64::MAX, values: Vec::new() };
        for name in names {
            let file = folder(root, app).join(name);
            let value = String::from_utf8(perm::read_capped(&file, MOST_VALUE as u64).ok()?).ok()?.trim().to_string();
            if value.is_empty() {
                return None;
            }
            let ours = fs::read_to_string(mark(root, app, name)).is_ok_and(|text| text.trim() == mark_text(name, &value));
            let at = if ours { fs::metadata(&file).and_then(|meta| meta.modified()).ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map_or(0, |at| at.as_secs()) } else { 0 };
            held.made = held.made.min(at);
            held.values.push((name.clone(), value));
        }
        Some(held)
    }

    #[must_use]
    pub fn digest(&self) -> [u8; 16] {
        let mut out = [0u8; 16];
        out.copy_from_slice(&digest(&self.values)[..16]);
        out
    }

    /// Whether the secrets of another server (when they were made, their digest) take the place of these.
    #[must_use]
    pub fn gives_way_to(&self, theirs: (u64, [u8; 16])) -> bool {
        self.made > 0 && theirs.0 > 0 && theirs.1 != self.digest() && theirs < (self.made, self.digest())
    }

    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("made {}\n", self.made);
        for (name, value) in &self.values {
            text.push_str(&format!("{name} {}\n", hex(value.as_bytes())));
        }
        text
    }

    /// Reads what [`Held::to_text`] wrote at the time `now`, for exactly the secrets `names`. A date that is none or lies ahead is refused.
    #[must_use]
    pub fn parse(text: &str, names: &[String], now: u64) -> Option<Held> {
        let mut lines = text.lines();
        let mut held = Held { made: lines.next()?.strip_prefix("made ")?.parse().ok()?, values: Vec::new() };
        if held.made == 0 || held.made > now.saturating_add(86_400) {
            return None;
        }
        for name in names {
            let (have, value) = lines.next()?.split_once(' ')?;
            let value = String::from_utf8(unhex_vec(value)?).ok()?;
            if have != name || value.is_empty() || value.len() > MOST_VALUE || value.contains(['\n', '\r', '\0']) {
                return None;
            }
            held.values.push((name.clone(), value));
        }
        lines.next().is_none().then_some(held)
    }

    /// Writes the secrets of another server here, with the date they were made there.
    ///
    /// # Errors
    ///
    /// The words of the disk.
    pub fn keep(&self, root: &Path, app: &str) -> Result<(), String> {
        perm::make_private_dir(&root.join("secrets")).map_err(|failure| failure.message)?;
        perm::make_private_dir(&folder(root, app)).map_err(|failure| failure.message)?;
        for (name, value) in &self.values {
            let file = folder(root, app).join(name);
            perm::write_file(&file, value.as_bytes(), 0o600, true).map_err(|failure| failure.message)?;
            if let Some(at) = UNIX_EPOCH.checked_add(std::time::Duration::from_secs(self.made)) {
                let _ = fs::OpenOptions::new().write(true).open(&file).and_then(|file| file.set_modified(at));
            }
            mark_made(root, app, name, value);
        }
        Ok(())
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
