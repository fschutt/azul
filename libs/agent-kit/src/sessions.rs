//! The small files a program keeps for a session of an agent: a folder for each session, named by a digest of its id so that no id can name
//! another folder. The one file this crate writes is `hinted`, the mark that the hint was shown; a program puts its own files in the folder
//! ([`Sessions::dir_of`]), for example the asks that its guard against polling counts.
//!
//! The folders are bounded: a folder that was not touched for [`SESSION_DAYS`] days is removed, and so are the oldest ones when there are
//! more than [`MOST_SESSIONS`].

use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::caller::Caller;

/// The session folders kept: the oldest are removed when a new one is made.
pub const MOST_SESSIONS: usize = 200;
/// A session folder that was not touched for this long is removed.
pub const SESSION_DAYS: u64 = 14;
/// A caller that tells no session id is hinted again after this long, as it cannot be told from the next one.
pub const HINT_AGAIN_MS: u64 = 3_600_000;
/// The longest name of a session folder.
const LONGEST_NAME: usize = 64;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub struct Sessions {
    /// The folder the session folders are made in (`<state folder of the program>/agent`).
    pub dir: PathBuf,
    /// The name of the folder of a session id: a digest of the id, made by the program with its own hash role, so that this crate has none.
    /// A name that is not letters, digits, `-` and `_`, or is empty or long, is no name: the folder is not made.
    pub name_of: fn(&str) -> Option<String>,
}

impl Sessions {
    /// The folder of a session, made when it is not there. A caller with no session id has the folder `unknown`.
    pub fn dir_of(&self, session: Option<&str>) -> Option<PathBuf> {
        let name = match session {
            Some(id) => (self.name_of)(id)?,
            None => "unknown".to_string(),
        };
        if name.is_empty() || name.len() > LONGEST_NAME || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return None;
        }
        let dir = self.dir.join(name);
        if !dir.is_dir() {
            self.prune(now_ms());
            make_private_dirs(&dir).ok()?;
        }
        Some(dir)
    }

    /// Removes the session folders that are old, and the oldest ones when there are more than [`MOST_SESSIONS`].
    fn prune(&self, now: u64) {
        let mut found: Vec<(u64, PathBuf)> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| {
                let touched = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64);
                (touched, e.path())
            })
            .collect();
        found.sort_unstable();
        let too_many = found.len().saturating_sub(MOST_SESSIONS - 1);
        for (at, (touched, path)) in found.into_iter().enumerate() {
            let old = now.saturating_sub(touched) > SESSION_DAYS * 86_400_000;
            if old || at < too_many {
                let _ = fs::remove_dir_all(path);
            }
        }
    }

    /// The hint, when this session has not had it. Asking marks the session as hinted. A person is never hinted. A caller with no session id
    /// is hinted again after [`HINT_AGAIN_MS`].
    pub fn hint_once(&self, caller: &Caller, hint: &'static str, now: u64) -> Option<&'static str> {
        if !caller.is_agent() {
            return None;
        }
        let marker = self.dir_of(caller.session())?.join("hinted");
        let before: Option<u64> = fs::read_to_string(&marker).ok().and_then(|t| t.trim().parse().ok());
        let again = caller.session().is_none() && before.is_some_and(|t| now.saturating_sub(t) >= HINT_AGAIN_MS);
        if before.is_some() && !again {
            return None;
        }
        std::io::Write::write_all(&mut private_options().open(&marker).ok()?, now.to_string().as_bytes()).ok()?;
        Some(hint)
    }
}

/// Makes `dir` and the folders above it that are missing, for this user alone (`rwx------` on Unix,
/// whatever the umask is).
fn make_private_dirs(dir: &std::path::Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// Opens (and makes when new) a file for writing, for this user alone (`rw-------` on Unix, whatever
/// the umask is).
fn private_options() -> std::fs::OpenOptions {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

#[cfg(test)]
#[path = "sessions_test.rs"]
mod tests;
