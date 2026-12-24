//! The plan of one site: what the owner wants for its versions. Signed records say it ([`crate::control`]); the proxy keeps it
//! in one small file, `state/plan.txt`, which the loop of the site reads once a second ([`crate::runner`]).
//!
//! ```text
//! azproxy-plan 1
//! mode staged
//! rollout <root of the new version> <root of the old version, or -> <percent> <issued>
//! grant <root> <hash of the token, 96 digits> <until, seconds since 1970>
//! ```
//!
//! * The mode is `auto` (a new verified file goes live at once; the default, and the state of a site with no file) or
//!   `staged` (a new verified file is kept and goes live only when a rollout names it).
//! * A rollout is a share of the visitors, from 0 to 100 percent, that gets the new version. The old version is
//!   `-` only at 100 percent: the first release of a site has no old version.
//! * A grant lets one browser that holds a secret token see one version, whatever the share is. The file holds the hash of the
//!   token, never the token. At most [`MAX_GRANTS`] grants.
//!
//! Each record kind changes its own part of the file, under a lock, and writes the whole file again beside and renames it,
//! so a reader never sees a half of it.

use std::fs;

use azdrive_cli::tools::{exit::Failure, perm};
use azlin_sdt::text::{hex, unhex};
use azul_crypto::hash::{self, HashRole};

use crate::store::Store;

/// The first line of the plan file.
pub const PLAN_HEADER: &str = "azproxy-plan 1";
/// The most grants of one site.
pub const MAX_GRANTS: usize = 8;
/// The shortest time a grant lasts, in seconds.
pub const MIN_GRANT_SECONDS: u64 = 60;
/// The longest time a grant lasts, in seconds: 7 days.
pub const MAX_GRANT_SECONDS: u64 = 7 * 24 * 3600;
/// The bytes of a token hash (SHA-384, the role `Id`).
pub const HASH_BYTES: usize = 48;
/// The bytes of the plan file that are read (8 grants are about 1.4 KiB).
pub const MAX_PLAN_BYTES: usize = 16 * 1024;

/// What a new verified file does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// It goes live at once.
    #[default]
    Auto,
    /// It is kept, and goes live when a rollout names it.
    Staged,
}

impl Mode {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Staged => "staged",
        }
    }
}

/// The share of the visitors that gets the new version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rollout {
    pub new: [u8; 32],
    /// `None` only at 100 percent.
    pub old: Option<[u8; 32]>,
    pub percent: u8,
    /// Seconds since 1970 when the owner issued the record.
    pub issued: u64,
}

impl Rollout {
    /// The versions that visitors get without a preview link: during a share these are two.
    #[must_use]
    pub fn shown(&self) -> Vec<[u8; 32]> {
        match self.percent {
            0 => self.old.into_iter().collect(),
            100 => vec![self.new],
            _ => std::iter::once(self.new).chain(self.old).collect(),
        }
    }
}

/// A browser that holds the token may see one version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub root: [u8; 32],
    pub token: [u8; HASH_BYTES],
    /// Seconds since 1970 when the grant ends.
    pub until: u64,
}

/// What the owner wants.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub mode: Mode,
    pub rollout: Option<Rollout>,
    pub grants: Vec<Grant>,
}

/// The hash of the token of a preview, for the site `host`. The role is `Id`; the domain text and the host keep a token of one
/// site from matching on another.
#[must_use]
pub fn token_hash(host: &str, token: &str) -> [u8; HASH_BYTES] {
    let digest = hash::hash_parts(HashRole::Id.alg(), &[b"azproxy-preview-1", &[0u8], host.as_bytes(), &[0u8], token.as_bytes()]);
    let mut out = [0u8; HASH_BYTES];
    let count = digest.bytes.len().min(HASH_BYTES);
    out[..count].copy_from_slice(&digest.bytes[..count]);
    out
}

fn damaged(why: impl Into<String>) -> Failure {
    Failure::config("plan-file", why)
}

/// How many of the grants of `plan` that are on at `now` the running proxy has loaded ([`crate::rollout::note_loaded`]).
#[must_use]
pub fn loaded_previews(store: &Store, plan: &Plan, now: u64) -> usize {
    let text = std::fs::read_to_string(store.loaded_previews_file()).unwrap_or_default();
    plan.grants.iter().filter(|grant| grant.until > now && text.lines().any(|line| line == hex(&grant.token))).count()
}

impl Plan {
    /// Whether this plan names the version with this root (a rollout, or a grant).
    #[must_use]
    pub fn names(&self, root: &[u8; 32]) -> bool {
        self.roots().contains(root)
    }

    /// Whether a rollout of this plan gives the version with this root to visitors. A grant shows a version to one browser and gives it
    /// to nobody else.
    #[must_use]
    pub fn rolls(&self, root: &[u8; 32]) -> bool {
        self.rollout.as_ref().is_some_and(|rollout| rollout.new == *root || rollout.old == Some(*root))
    }

    /// The roots the plan names, each once.
    #[must_use]
    pub fn roots(&self) -> Vec<[u8; 32]> {
        let mut roots: Vec<[u8; 32]> = Vec::new();
        let mut add = |root: [u8; 32]| {
            if !roots.contains(&root) {
                roots.push(root);
            }
        };
        if let Some(rollout) = &self.rollout {
            add(rollout.new);
            if let Some(old) = rollout.old {
                add(old);
            }
        }
        for grant in &self.grants {
            add(grant.root);
        }
        roots
    }

    /// The text of the file.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{PLAN_HEADER}\nmode {}\n", self.mode.word());
        if let Some(rollout) = &self.rollout {
            text.push_str(&format!("rollout {} {} {} {}\n", hex(&rollout.new), rollout.old.map_or_else(|| "-".to_string(), |old| hex(&old)), rollout.percent, rollout.issued));
        }
        for grant in &self.grants {
            text.push_str(&format!("grant {} {} {}\n", hex(&grant.root), hex(&grant.token), grant.until));
        }
        text
    }

    /// Reads the text of the file. The text must be the one way [`Plan::to_text`] writes it.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a file that is too long, has another header, a line that is not known or is out of place, a
    /// value that is no number or no hash, a rollout that is not a rollout, or more grants than the most.
    pub fn parse(text: &str) -> Result<Plan, Failure> {
        if text.len() > MAX_PLAN_BYTES {
            return Err(damaged(format!("the plan file is over {MAX_PLAN_BYTES} bytes")));
        }
        let mut lines = text.lines().enumerate().map(|(at, line)| (at + 1, line));
        if lines.next().map(|(_, line)| line) != Some(PLAN_HEADER) {
            return Err(damaged(format!("the plan file does not start with the line {PLAN_HEADER:?}")));
        }
        let mut plan = Plan::default();
        let mut have_mode = false;
        for (number, line) in lines {
            let bad = |why: &str| damaged(format!("the plan file, line {number}: {why}"));
            let parts: Vec<&str> = line.split(' ').collect();
            match parts.as_slice() {
                ["mode", word] if !have_mode && plan.rollout.is_none() && plan.grants.is_empty() => {
                    plan.mode = match *word {
                        "auto" => Mode::Auto,
                        "staged" => Mode::Staged,
                        _ => return Err(bad("the mode is auto or staged")),
                    };
                    have_mode = true;
                }
                ["rollout", new, old, percent, issued] if have_mode && plan.rollout.is_none() && plan.grants.is_empty() => {
                    let new = unhex::<32>(new).ok_or_else(|| bad("the new version is no root"))?;
                    let old = if *old == "-" { None } else { Some(unhex::<32>(old).ok_or_else(|| bad("the old version is no root"))?) };
                    let percent: u8 = percent.parse::<u8>().ok().filter(|percent| *percent <= 100).ok_or_else(|| bad("the share is a whole number from 0 to 100"))?;
                    let issued: u64 = issued.parse().map_err(|_| bad("the date is no number"))?;
                    if old == Some(new) {
                        return Err(bad("the new and the old version are the same"));
                    }
                    if old.is_none() && percent != 100 {
                        return Err(bad("a rollout with no old version is at 100 percent"));
                    }
                    plan.rollout = Some(Rollout { new, old, percent, issued });
                }
                ["grant", root, token, until] if have_mode && plan.grants.len() < MAX_GRANTS => {
                    let root = unhex::<32>(root).ok_or_else(|| bad("the version of a grant is no root"))?;
                    let token = unhex::<HASH_BYTES>(token).ok_or_else(|| bad("the token of a grant is no hash"))?;
                    let until: u64 = until.parse().map_err(|_| bad("the end of a grant is no number"))?;
                    plan.grants.push(Grant { root, token, until });
                }
                _ => return Err(bad("a line this program does not know, or one that is out of its place")),
            }
        }
        if !have_mode {
            return Err(damaged("the plan file has no line \"mode\""));
        }
        if plan.to_text() != text {
            return Err(damaged("the plan file is not written the one way it is written"));
        }
        Ok(plan)
    }

    /// The plan of the site of `store`; the plan of a site with no file is the default (mode auto, nothing else).
    ///
    /// # Errors
    ///
    /// A config failure (78) for a file that is damaged.
    pub fn load(store: &Store) -> Result<Plan, Failure> {
        let path = store.plan_file();
        if !path.is_file() {
            return Ok(Plan::default());
        }
        Plan::parse(&Store::read_text(&path)?)
    }

    /// Writes the file (mode 0600, beside and renamed).
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, store: &Store) -> Result<(), Failure> {
        perm::write_file(&store.plan_file(), self.to_text().as_bytes(), 0o600, true)
    }

    /// Changes the plan under a lock: reads it, lets `change` edit it, and writes it when `change` says nothing is wrong. Two
    /// records that are applied at the same time (the pull of a link and a command on the server) do not lose each other.
    ///
    /// # Errors
    ///
    /// The failure of `change`, and (74) for a disk that fails, (78) for a plan file that is damaged.
    pub fn update<T>(store: &Store, change: impl FnOnce(&mut Plan) -> Result<T, Failure>) -> Result<T, Failure> {
        store.ensure()?;
        let path = store.plan_lock_file();
        let lock = azul_storage::durable::open_private(&path, fs::OpenOptions::new().create(true).truncate(false).write(true)).map_err(|error| Failure::io(&path.display().to_string(), &error))?;
        lock.lock().map_err(|error| Failure::io(&path.display().to_string(), &error))?;
        let mut plan = Plan::load(store)?;
        let result = change(&mut plan)?;
        plan.save(store)?;
        drop(lock);
        Ok(result)
    }

    /// The sentence the status of the proxy gives for the mode and the rollout: nothing for a site with the default plan.
    #[must_use]
    pub fn describe(&self, store: &Store, now: u64) -> Vec<String> {
        let number = |root: &[u8; 32]| store.version_number(root).map_or_else(|| format!("a version that is not here yet (root {})", &hex(root)[..16]), |number| format!("version {number}"));
        let mut lines = Vec::new();
        match self.mode {
            Mode::Auto => lines.push("mode          auto: a new verified file goes live at once".to_string()),
            Mode::Staged => lines.push("mode          staged: a new verified file is kept and goes live when a rollout names it".to_string()),
        }
        if let Some(rollout) = &self.rollout {
            let line = match (rollout.percent, rollout.old) {
                (100, _) => format!("rollout       everyone gets {} (100%, record of {} seconds ago)", number(&rollout.new), now.saturating_sub(rollout.issued)),
                (0, Some(old)) => format!("rollout       everyone gets {} (0% for {}, record of {} seconds ago)", number(&old), number(&rollout.new), now.saturating_sub(rollout.issued)),
                (percent, Some(old)) => format!("rollout       {percent}% of the visitors get {}, the rest get {} (record of {} seconds ago)", number(&rollout.new), number(&old), now.saturating_sub(rollout.issued)),
                (percent, None) => format!("rollout       {percent}% of the visitors get {}", number(&rollout.new)),
            };
            lines.push(line);
        }
        if !self.grants.is_empty() {
            let running = self.grants.iter().filter(|grant| grant.until > now).count();
            let last = self.grants.iter().map(|grant| grant.until).max().unwrap_or(0);
            lines.push(format!("previews      {} grants, {running} still open; the last ends in {} minutes", self.grants.len(), last.saturating_sub(now) / 60));
        }
        lines
    }
}

#[cfg(test)]
#[path = "plan_test.rs"]
mod tests;
